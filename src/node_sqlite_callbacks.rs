//! JavaScript that SQLite calls while it runs a request of `node:sqlite` (`node_sqlite.rs`):
//! the scope they run in, the values they get and give, `DatabaseSync.function()` and
//! `setAuthorizer()`.
//!
//! As in Node, an exception stays pending in V8 and SQLite only learns that the function failed.
//! It unwinds through SQLite's own error handling, and JavaScript gets the same object when the
//! request returns (`enter`). A termination takes the same way.

use crate::node_sqlite::{
    c_text, copied, flag, out_of_range, text, Database, Fault, Request, MAX_SAFE_INTEGER,
};
use crate::node_sqlite_statement::bytes_at;
use rusqlite::ffi;
use serde_json::Value as Json;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_void};
use std::rc::Rc;

pub type Scope<'s, 'i> = v8::PinScope<'s, 'i>;

/// The V8 values of a request.
#[derive(Default)]
pub struct Values {
    /// The JavaScript object that a new statement belongs to.
    pub owner: Option<v8::Weak<v8::Value>>,
    pub callbacks: Vec<v8::Global<v8::Value>>,
}

impl Values {
    pub fn get(&self, index: usize) -> Option<v8::Global<v8::Value>> {
        self.callbacks.get(index).cloned()
    }

    /// The value at `index` when it is a function.
    pub fn function(&self, index: usize) -> Option<v8::Global<v8::Function>> {
        let value = self.get(index)?;
        in_scope(|scope| {
            let value = v8::Local::new(scope, value);
            let function = v8::Local::<v8::Function>::try_from(value).ok()?;
            Some(v8::Global::new(scope, function))
        })?
    }
}

thread_local! {
    /// The scope of the request that is running, null when none is.
    static SCOPE: Cell<*mut c_void> = const { Cell::new(std::ptr::null_mut()) };
    /// A callback of the running request left an exception pending.
    static THREW: Cell<bool> = const { Cell::new(false) };
}

/// Run a request whose callbacks may run JavaScript. `None`: one of them threw.
pub fn enter<R>(scope: &mut Scope, request: impl FnOnce() -> R) -> Option<R> {
    let _outer = Outer(
        SCOPE.replace(std::ptr::from_mut(scope).cast()),
        THREW.replace(false),
    );
    let reply = request();
    (!THREW.get()).then_some(reply)
}

/// What `enter` puts back, also after a panic.
struct Outer(*mut c_void, bool);

impl Drop for Outer {
    fn drop(&mut self) {
        SCOPE.set(self.0);
        THREW.set(self.1);
    }
}

/// Run `work` in a handle scope of its own, so that a query with a million calls keeps nothing.
/// There is no JavaScript outside of a request (a statement is finalized when the file has ended),
/// and none after a callback of this one threw: its exception is pending.
pub fn in_scope<R>(work: impl FnOnce(&mut Scope) -> R) -> Option<R> {
    let scope = SCOPE.get().cast::<Scope<'static, 'static>>();
    if scope.is_null() || THREW.get() {
        return None;
    }
    // SAFETY: `enter` set it, and its caller is below us on the stack and waits for SQLite.
    v8::scope!(let inner, unsafe { &mut *scope });
    Some(work(inner))
}

/// Run a callback that gives SQLite its answer directly. `None`: it threw, or cannot run.
pub fn call_from_sqlite<R>(work: impl FnOnce(&mut Scope) -> Option<R>) -> Option<R> {
    let answer = in_scope(work).flatten();
    if answer.is_none() {
        note_exception();
    }
    answer
}

/// The running request ends with the exception that is pending.
fn note_exception() {
    THREW.set(!SCOPE.get().is_null());
}

pub fn call<'s>(
    scope: &mut Scope<'s, '_>,
    function: &v8::Global<v8::Function>,
    receiver: v8::Local<v8::Value>,
    arguments: &[v8::Local<v8::Value>],
) -> Option<v8::Local<'s, v8::Value>> {
    v8::Local::new(scope, function).call(scope, receiver, arguments)
}

/// Counts a running callback of a connection, which cannot close until it returns.
pub struct Inside<'a>(&'a Cell<u32>);

