//! The thread behind a `worker_threads.Worker` that shares memory with its creator: a second isolate
//! with the same runtime, on a thread of this process. The other workers run in a Node process of
//! their own (src/node_worker.js chooses).
//!
//! Two threads talk through a `Link`: a queue for each direction, whose arrival ends the wait of the
//! receiving event loop. A worker thread always says that it ended, whatever ended it.
//!
//! A MessagePort that goes to another thread gets a `Wire` to its peer (src/node_worker_thread.js
//! connects the two). The thread that holds a port owns a `WireEnd`, and one that is dropped, with
//! its thread or with a message that nobody takes, closes the port for the other side.
use super::*;
use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use v8::{ValueDeserializerHelper, ValueSerializerHelper};

/// How often a worker that was told to stop is interrupted: one interrupt ends only the JS that runs.
const STOP_AGAIN: Duration = Duration::from_millis(10);
/// How long the end of a test file waits for a worker that was told to stop. A native call that takes
/// longer is left behind; its thread touches nothing of the next file.
const STOP_LIMIT: Duration = Duration::from_secs(5);
/// What the runtime itself needs, beside the memory that `resourceLimits` gives the program.
const RUNTIME_HEAP_MB: usize = 64;

/// The memory behind a SharedArrayBuffer. Not `Send` by itself, as V8's type also covers memory of one
/// isolate.
struct Memory(v8::SharedRef<v8::BackingStore>);
// SAFETY: a std::shared_ptr counts atomically, and shared memory is made for several isolates.
unsafe impl Send for Memory {}

enum Content {
    /// A value in V8's format, and the memory and ports it refers to by number.
    Value(Vec<u8>, Vec<Memory>, Vec<WireEnd>),
    Code(i32),
}
struct Packet {
    kind: String,
    content: Content,
}

#[derive(Default)]
struct Side {
    queue: Mutex<VecDeque<Packet>>,
    receiver: Mutex<Option<crate::io_wait::Waker>>,
}
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
impl Side {
    fn received_here(&self) {
        *locked(&self.receiver) = Some(crate::io_wait::waker());
    }
    fn wake(&self) {
        if let Some(receiver) = &*locked(&self.receiver) {
            receiver.wake();
        }
    }
    fn push(&self, kind: &str, content: Content) {
        let kind = kind.to_string();
        locked(&self.queue).push_back(Packet { kind, content });
        self.wake();
    }
    fn is_empty(&self) -> bool {
        locked(&self.queue).is_empty()
    }
    fn take(&self) -> Option<Packet> {
        locked(&self.queue).pop_front()
    }
}

#[derive(Default)]
struct Wire {
    sides: [Side; 2],
    closed: AtomicBool,
}
struct WireEnd {
    wire: Arc<Wire>,
    side: usize,
    /// Its port here knows that the wire is over.
    told: Cell<bool>,
}
impl WireEnd {
    fn pair() -> [WireEnd; 2] {
        let wire = Arc::new(Wire::default());
        [0, 1].map(|side| WireEnd {
            wire: wire.clone(),
            side,
            told: Cell::new(false),
        })
    }
    fn inbox(&self) -> &Side {
        &self.wire.sides[self.side]
    }
    fn peer(&self) -> &Side {
        &self.wire.sides[1 - self.side]
    }
    fn is_closed(&self) -> bool {
        self.wire.closed.load(Ordering::SeqCst)
    }
    /// The peer has closed, and all that it sent is taken. In this order: it sends nothing after.
    fn is_over(&self) -> bool {
        self.is_closed() && self.inbox().is_empty()
    }
    /// Closed, and its port here has yet to hear that. Told once: a port can go on for long after, with
    /// messages that nobody reads.
    fn has_news(&self) -> bool {
        self.is_closed() && !self.told.get()
    }
    fn tell_over(&self) -> bool {
        self.told.set(self.is_over());
        self.told.get()
    }
    fn is_other_end_in(&self, content: &Content) -> bool {
        let Content::Value(_, _, ends) = content else {
            return false;
        };
        ends.iter().any(|end| Arc::ptr_eq(&end.wire, &self.wire))
    }
    fn post(&self, content: Content) {
        // a port that is sent to itself is lost, as in Node: nobody could take it out again
        if !self.is_closed() && !self.is_other_end_in(&content) {
            self.peer().push("", content);
        }
    }
}
impl Drop for WireEnd {
    fn drop(&mut self) {
        self.wire.closed.store(true, Ordering::SeqCst);
        // the messages may hold ends of other wires, so they go when the queue is unlocked
        let unread = std::mem::take(&mut *locked(&self.inbox().queue));
        drop(unread);
        self.peer().wake();
    }
}

