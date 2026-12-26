//! The engine behind `node:sqlite` (`DatabaseSync` / `StatementSync`): bundled SQLite through
//! rusqlite's bindings. `node_sqlite.js` speaks to it with one JSON request per call and gets one
//! JSON response (`call`); the V8 binding is `node_sqlite_native.rs`, a prepared statement is
//! `node_sqlite_statement.rs`, a session `node_sqlite_changes.rs`, a backup
//! `node_sqlite_copies.rs`. All of them live in thread-local tables (one worker thread per V8
//! isolate) until they are closed or `reset()`.
//!
//! SQLite calls JavaScript functions in the middle of a request (`node_sqlite_callbacks.rs`), and
//! those send requests of their own. So no borrow of the tables is held while SQLite runs.
//!
//! Value cells cross the boundary losslessly: JSON `null`, strings and finite numbers are
//! themselves; integers, blobs and non-finite reals are tagged objects (`{"int": "…"}`,
//! `{"blob": "<base64>"}`, `{"real": "…"}`). JavaScript numbers are always sent as `{"real"}`
//! so that no float is rounded by a JSON parser.

use crate::node_sqlite_callbacks::{self as callbacks, Authorizer};
use crate::node_sqlite_changes::{self as changes, Session};
use crate::node_sqlite_copies::{self as copies, Backup};
use crate::node_sqlite_statement::Statement;
use crate::node_sqlite_table::Table;
use base64::{engine::general_purpose::STANDARD, Engine};
use rusqlite::{
    config::DbConfig,
    ffi,
    types::{Value, ValueRef},
    Connection, OpenFlags,
};
use serde_json::{json, Value as Json};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ffi::{c_char, c_int, CStr, CString};
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Duration;

/// 2^53 - 1: the largest integer a JavaScript number holds exactly.
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// An id that no table gives.
const NO_STATEMENT: u32 = 0;

/// Everything this thread holds open.
#[derive(Default)]
struct Registry {
    backups: Table<Backup>,
    sessions: Table<Session>,
    statements: Table<Statement>,
    databases: Table<Database>,
}

/// An open connection. Its statements, sessions and backups hold it too, so it closes after the
/// last of them.
pub struct Database {
    connection: Connection,
    id: u32,
    /// Boxed, because SQLite has a pointer to it.
    authorizer: RefCell<Option<Box<Authorizer>>>,
    /// The ids of its statements.
    pub statements: RefCell<HashSet<u32>>,
    /// How many JavaScript callbacks of this connection are running now.
    pub depth: Rc<Cell<u32>>,
}

impl Database {
    pub fn handle(&self) -> *mut ffi::sqlite3 {
        // SAFETY: the pointer is used only while `self` keeps the connection open.
        unsafe { self.connection.handle() }
    }

    /// The error of a result code that is not `SQLITE_OK`, as SQLite describes it now.
    pub fn check(&self, code: c_int) -> Result<(), Fault> {
        match code {
            ffi::SQLITE_OK => Ok(()),
            _ => Err(self.fault()),
        }
    }

    pub fn fault(&self) -> Fault {
        sqlite_fault(self.handle())
    }

    fn configure(&self, option: DbConfig, enabled: bool) -> Result<Json, Fault> {
        self.connection.set_db_config(option, enabled)?;
        Ok(Json::Null)
    }
}

/// The last error of a connection, which is open.
pub(crate) fn sqlite_fault(connection: *mut ffi::sqlite3) -> Fault {
    // SAFETY: the message is copied before SQLite is called again.
    let (code, message) = unsafe {
        let message = CStr::from_ptr(ffi::sqlite3_errmsg(connection));
        let code = ffi::sqlite3_extended_errcode(connection);
        (code, message.to_string_lossy().into_owned())
    };
    Fault::sqlite(code, message)
}

/// One call from JavaScript: the JSON request, and the V8 values that came with it.
pub struct Request {
    body: Json,
    pub values: callbacks::Values,
}

impl std::ops::Deref for Request {
    type Target = Json;

    fn deref(&self) -> &Json {
        &self.body
    }
}

thread_local! {
    static REGISTRY: Registry = Registry::default();
}

/// Close everything this thread still holds.
pub fn reset() {
    REGISTRY.with(|registry| {
        registry.backups.clear();
        registry.sessions.clear();
        registry.statements.clear();
        registry.databases.clear();
    });
}

