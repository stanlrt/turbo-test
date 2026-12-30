//! Real synchronous child processes with concurrent pipe draining and bounded cleanup.
use base64::Engine;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::process::{Command, ExitStatus};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[cfg(unix)]
use crate::child_spawn::Spawned as Child;
#[cfg(unix)]
use std::os::fd::AsRawFd as Handle;
#[cfg(not(unix))]
use std::os::windows::io::AsRawHandle as Handle;
#[cfg(not(unix))]
use std::process::Child;

type Reader = JoinHandle<std::io::Result<Vec<u8>>>;

fn error_code(error: &std::io::Error) -> &'static str {
    match error.kind() {
        std::io::ErrorKind::NotFound => "ENOENT",
        std::io::ErrorKind::PermissionDenied => "EACCES",
        std::io::ErrorKind::InvalidInput => "EINVAL",
        std::io::ErrorKind::BrokenPipe => "EPIPE",
        _ => "UNKNOWN",
    }
}

fn error_json(code: &str, message: &str, errno: Option<i32>) -> Value {
    json!({ "code": code, "message": message, "errno": errno })
}

fn spawn_error(error: &std::io::Error) -> Value {
    json!({ "pid": 0, "status": null, "signal": null, "stdout": null, "stderr": null,
        "error": error_json(error_code(error), &error.to_string(), error.raw_os_error().map(|n| -n)) })
}

/// The mode of one standard stream: `stdio` is a single mode or one mode per descriptor.
pub(crate) fn stdio_mode(request: &Value, fd: usize) -> &str {
    match &request["stdio"] {
        Value::String(mode) => mode,
        Value::Array(modes) => modes.get(fd).and_then(Value::as_str).unwrap_or("pipe"),
        _ => "pipe",
    }
}

#[cfg(unix)]
fn terminate(child: &mut Child, signal: i32) {
    signal_group(child.id(), signal);
}
#[cfg(not(unix))]
fn terminate(child: &mut Child, _signal: i32) {
    let _ = child.kill();
}

struct ChildGuard(Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            terminate(&mut self.0, 9);
            let _ = self.0.wait();
        }
    }
}

fn read_pipe(
    mut pipe: impl Read + Send + 'static,
    maximum: usize,
    overflow: Arc<Overflow>,
    finished: Arc<AtomicUsize>,
) -> Reader {
    std::thread::spawn(move || {
        let result = drain_pipe(&mut pipe, maximum, &overflow);
        finished.fetch_add(1, Ordering::Release);
        result
    })
}

fn read_optional_pipe<T: Read + Send + 'static>(
    pipe: Option<T>,
    maximum: usize,
    overflow: Arc<Overflow>,
    finished: Arc<AtomicUsize>,
) -> Reader {
    match pipe {
        Some(pipe) => read_pipe(pipe, maximum, overflow, finished),
        None => read_pipe(std::io::empty(), maximum, overflow, finished),
    }
}

fn drain_pipe(
    pipe: &mut impl Read,
    maximum: usize,
    overflow: &Overflow,
) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut chunk = vec![0u8; 65536]; // as Node reads, which keeps the read that is too much
    loop {
        let count = pipe.read(&mut chunk)?;
        if count == 0 {
            return Ok(bytes);
        }
        if overflow.seen() {
            continue; // Node has closed the pipes
        }
        bytes.extend_from_slice(&chunk[..count]);
        if overflow.exceeds(count, maximum) {
            overflow.found();
        }
    }
}

/// The result of the writing, and the parent's end of the child's stdin. That stays open until the
/// child has ended, as in Node: one that writes to its stdin has somebody at the other end.
type Writer<T> = JoinHandle<(std::io::Result<()>, Option<T>)>;

fn write_input<T: Write + Handle + Send + 'static>(
    pipe: Option<T>,
    input: Vec<u8>,
    finished: Arc<AtomicUsize>,
) -> Writer<T> {
    std::thread::spawn(move || {
        let (result, open) = match pipe {
            Some(mut pipe) => (pipe.write_all(&input), end_input(pipe)),
            None => (Ok(()), None),
        };
        finished.fetch_add(1, Ordering::Release);
        (result, open)
    })
}