impl<'a> Inside<'a> {
    pub fn of(depth: &'a Cell<u32>) -> Inside<'a> {
        depth.set(depth.get() + 1);
        Inside(depth)
    }
}

impl Drop for Inside<'_> {
    fn drop(&mut self) {
        self.0.set(self.0.get() - 1);
    }
}

// ---- values, both ways ----

/// Throw as Node does: the class, with a `code`. `None` is what a throwing call returns.
fn throw(scope: &mut Scope, fault: &Fault) -> Option<()> {
    let message = v8::String::new(scope, &fault.message)?;
    let error = match fault.class {
        "RangeError" => v8::Exception::range_error(scope, message),
        _ => v8::Exception::error(scope, message),
    };
    let key = v8::String::new(scope, "code")?;
    let code = v8::String::new(scope, fault.code)?;
    error.to_object(scope)?.set(scope, key.into(), code.into());
    scope.throw_exception(error);
    None
}

/// V8 gives no string above its limit, and no exception. Node then answers `undefined`.
pub fn throw_too_long<T>(scope: &mut Scope) -> Option<T> {
    let length = v8::String::MAX_LENGTH;
    let message = format!("Cannot create a string longer than 0x{length:x} characters");
    throw(scope, &Fault::new("Error", "ERR_STRING_TOO_LONG", message))?;
    None
}

fn integer<'s>(
    scope: &mut Scope<'s, '_>,
    value: i64,
    big_ints: bool,
) -> Option<v8::Local<'s, v8::Value>> {
    if big_ints {
        return Some(v8::BigInt::new_from_i64(scope, value).into());
    }
    if value.unsigned_abs() > MAX_SAFE_INTEGER {
        throw(scope, &out_of_range(value))?;
    }
    Some(v8::Number::new(scope, value as f64).into())
}

fn byte_array<'s>(scope: &mut Scope<'s, '_>, bytes: &[u8]) -> Option<v8::Local<'s, v8::Value>> {
    let store = v8::ArrayBuffer::new_backing_store_from_vec(bytes.to_vec()).make_shared();
    let buffer = v8::ArrayBuffer::with_backing_store(scope, &store);
    Some(v8::Uint8Array::new(scope, buffer, 0, bytes.len())?.into())
}

/// # Safety
/// `value` is an argument that SQLite passed to the running callback.
pub unsafe fn to_js<'s>(
    scope: &mut Scope<'s, '_>,
    value: *mut ffi::sqlite3_value,
    big_ints: bool,
) -> Option<v8::Local<'s, v8::Value>> {
    match ffi::sqlite3_value_type(value) {
        ffi::SQLITE_INTEGER => integer(scope, ffi::sqlite3_value_int64(value), big_ints),
        ffi::SQLITE_FLOAT => Some(v8::Number::new(scope, ffi::sqlite3_value_double(value)).into()),
        ffi::SQLITE_TEXT => {
            let start = ffi::sqlite3_value_text(value);
            let text = bytes_at(start, ffi::sqlite3_value_bytes(value));
            let kind = v8::NewStringType::Normal;
            match v8::String::new_from_utf8(scope, text, kind) {
                Some(text) => Some(text.into()),
                None => throw_too_long(scope),
            }
        }
        ffi::SQLITE_BLOB => {
            let start = ffi::sqlite3_value_blob(value).cast();
            byte_array(scope, bytes_at(start, ffi::sqlite3_value_bytes(value)))
        }
        _ => Some(v8::null(scope).into()),
    }
}

/// The bytes of a view, an ArrayBuffer or a SharedArrayBuffer. As in Node 24, a buffer without
/// any is null.
fn with_bytes(value: v8::Local<v8::Value>, use_bytes: impl FnOnce(*const u8, usize)) -> bool {
    if let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(value) {
        let mut inline = [0; 64];
        let bytes = view.get_contents(&mut inline);
        use_bytes(bytes.as_ptr(), bytes.len());
    } else if let Ok(buffer) = v8::Local::<v8::ArrayBuffer>::try_from(value) {
        let start = buffer.data().map_or(std::ptr::null(), |data| data.as_ptr());
        use_bytes(start.cast(), buffer.byte_length());
    } else if let Ok(buffer) = v8::Local::<v8::SharedArrayBuffer>::try_from(value) {
        let start = buffer.data().map_or(std::ptr::null(), |data| data.as_ptr());
        use_bytes(start.cast(), buffer.byte_length());
    } else {
        return false;
    }
    true
}