/// What reaches into a running isolate from another thread.
struct Reach {
    isolate: v8::IsolateHandle,
    cancellation: crate::native_cancellation::NativeCancellation,
}

#[derive(Default)]
struct Link {
    to_worker: Side,
    to_creator: Side,
    /// The worker's isolate, while it can run JS.
    reach: Mutex<Option<Reach>>,
    stopped: AtomicBool,
    /// The thread that interrupts a stopped worker until it has ended.
    stopper: Mutex<Option<std::thread::JoinHandle<()>>>,
    ended: Mutex<bool>,
    end: Condvar,
}
impl Link {
    /// Ends the worker's JS, an endless loop, an `Atomics.wait` and a `spawnSync` too. Listeners and
    /// jobs that are still to run must not begin a new one, so this goes on until the worker has ended.
    fn stop(self: &Arc<Self>) {
        if self.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        self.interrupt();
        self.to_worker.wake();
        let link = self.clone();
        let again = move || {
            while !link.ends_within(STOP_AGAIN) {
                link.interrupt();
            }
        };
        // without it the first interrupt has to do
        *locked(&self.stopper) = std::thread::Builder::new()
            .name("node-worker end".into())
            .spawn(again)
            .ok();
    }
    fn interrupt(&self) {
        if let Some(reach) = &*locked(&self.reach) {
            reach.cancellation.request_stop();
            reach.isolate.terminate_execution();
        }
    }
    fn attach(&self, isolate: &mut v8::Isolate) {
        *locked(&self.reach) = Some(Reach {
            cancellation: crate::native_cancellation::for_isolate(isolate),
            isolate: isolate.thread_safe_handle(),
        });
    }
    /// From here on nothing reaches the isolate any more.
    fn detach(&self) {
        locked(&self.reach).take();
    }
    fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }
    fn ends_within(&self, limit: Duration) -> bool {
        let ended = locked(&self.ended);
        let waited = self.end.wait_timeout_while(ended, limit, |ended| !*ended);
        *waited.unwrap_or_else(PoisonError::into_inner).0
    }
}

/// A worker that this thread has started.
struct Started {
    link: Arc<Link>,
    thread: std::thread::JoinHandle<()>,
}
impl Started {
    fn finish(self) {
        if self.link.ends_within(STOP_LIMIT) {
            let _ = self.thread.join();
            let stopper = locked(&self.link.stopper).take();
            let _ = stopper.map(std::thread::JoinHandle::join);
        } else {
            eprintln!("turbo-test: a worker_threads.Worker is still in a native call {STOP_LIMIT:?} after it was told to stop; its thread is left behind");
        }
    }
}

/// Tells the end of a worker when the thread is done with it, also by a panic.
struct End {
    link: Arc<Link>,
    kind: &'static str,
    code: i32,
}
impl Drop for End {
    fn drop(&mut self) {
        self.link.detach();
        self.link
            .to_creator
            .push(self.kind, Content::Code(self.code));
        *locked(&self.link.ended) = true;
        self.link.end.notify_all();
    }
}