/// The child has all of its input. A pipe says so only by its end.
#[cfg(unix)]
fn end_input<T: Handle>(pipe: T) -> Option<T> {
    // SAFETY: the descriptor is open; the call refuses one that is no socket.
    let ended = unsafe { libc::shutdown(pipe.as_raw_fd(), libc::SHUT_WR) } == 0;
    ended.then_some(pipe)
}
#[cfg(not(unix))]
fn end_input<T: Handle>(_pipe: T) -> Option<T> {
    None
}

/// Whether a child has written more than `maxBuffer`. The thread that reads it ends the child at once,
/// as Node does: a child that is about to end would look like one that ended by itself.
#[derive(Default)]
struct Overflow {
    read: AtomicUsize,
    seen: AtomicBool,
    /// The child has its signal, or gets none for this.
    settled: AtomicBool,
    child: Option<(u32, i32)>,
}
impl Overflow {
    /// Whether the child has written more than `maximum` to all of its pipes; 0 is no limit.
    fn exceeds(&self, count: usize, maximum: usize) -> bool {
        let before = self.read.fetch_add(count, Ordering::AcqRel);
        maximum > 0 && before + count > maximum
    }
    fn of(pid: u32, signal: i32) -> Self {
        Self {
            child: Some((pid, signal)),
            ..Self::default()
        }
    }
    fn seen(&self) -> bool {
        self.seen.load(Ordering::Acquire)
    }
    /// The child is ended for another reason, and may be gone by the time it writes too much.
    fn settle(&self) -> bool {
        !self.settled.swap(true, Ordering::AcqRel)
    }
    fn found(&self) {
        if let (true, Some((pid, signal))) = (self.settle(), self.child) {
            // before the other thread hears of it, which reaps the child
            signal_group(pid, signal);
        }
        self.seen.store(true, Ordering::Release);
    }
}
#[cfg(unix)]
fn signal_group(pid: u32, signal: i32) {
    // Each child owns a new process group; kill descendants too so inherited pipes close.
    unsafe {
        libc::kill(-(pid as i32), signal);
    }
}
#[cfg(not(unix))]
fn signal_group(_pid: u32, _signal: i32) {}

fn abort_reason(start: Instant, timeout: u64, overflow: &Overflow) -> Option<&'static str> {
    if overflow.seen() {
        return Some("ENOBUFS");
    }
    if timeout > 0 && start.elapsed() >= Duration::from_millis(timeout) {
        return Some("ETIMEDOUT");
    }
    None
}

fn signal_aborted_child(child: &mut Child, overflow: &Overflow, signal: i32) {
    // On Unix an overflowing stream may already have sent the signal.
    if overflow.settle() || cfg!(not(unix)) {
        terminate(child, signal);
    }
}

