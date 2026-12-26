//! A prepared statement of `node:sqlite` (`node_sqlite.rs`), kept for as long as its JavaScript
//! object: binding, stepping and reading rows as Node does. It uses SQLite's C interface directly,
//! because rusqlite keeps its connection borrowed while it prepares, and SQLite can call a
//! JavaScript function that prepares another statement then.

use crate::node_sqlite::{c_text, cell, copied, flag, items, to_value, Database, Fault};
use rusqlite::{
    ffi,
    types::{Value, ValueRef},
};
use serde_json::{json, Value as Json};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_int;
use std::ptr::NonNull;
use std::rc::Rc;

thread_local! {
    /// What SQLite uses for the statements of this thread.
    static BYTES: Cell<i64> = const { Cell::new(0) };
}

/// The memory of the live statements, which V8 does not see.
pub fn live_bytes() -> i64 {
    BYTES.get()
}

pub struct Statement {
    handle: NonNull<ffi::sqlite3_stmt>,
    /// The connection cannot close before `Drop` has finalized the statement.
    pub database: Rc<Database>,
    /// The JavaScript object, when there is one (the unit tests have none).
    owner: Option<v8::Weak<v8::Value>>,
    bare_names: RefCell<Option<HashMap<String, c_int>>>,
    busy: Cell<bool>,
    generation: Cell<u32>,
    /// The iterator has the names. SQLite prepares a statement anew only when it starts to run.
    named: Cell<bool>,
    id: u32,
    bytes: i64,
    /// It belongs to a tag store.
    is_tagged: bool,
}

impl Drop for Statement {
    fn drop(&mut self) {
        BYTES.set(BYTES.get() - self.bytes);
        self.database.statements.borrow_mut().remove(&self.id);
        // SAFETY: the handle is finalized once, here, and `database` is still open.
        unsafe { ffi::sqlite3_finalize(self.handle.as_ptr()) };
    }
}

/// The statement is running: nothing may step, reset or finalize it.
pub struct Busy<'a>(&'a Cell<bool>);

impl<'a> Busy<'a> {
    pub fn of(busy: &'a Cell<bool>) -> Busy<'a> {
        busy.set(true);
        Busy(busy)
    }
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

/// Resets the statement after its rows are read, also after an error.
struct Finished<'a>(&'a Statement);

impl Drop for Finished<'_> {
    fn drop(&mut self) {
        self.0.reset();
    }
}

impl Statement {
    /// The first statement of `sql`, if it has one: text after it is ignored.
    pub fn prepare(
        database: Rc<Database>,
        sql: &str,
        owner: Option<v8::Weak<v8::Value>>,
        is_tagged: bool,
    ) -> Result<Option<Statement>, Fault> {
        let sql = c_text(sql);
        let mut handle = std::ptr::null_mut();
        // SAFETY: the connection is open and `sql` ends with a null character.
        database.check(unsafe {
            let tail = std::ptr::null_mut();
            ffi::sqlite3_prepare_v2(database.handle(), sql.as_ptr(), -1, &mut handle, tail)
        })?;
        let Some(handle) = NonNull::new(handle) else {
            return Ok(None);
        };
        let counter = ffi::SQLITE_STMTSTATUS_MEMUSED;
        // SAFETY: the statement is live.
        let bytes = i64::from(unsafe { ffi::sqlite3_stmt_status(handle.as_ptr(), counter, 0) });
        BYTES.set(BYTES.get() + bytes);
        Ok(Some(Statement {
            bytes,
            is_tagged,
            handle,
            database,
            owner,
            bare_names: RefCell::new(None),
            busy: Cell::new(false),
            generation: Cell::new(0),
            named: Cell::new(false),
            id: 0,
        }))
    }

    /// The id JavaScript knows it by, which the database notes until it is finalized.
    pub fn known_as(mut self, id: u32) -> Statement {
        self.id = id;
        self.database.statements.borrow_mut().insert(id);
        self
    }

    fn raw(&self) -> *mut ffi::sqlite3_stmt {
        self.handle.as_ptr()
    }

    /// The JavaScript object was collected, and no call is using the statement.
    pub fn is_abandoned(&self) -> bool {
        !self.is_busy() && self.owner.as_ref().is_some_and(v8::Weak::is_empty)
    }

    /// An iterator of a tag store has begun and not ended.
    pub fn outlives_close(&self) -> bool {
        // SAFETY: the statement is live.
        self.is_tagged && unsafe { ffi::sqlite3_stmt_busy(self.raw()) } != 0
    }

    pub fn is_busy(&self) -> bool {
        self.busy.get()
    }

