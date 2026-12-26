use crate::child_spawn::{self, Channel, Spawned};
use crate::child_stdio::{self, Extra};
use crate::ready_order::ReadyOrder;
use base64::Engine;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::ExitStatusExt;
use std::process::{ChildStdin, ExitStatus};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const MAX_BYTES: usize = 1_048_576;
const CHUNK: usize = 8192;
/// What one read takes of an output: libuv's buffer.
const OUTPUT_CHUNK: usize = 65_536;
/// The reads that libuv makes of one pipe before it goes on to the next one.
const OUTPUT_READS: usize = 32;
/// The IPC messages one poll moves in each direction, so that a burst leaves room for timers.
const BURST: usize = 64;
const BASE64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;
type Result<T> = std::result::Result<T, Failure>;

#[derive(Debug)]
struct Failure {
    code: &'static str,
    message: String,
}
fn failure(code: &'static str, message: impl Into<String>) -> Failure {
    Failure {
        code,
        message: message.into(),
    }
}
fn io_failure(error: std::io::Error) -> Failure {
    if let Some((code, _)) = crate::runner::errno_name(&error) {
        return failure(code, error.to_string());
    }
    let code = match error.kind() {
        std::io::ErrorKind::NotFound => "ENOENT",
        std::io::ErrorKind::PermissionDenied => "EACCES",
        std::io::ErrorKind::BrokenPipe => "EPIPE",
        std::io::ErrorKind::InvalidInput => "EINVAL",
        _ => "EIO",
    };
    failure(code, error.to_string())
}
fn error_value(error: &Failure) -> Value {
    json!({"code":error.code,"message":error.message})
}
fn retry(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
    )
}
fn nonblocking(fd: i32) -> Result<()> {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io_failure(std::io::Error::last_os_error()));
    }
    Ok(())
}
fn event(id: u64, kind: &str, mut value: Value) -> Value {
    value["id"] = id.into();
    value["kind"] = kind.into();
    value
}
trait ReadFd: Read + AsRawFd {}
impl<T: Read + AsRawFd> ReadFd for T {}
struct Output {
    fd: i32,
    pipe: Box<dyn ReadFd>,
    paused: bool,
    /// `ready` names it when there is something to read. None: not registered there yet.
    watched: Option<bool>,
}
struct Pending {
    serial: u64,
    bytes: Vec<u8>,
    written: usize,
}
fn pending(args: &Value) -> Result<Pending> {
    let encoded = args["data"].as_str().unwrap_or_default();
    if encoded.len() > MAX_BYTES * 4 / 3 + 4 {
        return Err(failure("ENOBUFS", "Child process write limit exceeded"));
    }
    let bytes = BASE64
        .decode(encoded)
        .map_err(|_| failure("ERR_INVALID_ARG_VALUE", "Invalid process bytes"))?;
    Ok(Pending {
        serial: args["serial"].as_u64().unwrap_or(0),
        bytes,
        written: 0,
    })
}
fn queue_bytes(queue: &VecDeque<Pending>) -> usize {
    queue
        .iter()
        .map(|item| item.bytes.len() - item.written)
        .sum()
}
fn enqueue(queue: &mut VecDeque<Pending>, item: Pending, maximum: usize) -> Result<Value> {
    if queue_bytes(queue).saturating_add(item.bytes.len()) > maximum {
        return Err(failure("ENOBUFS", "Child process queue limit exceeded"));
    }
    queue.push_back(item);
    Ok(json!(true))
}
fn drain_queue(
    id: u64,
    queue: &mut VecDeque<Pending>,
    writer: &mut impl Write,
    kind: &str,
    events: &mut Vec<Value>,
) -> std::io::Result<()> {
    let Some(item) = queue.front_mut() else {
        return Ok(());
    };
    match writer.write(&item.bytes[item.written..]) {
        Ok(count) => item.written += count,
        Err(error) if retry(&error) => return Ok(()),
        Err(error) => return Err(error),
    }
    if item.written == item.bytes.len() {
        let serial = item.serial;
        queue.pop_front();
        events.push(event(id, kind, json!({"serial":serial})));
    }
    Ok(())
}
/// Write the queued messages until the channel takes no more, as many as a burst.
fn drain_burst(
    id: u64,
    queue: &mut VecDeque<Pending>,
    channel: &mut UnixStream,
    events: &mut Vec<Value>,
) -> std::io::Result<()> {
    for _ in 0..BURST {
        let waiting = queue.len();
        drain_queue(id, queue, channel, "sent", events)?;
        if queue.len() == waiting {
            break;
        }
    }
    Ok(())
}
/// Read a pipe until it is empty, so that no later bytes of another pipe overtake the rest of it.
fn drain_output(id: u64, output: &mut Output, events: &mut Vec<Value>) -> bool {
    for _ in 0..OUTPUT_READS {
        let before = events.len();
        if !read_output(id, output, events) {
            return false;
        }
        let full = OUTPUTS.with_borrow(|outputs| {
            let last = outputs.back();
            last.is_some_and(|bytes| bytes.len() == OUTPUT_CHUNK)
        });
        if events.len() == before || !full {
            break;
        }
    }
    true
}
fn read_output(id: u64, output: &mut Output, events: &mut Vec<Value>) -> bool {
    if output.paused {
        return true;
    }
    let read = OUTPUT_BUFFER.with_borrow_mut(|bytes| {
        bytes.resize(OUTPUT_CHUNK, 0);
        let count = output.pipe.read(bytes)?;
        Ok(bytes[..count].to_vec())
    });
    match read {
        Ok(bytes) if bytes.is_empty() => {
            events.push(event(id, "end", json!({"fd":output.fd})));
            false
        }
        Ok(bytes) => {
            events.push(event(id, "data", json!({"fd":output.fd})));
            OUTPUTS.with_borrow_mut(|outputs| outputs.push_back(bytes));
            true
        }
        Err(error) if retry(&error) => true,
        Err(error) => {
            events.push(event(
                id,
                "streamError",
                json!({"fd":output.fd,"error":error_value(&io_failure(error))}),
            ));
            false
        }
    }
}
fn reserve_ipc_fd(fd: i32) -> std::io::Result<OwnedFd> {
    // stdio may be closed in the host; reserve outside 0..=3 before Command remaps it.
    child_stdio::reserve(fd, 4)
}
fn waitid_nowait(pid: u32, info: &mut libc::siginfo_t) -> std::io::Result<()> {
    loop {
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                pid as libc::id_t,
                info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if result == 0 {
            return Ok(());
        }
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}
fn exited_unreaped(pid: u32) -> std::io::Result<Option<ExitStatus>> {
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    waitid_nowait(pid, &mut info)?;
    if unsafe { info.si_pid() } == 0 {
        return Ok(None);
    }
    let status = unsafe { info.si_status() };
    let raw = if info.si_code == libc::CLD_EXITED {
        status << 8
    } else {
        status
    };
    Ok(Some(ExitStatus::from_raw(raw)))
}

/// `serialization: 'advanced'`: each message is its length, then V8's bytes (`ipc_codec`). The
/// other mode has one JSON text a line.
fn advanced(args: &Value) -> bool {
    args["serialization"] == "advanced"
}
/// The size of the message `bytes` start with, as far as they tell it, and the bytes around it.
fn frame(advanced: bool, bytes: &[u8]) -> Option<(usize, usize)> {
    if advanced {
        let head = bytes.first_chunk::<4>()?;
        return Some((u32::from_be_bytes(*head) as usize, 4));
    }
    let end = bytes.iter().position(|byte| *byte == b'\n')?;
    Some((end, 1))
}
fn encoded(args: &Value) -> Result<Vec<u8>> {
    let invalid = |message: String| failure("ERR_INVALID_ARG_VALUE", message);
    let Some(text) = args["encoded"].as_str() else {
        let mut bytes =
            serde_json::to_vec(&args["message"]).map_err(|error| invalid(error.to_string()))?;
        bytes.push(b'\n');
        return Ok(bytes);
    };
    let message = base64::engine::general_purpose::STANDARD
        .decode(text)
        .map_err(|error| invalid(error.to_string()))?;
    let length = u32::try_from(message.len()).map_err(|error| invalid(error.to_string()))?;
    Ok([&length.to_be_bytes()[..], &message].concat())
}

/// The two ends of the IPC channel. The child's gets the number of its place in `stdio`, as libuv
/// gives it: a program between the parent and Node may keep only the descriptors it knows of.
fn prepare_ipc(args: &Value) -> Result<Option<(UnixStream, Channel)>> {
    if child_stdio::channel(args).is_none() {
        return Ok(None);
    }
    let mode = if advanced(args) { "advanced" } else { "json" };
    let (parent_original, child_original) = UnixStream::pair().map_err(io_failure)?;
    let parent = UnixStream::from(reserve_ipc_fd(parent_original.as_raw_fd()).map_err(io_failure)?);
    let end = child_stdio::reserve(child_original.as_raw_fd(), child_stdio::count(args))
        .map_err(io_failure)?;
    parent.set_nonblocking(true).map_err(io_failure)?;
    Ok(Some((parent, Channel { end, mode })))
}
fn collect_outputs(child: &mut Spawned) -> Result<Vec<Output>> {
    let mut outputs = Vec::new();
    if let Some(pipe) = child.stdout.take() {
        nonblocking(pipe.as_raw_fd())?;
        outputs.push(Output {
            fd: 1,
            pipe: Box::new(pipe),
            paused: false,
            watched: None,
        });
    }
    if let Some(pipe) = child.stderr.take() {
        nonblocking(pipe.as_raw_fd())?;
        outputs.push(Output {
            fd: 2,
            pipe: Box::new(pipe),
            paused: false,
            watched: None,
        });
    }
    Ok(outputs)
}
/// The parent's end of a pipe beyond stderr, as far as it writes; `outputs` reads it.
struct ExtraInput {
    fd: i32,
    pipe: UnixStream,
    writes: VecDeque<Pending>,
    end: Option<u64>,
}
impl ExtraInput {
    /// False once the pipe takes no more bytes.
    fn write(&mut self, id: u64, events: &mut Vec<Value>) -> bool {
        if let Err(error) = drain_queue(id, &mut self.writes, &mut self.pipe, "written", events) {
            self.abort(id, &io_failure(error), events);
            return false;
        }
        if !self.writes.is_empty() {
            return true;
        }
        let Some(serial) = self.end.take() else {
            return true;
        };
        // (the child may have closed its end)
        let _ = self.pipe.shutdown(std::net::Shutdown::Write);
        events.push(event(id, "inputEnd", json!({"serial":serial})));
        false
    }
    fn abort(&mut self, id: u64, error: &Failure, events: &mut Vec<Value>) {
        let writes = self.writes.drain(..).map(|item| item.serial);
        for serial in writes.chain(self.end.take()) {
            events.push(event(
                id,
                "writeError",
                json!({"serial":serial,"error":error_value(error)}),
            ));
        }
    }
}
struct Process {
    id: u64,
    child: Spawned,
    /// Readable once the child has ended. None where the system has no such descriptor: the loop
    /// then sees the end at its next look.
    ended: Option<OwnedFd>,
    input: Option<ChildStdin>,
    outputs: Vec<Output>,
    ready: ReadyOrder,
    extras: Vec<ExtraInput>,
    channel: Option<UnixStream>,
    writes: VecDeque<Pending>,
    messages: VecDeque<Pending>,
    ipc_bytes: Vec<u8>,
    ipc_eof: bool,
    advanced: bool,
    disconnecting: bool,
    input_end: Option<u64>,
    status: Option<ExitStatus>,
    reaped: bool,
    owned: bool,
    started: Instant,
    timeout: u64,
    kill_signal: i32,
    terminating: Option<Instant>,
    forced: bool,
    maximum: usize,
    refed: bool,
    detached: bool,
}
impl Process {
    fn new(id: u64, child: Spawned, channel: Option<UnixStream>, args: &Value) -> Result<Self> {
        let mut process = Self {
            id,
            ended: exit_descriptor(child.id()),
            child,
            input: None,
            outputs: Vec::new(),
            ready: ReadyOrder::default(),
            extras: Vec::new(),
            channel,
            writes: VecDeque::new(),
            messages: VecDeque::new(),
            ipc_bytes: Vec::new(),
            ipc_eof: false,
            advanced: advanced(args),
            disconnecting: false,
            input_end: None,
            status: None,
            reaped: false,
            owned: true,
            started: Instant::now(),
            timeout: args["timeout"].as_u64().unwrap_or(0),
            kill_signal: args["killSignal"].as_i64().unwrap_or(15) as i32,
            terminating: None,
            forced: false,
            maximum: args["maxBuffer"]
                .as_u64()
                .unwrap_or(MAX_BYTES as u64)
                .min(MAX_BYTES as u64) as usize,
            refed: true,
            detached: args["detached"].as_bool().unwrap_or(false),
        };
        process.outputs = collect_outputs(&mut process.child)?;
        process.input = process.child.stdin.take();
        if let Some(input) = &process.input {
            nonblocking(input.as_raw_fd())?;
        }
        Ok(process)
    }
    /// Read and write the pipes beyond stderr.
    fn attach(&mut self, extras: Vec<Extra>) -> Result<()> {
        for Extra { fd, pipe } in extras {
            self.outputs.push(Output {
                fd,
                pipe: Box::new(pipe.try_clone().map_err(io_failure)?),
                paused: false,
                watched: None,
            });
            self.extras.push(ExtraInput {
                fd,
                pipe,
                writes: VecDeque::new(),
                end: None,
            });
        }
        Ok(())
    }
    /// As in libuv, a pipe is registered at the first poll, not at the spawn: what the child wrote
    /// until then comes in the order of the descriptors.
    fn watch_outputs(&mut self) {
        for output in self
            .outputs
            .iter_mut()
            .filter(|output| output.watched.is_none())
        {
            let pipe = output.pipe.as_raw_fd();
            output.watched = Some(self.ready.watch_readable(output.fd as u64, pipe));
        }
    }
    /// Read the pipes in the order in which the child wrote to them. One that it writes to only
    /// now waits for the next poll: another pipe, already passed over here, may hold older bytes.
    fn read_outputs(&mut self, ended: bool, events: &mut Vec<Value>) {
        self.watch_outputs();
        let id = self.id;
        let ready = self.ready.readable();
        let read = if ended || ready.len() > 1 {
            drain_output
        } else {
            read_output
        };
        let place = |output: &Output| ready.iter().position(|fd| *fd == output.fd as u64);
        self.outputs
            .sort_by_key(|output| place(output).unwrap_or(usize::MAX));
        self.outputs.retain_mut(|output| {
            let waits = output.watched == Some(true) && place(output).is_none();
            waits || read(id, output, events)
        });
    }
    fn poll(&mut self, events: &mut Vec<Value>) -> bool {
        self.check_timeout(events);
        self.write_input(events);
        let id = self.id;
        self.extras.retain_mut(|extra| extra.write(id, events));
        // Looked at before the reads: the pipes then hold all that the child wrote, and `exit`
        // comes after it. An end that comes only now is for the next poll.
        let ended = self.has_ended();
        self.read_outputs(ended, events);
        self.write_ipc(events);
        self.read_ipc(events);
        if ended {
            self.check_exit(events);
        }
        if self.outputs.is_empty() && self.channel.is_none() {
            if let Some(status) = self.status.as_ref() {
                events.push(event(self.id, "close", status_value(status)));
                return true;
            }
        }
        false
    }
    fn owns_child(&mut self) -> bool {
        if self.reaped || !self.owned {
            return false;
        }
        match exited_unreaped(self.child.id()) {
            Ok(_) => true,
            Err(error) => {
                self.owned = false;
                if error.raw_os_error() == Some(libc::ECHILD) {
                    self.reaped = true;
                }
                false
            }
        }
    }
    fn signal_with(
        &mut self,
        signal: i32,
        group: bool,
        mut send: impl FnMut(i32, i32) -> bool,
    ) -> bool {
        if (!group && self.status.is_some()) || !self.owns_child() {
            return false;
        }
        let pid = self.child.id() as i32;
        send(if group { -pid } else { pid }, signal)
    }
    fn kill(&mut self, signal: i32) -> bool {
        self.signal_with(signal, false, |pid, signal| unsafe {
            libc::kill(pid, signal) == 0
        })
    }
    fn kill_group(&mut self, signal: i32) -> bool {
        self.signal_with(signal, true, |pid, signal| unsafe {
            libc::kill(pid, signal) == 0
        })
    }
    fn check_timeout(&mut self, events: &mut Vec<Value>) {
        self.force_timeout();
        if self.status.is_some() {
            return;
        }
        if self.terminating.is_none()
            && self.timeout > 0
            && self.started.elapsed() >= Duration::from_millis(self.timeout)
        {
            self.kill_group(self.kill_signal);
            self.terminating = Some(Instant::now());
            events.push(event(self.id, "timeout", json!({})));
        }
    }
    fn force_timeout(&mut self) {
        if !self.forced
            && self
                .terminating
                .is_some_and(|at| at.elapsed() >= Duration::from_millis(100))
        {
            self.kill_group(9);
            self.forced = true;
        }
    }
    fn write_input(&mut self, events: &mut Vec<Value>) {
        let Some(input) = self.input.as_mut() else {
            return;
        };
        if let Err(error) = drain_queue(self.id, &mut self.writes, input, "written", events) {
            self.abort_input(io_failure(error), events);
            return;
        }
        if self.writes.is_empty() {
            if let Some(serial) = self.input_end.take() {
                self.input.take();
                events.push(event(self.id, "inputEnd", json!({"serial":serial})));
            }
        }
    }
    fn abort_input(&mut self, error: Failure, events: &mut Vec<Value>) {
        self.input.take();
        for item in self.writes.drain(..) {
            events.push(event(
                self.id,
                "writeError",
                json!({"serial":item.serial,"error":error_value(&error)}),
            ));
        }
        if let Some(serial) = self.input_end.take() {
            events.push(event(
                self.id,
                "writeError",
                json!({"serial":serial,"error":error_value(&error)}),
            ));
        }
    }
    fn write_ipc(&mut self, events: &mut Vec<Value>) {
        let Some(channel) = self.channel.as_mut() else {
            return;
        };
        if let Err(error) = drain_burst(self.id, &mut self.messages, channel, events) {
            self.channel_error(io_failure(error), events);
            return;
        }
        if self.disconnecting && self.messages.is_empty() {
            self.disconnect(events);
        }
    }
    /// A complete message waits for the next poll.
    fn has_message(&self) -> bool {
        frame(self.advanced, &self.ipc_bytes)
            .is_some_and(|(size, around)| self.ipc_bytes.len() >= size + around)
    }
    /// Messages that wait stop the reading: the socket fills, and the child waits in its turn.
    fn read_ipc(&mut self, events: &mut Vec<Value>) {
        let waiting = self.has_message();
        let Some(channel) = self.channel.as_mut() else {
            return;
        };
        let mut bytes = [0; CHUNK];
        let result = if waiting {
            Err(std::io::ErrorKind::WouldBlock.into())
        } else {
            channel.read(&mut bytes)
        };
        self.receive_ipc(result, &bytes, events);
    }
    fn receive_ipc(
        &mut self,
        result: std::io::Result<usize>,
        bytes: &[u8],
        events: &mut Vec<Value>,
    ) {
        match result {
            Ok(0) => self.ipc_eof = true,
            Ok(count) => self.ipc_bytes.extend_from_slice(&bytes[..count]),
            Err(error) if retry(&error) => {}
            Err(error) => {
                self.channel_error(io_failure(error), events);
                return;
            }
        }
        self.parse_messages(events);
        // `maximum` bounds one message, not what a burst leaves for the next poll
        if self.ipc_bytes.len() > self.maximum && !self.has_message() {
            self.channel_error(failure("ENOBUFS", "IPC message limit exceeded"), events);
        }
        self.finish_ipc(events);
    }
    fn finish_ipc(&mut self, events: &mut Vec<Value>) {
        if !self.ipc_eof {
            return;
        }
        if self.ipc_bytes.is_empty() {
            self.disconnect(events);
            return;
        }
        if !self.has_message() {
            self.channel_error(
                failure("ERR_IPC_PROTOCOL", "Truncated IPC JSON message"),
                events,
            );
        }
    }
    fn parse_messages(&mut self, events: &mut Vec<Value>) {
        for _ in 0..BURST {
            let Some((size, around)) = frame(self.advanced, &self.ipc_bytes) else {
                return;
            };
            if size > self.maximum {
                self.channel_error(failure("ENOBUFS", "IPC message limit exceeded"), events);
                return;
            }
            if self.ipc_bytes.len() < size + around {
                return;
            }
            let message: Vec<_> = self.ipc_bytes.drain(..size + around).collect();
            if self.advanced {
                let encoded = base64::engine::general_purpose::STANDARD.encode(&message[around..]);
                events.push(event(self.id, "message", json!({"encoded":encoded})));
                continue;
            }
            match serde_json::from_slice::<Value>(&message) {
                Ok(message) => self.dispatch_message(message, events),
                Err(error) => {
                    self.channel_error(failure("ERR_IPC_PROTOCOL", error.to_string()), events);
                    return;
                }
            }
        }
    }
    fn dispatch_message(&mut self, message: Value, events: &mut Vec<Value>) {
        if message["cmd"].as_str() == Some("NODE_HANDLE") {
            self.channel_error(
                failure(
                    "ERR_IPC_HANDLE_UNSUPPORTED",
                    "IPC handle transfer is not supported",
                ),
                events,
            );
            return;
        }
        events.push(event(
            self.id,
            ipc_message_kind(&message),
            json!({"message":message}),
        ));
    }
    fn disconnect(&mut self, events: &mut Vec<Value>) {
        if self.channel.take().is_some() {
            let error = failure("ERR_IPC_CHANNEL_CLOSED", "Channel closed");
            for item in self.messages.drain(..) {
                events.push(event(
                    self.id,
                    "sendError",
                    json!({"serial":item.serial,"error":error_value(&error)}),
                ));
            }
            events.push(event(self.id, "disconnect", json!({})));
        }
    }
    fn channel_error(&mut self, error: Failure, events: &mut Vec<Value>) {
        let notify = self.messages.is_empty();
        for item in self.messages.drain(..) {
            events.push(event(
                self.id,
                "sendError",
                json!({"serial":item.serial,"error":error_value(&error)}),
            ));
        }
        if notify {
            events.push(event(
                self.id,
                "error",
                json!({"error":error_value(&error)}),
            ));
        }
        self.ipc_bytes.clear();
        self.disconnect(events);
    }
    fn has_ended(&self) -> bool {
        self.status.is_some() || !matches!(exited_unreaped(self.child.id()), Ok(None))
    }
    fn check_exit(&mut self, events: &mut Vec<Value>) {
        if self.status.is_some() {
            return;
        }
        match exited_unreaped(self.child.id()) {
            Ok(Some(status)) => {
                self.abort_input(failure("EPIPE", "Child process exited"), events);
                events.push(event(self.id, "exit", status_value(&status)));
                self.status = Some(status);
            }
            Ok(None) => {}
            Err(error) => events.push(event(
                self.id,
                "error",
                json!({"error":error_value(&io_failure(error))}),
            )),
        }
    }
    fn control(&mut self, name: &str, args: &Value) -> Result<Value> {
        if let Some(fd) = args["fd"].as_i64().filter(|fd| *fd >= 3) {
            if matches!(name, "write" | "end" | "closeInput") {
                return self.extra_control(name, fd as i32, args);
            }
        }
        match name {
            "ref" => {
                self.refed = args["enabled"].as_bool().unwrap_or(true);
                Ok(Value::Null)
            }
            "write" => self.queue_input(args),
            "end" => {
                self.input_end = Some(args["serial"].as_u64().unwrap_or(0));
                Ok(Value::Null)
            }
            "sendOff" => {
                let mut events = Vec::new();
                self.write_input(&mut events);
                Ok(events.into())
            }
            "closeInput" => {
                self.input.take();
                self.writes.clear();
                self.input_end = None;
                Ok(Value::Null)
            }
            "pause" | "resume" | "closeOutput" => self.output_control(name, args),
            "lend" => self.lend(args),
            _ => self.channel_control(name, args),
        }
    }
    /// A pipe of this child, for another child to use as one of its own; null when it is closed.
    fn lend(&self, args: &Value) -> Result<Value> {
        let fd = args["fd"].as_i64().unwrap_or(0);
        let output = self
            .outputs
            .iter()
            .find(|output| i64::from(output.fd) == fd);
        let pipe = match output {
            Some(output) => Some(output.pipe.as_raw_fd()),
            None => (self.input.as_ref().filter(|_| fd == 0)).map(AsRawFd::as_raw_fd),
        };
        let lent = pipe.map(|pipe| child_stdio::lend(&pipe, args["blocking"] == true));
        lent.unwrap_or(Ok(Value::Null)).map_err(io_failure)
    }
    fn extra_control(&mut self, name: &str, fd: i32, args: &Value) -> Result<Value> {
        let maximum = self.maximum;
        let at = self.extras.iter().position(|extra| extra.fd == fd);
        let Some(at) = at else {
            return Err(failure("EPIPE", "Child pipe is closed"));
        };
        match name {
            "write" => return enqueue(&mut self.extras[at].writes, pending(args)?, maximum),
            "end" => self.extras[at].end = Some(args["serial"].as_u64().unwrap_or(0)),
            _ => drop(self.extras.remove(at)),
        }
        Ok(Value::Null)
    }
    fn output_control(&mut self, name: &str, args: &Value) -> Result<Value> {
        let fd = args["fd"].as_i64().unwrap_or(1) as i32;
        if name == "closeOutput" {
            self.outputs.retain(|output| output.fd != fd);
            return Ok(Value::Null);
        }
        for output in &mut self.outputs {
            if output.fd == fd {
                output.paused = name == "pause";
            }
        }
        Ok(Value::Null)
    }
    fn queue_input(&mut self, args: &Value) -> Result<Value> {
        if self.input.is_none() {
            return Err(failure("EPIPE", "Child stdin is closed"));
        }
        enqueue(&mut self.writes, pending(args)?, self.maximum)
    }
    fn channel_control(&mut self, name: &str, args: &Value) -> Result<Value> {
        match name {
            "kill" => Ok(json!(
                self.kill(args["signal"].as_i64().unwrap_or(15) as i32)
            )),
            "send" => self.queue_message(args),
            "disconnect" => {
                self.disconnecting = true;
                Ok(Value::Null)
            }
            _ => Err(failure(
                "ERR_INVALID_ARG_VALUE",
                "Unknown child process operation",
            )),
        }
    }
    fn queue_message(&mut self, args: &Value) -> Result<Value> {
        if self.channel.is_none() || self.disconnecting {
            return Err(failure("ERR_IPC_CHANNEL_CLOSED", "Channel closed"));
        }
        let bytes = encoded(args)?;
        // send() cannot wait, so what the child has not read stays here, as in Node
        if bytes.len() > self.maximum {
            return Err(failure("ENOBUFS", "IPC message limit exceeded"));
        }
        self.messages.push_back(Pending {
            serial: args["serial"].as_u64().unwrap_or(0),
            bytes,
            written: 0,
        });
        Ok(json!(true))
    }
    fn cleanup_with(&mut self, mut signal_group: impl FnMut(u32)) {
        // WNOWAIT retains this PID until cleanup; any ownership-query error fails closed.
        if !self.owns_child() {
            return;
        }
        signal_group(self.child.id());
        self.reaped = self.child.wait().is_ok();
        self.owned = false;
    }
    fn descriptors(&self) -> Vec<libc::pollfd> {
        let mut result: Vec<_> = self
            .outputs
            .iter()
            .filter(|output| !output.paused)
            .map(|output| descriptor(output.pipe.as_raw_fd(), false))
            .collect();
        if !self.writes.is_empty() {
            if let Some(input) = &self.input {
                // (nobody reads what a child writes to its stdin: it would end each wait at once)
                let mut writable = descriptor(input.as_raw_fd(), true);
                writable.events = libc::POLLOUT;
                result.push(writable);
            }
        }
        let writing = self.extras.iter().filter(|extra| !extra.writes.is_empty());
        result.extend(writing.map(|extra| descriptor(extra.pipe.as_raw_fd(), true)));
        if let Some(channel) = &self.channel {
            // a message that waits is ready now: a writable socket ends the wait at once
            let ready = !self.messages.is_empty() || self.has_message();
            result.push(descriptor(channel.as_raw_fd(), ready));
        }
        let running = self.ended.iter().filter(|_| self.status.is_none());
        result.extend(running.map(|ended| descriptor(ended.as_raw_fd(), false)));
        result
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        // `{ detached: true }` + `unref()` relinquishes ownership: the child keeps
        // running past the context drop (Node's documented behaviour, mongo_killer).
        if self.detached && !self.refed {
            self.owned = false;
            return;
        }
        // A child that ended by itself may have left a process running, which Node lets live.
        let ended = self.status.is_some();
        self.cleanup_with(|pid| {
            if !ended {
                unsafe { libc::kill(-(pid as i32), libc::SIGKILL) };
            }
        });
    }
}

/// A pidfd: the event loop waits for the end of a child as for its pipes.
#[cfg(target_os = "linux")]
fn exit_descriptor(pid: u32) -> Option<OwnedFd> {
    // SAFETY: the call takes two numbers, and a descriptor it returns is new and owned here.
    unsafe {
        let fd = libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0);
        (fd >= 0).then(|| OwnedFd::from_raw_fd(fd as i32))
    }
}
#[cfg(not(target_os = "linux"))]
fn exit_descriptor(_pid: u32) -> Option<OwnedFd> {
    None
}

