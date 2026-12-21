//! The engine behind `node:sqlite` (`DatabaseSync` / `StatementSync`): bundled SQLite through
//! rusqlite. `node_sqlite.js` speaks to it with one JSON request per call and gets one JSON
//! response (`call`); the V8 binding is `node_sqlite_native.rs`, a prepared statement is
//! `node_sqlite_statement.rs`. Both kinds live in thread-local tables (one worker thread per V8
//! isolate) until they are closed or `reset()`.
//!
//! Value cells cross the boundary losslessly: JSON `null`, strings and finite numbers are
//! themselves; integers, blobs and non-finite reals are tagged objects (`{"int": "…"}`,
//! `{"blob": 0}`, `{"real": "…"}`). The number of a blob is its place in the list of blobs that
//! goes beside the request or the response. JavaScript numbers are always sent as `{"real"}` so
//! that no float is rounded by a JSON parser.

use crate::node_sqlite_statement::Statement;
use rusqlite::{
    config::DbConfig,
    ffi,
    types::{Value, ValueRef},
    Connection, OpenFlags,
};
use serde_json::{json, Value as Json};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, CStr, CString};
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Duration;

/// 2^53 - 1: the largest integer a JavaScript number holds exactly.
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
/// The first number of statements at which `prepare` looks for what JavaScript has dropped.
const SWEEP_AT: usize = 256;

pub type Blobs = Vec<Vec<u8>>;

/// Everything this thread holds open. An id is never used twice.
#[derive(Default)]
struct Registry {
    statements: RefCell<HashMap<u64, Statement>>,
    databases: RefCell<HashMap<u64, Rc<Database>>>,
    last_id: Cell<u64>,
    sweep_at: Cell<usize>,
}

impl Registry {
    fn next_id(&self) -> u64 {
        self.last_id.set(self.last_id.get() + 1);
        self.last_id.get()
    }
}

thread_local! {
    static REGISTRY: Registry = Registry::default();
}

/// An open connection. Its statements hold it too, so it closes after the last of them.
pub struct Database(Connection);

impl Database {
    pub fn handle(&self) -> *mut ffi::sqlite3 {
        // SAFETY: the pointer is used only while `self` keeps the connection open.
        unsafe { self.0.handle() }
    }

    /// The error of a result code that is not `SQLITE_OK`, as SQLite describes it now.
    pub fn check(&self, code: c_int) -> Result<(), Fault> {
        match code {
            ffi::SQLITE_OK => Ok(()),
            _ => Err(self.fault()),
        }
    }

    pub fn fault(&self) -> Fault {
        // SAFETY: the connection is open, and the message is copied before SQLite runs again.
        let (code, message) = unsafe {
            let message = copied(ffi::sqlite3_errmsg(self.handle()));
            (ffi::sqlite3_extended_errcode(self.handle()), message)
        };
        Fault::sqlite(code, message.unwrap_or_default())
    }
}

/// Close everything this thread still holds.
pub fn reset() {
    REGISTRY.with(|registry| {
        registry.statements.take();
        registry.databases.take();
    });
}

/// One call from JavaScript: the JSON request, and what came with it.
pub struct Request {
    body: Json,
    pub blobs: Blobs,
    /// The JavaScript object that a new statement belongs to.
    owner: Option<v8::Weak<v8::Value>>,
}

impl std::ops::Deref for Request {
    type Target = Json;

    fn deref(&self) -> &Json {
        &self.body
    }
}

/// An error as Node throws it: the JavaScript class, its `code` and message, and for a SQLite
/// failure its `errcode` / `errstr`.
#[derive(Debug)]
pub struct Fault {
    class: &'static str,
    code: &'static str,
    message: String,
    sqlite: Option<c_int>,
}

impl Fault {
    pub fn new(class: &'static str, code: &'static str, message: impl Into<String>) -> Fault {
        Fault {
            class,
            code,
            message: message.into(),
            sqlite: None,
        }
    }

    pub fn state(message: impl Into<String>) -> Fault {
        Fault::new("Error", "ERR_INVALID_STATE", message)
    }

    fn sqlite(code: c_int, message: String) -> Fault {
        Fault {
            sqlite: Some(code),
            ..Fault::new("Error", "ERR_SQLITE_ERROR", message)
        }
    }

    fn to_json(&self) -> Json {
        let mut fault = json!({"type": self.class, "code": self.code, "message": self.message});
        if let Some(code) = self.sqlite {
            fault["errcode"] = json!(code);
            // SAFETY: SQLite has a static text for any code.
            fault["errstr"] = json!(unsafe { copied(ffi::sqlite3_errstr(code)) });
        }
        fault
    }
}

