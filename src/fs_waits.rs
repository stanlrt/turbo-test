//! Async calls on files that can wait for somebody else: the opening of a named pipe waits for its
//! other end, and a read or a write of a pipe, a socket or a terminal for whoever is there. Each one
//! runs on a thread of its own, as on a thread of libuv's pool, and wakes the loop when it is over.
//! The calls on all other files are done at the call, see src/node_fs_waits.js.
use crate::reachable::Reachable;
use crate::runner::{throw_fs_error, throw_fs_error_at};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{FromRawFd, IntoRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, FileTypeExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

enum Call {
    Open(Reachable, i32, u32),
    Read(File, usize, i64),
    Write(File, Vec<u8>, i64),
}
enum Outcome {
    /// Closes the descriptor when nobody takes it.
    Opened(OwnedFd),
    Read(Vec<u8>),
    Written(usize),
}
struct Done {
    id: u32,
    syscall: &'static str,
    path: Option<PathBuf>,
    result: io::Result<Outcome>,
}
/// The results that wait for the loop. None once the file that asked is over: what comes then is dropped.
type Line = Arc<Mutex<Option<VecDeque<Done>>>>;

thread_local! {
    static LINE: RefCell<Line> = RefCell::new(new_line());
    static PENDING: Cell<usize> = const { Cell::new(0) };
    static LAST_ID: Cell<u32> = const { Cell::new(0) };
    /// The result whose turn it is.
    static CURRENT: RefCell<Option<Done>> = const { RefCell::new(None) };
}

fn new_line() -> Line {
    Arc::new(Mutex::new(Some(VecDeque::new())))
}

fn with_line<T>(line: &Line, work: impl FnOnce(&mut Option<VecDeque<Done>>) -> T) -> T {
    work(&mut line.lock().unwrap_or_else(PoisonError::into_inner))
}

/// The calls that still wait are of no interest any more. Their threads end when the calls do.
pub fn reset() {
    let line = LINE.replace(new_line());
    with_line(&line, Option::take);
    CURRENT.take();
    PENDING.set(0);
}

pub fn has_pending_io() -> bool {
    PENDING.get() > 0
}

pub fn has_events() -> bool {
    has_pending_io() && finished() > 0
}

fn finished() -> usize {
    LINE.with_borrow(|line| with_line(line, |done| done.as_ref().map_or(0, VecDeque::len)))
}

fn next() -> Option<u32> {
    let done = LINE.with_borrow(|line| with_line(line, |done| done.as_mut()?.pop_front()))?;
    PENDING.set(PENDING.get().saturating_sub(1));
    let id = done.id;
    CURRENT.set(Some(done));
    Some(id)
}

fn retried<T>(mut call: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    loop {
        match call() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            result => return result,
        }
    }
}

fn open(path: &Path, flags: i32, mode: u32) -> io::Result<OwnedFd> {
    let path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    retried(|| {
        // SAFETY: the path ends in NUL and outlives the call; the new descriptor is owned here.
        unsafe {
            match libc::open(path.as_ptr(), flags | libc::O_CLOEXEC, mode) {
                -1 => Err(io::Error::last_os_error()),
                fd => Ok(OwnedFd::from_raw_fd(fd)),
            }
        }
    })
}

/// (as in Node, a read of nothing asks nobody)
fn read(file: &File, length: usize, position: i64) -> io::Result<Vec<u8>> {
    let mut bytes = vec![0; length];
    if length == 0 {
        return Ok(bytes);
    }
    let count = retried(|| match u64::try_from(position) {
        Ok(position) => file.read_at(&mut bytes, position),
        Err(_) => (&*file).read(&mut bytes),
    })?;
    bytes.truncate(count);
    Ok(bytes)
}

fn write(file: &File, bytes: &[u8], position: i64) -> io::Result<usize> {
    retried(|| match u64::try_from(position) {
        Ok(position) => file.write_at(bytes, position),
        Err(_) => (&*file).write(bytes),
    })
}

impl Call {
    fn syscall(&self) -> &'static str {
        match self {
            Call::Open(..) => "open",
            Call::Read(..) => "read",
            Call::Write(..) => "write",
        }
    }
    fn path(&self) -> Option<PathBuf> {
        match self {
            Call::Open(path, ..) => Some(path.full().to_path_buf()),
            _ => None,
        }
    }
    /// The file is closed when this returns, so the other end hears of a close that the test makes next.
    fn run(self) -> io::Result<Outcome> {
        match self {
            Call::Open(path, flags, mode) => open(&path, flags, mode).map(Outcome::Opened),
            Call::Read(file, length, position) => read(&file, length, position).map(Outcome::Read),
            Call::Write(file, bytes, position) => {
                write(&file, &bytes, position).map(Outcome::Written)
            }
        }
    }
}

/// A result has its turn also when the call could not be started. The id of the call.
fn start(syscall: &'static str, call: io::Result<Call>) -> u32 {
    let id = LAST_ID.get().wrapping_add(1);
    LAST_ID.set(id);
    PENDING.set(PENDING.get() + 1);
    let line = LINE.with_borrow(Arc::clone);
    let waker = crate::io_wait::waker();
    let tell = move |path, result| {
        let done = Done {
            id,
            syscall,
            path,
            result,
        };
        // (dropped after the lock, as a close can take its time)
        let _late = with_line(&line, |all| match all {
            Some(all) => {
                all.push_back(done);
                None
            }
            None => Some(done),
        });
        waker.wake();
    };
    let failed = tell.clone();
    let path = call.as_ref().ok().and_then(Call::path);
    let started = call.and_then(|call| {
        let path = path.clone();
        std::thread::Builder::new().spawn(move || tell(path, call.run()))
    });
    if let Err(error) = started {
        failed(path, Err(error));
    }
    id
}