/// An error as Node throws it: the JavaScript class, its `code` and message, and for a SQLite
/// failure its `errcode` / `errstr`.
#[derive(Debug)]
pub struct Fault {
    pub class: &'static str,
    pub code: &'static str,
    pub message: String,
    pub sqlite: Option<(c_int, Option<String>)>,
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

    pub fn sqlite(code: c_int, message: String) -> Fault {
        Fault {
            sqlite: Some((code, Some(error_string(code)))),
            ..Fault::new("Error", "ERR_SQLITE_ERROR", message)
        }
    }

    fn to_json(&self) -> Json {
        let mut fault = json!({"type": self.class, "code": self.code, "message": self.message});
        if let Some((errcode, errstr)) = &self.sqlite {
            fault["errcode"] = json!(errcode);
            if let Some(errstr) = errstr {
                fault["errstr"] = json!(errstr);
            }
        }
        fault
    }
}

/// `sqlite3_errstr`: the generic text of a result code (Node's `errstr`).
pub fn error_string(code: i32) -> String {
    // SAFETY: sqlite3_errstr returns a pointer to a static, NUL-terminated string for any code.
    let text = unsafe { CStr::from_ptr(rusqlite::ffi::sqlite3_errstr(code)) };
    text.to_string_lossy().into_owned()
}