fn descriptor(fd: i32, writing: bool) -> libc::pollfd {
    libc::pollfd {
        fd,
        events: libc::POLLIN | if writing { libc::POLLOUT } else { 0 },
        revents: 0,
    }
}
fn ipc_message_kind(message: &Value) -> &'static str {
    if message["cmd"]
        .as_str()
        .is_some_and(|command| command.starts_with("NODE_"))
    {
        "internalMessage"
    } else {
        "message"
    }
}
/// The errors of a start that Node reports by an event. `spawn` throws any other.
fn is_event(error: &std::io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(libc::EACCES | libc::EAGAIN | libc::EMFILE | libc::ENFILE | libc::ENOENT)
    )
}
fn status_value(status: &ExitStatus) -> Value {
    json!({"code":status.code(),"signal":crate::process_compat::signal_name(status)})
}
#[derive(Default)]
struct Table {
    children: HashMap<u64, Process>,
    pending: Vec<Value>,
}
impl Table {
    fn spawn(&mut self, args: &Value) -> Result<Value> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let (channel, child_end) = prepare_ipc(args)?.unzip();
        crate::live_report::before_child(args);
        match child_spawn::start(args, child_end) {
            Ok((child, extras)) => self.register(id, child, channel, (args, extras)),
            Err(error) if !is_event(&error) => Err(io_failure(error)),
            Err(error) => {
                let code = -error.raw_os_error().unwrap_or(1);
                self.pending.push(event(
                    id,
                    "error",
                    json!({"error":error_value(&io_failure(error))}),
                ));
                self.pending
                    .push(event(id, "close", json!({"code":code,"signal":null})));
                Ok(json!({"id":id,"pid":null}))
            }
        }
    }
    fn register(
        &mut self,
        id: u64,
        child: Spawned,
        channel: Option<UnixStream>,
        (args, extras): (&Value, Vec<Extra>),
    ) -> Result<Value> {
        let pid = child.id();
        let mut process = Process::new(id, child, channel, args)?;
        process.attach(extras)?;
        self.children.insert(id, process);
        self.pending.push(event(id, "spawn", json!({})));
        Ok(json!({"id":id,"pid":pid}))
    }
    fn poll(&mut self) -> Value {
        let mut events = std::mem::take(&mut self.pending);
        OUTPUTS.with_borrow_mut(VecDeque::clear);
        self.children
            .retain(|_, process| !process.poll(&mut events));
        json!(events)
    }
    fn operation(&mut self, name: &str, args: &Value) -> Result<Value> {
        match name {
            "spawn" => self.spawn(args),
            "poll" => Ok(self.poll()),
            "reset" => {
                self.children.clear();
                self.pending.clear();
                Ok(Value::Null)
            }
            _ => self
                .children
                .get_mut(&args["id"].as_u64().unwrap_or(0))
                .ok_or_else(|| {
                    failure("ERR_CHILD_PROCESS_CLOSED", "Child process handle is closed")
                })?
                .control(name, args),
        }
    }
}
thread_local! {
    static TABLE: RefCell<Table> = RefCell::new(Table::default());
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    /// The bytes of the `data` events of the last poll, in their order.
    static OUTPUTS: RefCell<VecDeque<Vec<u8>>> = const { RefCell::new(VecDeque::new()) };
    static OUTPUT_BUFFER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}