fn wait_child(
    child: &mut Child,
    timeout: u64,
    overflow: &Overflow,
    signal: i32,
    (finished, streams): (&AtomicUsize, usize),
    cancelled: &impl Fn() -> bool,
) -> std::io::Result<(ExitStatus, Option<&'static str>)> {
    let start = Instant::now();
    loop {
        if cancelled() {
            overflow.settle();
            return abort_child(child, 9, "ECANCELED");
        }
        if let Some(reason) = abort_reason(start, timeout, overflow) {
            signal_aborted_child(child, overflow, signal);
            return await_end(child, reason);
        }
        if finished.load(Ordering::Acquire) == streams {
            if let Some(status) = child.try_wait()? {
                return Ok((status, None));
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn abort_child(
    child: &mut Child,
    signal: i32,
    reason: &'static str,
) -> std::io::Result<(ExitStatus, Option<&'static str>)> {
    terminate(child, signal);
    await_end(child, reason)
}

/// The end of a child that has its signal: a second one follows, which nothing can ignore.
fn await_end(
    child: &mut Child,
    reason: &'static str,
) -> std::io::Result<(ExitStatus, Option<&'static str>)> {
    let deadline = Instant::now() + Duration::from_millis(100);
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait()? {
            terminate(child, 9);
            return Ok((status, Some(reason)));
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    terminate(child, 9);
    Ok((child.wait()?, Some(reason)))
}

fn join_reader(reader: Reader) -> std::io::Result<Vec<u8>> {
    reader
        .join()
        .map_err(|_| std::io::Error::other("child pipe reader panicked"))?
}

#[cfg(unix)]
pub(crate) fn signal_name(status: &ExitStatus) -> Option<String> {
    use std::os::unix::process::ExitStatusExt;
    status.signal().map(|signal| {
        crate::platform_constants::signal_name(signal).unwrap_or_else(|| format!("SIG{signal}"))
    })
}
#[cfg(not(unix))]
fn signal_name(_status: &ExitStatus) -> Option<String> {
    None
}

fn completed(
    pid: u32,
    status: ExitStatus,
    error: Option<Value>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
) -> Value {
    let encoding = base64::engine::general_purpose::STANDARD;
    json!({ "pid": pid, "status": status.code(), "signal": signal_name(&status),
        "stdout": encoding.encode(stdout), "stderr": encoding.encode(stderr),
        "error": error })
}

pub fn spawn(request: &Value, input: Vec<u8>) -> std::io::Result<Value> {
    spawn_with_cancel(request, input, || false)
}

/// The parent's end of a pipe beyond stderr, and its number in the child.
type ExtraPipe = (i32, Box<dyn Read + Send>);

#[cfg(unix)]
fn spawn_command(request: &Value) -> std::io::Result<(Child, Vec<ExtraPipe>)> {
    let (child, extras) = crate::child_spawn::start(request, None)?;
    let mut pipes: Vec<ExtraPipe> = Vec::new();
    for extra in extras {
        extra.pipe.set_nonblocking(false)?;
        pipes.push((extra.fd, Box::new(extra.pipe)));
    }
    Ok((child, pipes))
}
#[cfg(not(unix))]
fn spawn_command(request: &Value) -> std::io::Result<(Child, Vec<ExtraPipe>)> {
    Ok((crate::child_spawn::command(request).spawn()?, Vec::new()))
}

/// What the child wrote to its pipes beyond stderr, by descriptor.
fn join_extras(readers: Vec<(i32, Reader)>) -> std::io::Result<Value> {
    let encoding = base64::engine::general_purpose::STANDARD;
    let mut extras = serde_json::Map::new();
    for (fd, reader) in readers {
        extras.insert(fd.to_string(), encoding.encode(join_reader(reader)?).into());
    }
    Ok(extras.into())
}

fn spawn_with_cancel(
    request: &Value,
    input: Vec<u8>,
    cancelled: impl Fn() -> bool,
) -> std::io::Result<Value> {
    crate::live_report::before_child(request);
    let (child, pipes) = match spawn_command(request) {
        Ok(started) => started,
        Err(error) => return Ok(spawn_error(&error)),
    };
    let mut child = ChildGuard(child);
    let maximum = request["maxBuffer"].as_u64().unwrap_or(1_048_576) as usize;
    let signal = request["killSignal"].as_i64().unwrap_or(15) as i32;
    let overflow = Arc::new(Overflow::of(child.0.id(), signal));
    let finished = Arc::new(AtomicUsize::new(0));
    let stdout = read_optional_pipe(
        child.0.stdout.take(),
        maximum,
        overflow.clone(),
        finished.clone(),
    );
    let stderr = read_optional_pipe(
        child.0.stderr.take(),
        maximum,
        overflow.clone(),
        finished.clone(),
    );
    let writer = write_input(child.0.stdin.take(), input, finished.clone());
    let streams = 3 + pipes.len();
    let extras = pipes
        .into_iter()
        .map(|(fd, pipe)| {
            let reader = read_pipe(pipe, maximum, overflow.clone(), finished.clone());
            (fd, reader)
        })
        .collect();
    let pid = child.0.id();
    let result = wait_child(
        &mut child.0,
        request["timeout"].as_u64().unwrap_or(0),
        &overflow,
        signal,
        (&finished, streams),
        &cancelled,
    );
    let mut output = finish_child(child, pid, result, stdout, stderr, writer, overflow)?;
    for (fd, name) in [(1, "stdout"), (2, "stderr")] {
        if stdio_mode(request, fd) != "pipe" {
            output[name] = Value::Null;
        }
    }
    output["extras"] = join_extras(extras)?;
    Ok(output)
}

fn finish_child<T>(
    mut child: ChildGuard,
    pid: u32,
    result: std::io::Result<(ExitStatus, Option<&'static str>)>,
    stdout: Reader,
    stderr: Reader,
    writer: Writer<T>,
    overflow: Arc<Overflow>,
) -> std::io::Result<Value> {
    if result.is_err() {
        terminate(&mut child.0, 9);
        let _ = child.0.wait();
    }
    let stdout = join_reader(stdout);
    let stderr = join_reader(stderr);
    let (write_result, _open) = writer.join().unwrap_or_else(|_| {
        let error = std::io::Error::other("child input writer panicked");
        (Err(error), None)
    });
    let stdout = stdout?;
    let stderr = stderr?;
    let (status, mut reason) = result?;
    if overflow.seen() && reason.is_none() {
        reason = Some("ENOBUFS");
    }
    let error = reason
        .map(|code| error_json(code, &format!("spawnSync {code}"), None))
        .or_else(|| {
            write_result.err().map(|error| {
                error_json(
                    error_code(&error),
                    &error.to_string(),
                    error.raw_os_error().map(|n| -n),
                )
            })
        });
    Ok(completed(pid, status, error, stdout, stderr))
}

fn input_bytes(value: v8::Local<v8::Value>) -> Vec<u8> {
    let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(value) else {
        return Vec::new();
    };
    let mut bytes = vec![0; view.byte_length()];
    view.copy_contents(&mut bytes);
    bytes
}

pub fn native_spawn_sync(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(request) = args.get(0).to_string(scope) else {
        return;
    };
    let cancellation = crate::native_cancellation::for_isolate(scope);
    let isolate = scope.thread_safe_handle();
    let result = serde_json::from_str::<Value>(&request.to_rust_string_lossy(scope))
        .map_err(|error| error.to_string())
        .and_then(|request| {
            spawn_with_cancel(&request, input_bytes(args.get(1)), || {
                cancellation.cancelled() || isolate.is_execution_terminating()
            })
            .map_err(|error| error.to_string())
        });
    if cancellation.cancelled() || isolate.is_execution_terminating() {
        return;
    }
    match result {
        Ok(result) => {
            let text = v8::String::new(scope, &result.to_string()).unwrap();
            rv.set(text.into());
        }
        Err(error) => {
            let text = v8::String::new(scope, &error).unwrap();
            let error = v8::Exception::error(scope, text);
            scope.throw_exception(error);
        }
    }
}

/// The process identity that depends on the host, installed per run (not in the snapshot).
/// As in a Vitest worker, argv[0] and argv0 are Node's absolute path and argv[1] is the absolute
/// path of the program that runs the tests: this binary.
pub(crate) fn identity_js() -> String {
    let executable = node_executable();
    let exec_path = executable
        .as_ref()
        .map_or("undefined".into(), |path| json!(path).to_string());
    let node = executable.unwrap_or_else(|| "node".into());
    let program = std::env::current_exe()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    format!(
        "{{ const p = globalThis.process; p.execPath = {exec_path}; p.argv0 = {node}; p.argv.splice(0, p.argv.length, {node}, {program}); }}{version}",
        node = json!(node),
        program = json!(program),
        version = version_js(reported_node_version()),
    )
}

fn version_js(version: Option<&str>) -> String {
    version.map_or_else(String::new, |version| {
        format!(
            "globalThis.process.version = {tag}; globalThis.process.versions.node = {number};",
            tag = json!(format!("v{version}")),
            number = json!(version),
        )
    })
}

/// The version of `TURBO_NODE_EXECUTABLE`, asked once per run; None keeps the built-in one.
fn reported_node_version() -> Option<&'static str> {
    static VERSION: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    VERSION
        .get_or_init(|| {
            let features = std::env::var("TURBO_NODE_FEATURES").ok();
            node_version_of(
                std::env::var_os("TURBO_NODE_EXECUTABLE"),
                features.as_deref(),
            )
        })
        .as_deref()
}

/// `__ttNodeFacts()`: what the Node of process.execPath says about itself, as JSON, asked once per
/// run and only when a file reads it. Nothing when there is no Node.
pub fn native_node_facts(
    scope: &mut v8::PinScope,
    _args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    static FACTS: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let facts = FACTS.get_or_init(|| node_prints(&node_executable()?, NODE_FACTS));
    if let Some(text) = facts
        .as_deref()
        .and_then(|text| v8::String::new(scope, text))
    {
        rv.set(text.into());
    }
}

const NODE_FACTS: &str = "JSON.stringify({ versions: process.versions, release: process.release, \
    config: process.config, flags: [...process.allowedNodeEnvironmentFlags] })";

/// The value of an expression in Node, without what the run gives its own processes.
fn node_prints(path: &str, expression: &str) -> Option<String> {
    let output = Command::new(path)
        .args(["-p", expression])
        .env_remove("NODE_OPTIONS")
        .output()
        .ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    output.status.success().then_some(text)
}

/// A version is reported only for a major whose behaviour the run already claims: 24 (the
/// built-in version), or up to `--node-features`. A newer Node would make libraries take paths
/// for APIs this runtime does not have.
fn node_version_of(
    override_path: Option<std::ffi::OsString>,
    features: Option<&str>,
) -> Option<String> {
    let path = executable_path(std::path::PathBuf::from(override_path?))?;
    let version = node_version_flag(&path)?;
    claims_major(&version, features).then_some(version)
}

fn node_version_flag(path: &str) -> Option<String> {
    let output = Command::new(path).arg("--version").output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    Some(text.trim().strip_prefix('v')?.to_string())
}

fn claims_major(version: &str, features: Option<&str>) -> bool {
    let claimed = if features == Some("26") { 26 } else { 24 };
    let major = version
        .split('.')
        .next()
        .and_then(|major| major.parse().ok());
    major.is_some_and(|major: u32| (24..=claimed).contains(&major))
}

pub fn node_executable() -> Option<String> {
    node_executable_from(
        std::env::var_os("TURBO_NODE_EXECUTABLE"),
        std::env::var_os("PATH"),
    )
}
fn node_executable_from(
    override_path: Option<std::ffi::OsString>,
    search_path: Option<std::ffi::OsString>,
) -> Option<String> {
    if let Some(path) = override_path {
        if let Some(path) = executable_path(std::path::PathBuf::from(path)) {
            return Some(path);
        }
    }
    std::env::split_paths(&search_path?).find_map(|directory| {
        let name = if cfg!(windows) { "node.exe" } else { "node" };
        executable_path(directory.join(name))
    })
}

fn executable_path(path: std::path::PathBuf) -> Option<String> {
    if !is_executable(&path) {
        return None;
    }
    crate::canon::canonicalize(path)
        .ok()
        .map(|path| path.to_string_lossy().into_owned())
}

#[cfg(unix)]
fn is_executable(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}
#[cfg(not(unix))]
fn is_executable(path: &std::path::Path) -> bool {
    path.is_file()
}

#[cfg(test)]
#[path = "process_compat_tests.rs"]
mod tests;