thread_local! {
    /// The link to the creator, on a worker's thread.
    static OWN: RefCell<Option<Arc<Link>>> = const { RefCell::new(None) };
    /// The workers that this thread has started.
    static STARTED: RefCell<HashMap<u32, Started>> = RefCell::new(HashMap::new());
    /// The ports of this thread whose peer is, or was, on another one.
    static WIRES: RefCell<HashMap<u32, WireEnd>> = RefCell::new(HashMap::new());
    /// The next key in `STARTED` or `WIRES`.
    static NEXT: Cell<u32> = const { Cell::new(1) };
    /// The code of a `process.exit` in this worker.
    static LEFT: Cell<Option<i32>> = const { Cell::new(None) };
    static INSIDE: Cell<bool> = const { Cell::new(false) };
}

/// Whether this is a worker's thread: its modules load as in plain Node, as under Vitest.
pub(crate) fn inside() -> bool {
    INSIDE.get()
}

/// Whether no more JS may run on this thread: its worker was stopped, or has left by itself.
pub(super) fn is_over() -> bool {
    inside()
        && OWN.with(|own| {
            own.borrow()
                .as_ref()
                .is_some_and(|link| over(link).is_some())
        })
}

/// Whether this thread is a worker's, or has a worker that still runs: JS may wait for the other one.
pub(crate) fn has_threads() -> bool {
    inside() || STARTED.with(|started| !started.borrow().is_empty())
}

/// Whether there is another thread to wait for.
pub(super) fn has_pending_io() -> bool {
    has_threads() || WIRES.with(|wires| !wires.borrow().is_empty())
}

/// Whether something waits that another thread has sent.
pub(super) fn has_messages() -> bool {
    let from_creator = OWN.with(|own| {
        let own = own.borrow();
        own.as_ref().is_some_and(|link| !link.to_worker.is_empty())
    });
    from_creator
        || STARTED.with(|started| {
            let started = started.borrow();
            started.values().any(|it| !it.link.to_creator.is_empty())
        })
        || WIRES.with(|wires| wires.borrow().values().any(|end| !end.inbox().is_empty()))
}
pub(super) fn has_events() -> bool {
    has_messages() || WIRES.with(|wires| wires.borrow().values().any(WireEnd::has_news))
}

/// The end of a file, or of a worker: its own workers end too, and its ports close.
pub(super) fn reset() {
    let workers: Vec<_> = STARTED.with(|started| started.borrow_mut().drain().collect());
    workers.iter().for_each(|(_, worker)| worker.link.stop());
    workers.into_iter().for_each(|(_, worker)| worker.finish());
    let wires = WIRES.with(|wires| std::mem::take(&mut *wires.borrow_mut()));
    drop(wires);
}

fn next_key() -> u32 {
    NEXT.replace(NEXT.get() + 1)
}
fn link_of(key: u32) -> Option<Arc<Link>> {
    if key == 0 {
        return OWN.with(|own| own.borrow().clone());
    }
    STARTED.with(|started| started.borrow().get(&key).map(|it| it.link.clone()))
}
/// Keeps `end` on this thread. Its key.
fn hold(end: WireEnd) -> u32 {
    end.told.set(false);
    let key = next_key();
    end.inbox().received_here();
    WIRES.with(|wires| wires.borrow_mut().insert(key, end));
    key
}
fn with_wire<T>(key: u32, act: impl FnOnce(&WireEnd) -> T) -> Option<T> {
    WIRES.with(|wires| wires.borrow().get(&key).map(act))
}
fn let_go(key: u32) -> Option<WireEnd> {
    WIRES.with(|wires| wires.borrow_mut().remove(&key))
}

