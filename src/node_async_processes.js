// Real owned Unix children. Only active children install the native-poll timer.
const __asyncChildren = new Map();
let __asyncChildTimer = null;
let __asyncChildSerial = 0;
function __asyncChildError(data) { return Object.assign(new Error(data.message), data); }
function __asyncChildNative(operation, args = {}) {
  if (operation === 'spawn') __loop.outside = true;
  const result = JSON.parse(globalThis.__ttAsyncProcess(operation, __nativeJson(args)));
  if (result.error) throw __asyncChildError(result.error);
  return result.value;
}
function __asyncChildCapture(callback) { return typeof __captureAsyncContext === 'function' ? __captureAsyncContext(callback) : callback; }
function __asyncChildLater(callback) { __realJobs.queueMicrotask(__asyncChildCapture(callback)); }
function __asyncChildHasRefed() {
  for (const child of __asyncChildren.values()) if (child._refed || __ipcHolding.has(child.channel)) return true;
  return false;
}
function __asyncChildOtherWork() {
  // Loop is kept alive by something OTHER than our own poll timer.
  if (__fsWatchers.size || __loop.internal.some((timer) => timer.gen === __loop.gen)) return true;
  return __loop.macro.some((timer) => timer.gen === __loop.gen && timer.id !== __asyncChildTimer);
}
function __asyncChildStopPoll() {
  if (__asyncChildTimer !== null) { __realTimers.clearTimeout(__asyncChildTimer); __asyncChildTimer = null; }
}
function __asyncChildEnsurePoll() {
  if (!__asyncChildren.size) { __asyncChildStopPoll(); return false; }
  if (!__asyncChildHasRefed() && !__asyncChildOtherWork()) { __asyncChildStopPoll(); return false; }
  if (__asyncChildTimer === null) __asyncChildTimer = __realTimers.setTimeout(__asyncChildPollStep, 1);
  return true;
}
globalThis.__ttAsyncProcessPreparePoll = __asyncChildEnsurePoll;
__loop.pollers.push(() => __asyncChildTimer);
const __asyncChildPollStep = __lookingAt(__asyncChildPoll);
function __asyncChildDrainEvents() {
  const events = __asyncChildNative('poll');
  // taken before the first callback, which may poll again
  for (const event of events) if (event.kind === 'data') event.data = Buffer.from(globalThis.__ttAsyncProcessOutput());
  for (const event of events) {
    const child = __asyncChildren.get(event.id);
    if (child) __deliverHostEvent(() => child._dispatch(event));
  }
  return events.length > 0;
}
function __asyncChildPoll() {
  __asyncChildTimer = null;
  __asyncChildDrainEvents();
  __asyncChildEnsurePoll();
}
globalThis.__ttAsyncProcessPump = () => {
  if (!__asyncChildren.size) return false;
  __asyncChildStopPoll();
  const progressed = __asyncChildDrainEvents();
  __asyncChildEnsurePoll();
  return progressed;
};
function __asyncProcessReset() {
  __asyncChildStopPoll();
  __asyncChildren.clear();
  __asyncChildNative('reset');
}
function __asyncChildControl(child, name, args = {}) {
  try { return __asyncChildNative(name, { id: child._id, ...args }); }
  catch (error) { if (error.code !== 'ERR_CHILD_PROCESS_CLOSED') throw error; return undefined; }
}
function __asyncChildWrite(child, name, args, callback) {
  const serial = ++__asyncChildSerial;
  child._callbacks.set(serial, { fd: args.fd ?? 0, kind: name, callback: __asyncChildCapture(callback) });
  if (child._callbacks.get(serial).fd === 0) __sendsSoon(child, () => __asyncChildSendOff(child));
  try { return Boolean(__asyncChildNative(name, { id: child._id, serial, ...args })); }
  catch (error) { __asyncChildLater(() => __asyncChildComplete(child, serial, error)); return false; }
}
function __asyncChildSendOff(child) {
  for (const event of __asyncChildControl(child, 'sendOff') ?? []) __deliverHostEvent(() => child._dispatch(event));
}
function __asyncChildComplete(child, serial, error) {
  const entry = child._callbacks.get(serial);
  if (!entry) return;
  child._callbacks.delete(serial); entry.callback(error);
}
// The writes one pipe still had to make fail when it is destroyed.
function __asyncChildAbortInput(child, fd, error) {
  for (const [serial, entry] of child._callbacks) {
    if (entry.fd === fd && (entry.kind === 'write' || entry.kind === 'end')) __asyncChildComplete(child, serial, error || __streamError('ERR_STREAM_DESTROYED', 'Child input destroyed'));
  }
}
// The native side takes 1 MiB at once.
function __asyncChildWriteAll(child, fd, bytes, callback) {
  const part = bytes.subarray(0, 524288);
  const next = (error) => {
    if (error || part.length === bytes.length) callback(error);
    else __asyncChildWriteAll(child, fd, bytes.subarray(part.length), callback);
  };
  __asyncChildWrite(child, 'write', { fd, data: part.toString('base64') }, next);
}
function __asyncChildReadable(child, fd) {
  return new __Readable({
    read() { __asyncChildControl(child, 'resume', { fd }); },
    destroy(error, callback) { __asyncChildControl(child, 'closeOutput', { fd }); callback(error); },
  });
}
function __asyncChildWritable(child) {
  return new __Writable({
    write(chunk, encoding, callback) { __asyncChildWriteAll(child, 0, Buffer.from(chunk), callback); },
    final(callback) { __asyncChildWrite(child, 'end', {}, callback); },
    destroy(error, callback) { __asyncChildControl(child, 'closeInput'); __asyncChildAbortInput(child, 0, error); callback(error); },
  });
}
// A pipe beyond stderr goes both ways. The child's end may be closed at any time.
function __asyncChildDuplex(child, fd) {
  const pipe = new __Duplex({
    read() { __asyncChildControl(child, 'resume', { fd }); },
    write(chunk, encoding, callback) { __asyncChildWriteAll(child, fd, Buffer.from(chunk), callback); },
    final(callback) { __asyncChildWrite(child, 'end', { fd }, () => callback()); },
    destroy(error, callback) {
      __asyncChildControl(child, 'closeOutput', { fd });
      try { __asyncChildControl(child, 'closeInput', { fd }); } catch (failure) { if (failure.code !== 'EPIPE') throw failure; }
      __asyncChildAbortInput(child, fd, error);
      callback(error);
    },
  });
  pipe.once('end', () => { if (!pipe.writableEnded) pipe.end(); });
  return pipe;
}
const __asyncChildMakeEnd = (child, fd) => (fd > 2 ? __asyncChildDuplex(child, fd) : fd ? __asyncChildReadable(child, fd) : __asyncChildWritable(child));
function __asyncChildEnd(child, fd) {
  const end = __asyncChildMakeEnd(child, fd);
  const lend = (blocking) => __asyncChildControl(child, 'lend', { fd, blocking }) ?? undefined;
  const taken = (at) => {
    __stdioLent.add(end);
    if (fd) { end.pause(); __asyncChildControl(child, 'pause', { fd }); }
    if (at < 3) lend(true);
  };
  return Object.defineProperties(end, { _stdioDescriptor: { value: () => lend(false) }, _stdioTaken: { value: taken } });
}
// `stdio` belongs to the test, which may put a stream of its own there; the pipes stay in `_pipes`.
function __asyncChildStreams(child, modes) {
  child._pipes = modes.map((mode, fd) => (mode === 'pipe' ? __asyncChildEnd(child, fd) : null));
  child.stdio = [...child._pipes];
  [child.stdin, child.stdout, child.stderr] = child.stdio;
}
function __asyncChildSpawnError(child, data) {
  const error = data.code ? __processSpawnError('spawn', child.spawnfile, child.spawnargs.slice(1), data) : __asyncChildError(data);
  if (error.errno) child.exitCode = error.errno;
  child.emit('error', error);
}
function __asyncChildData(child, event) {
  const stream = child._pipes[event.fd];
  if (!stream || stream.destroyed) return;
  if (!stream.push(event.data)) __asyncChildControl(child, 'pause', { fd: event.fd });
}
function __asyncChildExit(child, event) {
  child.exitCode = event.code; child.signalCode = event.signal;
  child.emit('exit', event.code, event.signal);
  child._unfollow?.();
  // what nobody reads must not hold up 'close'
  for (const stream of child.stdio.slice(1)) if (stream?.readable && !__stdioLent.has(stream)) stream.resume();
}
function __asyncChildClose(child, event) {
  __asyncChildren.delete(child._id);
  const streams = child._pipes.filter((stream) => stream && !stream.closed);
  let remaining = streams.length;
  const complete = () => { if (--remaining === 0) child.emit('close', event.code, event.signal); };
  if (!remaining) { __asyncChildLater(() => child.emit('close', event.code, event.signal)); return; }
  for (const stream of streams) {
    stream.once('close', complete);
    if (stream === child._pipes[0] || child.pid === undefined) stream.destroy();
    else stream.resume();
  }
}
function __asyncChildStreamEvent(child, event) {
  const stream = child._pipes[event.fd];
  if (!stream) return;
  if (event.kind === 'data') __asyncChildData(child, event);
  else if (event.kind === 'end') stream.push(null);
  else stream.destroy(__asyncChildError(event.error));
}
function __asyncChildMessageEvent(child, event) {
  if (event.kind === 'disconnect') { __asyncChildDisconnected(child); child.emit('disconnect'); return; }
  if (event.encoded === undefined) { child.emit(event.kind, event.message); return; }
  const message = __ipcDecode(event.encoded);
  child.emit(__ipcInternal(message) ? 'internalMessage' : 'message', message);
}
const __asyncChildEvents = {
  spawn: (child) => child.emit('spawn'),
  error: (child, event) => __asyncChildSpawnError(child, event.error),
  exit: __asyncChildExit, close: __asyncChildClose,
  data: __asyncChildStreamEvent, end: __asyncChildStreamEvent, streamError: __asyncChildStreamEvent,
  message: __asyncChildMessageEvent, internalMessage: __asyncChildMessageEvent, disconnect: __asyncChildMessageEvent,
  timeout: (child) => { child.killed = true; },
  written: (child, event) => __asyncChildComplete(child, event.serial),
  inputEnd: (child, event) => __asyncChildComplete(child, event.serial),
  sent: (child, event) => __asyncChildComplete(child, event.serial),
  writeError: (child, event) => __asyncChildComplete(child, event.serial, __asyncChildError(event.error)),
  sendError: (child, event) => __asyncChildComplete(child, event.serial, __asyncChildError(event.error)),
};
class __AsyncChildProcess extends __EventEmitter {
  constructor() {
    super();
    this.spawnfile = null; this.exitCode = null; this.signalCode = null; this.killed = false; this.connected = false;
  }
  _started(record, request) {
    this._id = record.id; this.pid = record.pid || undefined; this.connected = Boolean(request.ipc && record.pid);
    this._callbacks = new Map(); this._refed = true;
    this._dispatch = __asyncChildCapture((event) => __asyncChildEvents[event.kind](this, event));
    __asyncChildStreams(this, request.stdio);
    if (request.ipc) __asyncChildIpc(this, request.serialization);
    __asyncChildren.set(this._id, this); __asyncChildEnsurePoll();
  }
  kill(signal) {
    const number = __processSignal(signal);
    if (this.exitCode !== null || this.signalCode !== null) return false;
    const sent = Boolean(__asyncChildControl(this, 'kill', { signal: number }));
    if (sent) this.killed = true;
    return sent;
  }
  ref() { __asyncChildReference(this, true); }
  unref() { __asyncChildReference(this, false); }
}
// Node's abortChildProcess: the signal kills the child, which reports an AbortError.
function __asyncChildFollow(child, signal, killSignal) {
  if (!signal) return child;
  const abort = () => { if (child.kill(killSignal)) child.emit('error', __eventsAbortError(signal)); };
  if (signal.aborted) { __asyncChildLater(abort); return child; }
  signal.addEventListener('abort', abort, __abortListenOptions);
  child._unfollow = () => signal.removeEventListener('abort', abort);
  return child;
}
function __asyncChildReference(child, enabled) {
  if (child._refed === enabled) return;
  child._refed = enabled;
  __asyncChildControl(child, 'ref', { enabled });
  __asyncChildEnsurePoll();
}
function __asyncChildUnsupported(name) {
  return Object.assign(new Error('turbo-test: asynchronous child_process ' + name + ' is not supported'), { code: 'ERR_ASYNC_PROCESS_UNSUPPORTED' });
}
function __asyncChildDisconnected(child) { child.connected = false; child.channel = null; }
function __asyncChildIpc(child, serialization) {
  child.channel = child.connected ? new __IpcControl() : null;
  child._advanced = serialization === 'advanced';
  child.send = (...args) => __asyncChildSend(child, args);
  child.disconnect = () => {
    if (!child.connected) throw Object.assign(new Error('IPC channel is already disconnected'), { code: 'ERR_IPC_DISCONNECTED' });
    __asyncChildNative('disconnect', { id: child._id }); __asyncChildDisconnected(child);
  };
}
function __asyncChildSend(child, args) {
  const message = args[0]; const tail = args[args.length - 1];
  const callback = typeof tail === 'function' ? tail : (error) => { if (error) child.emit('error', error); };
  __asyncChildValidateMessage(message); __asyncChildValidateHandle(args);
  if (!child.connected) {
    __asyncChildLater(() => callback(Object.assign(new Error('Channel closed'), { code: 'ERR_IPC_CHANNEL_CLOSED' })));
    return false;
  }
  // A copy is taken now, and what cannot be sent throws here.
  const sent = child._advanced ? { encoded: __ipcEncode(message) } : { message: JSON.parse(JSON.stringify(message)) };
  return __asyncChildWrite(child, 'send', sent, callback);
}
function __asyncChildValidateMessage(message) {
  if (message === undefined) throw __codecError(TypeError, 'ERR_MISSING_ARGS', 'The "message" argument must be specified');
  if (['string', 'object', 'number', 'boolean'].includes(typeof message)) return;
  throw __codecError(TypeError, 'ERR_INVALID_ARG_TYPE', `The "message" argument must be one of type string, object, number, or boolean. Received ${__bufferReceived(message)}`);
}
function __asyncChildValidateHandle(args) {
  if (args.length > 2 && args[1] != null && typeof args[1] !== 'function') throw __asyncChildUnsupported('IPC handle transfer');
}
function __asyncChildStdio(options) {
  const modes = __processStdioModes(options.stdio), channel = modes.indexOf('ipc');
  if (modes.lastIndexOf('ipc') !== channel) throw Object.assign(new Error('Child process can have only one IPC pipe'), { code: 'ERR_IPC_ONE_PIPE' });
  if (channel >= 0 && channel < 3) throw __asyncChildUnsupported('IPC on a standard stream');
  return modes;
}
// fork's own channel, unless `stdio` places it.
function __asyncChildForkStdio(options) {
  const base = options.silent ? 'pipe' : 'inherit', modes = options.stdio ?? [base, base, base, 'ipc'];
  if (typeof modes === 'string') return [modes, modes, modes, 'ipc'];
  if (!modes.includes('ipc')) throw Object.assign(new Error("Forked processes must have an IPC channel, missing value 'ipc' in options.stdio"), { code: 'ERR_CHILD_PROCESS_IPC_REQUIRED' });
  return modes;
}
function __asyncChildOptions(options) {
  if (options == null) options = {};
  if (typeof options !== 'object' || Array.isArray(options)) throw __processType('options must be an object');
  const result = __processOptions({ ...options, stdio: 'pipe' });
  __asyncChildSerialization(result.serialization);
  return result;
}
function __asyncChildSerialization(value) {
  if (value === undefined || value === 'json' || value === 'advanced') return;
  throw __codecError(TypeError, 'ERR_INVALID_ARG_VALUE', `The property 'options.serialization' must be one of: undefined, 'json', 'advanced'. Received ${__util.inspect(value)}`);
}
function __asyncChildArguments(args) {
  if (!Array.isArray(args)) throw __processType('args must be an array');
  return args.map((value) => __processString(String(value), 'argument'));
}
function __asyncChildNormalize(file, args, options) {
  file = __processString(file, 'file');
  if (!file) throw Object.assign(new TypeError('file must not be empty'), { code: 'ERR_INVALID_ARG_VALUE' });
  if (args && !Array.isArray(args) && typeof args === 'object') { options = args; args = []; }
  const original = options || {};
  options = __asyncChildOptions(options);
  __validateAbortSignal(original.signal, 'options.signal');
  return { file, args: __asyncChildArguments(args || []), options, original };
}
// What node:diagnostics_channel tells of a child, as Node's ChildProcess: all of it before spawn() returns.
const __childCreated = __dc.channel('child_process');
const __childTracing = __dc.tracingChannel('child_process.spawn');
const __childUntold = { created() {}, start() {}, end() {}, error() {} };
const __childTold = (given) => ({
  created(child) { __childCreated.publish({ process: child }); },
  start(child, request) {
    if (__childTracing.start.hasSubscribers) __childTracing.start.publish({ process: child, options: __childToldOptions(child, request, given) });
  },
  end(child) { __childTracing.end.publish({ process: child }); },
  error(child, error) { __childTracing.error.publish({ process: child, error }); },
});
function __childToldStdio(mode, fd) {
  if (mode === 'ipc') return { type: 'pipe', ipc: true };
  if (typeof mode === 'number') return { type: 'fd', fd: mode };
  return mode === 'inherit' ? { type: mode, fd } : { type: mode };
}
// The options as Node has them by then: a copy of the given ones with what it has worked out.
function __childToldOptions(child, request, given) {
  const envPairs = Object.entries(request.env).map(([name, value]) => `${name}=${value}`);
  if (request.ipc) envPairs.push(`NODE_CHANNEL_FD=${request.stdio.indexOf('ipc')}`, `NODE_CHANNEL_SERIALIZATION_MODE=${request.serialization || 'json'}`);
  return { __proto__: null, ...given, args: child.spawnargs, cwd: given.cwd == null ? given.cwd : request.cwd, detached: request.detached, envPairs, file: request.file,
    windowsHide: Boolean(given.windowsHide), windowsVerbatimArguments: Boolean(given.windowsVerbatimArguments), stdio: request.stdio.map(__childToldStdio) };
}
function __asyncChildStart(request, told) {
  const child = new __AsyncChildProcess();
  told.created(child);
  Object.assign(child, { spawnfile: request.file, spawnargs: [request.argv0 ?? request.file, ...request.args] });
  told.start(child, request);
  const record = __asyncChildRecord(child, request, told);
  if (record.error) told.error(child, __asyncChildNotStarted(__asyncChildError(record.error))); else told.end(child);
  child._started(record, request);
  return child;
}
function __asyncChildRecord(child, request, told) {
  try { return __asyncChildNative('spawn', request); }
  catch (error) {
    const failure = __asyncChildNotStarted(error);
    told.error(child, failure);
    throw failure;
  }
}
// The system's errors that are not worth an event name neither the file nor its arguments.
function __asyncChildNotStarted(error) {
  const number = globalThis.__nodeBuiltins.os.constants.errno[error.code];
  if (number === undefined) return error;
  return Object.assign(new Error(`spawn ${error.code}`), { errno: -number, code: error.code, syscall: 'spawn' });
}
// An empty cwd is as good as none here. (The synchronous functions fail with it.)
function __asyncChildRequest(file, args, options) {
  const request = __processRequest(file, args, options);
  request.cwd ||= process.cwd();
  return request;
}
function __spawnAsync(file, args, options) { return __asyncChildSpawn(file, args, options, __childTold); }
// `tell` makes what is told of the child from the options; a child of the runtime's own is not told.
function __asyncChildSpawn(file, args, options, tell) {
  const normalized = __asyncChildNormalize(file, args, options);
  const request = __asyncChildRequest(normalized.file, normalized.args, normalized.options);
  request.stdio = __asyncChildStdio(normalized.original); request.ipc = request.stdio.includes('ipc');
  request.detached = normalized.options.detached === true; request.serialization = normalized.options.serialization;
  return __asyncChildFollow(__asyncChildStart(request, tell(normalized.original)), normalized.original.signal, normalized.original.killSignal);
}
function __forkAsync(module, args, options) {
  const normalized = __asyncChildNormalize(module, args, options);
  const executable = normalized.options.execPath || process.execPath;
  const execArgs = __asyncChildArguments(normalized.options.execArgv || []);
  const request = __asyncChildRequest(__processString(executable, 'execPath'), [...execArgs, normalized.file, ...normalized.args], { ...normalized.options, shell: false });
  request.ipc = true; request.stdio = __asyncChildStdio({ stdio: __asyncChildForkStdio(normalized.original) });
  request.detached = normalized.options.detached === true; request.serialization = normalized.options.serialization;
  return __asyncChildFollow(__asyncChildStart(request, __childTold({ ...normalized.original, shell: false })), normalized.original.signal, normalized.original.killSignal);
}
__childProcess.spawn = __spawnAsync;
__childProcess.fork = __forkAsync;
// Buffers a child's output and reports it through callback(error, stdout, stderr) once it closes.
function __execCapture(start, command, options, callback) {
  const encoding = options.encoding === undefined ? 'utf8' : options.encoding;
  const maximum = __processMaxBuffer(options.maxBuffer), timeout = __processTimeout(options.timeout);
  const child = start();
  const state = { stdout: [], stderr: [], stdoutLength: 0, stderrLength: 0, error: null, killed: false, signal: options.killSignal };
  // (`buffer` and what names no encoding give Buffers)
  if (Buffer.isEncoding(encoding)) { child.stdout.setEncoding(encoding); child.stderr.setEncoding(encoding); }
  for (const name of ['stdout', 'stderr']) child[name].on('data', (chunk) => __execCollect(child, state, name, chunk, maximum));
  const timer = timeout > 0 ? __globalTimers.setTimeout(() => __execKill(child, state), timeout) : undefined;
  let done = false;
  const finish = (code, signal) => {
    if (done) return;
    done = true;
    __globalTimers.clearTimeout(timer);
    const stdout = __execOutput(state.stdout, child.stdout);
    const stderr = __execOutput(state.stderr, child.stderr);
    const error = __execError(state, command, code, signal, child, stdout, stderr);
    if (typeof callback === 'function') callback(error, stdout, stderr);
  };
  child.on('error', (error) => { state.error = error; __execLetGo(child); finish(); });
  child.on('close', finish);
  return child;
}
// (a process that the child started can hold its pipes open: their end is not waited for)
function __execLetGo(child) {
  child.stdout.destroy();
  child.stderr.destroy();
}
function __execKill(child, state) {
  __execLetGo(child);
  state.killed = true;
  child.kill(state.signal);
}
function __execAsync(command, options, callback) {
  __processString(command, 'command');
  if (typeof options === 'function') { callback = options; options = {}; }
  options = __processOptions(options || {});
  const start = () => __spawnAsync(command, [], { ...options, shell: options.shell || true, stdio: 'pipe', timeout: undefined });
  return __execCapture(start, command, options, callback);
}
// execFile(file[, args][, options][, callback]): arguments may be omitted from the right of file.
function __execFileShift(args, options, callback) {
  if (typeof args === 'function') return [[], {}, args];
  if (args != null && !Array.isArray(args)) return [[], args, options];
  return [args, options, callback];
}
function __execFileArguments(...input) {
  let [args, options, callback] = __execFileShift(...input);
  if (typeof options === 'function') { callback = options; options = {}; }
  return { args: args || [], options: options || {}, callback };
}
function __execFileAsync(file, ...rest) {
  const request = __execFileArguments(...rest);
  const options = __processOptions(request.options);
  const start = () => __spawnAsync(file, request.args, { ...options, stdio: 'pipe', timeout: undefined });
  return __execCapture(start, [file, ...request.args].join(' '), options, request.callback);
}
function __execCollect(child, state, name, chunk, maximum) {
  const key = name + 'Length';
  // (Node counts the bytes of a text, and cuts it by characters)
  const remaining = Math.max(0, maximum - state[key]);
  state[key] += Buffer.byteLength(chunk, child[name].readableEncoding || undefined);
  if (state[key] <= maximum) { state[name].push(chunk); return; }
  state[name].push(chunk.slice(0, remaining));
  if (!state.error) {
    state.error = Object.assign(new RangeError(name + ' maxBuffer length exceeded'), { code: 'ERR_CHILD_PROCESS_STDIO_MAXBUFFER' });
    __execKill(child, state);
  }
}
// (the caller can have given the stream an encoding)
const __execOutput = (chunks, stream) => (stream.readableEncoding ? chunks.join('') : Buffer.concat(chunks));
function __execError(state, command, code, signal, child, stdout, stderr) {
  if (!state.error && code === 0 && !signal) return null;
  const error = state.error || Object.assign(new Error(`Command failed: ${command}\n${stderr}`), { code, killed: child.killed || state.killed, signal });
  return Object.assign(error, { cmd: command });
}
function __execPromisified(execute) {
  return (...args) => {
    let child;
    const promise = new Promise((resolve, reject) => {
      child = execute(...args, (error, stdout, stderr) => error ? reject(Object.assign(error, { stdout, stderr })) : resolve({ stdout, stderr }));
    });
    promise.child = child;
    return promise;
  };
}
__execAsync[Symbol.for('nodejs.util.promisify.custom')] = __execPromisified(__execAsync);
__execFileAsync[Symbol.for('nodejs.util.promisify.custom')] = __execPromisified(__execFileAsync);
__childProcess.exec = __execAsync;
__childProcess.execFile = __execFileAsync;