impl From<rusqlite::Error> for Fault {
    fn from(error: rusqlite::Error) -> Fault {
        match error {
            rusqlite::Error::SqliteFailure(failure, Some(message)) => {
                Fault::sqlite(failure.extended_code, message)
            }
            other => Fault::sqlite(ffi::SQLITE_ERROR, other.to_string()),
        }
    }
}

/// Whether `--node-features` asks for this version of Node or a newer one (turbo-test#453).
pub fn node_at_least(version: u32) -> bool {
    static LEVEL: OnceLock<u32> = OnceLock::new();
    *LEVEL.get_or_init(crate::runner::node_features) >= version
}

/// A string for SQLite, which ends at a null character as it does in Node.
pub fn c_text(text: &str) -> CString {
    let end = text.find('\0').unwrap_or(text.len());
    CString::new(&text[..end]).unwrap_or_default()
}

/// A copy of a string that SQLite owns.
///
/// # Safety
/// `text` is null or a string that ends with a null character.
pub unsafe fn copied(text: *const c_char) -> Option<String> {
    let text = (!text.is_null()).then(|| CStr::from_ptr(text))?;
    Some(text.to_string_lossy().into_owned())
}

pub fn text<'a>(request: &'a Json, key: &str) -> &'a str {
    request[key].as_str().unwrap_or("")
}

pub fn flag(request: &Json, key: &str) -> bool {
    request[key].as_bool().unwrap_or(false)
}

pub fn items<'a>(request: &'a Json, key: &str) -> &'a [Json] {
    request[key].as_array().map_or(&[], Vec::as_slice)
}

fn id_of(request: &Json, key: &str) -> u64 {
    request[key].as_u64().unwrap_or(0)
}

fn not_open() -> Fault {
    Fault::state("database is not open")
}

fn database_of(request: &Json) -> Result<Rc<Database>, Fault> {
    let id = id_of(request, "id");
    let found = REGISTRY.with(|registry| registry.databases.borrow().get(&id).cloned());
    found.ok_or_else(not_open)
}

fn with_statement<T>(
    request: &Json,
    work: impl FnOnce(&Statement) -> Result<T, Fault>,
) -> Result<T, Fault> {
    let id = id_of(request, "statement");
    REGISTRY.with(|registry| match registry.statements.borrow().get(&id) {
        Some(statement) => work(statement),
        None => Err(Fault::state("statement has been finalized")),
    })
}

fn open_flags(read_only: bool) -> OpenFlags {
    let mode = if read_only {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    } else {
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE
    };
    mode | OpenFlags::SQLITE_OPEN_NO_MUTEX
}

fn configure(database: &Connection, request: &Json) -> Result<(), Fault> {
    // rusqlite waits 5 s on a locked database by default; Node waits only when asked to.
    let timeout = request["timeout"].as_u64().unwrap_or(0);
    let timeout = timeout.min(i32::MAX as u64); // (it panics above that)
    database.busy_timeout(Duration::from_millis(timeout))?;
    for (option, key) in [
        (DbConfig::SQLITE_DBCONFIG_ENABLE_FKEY, "foreignKeys"),
        (DbConfig::SQLITE_DBCONFIG_DQS_DML, "doubleQuotes"),
        (DbConfig::SQLITE_DBCONFIG_DQS_DDL, "doubleQuotes"),
        (DbConfig::SQLITE_DBCONFIG_DEFENSIVE, "defensive"),
    ] {
        database.set_db_config(option, flag(request, key))?;
    }
    Ok(())
}

/// rusqlite appends the path to "unable to open database file"; Node reports SQLite's text.
fn open_fault(error: rusqlite::Error, location: &str) -> Fault {
    let mut fault = Fault::from(error);
    let suffix = format!(": {location}");
    if let Some(message) = fault.message.strip_suffix(&suffix).map(str::to_string) {
        fault.message = message;
    }
    fault
}

fn open(request: &Request, _: &mut Blobs) -> Result<Json, Fault> {
    let flags = open_flags(flag(request, "readOnly"));
    let location = text(request, "location");
    let connection = Connection::open_with_flags(location, flags)
        .map_err(|error| open_fault(error, location))?;
    configure(&connection, request)?;
    Ok(REGISTRY.with(|registry| {
        let id = registry.next_id();
        let database = Rc::new(Database(connection));
        registry.databases.borrow_mut().insert(id, database);
        json!(id)
    }))
}

fn close(request: &Request, _: &mut Blobs) -> Result<Json, Fault> {
    let database = database_of(request)?;
    REGISTRY.with(|registry| {
        let mut statements = registry.statements.borrow_mut();
        statements.retain(|_, statement| !Rc::ptr_eq(&statement.database, &database));
        let id = id_of(request, "id");
        registry.databases.borrow_mut().remove(&id);
    });
    Ok(Json::Null)
}

