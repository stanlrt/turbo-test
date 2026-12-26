//! Native halves of fs.promises.access / chmod / rename / open and its FileHandle
//! (turbo-test#420): real syscalls on real file descriptors, failing with Node's errors
//! (`ENOENT: no such file or directory, access '<path>'`, `EBADF: bad file descriptor, write`).
//! The JS side (runtime.js) validates arguments, tracks a handle's closed state and shapes the
//! results.
use crate::reachable::Reachable;
use crate::runner::{stat_fields, throw_fs_dest_error, throw_fs_error, throw_fs_error_at};
use std::fs::File;
use std::io::{Read, Write};
use std::mem::ManuallyDrop;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, PermissionsExt};
use std::os::unix::io::{AsRawFd, FromRawFd};
use std::path::Path;

fn text(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments, index: i32) -> String {
    args.get(index).to_rust_string_lossy(scope)
}

fn path_arg(
    scope: &mut v8::PinScope,
    args: &v8::FunctionCallbackArguments,
    index: i32,
) -> Reachable {
    crate::fs_path::path(scope, args.get(index))
}

fn integer(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments, index: i32) -> i64 {
    args.get(index).integer_value(scope).unwrap_or(0)
}

/// Set the result of a path call, or throw Node's error for it.
fn path_result(
    scope: &mut v8::PinScope,
    result: std::io::Result<()>,
    syscall: &str,
    path: &Reachable,
) {
    if let Err(error) = result {
        throw_fs_error(scope, &error, syscall, path.full());
    }
}

/// Set the result of a descriptor call (one number, or fstat's fields), or throw Node's error
/// for it (reported without a path).
fn fd_result(
    scope: &mut v8::PinScope,
    rv: &mut v8::ReturnValue,
    result: std::io::Result<Vec<f64>>,
    syscall: &str,
) {
    match result {
        Ok(values) if values.len() == 1 => rv.set_double(values[0]),
        Ok(values) => {
            let items: Vec<v8::Local<v8::Value>> = values
                .iter()
                .map(|v| v8::Number::new(scope, *v).into())
                .collect();
            rv.set(v8::Array::new_with_elements(scope, &items).into());
        }
        Err(error) => throw_fs_error_at(scope, &error, syscall, None),
    }
}

fn os_result(status: libc::c_int) -> std::io::Result<libc::c_int> {
    if status < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(status)
}

fn c_path(path: &Path) -> std::ffi::CString {
    // the JS side rejects a path with a NUL byte before it gets here
    std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap_or_default()
}

/// native __fs_access(path, mode): access(2) with the R_OK / W_OK / X_OK bits
pub fn native_access(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let path = path_arg(scope, &args, 0);
    let mode = integer(scope, &args, 1) as libc::c_int;
    let status = unsafe { libc::access(c_path(&path).as_ptr(), mode) };
    path_result(scope, os_result(status).map(drop), "access", &path);
}

/// native __fs_chmod(path, mode)
pub fn native_chmod(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let path = path_arg(scope, &args, 0);
    let mode = std::fs::Permissions::from_mode(integer(scope, &args, 1) as u32);
    path_result(
        scope,
        std::fs::set_permissions(&*path, mode),
        "chmod",
        &path,
    );
}

/// native __fs_rename(from, to): Node's error names both paths
pub fn native_rename(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let from = path_arg(scope, &args, 0);
    let to = path_arg(scope, &args, 1);
    if let Err(error) = std::fs::rename(&*from, &*to) {
        throw_fs_dest_error(scope, &error, "rename", &from, &to);
    }
}

/// native __fs_link(existing, new): a hard link; Node's error names both paths
pub fn native_link(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let existing = path_arg(scope, &args, 0);
    let new = path_arg(scope, &args, 1);
    if let Err(error) = std::fs::hard_link(&*existing, &*new) {
        throw_fs_dest_error(scope, &error, "link", &existing, &new);
    }
}

fn number(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments, index: i32) -> f64 {
    args.get(index).number_value(scope).unwrap_or(0.0)
}