    pub fn occupy(&self) -> Busy<'_> {
        Busy::of(&self.busy)
    }

    pub fn generation(&self) -> u32 {
        self.generation.get()
    }

    /// SQLite may prepare it anew when it runs again, so its iterator needs the names again.
    pub fn reset(&self) -> c_int {
        self.named.set(false);
        // SAFETY: the handle is live until `Drop`, here and in every call below.
        unsafe { ffi::sqlite3_reset(self.raw()) }
    }

    /// Reset the statement, which ends its iterators, and bind the values of the request.
    pub fn restart(&self, request: &Json) -> Result<(), Fault> {
        self.generation.set(self.generation.get().wrapping_add(1));
        self.database.check(self.reset())?;
        self.database
            .check(unsafe { ffi::sqlite3_clear_bindings(self.raw()) })?;
        if flag(request, "template") {
            return self.bind_template(request);
        }
        self.bind_named(request)?;
        self.bind_positional(request)
    }

    /// The values of a template literal: one for each parameter, names or not.
    fn bind_template(&self, request: &Json) -> Result<(), Fault> {
        let values = items(request, "positional");
        if values.len() != self.parameter_count() as usize {
            let message = "SQLite parameters must be bound using template literal placeholders.";
            return Err(Fault::new("TypeError", "ERR_INVALID_ARG_VALUE", message));
        }
        for (index, value) in (1..).zip(values) {
            self.bind_value(index, value)?;
        }
        Ok(())
    }

    fn parameter_count(&self) -> c_int {
        unsafe { ffi::sqlite3_bind_parameter_count(self.raw()) }
    }

    fn bind_named(&self, request: &Json) -> Result<(), Fault> {
        let (named, allow_bare) = (items(request, "named"), flag(request, "bare"));
        if allow_bare && request["named"].is_array() {
            self.learn_bare_names()?;
        }
        for pair in named {
            let key = pair[0].as_str().unwrap_or("");
            match self.named_index(key, allow_bare) {
                Some(index) => self.bind_value(index, &pair[1])?,
                None if flag(request, "unknown") => {}
                None => return Err(Fault::state(format!("Unknown named parameter '{key}'"))),
            }
        }
        Ok(())
    }

    /// Anonymous values fill the parameters that have no name, in order.
    fn bind_positional(&self, request: &Json) -> Result<(), Fault> {
        let mut index = 1;
        for cell in items(request, "positional") {
            while self.has_name(index) {
                index += 1;
            }
            self.bind_value(index, cell)?;
            index += 1;
        }
        Ok(())
    }

    fn parameter_name(&self, index: c_int) -> Option<String> {
        unsafe { copied(ffi::sqlite3_bind_parameter_name(self.raw(), index)) }
    }

    /// `?` has no name, and `?NNN` is positional too.
    fn has_name(&self, index: c_int) -> bool {
        self.parameter_name(index)
            .is_some_and(|name| !name.starts_with('?'))
    }

    /// Node's "bare" names: each parameter without its prefix character, so that the key `1`
    /// binds `?1`. Only a plain `?` has no name. As in Node, a conflict is an error once: the
    /// names found before it stay.
    fn learn_bare_names(&self) -> Result<(), Fault> {
        let mut bare_names = self.bare_names.borrow_mut();
        if bare_names.is_some() {
            return Ok(());
        }
        let names = bare_names.insert(HashMap::new());
        for index in 1..=self.parameter_count() {
            let Some(full) = self.parameter_name(index) else {
                continue;
            };
            let bare: String = full.chars().skip(1).collect();
            if let Some(first) = names
                .get(&bare)
                .and_then(|index| self.parameter_name(*index))
            {
                return Err(Fault::state(format!(
                    "Cannot create bare named parameter '{bare}' because of conflicting names '{first}' and '{full}'."
                )));
            }
            names.insert(bare, index);
        }
        Ok(())
    }

    /// The index a named key binds to: the key as written, else (when allowed) without its prefix.
    fn named_index(&self, key: &str, allow_bare: bool) -> Option<c_int> {
        let full = c_text(key);
        let index = unsafe { ffi::sqlite3_bind_parameter_index(self.raw(), full.as_ptr()) };
        if index > 0 {
            return Some(index);
        }
        // (the bare name, too, ends at a null character)
        let names = self.bare_names.borrow();
        let bare = names.as_ref().filter(|_| allow_bare)?;
        bare.get(full.to_str().ok()?).copied()
    }

    fn bind_value(&self, index: c_int, cell: &Json) -> Result<(), Fault> {
        let value = to_value(cell, index as usize)?;
        let statement = self.raw();
        // SAFETY: SQLite copies text and blobs (SQLITE_TRANSIENT) before the call returns.
        self.database.check(unsafe {
            match &value {
                Value::Null => ffi::sqlite3_bind_null(statement, index),
                Value::Integer(integer) => ffi::sqlite3_bind_int64(statement, index, *integer),
                Value::Real(real) => ffi::sqlite3_bind_double(statement, index, *real),
                Value::Text(text) => ffi::sqlite3_bind_text64(
                    statement,
                    index,
                    text.as_ptr().cast(),
                    text.len() as u64,
                    ffi::SQLITE_TRANSIENT(),
                    ffi::SQLITE_UTF8 as u8,
                ),
                Value::Blob(bytes) => ffi::sqlite3_bind_blob64(
                    statement,
                    index,
                    bytes.as_ptr().cast(),
                    bytes.len() as u64,
                    ffi::SQLITE_TRANSIENT(),
                ),
            }
        })
    }

    /// One step: whether there is a row.
    fn step(&self) -> Result<bool, Fault> {
        match unsafe { ffi::sqlite3_step(self.raw()) } {
            ffi::SQLITE_ROW => Ok(true),
            ffi::SQLITE_DONE => Ok(false),
            _ => {
                self.named.set(false);
                Err(self.database.fault())
            }
        }
    }

    /// `run` steps once: that makes every change of the statement, and reads at most one row.
    pub fn run(&self) -> Result<Json, Fault> {
        unsafe { ffi::sqlite3_step(self.raw()) };
        self.database.check(self.reset())?;
        let connection = self.database.handle();
        let (changes, rowid) = unsafe {
            (
                ffi::sqlite3_changes64(connection),
                ffi::sqlite3_last_insert_rowid(connection),
            )
        };
        Ok(json!({"changes": changes.to_string(), "rowid": rowid.to_string()}))
    }

    pub fn first_row(&self, big_ints: bool) -> Result<Json, Fault> {
        let _finished = Finished(self);
        let mut rows = Vec::new();
        if self.step()? && self.column_count() > 0 {
            rows.push(self.read_row(big_ints)?);
        }
        Ok(json!({"columns": self.column_names(), "rows": rows}))
    }

    pub fn every_row(&self, big_ints: bool) -> Result<Json, Fault> {
        let _finished = Finished(self);
        let mut rows = Vec::new();
        while self.step()? {
            rows.push(self.read_row(big_ints)?);
        }
        Ok(json!({"columns": self.column_names(), "rows": rows}))
    }

    /// The next row of an iterator. The names come with the first one.
    pub fn next_row(&self, big_ints: bool) -> Result<Json, Fault> {
        if !self.step()? {
            self.reset();
            return Ok(json!({"done": true}));
        }
        let mut reply = json!({"row": self.read_row(big_ints)?});
        if !self.named.replace(true) {
            reply["columns"] = json!(self.column_names());
        }
        Ok(reply)
    }

    fn column_count(&self) -> c_int {
        unsafe { ffi::sqlite3_column_count(self.raw()) }
    }

    fn column_names(&self) -> Vec<String> {
        let name = |index| unsafe { copied(ffi::sqlite3_column_name(self.raw(), index)) };
        (0..self.column_count())
            .map(|index| name(index).unwrap_or_default())
            .collect()
    }

    fn read_row(&self, big_ints: bool) -> Result<Json, Fault> {
        let cells = (0..self.column_count())
            .map(|index| cell(self.column(index), big_ints))
            .collect::<Result<Vec<_>, Fault>>()?;
        Ok(Json::Array(cells))
    }

    fn column(&self, index: c_int) -> ValueRef<'_> {
        let row = self.raw();
        // SAFETY: the statement is on a row, and the caller copies the value before the next call.
        unsafe {
            match ffi::sqlite3_column_type(row, index) {
                ffi::SQLITE_INTEGER => ValueRef::Integer(ffi::sqlite3_column_int64(row, index)),
                ffi::SQLITE_FLOAT => ValueRef::Real(ffi::sqlite3_column_double(row, index)),
                ffi::SQLITE_TEXT => {
                    let text = ffi::sqlite3_column_text(row, index);
                    ValueRef::Text(bytes_at(text, ffi::sqlite3_column_bytes(row, index)))
                }
                ffi::SQLITE_BLOB => {
                    let blob = ffi::sqlite3_column_blob(row, index);
                    ValueRef::Blob(bytes_at(blob.cast(), ffi::sqlite3_column_bytes(row, index)))
                }
                _ => ValueRef::Null,
            }
        }
    }

    pub fn columns(&self) -> Json {
        let statement = self.raw();
        let describe = |index| unsafe {
            json!({
                "column": copied(ffi::sqlite3_column_origin_name(statement, index)),
                "database": copied(ffi::sqlite3_column_database_name(statement, index)),
                "name": copied(ffi::sqlite3_column_name(statement, index)),
                "table": copied(ffi::sqlite3_column_table_name(statement, index)),
                "type": copied(ffi::sqlite3_column_decltype(statement, index)),
            })
        };
        (0..self.column_count()).map(describe).collect()
    }

    pub fn source_sql(&self) -> Option<String> {
        unsafe { copied(ffi::sqlite3_sql(self.raw())) }
    }

    /// The SQL with the values that are bound now. SQLite has none when it would be too long.
    pub fn expanded_sql(&self) -> Option<String> {
        // SAFETY: the string is ours to free, after it is copied.
        unsafe {
            let expanded = ffi::sqlite3_expanded_sql(self.raw());
            let sql = copied(expanded);
            ffi::sqlite3_free(expanded.cast());
            sql
        }
    }
}

/// The bytes of a text or blob, which SQLite gives as null when there are none.
///
/// # Safety
/// `start` is null or points at `length` bytes that outlive `'a`.
pub unsafe fn bytes_at<'a>(start: *const u8, length: c_int) -> &'a [u8] {
    if start.is_null() {
        return &[];
    }
    std::slice::from_raw_parts(start, length as usize)
}