/// The same open file under a number of its own. The test can close its number while the call waits,
/// and the system can give that number to another file.
fn duplicate(fd: i32) -> io::Result<File> {
    if crate::stdio_fds::is_closed(fd.into()) {
        return Err(io::Error::from_raw_os_error(libc::EBADF));
    }
    // SAFETY: fcntl takes any number; the duplicate is new and owned here.
    unsafe {
        match libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) {
            -1 => Err(io::Error::last_os_error()),
            duplicate => Ok(File::from_raw_fd(duplicate)),
        }
    }
}

fn fd_can_wait(fd: i32) -> bool {
    // SAFETY: stat is plain numbers, filled by the call, which refuses a bad descriptor.
    let mode = unsafe {
        let mut stat: libc::stat = std::mem::zeroed();
        if crate::stdio_fds::is_closed(fd.into()) || libc::fstat(fd, &mut stat) != 0 {
            return false;
        }
        stat.st_mode & libc::S_IFMT
    };
    match mode {
        libc::S_IFIFO | libc::S_IFSOCK => true,
        // SAFETY: isatty takes any descriptor.
        libc::S_IFCHR => unsafe { libc::isatty(fd) == 1 },
        _ => false,
    }
}

/// A terminal is a device, as a serial line is, whose opening waits for the other side.
fn path_can_wait(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|found| {
        let kind = found.file_type();
        kind.is_fifo() || kind.is_char_device()
    })
}

fn integer(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments, index: i32) -> i64 {
    args.get(index).integer_value(scope).unwrap_or(0)
}

/// native __ttFsCanWait(path or descriptor)
pub fn native_can_wait(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let target = args.get(0);
    rv.set_bool(if target.is_number() {
        i32::try_from(integer(scope, &args, 0)).is_ok_and(fd_can_wait)
    } else {
        path_can_wait(&crate::fs_path::path(scope, target))
    });
}

/// native __ttFsWaitOpen(path, flags, mode) -> the id of the call
pub fn native_open(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let path = crate::fs_path::path(scope, args.get(0));
    let flags = integer(scope, &args, 1) as i32;
    let mode = integer(scope, &args, 2) as u32;
    let call = Call::Open(path, flags, mode);
    rv.set_uint32(start(call.syscall(), Ok(call)));
}

/// native __ttFsWaitRead(fd, length, position) -> the id of the call; position < 0 reads at the
/// file position
pub fn native_read(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let file = duplicate(integer(scope, &args, 0) as i32);
    let length = integer(scope, &args, 1).max(0) as usize;
    let position = integer(scope, &args, 2);
    let call = file.map(|file| Call::Read(file, length, position));
    rv.set_uint32(start("read", call));
}

/// native __ttFsWaitWrite(fd, bytes, position) -> the id of the call, which has a copy of the bytes
pub fn native_write(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let file = duplicate(integer(scope, &args, 0) as i32);
    let mut bytes = Vec::new();
    if let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(args.get(1)) {
        bytes.resize(view.byte_length(), 0);
        view.copy_contents(&mut bytes);
    }
    let position = integer(scope, &args, 2);
    let call = file.map(|file| Call::Write(file, bytes, position));
    rv.set_uint32(start("write", call));
}

/// native __ttFsWaitFinished() -> how many results there are
pub fn native_finished(
    _scope: &mut v8::PinScope,
    _args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    rv.set_uint32(finished() as u32);
}

/// native __ttFsWaitNext() -> the id of the call whose result `__ttFsWaitResult` gives next
pub fn native_next(
    _scope: &mut v8::PinScope,
    _args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    if let Some(id) = next() {
        rv.set_uint32(id);
    }
}

fn copy_into(value: v8::Local<v8::Value>, bytes: &[u8]) {
    let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(value) else {
        return;
    };
    // (the test can have taken the memory away since)
    let length = bytes.len().min(view.byte_length());
    if length > 0 {
        // SAFETY: the view has `length` bytes at its start, and no JavaScript runs meanwhile.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), view.data().cast(), length) };
    }
}

/// native __ttFsWaitResult(view) -> the descriptor or the number of bytes, those of a read being in
/// `view`; throws Node's error
pub fn native_result(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(done) = CURRENT.take() else {
        return;
    };
    match (done.result, done.path) {
        (Ok(Outcome::Opened(fd)), _) => rv.set_int32(fd.into_raw_fd()),
        (Ok(Outcome::Written(count)), _) => rv.set_double(count as f64),
        (Ok(Outcome::Read(bytes)), _) => {
            copy_into(args.get(0), &bytes);
            rv.set_double(bytes.len() as f64);
        }
        (Err(error), Some(path)) => throw_fs_error(scope, &error, done.syscall, &path),
        (Err(error), None) => throw_fs_error_at(scope, &error, done.syscall, None),
    }
}

#[cfg(test)]
#[path = "fs_waits_tests.rs"]
mod tests;