/// libuv's uv__fs_to_timespec (the version Node 22 bundles): whole seconds truncated toward zero,
/// the rest in microseconds. NaN (an Invalid Date) has no nanosecond count: -1 makes the kernel
/// answer EINVAL, as Node 22 does on x86-64 Linux.
fn timespec(seconds: f64) -> libc::timespec {
    if seconds.is_nan() {
        return libc::timespec {
            tv_sec: 0,
            tv_nsec: -1,
        };
    }
    let whole = seconds.trunc();
    let nanos = ((seconds - whole) * 1e9) as libc::c_long;
    let nanos = nanos - nanos % 1000;
    let (sec, nsec) = if nanos < 0 {
        (whole as libc::time_t - 1, nanos + 1_000_000_000)
    } else {
        (whole as libc::time_t, nanos)
    };
    libc::timespec {
        tv_sec: sec,
        tv_nsec: nsec,
    }
}

fn times(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments) -> [libc::timespec; 2] {
    [
        timespec(number(scope, args, 1)),
        timespec(number(scope, args, 2)),
    ]
}

/// The destination of a copy gets, as in libuv's copyfile once it is emptied: the source's times,
/// then (best effort, like `cp -p`) its owner, then its exact mode, the umask not applied. A
/// refused mode is an error, except EPERM on an SMB share, where chmod never works.
pub(crate) fn copy_attributes(output: &File, source: &std::fs::Metadata) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let times = std::fs::FileTimes::new()
        .set_accessed(source.accessed()?)
        .set_modified(source.modified()?);
    output.set_times(times)?;
    // SAFETY: fchown reads only its integer arguments; the descriptor stays open as `output` lives.
    let _ = unsafe { libc::fchown(output.as_raw_fd(), source.uid(), source.gid()) };
    match output.set_permissions(std::fs::Permissions::from_mode(source.mode())) {
        Err(e) if e.raw_os_error() == Some(libc::EPERM) && on_smb(output) => Ok(()),
        other => other,
    }
}

#[cfg(target_os = "linux")]
#[allow(clippy::unnecessary_cast)] // f_type's width differs by target
fn on_smb(file: &File) -> bool {
    // SAFETY: statfs is plain integers, for which all-zero bytes are a valid value.
    let mut buf: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: fstatfs writes only into `buf`, which outlives the call; the descriptor is open.
    let status = unsafe { libc::fstatfs(file.as_raw_fd(), &mut buf) };
    status == 0 && matches!(buf.f_type as i64, 0xFF53_4D42 | 0xFE53_4D42)
}

#[cfg(not(target_os = "linux"))]
fn on_smb(_file: &File) -> bool {
    false
}

/// native __fs_utimes(path, atime, mtime, nofollow): utimensat(2); a symlink itself when
/// `nofollow` (fs.lutimes, whose Node syscall is `lutime`)
pub fn native_utimes(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let path = path_arg(scope, &args, 0);
    let stamps = times(scope, &args);
    let nofollow = args.get(3).boolean_value(scope);
    let flags = if nofollow {
        libc::AT_SYMLINK_NOFOLLOW
    } else {
        0
    };
    let syscall = if nofollow { "lutime" } else { "utime" };
    // SAFETY: the path is a NUL-terminated copy and `stamps` two timespecs, both alive for the call.
    let status = unsafe {
        libc::utimensat(
            libc::AT_FDCWD,
            c_path(&path).as_ptr(),
            stamps.as_ptr(),
            flags,
        )
    };
    path_result(scope, os_result(status).map(drop), syscall, &path);
}

/// native __fs_futimes(fd, atime, mtime): futimens(2); Node reports it without a path
pub fn native_futimes(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let fd = integer(scope, &args, 0) as libc::c_int;
    let stamps = times(scope, &args);
    // SAFETY: `stamps` is two timespecs alive for the call; a bad descriptor only fails with EBADF.
    let status = unsafe { libc::futimens(fd, stamps.as_ptr()) };
    if let Err(error) = os_result(status) {
        throw_fs_error_at(scope, &error, "futime", None);
    }
}

/// native __fs_chown(path, uid, gid, nofollow): fchownat(2); -1 leaves an id unchanged
pub fn native_chown(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let path = path_arg(scope, &args, 0);
    let uid = integer(scope, &args, 1) as libc::uid_t;
    let gid = integer(scope, &args, 2) as libc::gid_t;
    let nofollow = args.get(3).boolean_value(scope);
    let flags = if nofollow {
        libc::AT_SYMLINK_NOFOLLOW
    } else {
        0
    };
    let syscall = if nofollow { "lchown" } else { "chown" };
    // SAFETY: the path is a NUL-terminated copy alive for the call; the ids are plain integers.
    let status = unsafe { libc::fchownat(libc::AT_FDCWD, c_path(&path).as_ptr(), uid, gid, flags) };
    path_result(scope, os_result(status).map(drop), syscall, &path);
}

