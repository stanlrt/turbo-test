use super::*;
use std::os::fd::AsRawFd;
use std::time::Duration;

fn fifo(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("tt-{name}-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let text = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: the path ends in NUL and outlives the call.
    assert_eq!(unsafe { libc::mkfifo(text.as_ptr(), 0o600) }, 0);
    path
}

fn begin_open(path: &Path) -> u32 {
    let path = Reachable::new(path.into());
    start("open", Ok(Call::Open(path, libc::O_RDONLY, 0)))
}

fn await_result() -> Done {
    while !has_events() {
        crate::io_wait::wait(Default::default(), Duration::from_secs(1));
    }
    next().unwrap();
    CURRENT.take().unwrap()
}

#[test]
fn a_call_waits_on_its_own_thread_and_then_has_its_turn() {
    let path = fifo("waits");
    assert!(path_can_wait(&path) && !path_can_wait(&std::env::temp_dir()));
    let id = begin_open(&path);
    assert!(has_pending_io() && !has_events());
    let writer = open(&path, libc::O_WRONLY, 0).unwrap();
    let done = await_result();
    assert_eq!(done.id, id);
    let Ok(Outcome::Opened(reader)) = done.result else {
        panic!("not opened");
    };
    assert!(fd_can_wait(reader.as_raw_fd()) && !has_pending_io());

    let file = duplicate(reader.as_raw_fd());
    start("read", file.map(|file| Call::Read(file, 9, -1)));
    // the call keeps the file, whatever becomes of the number
    drop(reader);
    assert_eq!(write(&File::from(writer), b"text", -1).unwrap(), 4);
    assert!(matches!(await_result().result, Ok(Outcome::Read(bytes)) if bytes == b"text"));
    std::fs::remove_file(path).unwrap();
}

#[test]
fn what_comes_after_a_reset_is_dropped_and_closed() {
    let path = fifo("reset");
    begin_open(&path);
    // another call that never ends does not hold the first one up
    let other = fifo("other");
    begin_open(&other);
    reset();
    assert!(!has_pending_io());
    let writer = File::from(open(&path, libc::O_WRONLY, 0).unwrap());
    // a pipe without a reader refuses the bytes
    while write(&writer, b"x", -1).is_ok() {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(!has_events() && next().is_none());
    std::fs::remove_file(path).unwrap();
    std::fs::remove_file(other).unwrap();
}

#[test]
fn a_call_that_cannot_start_has_a_result_too() {
    assert!(!fd_can_wait(-1));
    start("read", duplicate(-1).map(|file| Call::Read(file, 1, -1)));
    let done = await_result();
    let error = done.result.err().unwrap();
    assert_eq!(error.raw_os_error(), Some(libc::EBADF));
    assert_eq!((done.syscall, done.path), ("read", None));
}