pub fn operation(name: &str, args: &Value) -> Value {
    let result = TABLE.with(|table| {
        let mut table = table.borrow_mut();
        let result = table.operation(name, args);
        ACTIVE.set(!table.children.is_empty() || !table.pending.is_empty());
        let idle = matches!(&result, Ok(Value::Array(events)) if events.is_empty());
        crate::io_wait::after(name, idle);
        result
    });
    match result {
        Ok(value) => json!({"value":value}),
        Err(error) => json!({"error":error_value(&error)}),
    }
}
pub fn reset() {
    TABLE.with(|table| {
        let mut table = table.borrow_mut();
        table.children.clear();
        table.pending.clear();
    });
    OUTPUTS.with_borrow_mut(VecDeque::clear);
    ACTIVE.set(false);
}
pub fn next_output() -> Option<Vec<u8>> {
    OUTPUTS.with_borrow_mut(VecDeque::pop_front)
}
pub fn has_pending_io() -> bool {
    ACTIVE.get()
}
pub fn descriptors() -> Vec<libc::pollfd> {
    if !has_pending_io() {
        return Vec::new();
    }
    TABLE.with(|table| {
        table
            .borrow()
            .children
            .values()
            .flat_map(Process::descriptors)
            .collect()
    })
}
#[cfg(test)]
#[path = "async_process_unix_tests.rs"]
mod tests;