/// native __fs_fchown(fd, uid, gid): fchown(2), reported without a path
pub fn native_fchown(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let fd = integer(scope, &args, 0) as libc::c_int;
    let uid = integer(scope, &args, 1) as libc::uid_t;
    let gid = integer(scope, &args, 2) as libc::gid_t;
    // SAFETY: plain integers; a bad descriptor only fails with EBADF.
    let result = os_result(unsafe { libc::fchown(fd, uid, gid) });
    if let Err(error) = result {
        throw_fs_error_at(scope, &error, "fchown", None);
    }
}

/// native __fs_statfs(path) -> [type, bsize, blocks, bfree, bavail, files, ffree]
pub fn native_statfs(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let path = path_arg(scope, &args, 0);
    // SAFETY: statfs is plain integers, for which all-zero bytes are a valid value.
    let mut buf: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: statfs writes only into `buf`; the path is a NUL-terminated copy alive for the call.
    let status = unsafe { libc::statfs(c_path(&path).as_ptr(), &mut buf) };
    if let Err(error) = os_result(status) {
        throw_fs_error(scope, &error, "statfs", path.full());
        return;
    }
    let fields = [
        buf.f_type as f64,
        buf.f_bsize as f64,
        buf.f_blocks as f64,
        buf.f_bfree as f64,
        buf.f_bavail as f64,
        buf.f_files as f64,
        buf.f_ffree as f64,
    ];
    let items: Vec<v8::Local<v8::Value>> = fields
        .iter()
        .map(|v| v8::Number::new(scope, *v).into())
        .collect();
    rv.set(v8::Array::new_with_elements(scope, &items).into());
}

/// Node's stringToFlags: the open(2) flags of an `fs.open` flag string (None when invalid).
pub(crate) fn open_flags(flags: &str) -> Option<libc::c_int> {
    use libc::{O_APPEND, O_CREAT, O_EXCL, O_RDONLY, O_RDWR, O_SYNC, O_TRUNC, O_WRONLY};
    let value = match flags {
        "r" => O_RDONLY,
        "rs" | "sr" => O_RDONLY | O_SYNC,
        "r+" => O_RDWR,
        "rs+" | "sr+" => O_RDWR | O_SYNC,
        "w" => O_TRUNC | O_CREAT | O_WRONLY,
        "wx" | "xw" => O_TRUNC | O_CREAT | O_WRONLY | O_EXCL,
        "w+" => O_TRUNC | O_CREAT | O_RDWR,
        "wx+" | "xw+" => O_TRUNC | O_CREAT | O_RDWR | O_EXCL,
        "a" => O_APPEND | O_CREAT | O_WRONLY,
        "ax" | "xa" => O_APPEND | O_CREAT | O_WRONLY | O_EXCL,
        "as" | "sa" => O_APPEND | O_CREAT | O_WRONLY | O_SYNC,
        "a+" => O_APPEND | O_CREAT | O_RDWR,
        "ax+" | "xa+" => O_APPEND | O_CREAT | O_RDWR | O_EXCL,
        "as+" | "sa+" => O_APPEND | O_CREAT | O_RDWR | O_SYNC,
        _ => return None,
    };
    Some(value)
}

/// native __fs_openFlags(flags): open_flags of a flag string, undefined when invalid
pub fn native_open_flags(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    if let Some(flags) = open_flags(&text(scope, &args, 0)) {
        rv.set_int32(flags);
    }
}

/// native __fs_open(path, flags, mode) -> fd (close-on-exec, as libuv opens files)
pub fn native_open(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let path = path_arg(scope, &args, 0);
    let flags = integer(scope, &args, 1) as libc::c_int | libc::O_CLOEXEC;
    let mode = integer(scope, &args, 2) as libc::c_uint;
    let fd = unsafe { libc::open(c_path(&path).as_ptr(), flags, mode) };
    match os_result(fd) {
        Ok(fd) => rv.set_int32(fd),
        Err(error) => throw_fs_error(scope, &error, "open", path.full()),
    }
}

/// The open descriptor `fd` (>= 0, checked by the JS side) as a File that is not closed on drop.
fn borrowed(fd: i64) -> ManuallyDrop<File> {
    // OwnedFd rejects -1; a negative or out-of-range descriptor fails its syscall with EBADF
    let fd = libc::c_int::try_from(fd)
        .ok()
        .filter(|open| *open >= 0 && !crate::stdio_fds::is_closed(fd))
        .unwrap_or(libc::c_int::MIN);
    ManuallyDrop::new(unsafe { File::from_raw_fd(fd) })
}