/// # Safety
/// `context` is that of the running callback, here and in the functions below.
unsafe fn result_error(context: *mut ffi::sqlite3_context, message: &str) {
    ffi::sqlite3_result_error(context, message.as_ptr().cast(), message.len() as c_int);
}

/// A JavaScript exception is pending: SQLite ends the statement, and its own error is not shown.
pub(crate) unsafe fn result_threw(context: *mut ffi::sqlite3_context) {
    note_exception();
    result_error(context, "");
}

unsafe fn result_text(
    context: *mut ffi::sqlite3_context,
    scope: &mut Scope,
    value: v8::Local<v8::Value>,
) {
    let text = value.to_rust_string_lossy(scope);
    let (start, length) = (text.as_ptr().cast(), text.len() as u64);
    let encoding = ffi::SQLITE_UTF8 as u8;
    ffi::sqlite3_result_text64(context, start, length, ffi::SQLITE_TRANSIENT(), encoding);
}

unsafe fn result_big_int(context: *mut ffi::sqlite3_context, value: v8::Local<v8::BigInt>) {
    match value.i64_value() {
        (integer, true) => ffi::sqlite3_result_int64(context, integer),
        _ => result_error(context, "BigInt value is too large for SQLite"),
    }
}

/// Bytes, or the error for a value that SQLite has no type for.
unsafe fn result_object(context: *mut ffi::sqlite3_context, value: v8::Local<v8::Value>) {
    let is_bytes = with_bytes(value, |start, length| {
        let copy = ffi::SQLITE_TRANSIENT();
        ffi::sqlite3_result_blob64(context, start.cast(), length as u64, copy)
    });
    if is_bytes {
        return;
    }
    let message = if value.is_promise() {
        "Asynchronous user-defined functions are not supported"
    } else {
        "Returned JavaScript value cannot be converted to a SQLite value"
    };
    result_error(context, message);
}

pub(crate) unsafe fn set_result(
    context: *mut ffi::sqlite3_context,
    scope: &mut Scope,
    value: v8::Local<v8::Value>,
) {
    if value.is_null_or_undefined() {
        ffi::sqlite3_result_null(context);
    } else if let Ok(number) = v8::Local::<v8::Number>::try_from(value) {
        ffi::sqlite3_result_double(context, number.value());
    } else if value.is_string() {
        result_text(context, scope, value);
    } else if let Ok(big) = v8::Local::<v8::BigInt>::try_from(value) {
        result_big_int(context, big);
    } else {
        result_object(context, value);
    }
}

// ---- function() ----

struct ScalarFunction {
    callback: v8::Global<v8::Function>,
    big_ints: bool,
    depth: Rc<Cell<u32>>,
}

/// # Safety
/// `values` holds `count` arguments of the running callback; it may be null when there are none.
pub unsafe fn arguments<'a>(
    count: c_int,
    values: *mut *mut ffi::sqlite3_value,
) -> &'a [*mut ffi::sqlite3_value] {
    if values.is_null() {
        return &[];
    }
    std::slice::from_raw_parts(values, count as usize)
}

/// What a callback was registered with. A share of it, because the callback can replace itself.
///
/// # Safety
/// The callback was registered with an `Rc<T>`.
pub unsafe fn registered<T>(context: *mut ffi::sqlite3_context) -> Rc<T> {
    let data = ffi::sqlite3_user_data(context) as *const T;
    Rc::increment_strong_count(data);
    Rc::from_raw(data)
}

pub(crate) unsafe extern "C" fn unregister<T>(data: *mut c_void) {
    drop(Rc::from_raw(data as *const T));
}