impl From<rusqlite::Error> for Fault {
    fn from(error: rusqlite::Error) -> Fault {
        let (code, message) = match &error {
            rusqlite::Error::SqliteFailure(failure, message) => (
                failure.extended_code,
                message.clone().unwrap_or_else(|| error.to_string()),
            ),
            other => (rusqlite::ffi::SQLITE_ERROR, other.to_string()),
        };
        Fault::sqlite(code, message)
    }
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

/// Whether `--node-features` asks for this version of Node or a newer one.
pub fn node_at_least(version: u32) -> bool {
    static LEVEL: OnceLock<u32> = OnceLock::new();
    *LEVEL.get_or_init(crate::runner::node_features) >= version
}

fn not_open() -> Fault {
    Fault::state("database is not open")
}

fn number(request: &Json, key: &str) -> u32 {
    request[key].as_u64().unwrap_or(0) as u32
}

fn database_of(request: &Request) -> Result<Rc<Database>, Fault> {
    let id = number(request, "id");
    let found = REGISTRY.with(|registry| registry.databases.get(id));
    found.ok_or_else(not_open)
}

fn statement_of(request: &Request) -> Result<Rc<Statement>, Fault> {
    let id = number(request, "statement");
    let found = REGISTRY.with(|registry| registry.statements.get(id));
    found.ok_or_else(|| Fault::state("statement has been finalized"))
}

/// The statement, unless it is running: SQLite cannot enter one twice.
fn idle_statement(request: &Request) -> Result<Rc<Statement>, Fault> {
    let statement = statement_of(request)?;
    if statement.is_busy() {
        return Err(Fault::state("statement is already being executed"));
    }
    Ok(statement)
}

fn open_flags(read_only: bool) -> OpenFlags {
    let mode = if read_only {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    } else {
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE
    };
    mode | OpenFlags::SQLITE_OPEN_NO_MUTEX
}

/// For `loadExtension()` alone: the SQL function `load_extension()` stays off, as in Node.
fn allow_extensions(connection: &Connection, allow: bool) -> Result<(), Fault> {
    let option = ffi::SQLITE_DBCONFIG_ENABLE_LOAD_EXTENSION;
    let unused = std::ptr::null_mut::<c_int>();
    // SAFETY: the connection is open; this option takes an int and a pointer that may be null.
    unsafe {
        let handle = connection.handle();
        match ffi::sqlite3_db_config(handle, option, c_int::from(allow), unused) {
            ffi::SQLITE_OK => Ok(()),
            _ => Err(sqlite_fault(handle)),
        }
    }
}

fn configure(database: &Connection, request: &Json) -> Result<(), Fault> {
    // rusqlite waits 5 s on a locked database by default; Node waits only when asked to.
    let timeout = request["timeout"].as_u64().unwrap_or(0);
    database.busy_timeout(Duration::from_millis(timeout))?;
    database.set_db_config(
        DbConfig::SQLITE_DBCONFIG_ENABLE_FKEY,
        flag(request, "foreignKeys"),
    )?;
    let double_quotes = flag(request, "doubleQuotes");
    database.set_db_config(DbConfig::SQLITE_DBCONFIG_DQS_DML, double_quotes)?;
    database.set_db_config(DbConfig::SQLITE_DBCONFIG_DQS_DDL, double_quotes)?;
    database.set_db_config(
        DbConfig::SQLITE_DBCONFIG_DEFENSIVE,
        flag(request, "defensive"),
    )?;
    allow_extensions(database, flag(request, "allowExtension"))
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

fn open(request: &Request) -> Result<Json, Fault> {
    let flags = open_flags(flag(request, "readOnly"));
    let location = text(request, "location");
    let connection = Connection::open_with_flags(location, flags)
        .map_err(|error| open_fault(error, location))?;
    configure(&connection, request)?;
    let database = |id| Database {
        connection,
        id,
        authorizer: RefCell::new(None),
        statements: RefCell::default(),
        depth: Rc::new(Cell::new(0)),
    };
    let id = REGISTRY.with(|registry| registry.databases.insert(database));
    for limit in items(request, "limits") {
        let (limit, value) = (limit[0].as_i64(), limit[1].as_i64());
        set_limit(id, limit.unwrap_or(-1), value.unwrap_or(-1));
    }
    Ok(json!(id))
}

fn set_limit(database: u32, limit: i64, value: i64) -> Option<c_int> {
    let database = REGISTRY.with(|registry| registry.databases.get(database))?;
    // SAFETY: the connection is open; a negative value only asks.
    Some(unsafe { ffi::sqlite3_limit(database.handle(), limit as c_int, value as c_int) })
}

/// The limit before the call, which sets it unless the value is negative.
fn limit(request: &Request) -> Result<Json, Fault> {
    let asked = |key| request[key].as_i64().unwrap_or(-1);
    let before = set_limit(number(request, "id"), asked("limit"), asked("value"));
    before.map(|limit| json!(limit)).ok_or_else(not_open)
}

fn close(request: &Request) -> Result<Json, Fault> {
    let database = outside_callbacks(request, "closed")?;
    REGISTRY.with(|registry| {
        finalize_statements(registry, &database);
        registry
            .sessions
            .drop_where(|session| session.database.id == database.id);
        registry.databases.remove(database.id);
    });
    Ok(Json::Null)
}

/// As in Node, a running iterator of a tag store goes on, and keeps its connection open.
fn finalize_statements(registry: &Registry, database: &Database) {
    let statement = |id: &u32| registry.statements.get(*id);
    let survives = |id: &u32| statement(id).is_some_and(|statement| statement.outlives_close());
    let (kept, dropped) = database.statements.take().into_iter().partition(survives);
    database.statements.replace(kept);
    let dropped: HashSet<u32> = dropped;
    registry.statements.drop_all(dropped);
}

/// The database, unless one of its callbacks is running.
fn outside_callbacks(request: &Request, action: &str) -> Result<Rc<Database>, Fault> {
    let database = database_of(request)?;
    if database.depth.get() > 0 {
        return Err(Fault::state(format!(
            "database cannot be {action} while in a callback"
        )));
    }
    Ok(database)
}

fn exec(request: &Request) -> Result<Json, Fault> {
    let database = database_of(request)?;
    let sql = c_text(text(request, "sql"));
    // SAFETY: the connection is open and `sql` ends with a null character.
    let code = unsafe {
        ffi::sqlite3_exec(
            database.handle(),
            sql.as_ptr(),
            None,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    database.check(code).map(|()| Json::Null)
}

fn defensive(request: &Request) -> Result<Json, Fault> {
    let active = flag(request, "active");
    database_of(request)?.configure(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, active)
}

fn enable_extensions(request: &Request) -> Result<Json, Fault> {
    let allow = flag(request, "allow");
    allow_extensions(&database_of(request)?.connection, allow)?;
    Ok(Json::Null)
}

fn load_extension(request: &Request) -> Result<Json, Fault> {
    let database = database_of(request)?;
    let path = c_text(text(request, "path"));
    let entry = request["entry"].as_str().map(c_text);
    let entry = entry
        .as_ref()
        .map_or(std::ptr::null(), |entry| entry.as_ptr());
    let mut problem = std::ptr::null_mut();
    // SAFETY: the connection is open, the strings end with a null character, and the message is
    // ours to free, after it is copied.
    let (code, message) = unsafe {
        let code =
            ffi::sqlite3_load_extension(database.handle(), path.as_ptr(), entry, &mut problem);
        let message = copied(problem).unwrap_or_default();
        ffi::sqlite3_free(problem.cast());
        (code, message)
    };
    match code {
        ffi::SQLITE_OK => Ok(Json::Null),
        _ => Err(Fault::new("Error", "ERR_LOAD_SQLITE_EXTENSION", message)),
    }
}

/// The file of a database of the connection, null when it is in memory.
fn location(request: &Request) -> Result<Json, Fault> {
    let database = database_of(request)?;
    let name = c_text(text(request, "name"));
    // SAFETY: the connection is open, and it owns the string.
    let file = unsafe { copied(ffi::sqlite3_db_filename(database.handle(), name.as_ptr())) };
    Ok(json!(file.filter(|file| !file.is_empty())))
}

fn prepare(request: &Request) -> Result<Json, Fault> {
    let database = database_of(request)?;
    let owner = request.values.owner.clone();
    let is_tagged = flag(request, "tagged");
    let sql = text(request, "sql");
    let Some(statement) = Statement::prepare(database, sql, owner, is_tagged)? else {
        return without_statement();
    };
    Ok(REGISTRY.with(|registry| {
        registry.statements.sweep(Statement::is_abandoned);
        json!(registry.statements.insert(|id| statement.known_as(id)))
    }))
}

/// Node 22 gives a statement for SQL that has none. It is one that has been finalized.
fn without_statement() -> Result<Json, Fault> {
    if node_at_least(24) {
        let message = "The SQL query contains no statements.";
        return Err(Fault::new("TypeError", "ERR_INVALID_ARG_VALUE", message));
    }
    Ok(json!(NO_STATEMENT))
}

/// `close()` of a statement.
fn finalize(request: &Request) -> Result<Json, Fault> {
    let statement = idle_statement(request)?;
    let id = number(request, "statement");
    REGISTRY.with(|registry| registry.statements.remove(id));
    drop(statement);
    Ok(Json::Null)
}

fn in_transaction(request: &Request) -> Result<Json, Fault> {
    Ok(json!(!database_of(request)?.connection.is_autocommit()))
}

fn define_function(request: &Request) -> Result<Json, Fault> {
    callbacks::define_function(&*database_of(request)?, request)?;
    Ok(Json::Null)
}

fn define_aggregate(request: &Request) -> Result<Json, Fault> {
    crate::node_sqlite_aggregate::define(&*database_of(request)?, request)?;
    Ok(Json::Null)
}

/// `setAuthorizer()`: without a function there is none any more.
fn authorize(request: &Request) -> Result<Json, Fault> {
    let database = database_of(request)?;
    let callback = request.values.function(0);
    let authorizer =
        callback.map(|callback| Box::new(Authorizer::new(callback, database.depth.clone())));
    database.check(callbacks::set_authorizer(&database, authorizer.as_deref()))?;
    database.authorizer.replace(authorizer);
    Ok(Json::Null)
}

fn create_session(request: &Request) -> Result<Json, Fault> {
    let session = Session::create(database_of(request)?, request)?;
    Ok(REGISTRY.with(|registry| {
        registry.sessions.sweep(Session::is_abandoned);
        json!(registry.sessions.insert(|_| session))
    }))
}

fn session_of(request: &Request) -> Result<Rc<Session>, Fault> {
    let found = REGISTRY.with(|registry| registry.sessions.get(number(request, "session")));
    found.ok_or_else(|| Fault::state("session is not open"))
}

fn session_changes(request: &Request) -> Result<Json, Fault> {
    session_of(request)?.changes(flag(request, "patchset"))
}

fn close_session(request: &Request) -> Result<Json, Fault> {
    if session_of(request)?.is_busy() {
        return Err(Fault::state("session is currently in use"));
    }
    REGISTRY.with(|registry| registry.sessions.remove(number(request, "session")));
    Ok(Json::Null)
}

/// The bytes of a `{"blob": …}` cell.
fn bytes_of(request: &Request, key: &str) -> Result<Vec<u8>, Fault> {
    match to_value(&request[key], 0)? {
        Value::Blob(bytes) => Ok(bytes),
        _ => Err(unbindable(0)),
    }
}

fn apply_changeset(request: &Request) -> Result<Json, Fault> {
    let changeset = bytes_of(request, "changeset")?;
    changes::apply(&*database_of(request)?, &changeset, request)
}

fn serialize(request: &Request) -> Result<Json, Fault> {
    copies::serialize(&*database_of(request)?, text(request, "name"))
}

/// Without bytes it only asks whether `deserialize()` is allowed now.
fn deserialize(request: &Request) -> Result<Json, Fault> {
    let database = outside_callbacks(request, "deserialized")?;
    if request["bytes"].is_null() {
        return Ok(Json::Null);
    }
    let bytes = bytes_of(request, "bytes")?;
    let name = text(request, "name");
    let is_copied = REGISTRY.with(|registry| {
        finalize_statements(registry, &database);
        registry
            .backups
            .any(|backup| backup.copies(&database, name))
    });
    // SQLite frees the pages at once, also those that a transaction or a backup is reading.
    if is_copied || copies::is_in_transaction(&database, name) {
        return Err(Fault::sqlite(
            ffi::SQLITE_BUSY,
            error_string(ffi::SQLITE_BUSY),
        ));
    }
    copies::deserialize(&database, name, &bytes)?;
    Ok(Json::Null)
}

fn start_backup(request: &Request) -> Result<Json, Fault> {
    let backup = Backup::start(database_of(request)?, request)?;
    let id = REGISTRY.with(|registry| registry.backups.insert(|_| backup));
    Ok(json!(id))
}

fn step_backup(request: &Request) -> Result<Json, Fault> {
    let backup = REGISTRY.with(|registry| registry.backups.get(number(request, "backup")));
    let pages = request["pages"].as_i64().unwrap_or(-1) as c_int;
    backup.ok_or_else(not_open)?.step(pages)
}

fn end_backup(request: &Request) -> Result<Json, Fault> {
    REGISTRY.with(|registry| registry.backups.remove(number(request, "backup")));
    Ok(Json::Null)
}

fn columns(request: &Request) -> Result<Json, Fault> {
    Ok(statement_of(request)?.columns())
}

fn source_sql(request: &Request) -> Result<Json, Fault> {
    Ok(json!(statement_of(request)?.source_sql()))
}

fn expanded_sql(request: &Request) -> Result<Json, Fault> {
    Ok(json!(statement_of(request)?.expanded_sql()))
}

fn unbindable(index: usize) -> Fault {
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
pub fn to_value(cell: &Json, index: usize) -> Result<Value, Fault> {
    let tagged = cell.as_object().and_then(|object| object.iter().next());
    match (cell, tagged) {
        (Json::Null, _) => Ok(Value::Null),
        (Json::String(string), _) => Ok(Value::Text(string.clone())),
        (_, Some((tag, digits))) => tagged_value(tag, digits.as_str().unwrap_or(""), index),
        _ => Err(unbindable(index)),
    }
}

fn tagged_value(tag: &str, digits: &str, index: usize) -> Result<Value, Fault> {
    match tag {
        "int" => parse_integer(digits),
        "real" => digits
            .parse::<f64>()
            .map(Value::Real)
            .map_err(|_| unbindable(index)),
        "blob" => STANDARD
            .decode(digits)
            .map(Value::Blob)
            .map_err(|_| unbindable(index)),
        _ => Err(unbindable(index)),
    }
}

pub fn out_of_range(value: i64) -> Fault {
    Fault::new(
        "RangeError",
        "ERR_OUT_OF_RANGE",
        format!("Value is too large to be represented as a JavaScript number: {value}"),
    )
}

/// Whether an integer can be a JavaScript number. Before Node 26 the smallest one is rounded.
pub fn is_number(value: i64) -> bool {
    value.unsigned_abs() <= MAX_SAFE_INTEGER || (value == i64::MIN && !node_at_least(26))
}

fn integer_cell(value: i64, big_ints: bool) -> Result<Json, Fault> {
    if big_ints {
        return Ok(json!({"int": value.to_string()}));
    }
    if !is_number(value) {
        return Err(out_of_range(value));
    }
    Ok(json!(value))
}

/// The text that JavaScript gets: Node 22 reads it up to a null character.
pub fn readable(text: &[u8]) -> &[u8] {
    let end = text
        .iter()
        .position(|byte| *byte == 0 && !node_at_least(24));
    &text[..end.unwrap_or(text.len())]
}

fn real_cell(value: f64) -> Json {
    match serde_json::Number::from_f64(value) {
        Some(number) => Json::Number(number),
        None if value > 0.0 => json!({"real": "Infinity"}),
        None => json!({"real": "-Infinity"}),
    }
}

pub fn cell(value: ValueRef<'_>, big_ints: bool) -> Result<Json, Fault> {
    match value {
        ValueRef::Null => Ok(Json::Null),
        ValueRef::Integer(integer) => integer_cell(integer, big_ints),
        ValueRef::Real(real) => Ok(real_cell(real)),
        ValueRef::Text(bytes) => Ok(json!(String::from_utf8_lossy(readable(bytes)))),
        ValueRef::Blob(bytes) => Ok(bytes_cell(bytes)),
    }
}

pub fn bytes_cell(bytes: &[u8]) -> Json {
    json!({"blob": STANDARD.encode(bytes)})
}

/// `run`, `get` and `all`: bind, step, and report the rows, or the connection's counters.
fn query(request: &Request) -> Result<Json, Fault> {
    let statement = idle_statement(request)?;
    statement.restart(request)?;
    let _busy = statement.occupy();
    let big_ints = flag(request, "bigints");
    match text(request, "op") {
        "run" => statement.run(),
        "get" => statement.first_row(big_ints),
        _ => statement.every_row(big_ints),
    }
}

/// `iterate`: bind the statement and leave it unstepped. Its iterators know by the generation
/// whether they are still the last one. In Node 22 all of them step the same statement.
fn iterate(request: &Request) -> Result<Json, Fault> {
    let statement = idle_statement(request)?;
    statement.restart(request)?;
    Ok(json!(statement.generation()))
}

/// `next`: one more row, or `{"done": true}`.
fn next(request: &Request) -> Result<Json, Fault> {
    let statement = idle_statement(request)?;
    if node_at_least(24) && number(request, "generation") != statement.generation() {
        return Err(Fault::state("iterator was invalidated"));
    }
    let _busy = statement.occupy();
    statement.next_row(flag(request, "bigints"))
}

/// `finish`: `return()` of an iterator.
fn finish(request: &Request) -> Result<Json, Fault> {
    idle_statement(request)?.reset();
    Ok(Json::Null)
}

type Operation = fn(&Request) -> Result<Json, Fault>;

const OPERATIONS: &[(&str, Operation)] = &[
    ("open", open),
    ("close", close),
    ("exec", exec),
    ("prepare", prepare),
    ("finalize", finalize),
    ("function", define_function),
    ("aggregate", define_aggregate),
    ("authorize", authorize),
    ("limit", limit),
    ("location", location),
    ("extensions", enable_extensions),
    ("load", load_extension),
    ("session", create_session),
    ("changes", session_changes),
    ("endSession", close_session),
    ("apply", apply_changeset),
    ("serialize", serialize),
    ("deserialize", deserialize),
    ("backup", start_backup),
    ("copy", step_backup),
    ("endBackup", end_backup),
    ("transaction", in_transaction),
    ("defensive", defensive),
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

fn dispatch(request: &Request) -> Result<Json, Fault> {
    let operation = text(request, "op");
    match OPERATIONS.iter().find(|(name, _)| *name == operation) {
        Some((_, handler)) => handler(request),
        None => Err(Fault::state(format!(
            "unknown sqlite operation '{operation}'"
        ))),
    }
}

/// One request in, one response out: `{"ok": …}` or `{"error": {type, code, message, …}}`.
pub fn call(request: &str, values: callbacks::Values) -> String {
    let outcome = serde_json::from_str::<Json>(request)
        .map_err(|error| Fault::state(error.to_string()))
        .and_then(|body| dispatch(&Request { body, values }));
    match outcome {
        Ok(value) => json!({"ok": value}),
        Err(fault) => json!({"error": fault.to_json()}),
    }
    .to_string()
}

#[cfg(test)]
#[path = "node_sqlite_tests.rs"]
mod tests;