/// The runner's own three descriptors are closed for the test file only.
fn close(fd: i64) -> std::io::Result<()> {
    if crate::stdio_fds::is_stdio(fd) {
        return crate::stdio_fds::close(fd)
            .then_some(())
            .ok_or_else(|| std::io::Error::from_raw_os_error(libc::EBADF));
    }
    os_result(unsafe { libc::close(fd as libc::c_int) }).map(drop)
}

/// The bytes `[offset, offset + length)` of a byte view, clamped to the view (the JS side
/// reports Node's range errors first; the clamp keeps a direct native call in bounds). Not a
/// view: no bytes.
fn view_bytes<'a>(value: v8::Local<'a, v8::Value>, offset: usize, length: usize) -> &'a mut [u8] {
    let view = v8::Local::<v8::ArrayBufferView>::try_from(value).ok();
    let (data, size) = view.map_or((std::ptr::null_mut(), 0), |v| (v.data(), v.byte_length()));
    let start = offset.min(size);
    let length = length.min(size - start);
    if length == 0 {
        return &mut [];
    }
    unsafe { std::slice::from_raw_parts_mut(data.cast::<u8>().add(start), length) }
}

struct Transfer<'a> {
    fd: i64,
    file: ManuallyDrop<File>,
    bytes: &'a mut [u8],
    position: i64,
}

fn transfer<'a>(
    scope: &mut v8::PinScope,
    args: &v8::FunctionCallbackArguments<'a>,
) -> Transfer<'a> {
    let offset = integer(scope, args, 2).max(0) as usize;
    let length = integer(scope, args, 3).max(0) as usize;
    let fd = integer(scope, args, 0);
    Transfer {
        fd,
        file: borrowed(fd),
        bytes: view_bytes(args.get(1), offset, length),
        position: integer(scope, args, 4),
    }
}

/// native __fs_read(fd, view, offset, length, position) -> bytes read; position < 0 reads at
/// (and advances) the file position
pub fn native_read(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let t = transfer(scope, &args);
    let read = if t.position < 0 {
        (&*t.file).read(t.bytes)
    } else {
        t.file.read_at(t.bytes, t.position as u64)
    };
    fd_result(scope, &mut rv, read.map(|n| vec![n as f64]), "read");
}

/// One write at the file position. One to the runner's own stdout or stderr takes its place among
/// the lines of the reporter.
fn write_next(t: &Transfer) -> std::io::Result<usize> {
    let write = || (&*t.file).write(t.bytes);
    if crate::stdio_fds::is_closed(t.fd) {
        return write();
    }
    crate::live_report::write_raw(t.fd, t.bytes, write)
}

/// native __fs_write(fd, view, offset, length, position) -> bytes written (one write, as Node)
pub fn native_write(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let t = transfer(scope, &args);
    let written = if t.position < 0 {
        write_next(&t)
    } else {
        t.file.write_at(t.bytes, t.position as u64)
    };
    fd_result(scope, &mut rv, written.map(|n| vec![n as f64]), "write");
}

/// native __fs_fdOp(op, fd, value): close / fstat / ftruncate / fsync / fdatasync / fchmod of an
/// open descriptor (the op is the syscall Node names); fstat returns fs_stat's fields
/// (as BigInts when `value` is 1)
pub fn native_fd_op(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let op = text(scope, &args, 0);
    let fd = integer(scope, &args, 1);
    let value = integer(scope, &args, 2);
    let file = borrowed(fd);
    if op == "fstat" && value == 1 {
        match file.metadata() {
            Ok(m) => rv.set(crate::runner::bigint_stats(scope, &m).into()),
            Err(error) => throw_fs_error_at(scope, &error, &op, None),
        }
        return;
    }
    let none = |()| Vec::new();
    let result = match op.as_str() {
        "fstat" => file.metadata().map(|m| stat_fields(&m).to_vec()),
        "close" => close(fd).map(none),
        "ftruncate" => file.set_len(value as u64).map(none),
        "fsync" => file.sync_all().map(none),
        "fdatasync" => file.sync_data().map(none),
        _ => file
            .set_permissions(PermissionsExt::from_mode(value as u32))
            .map(none),
    };
    fd_result(scope, &mut rv, result, &op);
}

#[cfg(test)]
#[path = "fs_handles_tests.rs"]
mod tests;