fn exec(request: &Request, _: &mut Blobs) -> Result<Json, Fault> {
    let database = database_of(request)?;
    let sql = c_text(text(request, "sql"));
    let (rows, message) = (std::ptr::null_mut(), std::ptr::null_mut());
    // SAFETY: the connection is open and `sql` ends with a null character.
    let code = unsafe { ffi::sqlite3_exec(database.handle(), sql.as_ptr(), None, rows, message) };
    database.check(code).map(|()| Json::Null)
}

/// The file of a database of the connection, null when it is in memory.
fn location(request: &Request, _: &mut Blobs) -> Result<Json, Fault> {
    let database = database_of(request)?;
    let name = c_text(text(request, "name"));
    // SAFETY: the connection is open, and it owns the string.
    let file = unsafe { copied(ffi::sqlite3_db_filename(database.handle(), name.as_ptr())) };
    Ok(json!(file.filter(|file| !file.is_empty())))
}

fn in_transaction(request: &Request, _: &mut Blobs) -> Result<Json, Fault> {
    Ok(json!(!database_of(request)?.0.is_autocommit()))
}

/// The id of the statement, null when the SQL has none.
fn prepare(request: &Request, _: &mut Blobs) -> Result<Json, Fault> {
    let database = database_of(request)?;
    let sql = c_text(text(request, "sql"));
    let statement = Statement::prepare(database, &sql, request.owner.clone())?;
    Ok(REGISTRY.with(|registry| {
        sweep(registry);
        let id = statement.map(|statement| {
            let id = registry.next_id();
            registry.statements.borrow_mut().insert(id, statement);
            id
        });
        json!(id)
    }))
}

/// Finalize the statements whose JavaScript object is gone, as Node does when it collects one.
/// Each sweep waits until their number has doubled, so that `prepare` stays cheap.
fn sweep(registry: &Registry) {
    let mut statements = registry.statements.borrow_mut();
    if statements.len() < registry.sweep_at.get().max(SWEEP_AT) {
        return;
    }
    statements.retain(|_, statement| !statement.is_abandoned());
    registry.sweep_at.set(statements.len() * 2);
}

/// `close()` of a statement.
fn finalize(request: &Request, _: &mut Blobs) -> Result<Json, Fault> {
    with_statement(request, |_| Ok(()))?;
    let id = id_of(request, "statement");
    REGISTRY.with(|registry| registry.statements.borrow_mut().remove(&id));
    Ok(Json::Null)
}

fn columns(request: &Request, _: &mut Blobs) -> Result<Json, Fault> {
    with_statement(request, |statement| Ok(statement.columns()))
}

fn source_sql(request: &Request, _: &mut Blobs) -> Result<Json, Fault> {
    with_statement(request, |statement| Ok(json!(statement.source_sql())))
}

fn expanded_sql(request: &Request, _: &mut Blobs) -> Result<Json, Fault> {
    with_statement(request, |statement| Ok(json!(statement.expanded_sql())))
}

/// `run`, `get` and `all`: bind, step, and report the rows, or the connection's counters.
fn query(request: &Request, blobs: &mut Blobs) -> Result<Json, Fault> {
    with_statement(request, |statement| {
        statement.restart(request)?;
        let big_ints = flag(request, "bigints");
        match text(request, "op") {
            "run" => statement.run(),
            "get" => statement.rows(1, big_ints, blobs),
            _ => statement.rows(usize::MAX, big_ints, blobs),
        }
    })
}

/// `iterate`: bind the statement and leave it unstepped. Its iterators know by the generation
/// whether they are still the last one. In Node 22 all of them step the same statement.
fn iterate(request: &Request, _: &mut Blobs) -> Result<Json, Fault> {
    with_statement(request, |statement| Ok(json!(statement.restart(request)?)))
}

/// `next`: one more row, or `{"done": true}`.
fn next(request: &Request, blobs: &mut Blobs) -> Result<Json, Fault> {
    with_statement(request, |statement| {
        if node_at_least(24) && request["generation"] != statement.generation() {
            return Err(Fault::state("iterator was invalidated"));
        }
        statement.next_row(flag(request, "bigints"), blobs)
    })
}

/// `finish`: `return()` of an iterator.
fn finish(request: &Request, _: &mut Blobs) -> Result<Json, Fault> {
    with_statement(request, |statement| {
        statement.reset();
        Ok(Json::Null)
    })
}