// ---- values ----
#[derive(Default)]
struct Outgoing {
    memory: RefCell<Vec<Memory>>,
    ports: Vec<v8::Global<v8::Object>>,
}
/// The serializer owns its delegate, and the memory is wanted after it.
struct Writer(std::rc::Rc<Outgoing>);
impl v8::ValueSerializerImpl for Writer {
    fn throw_data_clone_error<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        message: v8::Local<'s, v8::String>,
    ) {
        let message = message.to_rust_string_lossy(scope);
        crate::message_port::throw_clone(scope, &message);
    }
    fn write_host_object<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        object: v8::Local<'s, v8::Object>,
        serializer: &dyn ValueSerializerHelper,
    ) -> Option<bool> {
        let index = self
            .0
            .ports
            .iter()
            .position(|port| v8::Local::new(scope, port).strict_equals(object.into()));
        let Some(index) = index else {
            crate::message_port::throw_clone(scope, "Object could not be cloned");
            return None;
        };
        serializer.write_uint32(index as u32);
        Some(true)
    }
    fn get_shared_array_buffer_id<'s>(
        &self,
        _scope: &mut v8::PinScope<'s, '_>,
        buffer: v8::Local<'s, v8::SharedArrayBuffer>,
    ) -> Option<u32> {
        let mut memory = self.0.memory.borrow_mut();
        memory.push(Memory(buffer.get_backing_store()));
        Some(memory.len() as u32 - 1)
    }
}
struct Reader {
    memory: Vec<Memory>,
    ports: Vec<v8::Global<v8::Object>>,
}
impl v8::ValueDeserializerImpl for Reader {
    fn read_host_object<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        deserializer: &dyn ValueDeserializerHelper,
    ) -> Option<v8::Local<'s, v8::Object>> {
        let mut index = 0;
        if !deserializer.read_uint32(&mut index) {
            return None;
        }
        let port = self.ports.get(index as usize)?;
        Some(v8::Local::new(scope, port))
    }
    fn get_shared_array_buffer_from_id<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        id: u32,
    ) -> Option<v8::Local<'s, v8::SharedArrayBuffer>> {
        let memory = self.memory.get(id as usize)?;
        Some(v8::SharedArrayBuffer::with_backing_store(scope, &memory.0))
    }
}

fn items<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    list: v8::Local<'s, v8::Value>,
) -> Vec<v8::Local<'s, v8::Value>> {
    let Ok(list) = v8::Local::<v8::Array>::try_from(list) else {
        return Vec::new();
    };
    (0..list.length())
        .filter_map(|index| list.get_index(scope, index))
        .collect()
}

/// The value at `at` in the arguments, after it the ports in it, and the keys of their wires. The
/// wires leave this thread, also when the value cannot be written.
fn write<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    args: &v8::FunctionCallbackArguments<'s>,
    at: i32,
) -> Option<Content> {
    let ports = items(scope, args.get(at + 1))
        .into_iter()
        .filter_map(|port| v8::Local::<v8::Object>::try_from(port).ok())
        .map(|port| v8::Global::new(scope, port))
        .collect();
    let ends = items(scope, args.get(at + 2))
        .into_iter()
        .filter_map(|key| let_go(key.uint32_value(scope)?))
        .collect();
    let context = scope.get_current_context();
    let outgoing = std::rc::Rc::new(Outgoing {
        ports,
        ..Default::default()
    });
    let serializer = v8::ValueSerializer::new(scope, Box::new(Writer(outgoing.clone())));
    serializer.write_header();
    if serializer.write_value(context, args.get(at)) != Some(true) {
        return None;
    }
    let bytes = serializer.release();
    Some(Content::Value(bytes, outgoing.memory.take(), ends))
}

/// A port of this thread for `end`, made by the runtime.
fn adopt<'s>(scope: &mut v8::PinScope<'s, '_>, end: WireEnd) -> Option<v8::Local<'s, v8::Object>> {
    let key = v8::Integer::new_from_unsigned(scope, hold(end));
    let global = scope.get_current_context().global(scope);
    let name = v8::String::new(scope, "__ttWireAdopt")?;
    let make = v8::Local::<v8::Function>::try_from(global.get(scope, name.into())?).ok()?;
    make.call(scope, global.into(), &[key.into()])?
        .try_into()
        .ok()
}