impl ScalarFunction {
    unsafe fn call<'s>(
        &self,
        scope: &mut Scope<'s, '_>,
        values: &[*mut ffi::sqlite3_value],
    ) -> Option<v8::Local<'s, v8::Value>> {
        let _inside = Inside::of(&self.depth);
        let arguments = values
            .iter()
            .map(|value| to_js(scope, *value, self.big_ints))
            .collect::<Option<Vec<_>>>()?;
        let receiver = v8::undefined(scope).into();
        call(scope, &self.callback, receiver, &arguments)
    }
}

unsafe extern "C" fn call_function(
    context: *mut ffi::sqlite3_context,
    count: c_int,
    values: *mut *mut ffi::sqlite3_value,
) {
    let function = registered::<ScalarFunction>(context);
    let answered = in_scope(|scope| {
        let result = function.call(scope, arguments(count, values))?;
        set_result(context, scope, result);
        Some(())
    });
    if answered.flatten().is_none() {
        result_threw(context);
    }
}

pub fn text_flags(request: &Json) -> c_int {
    let chosen = |key, bit| if flag(request, key) { bit } else { 0 };
    ffi::SQLITE_UTF8
        | chosen("deterministic", ffi::SQLITE_DETERMINISTIC)
        | chosen("directOnly", ffi::SQLITE_DIRECTONLY)
}

pub fn define_function(database: &Database, request: &Request) -> Result<(), Fault> {
    let Some(callback) = request.values.function(0) else {
        return Err(Fault::state("a function is missing"));
    };
    let function = Rc::new(ScalarFunction {
        callback,
        big_ints: flag(request, "useBigIntArguments"),
        depth: database.depth.clone(),
    });
    let name = c_text(text(request, "name"));
    // SAFETY: the connection is open. SQLite owns the function from here on: it calls
    // `unregister` when the function is replaced, the connection closes, or this call fails.
    let code = unsafe {
        ffi::sqlite3_create_function_v2(
            database.handle(),
            name.as_ptr(),
            request["count"].as_i64().unwrap_or(-1) as c_int,
            text_flags(request),
            Rc::into_raw(function) as *mut c_void,
            Some(call_function),
            None,
            None,
            Some(unregister::<ScalarFunction>),
        )
    };
    database.check(code)
}

// ---- setAuthorizer() ----

pub struct Authorizer {
    callback: v8::Global<v8::Function>,
    depth: Rc<Cell<u32>>,
}

impl Authorizer {
    pub fn new(callback: v8::Global<v8::Function>, depth: Rc<Cell<u32>>) -> Authorizer {
        Authorizer { callback, depth }
    }

    /// The answer, which `node_sqlite.js` has checked: allow, deny or ignore.
    unsafe fn ask(
        &self,
        scope: &mut Scope,
        action: c_int,
        details: [*const c_char; 4],
    ) -> Option<c_int> {
        let _inside = Inside::of(&self.depth);
        let mut arguments = vec![v8::Integer::new(scope, action).into()];
        for detail in details {
            arguments.push(match copied(detail) {
                Some(text) => v8::String::new(scope, &text)?.into(),
                None => v8::null(scope).into(),
            });
        }
        let receiver = v8::undefined(scope).into();
        let answer = call(scope, &self.callback, receiver, &arguments)?;
        answer.int32_value(scope)
    }
}

unsafe extern "C" fn authorize(
    authorizer: *mut c_void,
    action: c_int,
    first: *const c_char,
    second: *const c_char,
    third: *const c_char,
    fourth: *const c_char,
) -> c_int {
    let authorizer = &*authorizer.cast::<Authorizer>();
    let details = [first, second, third, fourth];
    call_from_sqlite(|scope| authorizer.ask(scope, action, details)).unwrap_or(ffi::SQLITE_DENY)
}

/// The caller keeps the authorizer where it is until it sets another one.
pub fn set_authorizer(database: &Database, authorizer: Option<&Authorizer>) -> c_int {
    let data = authorizer.map_or(std::ptr::null(), std::ptr::from_ref);
    // SAFETY: the connection is open, and SQLite calls back only while `authorizer` is set.
    unsafe {
        ffi::sqlite3_set_authorizer(
            database.handle(),
            authorizer.is_some().then_some(authorize),
            data as *mut c_void,
        )
    }
}