fn unbindable(index: c_int) -> Fault {
    Fault::new(
        "TypeError",
        "ERR_INVALID_ARG_TYPE",
        format!("Provided value cannot be bound to SQLite parameter {index}."),
    )
}

fn parse_integer(digits: &str) -> Result<Value, Fault> {
    digits.parse::<i64>().map(Value::Integer).map_err(|_| {
        Fault::new(
            "TypeError",
            "ERR_INVALID_ARG_VALUE",
            "BigInt value is too large to bind.",
        )
    })
}

/// The SQLite value for one encoded JavaScript argument, bound to parameter `index`.
pub fn to_value(cell: &Json, blobs: &Blobs, index: c_int) -> Result<Value, Fault> {
    if cell.is_null() {
        return Ok(Value::Null);
    }
    if let Some(text) = cell.as_str() {
        return Ok(Value::Text(text.to_string()));
    }
    if let Some(digits) = cell["int"].as_str() {
        return parse_integer(digits);
    }
    let real = cell["real"].as_str().and_then(|digits| digits.parse().ok());
    let blob = || cell["blob"].as_u64().and_then(|at| blobs.get(at as usize));
    let value = real.map(Value::Real);
    value
        .or_else(|| blob().cloned().map(Value::Blob))
        .ok_or_else(|| unbindable(index))
}

/// Before Node 26 the smallest integer is a number too.
fn integer_cell(value: i64, big_ints: bool) -> Result<Json, Fault> {
    if big_ints {
        return Ok(json!({"int": value.to_string()}));
    }
    let is_smallest = value == i64::MIN && !node_at_least(26);
    if value.unsigned_abs() <= MAX_SAFE_INTEGER || is_smallest {
        return Ok(json!(value));
    }
    Err(Fault::new(
        "RangeError",
        "ERR_OUT_OF_RANGE",
        format!("Value is too large to be represented as a JavaScript number: {value}"),
    ))
}

fn real_cell(value: f64) -> Json {
    match serde_json::Number::from_f64(value) {
        Some(number) => Json::Number(number),
        None if value > 0.0 => json!({"real": "Infinity"}),
        None => json!({"real": "-Infinity"}),
    }
}

/// Node 22 reads a text up to a null character.
fn text_cell(text: &[u8]) -> Json {
    let end = text
        .iter()
        .position(|byte| *byte == 0 && !node_at_least(24));
    json!(String::from_utf8_lossy(&text[..end.unwrap_or(text.len())]))
}

pub fn cell(value: ValueRef<'_>, big_ints: bool, blobs: &mut Blobs) -> Result<Json, Fault> {
    match value {
        ValueRef::Null => Ok(Json::Null),
        ValueRef::Integer(integer) => integer_cell(integer, big_ints),
        ValueRef::Real(real) => Ok(real_cell(real)),
        ValueRef::Text(bytes) => Ok(text_cell(bytes)),
        ValueRef::Blob(bytes) => {
            blobs.push(bytes.to_vec());
            Ok(json!({"blob": blobs.len() - 1}))
        }
    }
}

type Operation = fn(&Request, &mut Blobs) -> Result<Json, Fault>;

const OPERATIONS: &[(&str, Operation)] = &[
    ("open", open),
    ("close", close),
    ("exec", exec),
    ("location", location),
    ("transaction", in_transaction),
    ("prepare", prepare),
    ("finalize", finalize),
    ("columns", columns),
    ("source", source_sql),
    ("expanded", expanded_sql),
    ("run", query),
    ("get", query),
    ("all", query),
    ("iterate", iterate),
    ("next", next),
    ("finish", finish),
];

fn dispatch(request: &Request, blobs: &mut Blobs) -> Result<Json, Fault> {
    let operation = text(request, "op");
    match OPERATIONS.iter().find(|(name, _)| *name == operation) {
        Some((_, handler)) => handler(request, blobs),
        None => Err(Fault::state(format!(
            "unknown sqlite operation '{operation}'"
        ))),
    }
}

/// One request in, one response out: `{"ok": …}` or `{"error": {type, code, message, …}}`, and the
/// blobs of the response.
pub fn call(request: &str, blobs: Blobs, owner: Option<v8::Weak<v8::Value>>) -> (String, Blobs) {
    let mut found = Blobs::new();
    let outcome = serde_json::from_str::<Json>(request)
        .map_err(|error| Fault::state(error.to_string()))
        .and_then(|body| dispatch(&Request { body, blobs, owner }, &mut found));
    let response = match outcome {
        Ok(value) => json!({"ok": value}),
        Err(fault) => json!({"error": fault.to_json()}),
    };
    (response.to_string(), found)
}

#[cfg(test)]
#[path = "node_sqlite_tests.rs"]
mod tests;