/// `[value, ports]`
fn read<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    content: Content,
) -> Option<[v8::Local<'s, v8::Value>; 2]> {
    let (bytes, memory, ends) = match content {
        Content::Code(code) => {
            let none = v8::undefined(scope);
            return Some([v8::Integer::new(scope, code).into(), none.into()]);
        }
        Content::Value(bytes, memory, ends) => (bytes, memory, ends),
    };
    let mut ports: Vec<v8::Local<v8::Value>> = Vec::new();
    for end in ends {
        ports.push(adopt(scope, end)?.into());
    }
    let list = v8::Array::new_with_elements(scope, &ports);
    let ports = ports
        .into_iter()
        .map(|port| v8::Global::new(scope, port.cast::<v8::Object>()))
        .collect();
    let context = scope.get_current_context();
    let reader = Reader { memory, ports };
    let deserializer = v8::ValueDeserializer::new(scope, Box::new(reader), &bytes);
    deserializer.read_header(context)?;
    Some([deserializer.read_value(context)?, list.into()])
}

// ---- the worker's thread ----
fn run(link: Arc<Link>, heap_mb: Option<usize>, zone: Option<String>) {
    link.to_worker.received_here();
    OWN.with(|own| *own.borrow_mut() = Some(link.clone()));
    INSIDE.set(true);
    let mut end = End {
        link: link.clone(),
        kind: "lost",
        code: 1,
    };
    let _profile = runtime_profile_of_worker().enter();
    let params = match heap_mb {
        Some(mb) => framework_snapshot()
            .create_params()
            .heap_limits(0, (mb + RUNTIME_HEAP_MB) << 20),
        None => isolate_params(),
    };
    let isolate = &mut v8::Isolate::new(params);
    let _backend_cleanup = FreshBackendCleanup;
    let _native_dom = turbo_dom_browser_env::browser_env::activate_isolate(isolate);
    isolate.set_host_initialize_import_meta_object_callback(import_meta_callback);
    isolate.set_host_import_module_dynamically_callback(dynamic_import_callback);
    crate::heap_guard::install(isolate);
    crate::error_stack::install(isolate);
    crate::heap_guard::arm();
    {
        v8::scope!(let scope, isolate);
        let context = framework_snapshot().new_context(scope, false);
        let scope = &mut v8::ContextScope::new(scope, context);
        let global = context.global(scope);
        crate::time_zone::enter(scope, zone);
        install_natives(scope, global);
        // import() needs a script to come from; the entry is named by its full path
        run_js(
            scope,
            "globalThis.__ttWorkerImport = (entry) => import(entry);",
        );
        // an interrupt would break the start of the runtime itself
        link.attach(scope);
        // the creator starts the thread and then says what it is for
        while link.to_worker.is_empty() && !link.is_stopped() {
            crate::io_wait::wait(Default::default(), crate::io_wait::LIMIT);
        }
        call_global_bool(scope, global, "__ttWorkerStart");
        end.code = drive(scope, global, &link);
        end.kind = if crate::heap_guard::tripped() {
            "memory"
        } else {
            "exit"
        };
        link.detach();
        scope.cancel_terminate_execution();
        reset();
        #[cfg(unix)]
        crate::fs_waits::reset();
        clear_registry();
        turbo_dom_browser_env::browser_env::reset_isolate(scope);
    }
}

fn runtime_profile_of_worker() -> crate::runtime_profile::RuntimeProfile {
    crate::runtime_profile::RuntimeProfile::from_dom(false)
}

/// The code of a worker that has been stopped, or has left by itself.
fn over(link: &Link) -> Option<i32> {
    if link.is_stopped() || crate::heap_guard::tripped() {
        return Some(1);
    }
    LEFT.get()
}

/// Whether the worker has something that can still happen, as libuv's `uv_loop_alive`.
fn is_alive(scope: &mut v8::PinScope, global: v8::Local<v8::Object>) -> bool {
    crate::napi_host::keeps_loop_alive(scope) || call_global_bool(scope, global, "__ttWorkerBusy")
}

/// Runs the event loop until nothing keeps it alive. The exit code.
fn drive(scope: &mut v8::PinScope, global: v8::Local<v8::Object>, link: &Link) -> i32 {
    let never = v8::PromiseResolver::new(scope).unwrap().get_promise(scope);
    let mut asked = false;
    // one turn comes in any case, as in Node, where the start of the worker holds the loop
    let mut first = true;
    loop {
        // the handles of one turn, as in run_turn
        v8::scope!(let scope, scope);
        drain_microtasks(scope, global);
        if let Some(code) = over(link) {
            return code;
        }
        if std::mem::take(&mut first) || is_alive(scope, global) {
            asked = false;
            step_macrotask(scope, global, never);
        } else if asked {
            break;
        } else {
            // a listener of 'beforeExit' may start something new
            asked = true;
            call_global_bool(scope, global, "__ttWorkerBeforeExit");
        }
    }
    let code = call_global_number(scope, global, "__ttWorkerExit") as i32;
    over(link).unwrap_or(code)
}

// ---- natives ----
/// __ttThreadStart(heapMb): starts a worker; the key of its link.
fn native_start(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let heap_mb = args.get(0).uint32_value(scope).filter(|mb| *mb > 0);
    crate::run_history::capture_unseen();
    let link = Arc::new(Link::default());
    link.to_creator.received_here();
    let (theirs, zone) = (link.clone(), crate::time_zone::own());
    let started = std::thread::Builder::new()
        .name("node-worker".into())
        .stack_size(16 << 20)
        .spawn(move || run(theirs, heap_mb.map(|mb| mb as usize), zone));
    let thread = match started {
        Ok(thread) => thread,
        Err(error) => return throw(scope, &format!("a worker's thread cannot start: {error}")),
    };
    let key = next_key();
    STARTED.with(|started| started.borrow_mut().insert(key, Started { link, thread }));
    // the JS that starts the worker may have been called by an addon, and may wait for the worker now
    crate::napi_host::let_addon_lock_go();
    rv.set_uint32(key);
}

/// The key that a native got first; 0 is the creator's.
fn key_of(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments) -> u32 {
    args.get(0).uint32_value(scope).unwrap_or(0)
}

/// __ttThreadPost(key, kind, value, ports, keys)
fn native_post<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    args: v8::FunctionCallbackArguments<'s>,
    _rv: v8::ReturnValue,
) {
    let key = key_of(scope, &args);
    let kind = args.get(1).to_rust_string_lossy(scope);
    let (Some(content), Some(link)) = (write(scope, &args, 2), link_of(key)) else {
        return;
    };
    let side = if key == 0 {
        &link.to_creator
    } else {
        &link.to_worker
    };
    side.push(&kind, content);
}

/// The side of a link that this thread takes from.
fn heard_from(link: &Link, key: u32) -> &Side {
    if key == 0 {
        &link.to_worker
    } else {
        &link.to_creator
    }
}

/// __ttThreadTake(key): the next `[kind, value, ports]`; undefined when there is none.
fn native_take<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    args: v8::FunctionCallbackArguments<'s>,
    mut rv: v8::ReturnValue,
) {
    let key = key_of(scope, &args);
    let Some(link) = link_of(key) else { return };
    let Some(Packet { kind, content }) = heard_from(&link, key).take() else {
        return;
    };
    if matches!(content, Content::Code(_)) {
        // the last thing that a worker says: its thread ends now
        let ended = STARTED.with(|started| started.borrow_mut().remove(&key));
        if let Some(ended) = ended {
            ended.finish();
        }
    }
    let kind = v8::String::new(scope, &kind).unwrap();
    if let Some([value, ports]) = read(scope, content) {
        rv.set(v8::Array::new_with_elements(scope, &[kind.into(), value, ports]).into());
    }
}

/// __ttWirePair(): the keys of the two ends of a new wire.
fn native_wire_pair(
    scope: &mut v8::PinScope,
    _args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let keys: [v8::Local<v8::Value>; 2] =
        WireEnd::pair().map(|end| v8::Integer::new_from_unsigned(scope, hold(end)).into());
    rv.set(v8::Array::new_with_elements(scope, &keys).into());
}

/// __ttWirePost(key, value, ports, keys)
fn native_wire_post<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    args: v8::FunctionCallbackArguments<'s>,
    _rv: v8::ReturnValue,
) {
    let key = key_of(scope, &args);
    if let Some(content) = write(scope, &args, 1) {
        with_wire(key, |end| end.post(content));
    }
}

/// __ttWireReturn(key, value, ports, keys): a message that this end had taken comes first again, for
/// the thread that the port goes to.
fn native_wire_return<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    args: v8::FunctionCallbackArguments<'s>,
    _rv: v8::ReturnValue,
) {
    let key = key_of(scope, &args);
    if let Some(content) = write(scope, &args, 1) {
        let kind = String::new();
        with_wire(key, |end| {
            locked(&end.inbox().queue).push_front(Packet { kind, content })
        });
    }
}

/// __ttWireTake(key): the next `[value, ports]`; undefined when there is none.
fn native_wire_take<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    args: v8::FunctionCallbackArguments<'s>,
    mut rv: v8::ReturnValue,
) {
    let key = key_of(scope, &args);
    let next = with_wire(key, |end| end.inbox().take()).flatten();
    if let Some(message) = next.and_then(|packet| read(scope, packet.content)) {
        rv.set(v8::Array::new_with_elements(scope, &message).into());
    }
}

/// __ttWireClosed(key): whether the other end is closed and nothing from it is left to take.
fn native_wire_closed(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let key = key_of(scope, &args);
    rv.set_bool(with_wire(key, WireEnd::tell_over).unwrap_or(true));
}

fn native_wire_close(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    drop(let_go(key_of(scope, &args)));
}

fn native_stop(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    if let Some(link) = link_of(args.get(0).uint32_value(scope).unwrap_or(0)) {
        link.stop();
    }
}

/// __ttThreadLeave(code): `process.exit` of a worker. No JS runs after it.
fn native_leave(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    LEFT.set(Some(args.get(0).int32_value(scope).unwrap_or(0)));
    scope.terminate_execution();
}

/// __ttThreadIsModule(path): whether the entry is an ES module.
fn native_is_module(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let path = args.get(0).to_rust_string_lossy(scope);
    rv.set_bool(matches!(detect_kind(Path::new(&path)), Kind::Esm));
}

/// Names a CommonJS module of a worker as Node does (src/node_worker_thread.js).
pub(super) fn name_module(
    scope: &mut v8::PinScope,
    module: v8::Local<v8::Object>,
    require: v8::Local<v8::Value>,
    filename: v8::Local<v8::String>,
) {
    if !inside() {
        return;
    }
    let global = scope.get_current_context().global(scope);
    let key = v8::String::new(scope, "__ttThreadModule").unwrap();
    let name = global.get(scope, key.into());
    if let Some(Ok(name)) = name.map(v8::Local::<v8::Function>::try_from) {
        let receiver = v8::undefined(scope).into();
        name.call(scope, receiver, &[module.into(), require, filename.into()]);
    }
}

pub(super) fn bind(scope: &mut v8::PinScope, global: v8::Local<v8::Object>) {
    bind_fn(scope, global, "__ttThreadStart", native_start);
    bind_fn(scope, global, "__ttThreadPost", native_post);
    bind_fn(scope, global, "__ttThreadTake", native_take);
    bind_fn(scope, global, "__ttThreadStop", native_stop);
    bind_fn(scope, global, "__ttThreadLeave", native_leave);
    bind_fn(scope, global, "__ttThreadIsModule", native_is_module);
    bind_fn(scope, global, "__ttWirePair", native_wire_pair);
    bind_fn(scope, global, "__ttWirePost", native_wire_post);
    bind_fn(scope, global, "__ttWireReturn", native_wire_return);
    bind_fn(scope, global, "__ttWireTake", native_wire_take);
    bind_fn(scope, global, "__ttWireClosed", native_wire_closed);
    bind_fn(scope, global, "__ttWireClose", native_wire_close);
}
