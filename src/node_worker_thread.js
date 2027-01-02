// A `worker_threads.Worker` on a thread of this process, with this same runtime (src/worker_thread.rs):
// for a worker that is created with shared memory or a MessagePort, which another process cannot
// have. The first part serves both threads, the second is the creator's side, and the third is what
// runs in the worker.

// ---- values and ports, on both sides ----
let __threadCodec = null;
let __threadMoved = null;
// The value stays one of V8's: the native half writes it, with the memory it refers to.
function __threadCodecOf() {
  __threadCodec ||= __workerValues({
    crypto: __crypto, keyOf: (key) => __crypto.KeyObject.from(key), blobBytes: __blobBytes, refuse: __threadRefuse,
    copy: (value, transfer) => globalThis.__ttStructuredClone(value, transfer, __threadMoved), serialize: (value) => value, deserialize: (value) => value,
  });
  return __threadCodec;
}
const __threadShares = ['SharedArrayBuffer', 'MessagePort', 'WebAssembly.Memory'];
function __threadRefuse(value) {
  const name = __workerInProcessName(value);
  if (name && !__threadShares.includes(name)) throw __threadUnsupported('sending a ' + name);
}
function __threadUnsupported(part) { return __workerUnsupported(part, 'it has a SharedArrayBuffer or a MessagePort, so it runs on a thread of the test process'); }
// What the natives write: a clone, and the ports in it with the keys of their wires.
class __ThreadPacked {
  constructor(value, transfer) {
    __threadMoved = [];
    this.data = __threadCodecOf().encode(value, transfer);
    this.ports = __threadMoved;
    this.keys = this.ports.map(__wireLeave);
  }
}
// A clone that keeps the objects of Node, which those of the port to a channel of this thread do not.
function __threadCopy(value) { return __threadCodecOf().decode(new __ThreadPacked(value, []).data); }
function __threadSend(key, kind, value) {
  const { data, ports, keys } = value instanceof __ThreadPacked ? value : { data: value };
  globalThis.__ttThreadPost(key, kind, data, ports, keys);
}
// The ports of this thread that have a wire to another one, by the key of its end.
const __wires = new Map();
function __wireAttach(record, key) {
  __wires.set(key, record);
  __portAttachWire(record, {
    key,
    post(value, transfer) {
      const { data, ports, keys } = new __ThreadPacked(value, transfer);
      globalThis.__ttWirePost(key, data, ports, keys);
    },
    hear: () => __wireHear(record, key),
    deliver: () => __portDeliver(record.id),
    close() { __wires.delete(key); globalThis.__ttWireClose(key); },
  });
}
// How many messages of a queue one turn of the loop takes: a side that sends faster than this one hears
// must not hold up the timers. (Node takes all that waited at the start of the turn when that is more,
// so its turns grow with the queue.)
const __threadShare = 1000;
function __threadTurn(key, take, hear) {
  for (let left = __threadShare; left > 0; left--) {
    const next = take(key);
    if (!next) return;
    hear(next);
  }
}
function __wireHear(record, key) {
  __threadTurn(key, globalThis.__ttWireTake, ([value, ports]) => record.queue.push({ data: __threadCodecOf().decode(value), ports }));
  record.ended = globalThis.__ttWireClosed(key);
  __portSchedule(record);
  __portSettled(record);
}
// Puts a wire between a port and its peer, before one of them leaves the thread.
function __wireConnect(record) {
  const [mine, theirs] = globalThis.__ttWirePair();
  const peer = __portMapGet(__portEndpoints, record.peer);
  __wireAttach(record, mine);
  if (peer) __wireAttach(peer, theirs);
  else globalThis.__ttWireClose(theirs);
}
// The port goes to another thread with what waits in it. The key of its wire.
function __wireLeave(port) {
  const record = __portEndpoint(port);
  if (!record.wire) __wireConnect(record);
  const { key } = record.wire;
  if (!key) throw __threadUnsupported('sending parentPort');
  for (const { data, ports } of record.queue.takeAll().reverse()) {
    const packed = new __ThreadPacked(data, ports);
    globalThis.__ttWireReturn(key, packed.data, packed.ports, packed.keys);
  }
  __wires.delete(key);
  record.wire = null;
  globalThis.__ttPortDetach(port);
  __portDestroyResource(record.resource);
  __portForget(record);
  return key;
}
globalThis.__ttWireAdopt = (key) => {
  const port = __portCreate(__portSequence++, null);
  __wireAttach(__portEndpoint(port), key);
  return port;
};

// ---- the creator's side ----
// The threads that this one has started, by their key.
const __threadWorkers = new Map();
function __threadReset() { __threadWorkers.clear(); __wires.clear(); }
const __threadLimits = ['stackSizeMb', 'codeRangeSizeMb'];
// The flags of Node that this runtime knows. It runs TypeScript without the first two.
const __threadKnownFlags = ['--experimental-strip-types', '--experimental-transform-types', '--no-warnings'];
// Options that Node applies to its own thread. The flags without the empty ones, which say nothing.
function __threadFlags({ resourceLimits, execArgv }) {
  const limit = __threadLimits.find((name) => resourceLimits?.[name] !== undefined);
  if (limit) throw __threadUnsupported('resourceLimits.' + limit);
  const flags = execArgv?.filter((value) => value !== '');
  const known = [...process.execArgv, ...__threadKnownFlags];
  const flag = flags?.find((value) => !known.includes(value));
  if (flag) throw __threadUnsupported('execArgv ' + flag);
  return flags;
}
function __threadStart(start, transferList) {
  const options = { ...start.options, execArgv: __threadFlags(start.options) };
  return new __ThreadPacked({ ...start, options, cwd: process.cwd(), execPath: globalThis.__ttNodeExecutable }, Array.from(transferList));
}
// Takes the place of a Node process and of the channel to it in the state of a Worker.
function __threadSpawn(worker, state) {
  const limits = state.resourceLimits;
  __loop.outside = true;
  const key = globalThis.__ttThreadStart(Math.max(0, limits.maxOldGenerationSizeMb) + Math.max(0, limits.maxYoungGenerationSizeMb));
  const thread = { worker, state, refed: true };
  __threadWorkers.set(key, thread);
  state.child = { ref() { thread.refed = true; }, unref() { thread.refed = false; }, stop() { globalThis.__ttThreadStop(key); } };
  state.channel = { send(kind, value) { __threadSend(key, kind, value); }, clear() {} };
}
const __threadEvents = {
  online: (worker, state, limits) => { state.resourceLimits = { ...state.resourceLimits, ...limits }; worker.emit('online'); },
  message: (worker, state, value) => worker.emit('message', __threadCodecOf().decode(value)),
  broadcast: (worker, state, value) => __broadcastHear(__threadCodecOf().decode(value), state),
  channel: (worker, state, value) => __broadcastName(__threadCodecOf().decode(value), state),
  error: (worker, state, parts) => worker.emit('error', __workerError(parts)),
  stdout: (worker, state, text) => state.stdout.push(Buffer.from(text)),
  stderr: (worker, state, text) => state.stderr.push(Buffer.from(text)),
  exit: (worker, state, code) => __workerExit(worker, state, code),
  memory: (worker, state, code) => __threadFailed(worker, state, code, 'ERR_WORKER_OUT_OF_MEMORY', 'Worker terminated due to reaching memory limit: JS heap out of memory'),
  lost: (worker, state, code) => __threadFailed(worker, state, code, 'ERR_WORKER_INIT_FAILED', 'turbo-test: the thread of a worker_threads.Worker ended by itself'),
};
function __threadFailed(worker, state, code, name, message) {
  // (what a stopped worker ends with is no news)
  try { if (!state.stopping) worker.emit('error', __workerCoded(Error, name, message)); } finally { __workerExit(worker, state, code); }
}
function __threadHear(key, { worker, state }) {
  __threadTurn(key, globalThis.__ttThreadTake, ([kind, value]) => {
    if (state.exited) return;
    if (kind in __threadEnds) __threadWorkers.delete(key);
    // each is an event of its own: jobs run between two, and what a listener throws stops none
    try { __threadEvents[kind](worker, state, value); } catch (error) { __reportUncaught(error); }
    __processTicksAndRejections();
  });
}
const __threadEnds = { exit: true, memory: true, lost: true };
// Something has come in from another thread.
globalThis.__ttThreadPump = () => {
  for (const [key, thread] of [...__threadWorkers]) __threadHear(key, thread);
  __workerInbox();
  for (const { wire } of [...__wires.values()]) { wire?.hear(); wire?.deliver(); }
  return true;
};
let __workerInbox = __noop;

// ---- the worker's side ----
const __threadErrorTypes = ['TypeError', 'RangeError', 'SyntaxError', 'ReferenceError', 'EvalError', 'URIError'];
function __threadCloneable(value) {
  try { return globalThis.__ttStructuredClone(value, [], []); } catch { return undefined; }
}
function __threadValueParts(value) {
  try { return { value: globalThis.__ttStructuredClone(value, [], []) }; } catch { return { value: String(value) }; }
}
function __threadOwnParts(error) {
  const names = Object.getOwnPropertyNames(error).filter((name) => !['message', 'stack', 'cause'].includes(name));
  return Object.fromEntries(names.map((name) => [name, __threadCloneable(error[name])]).filter(([, value]) => value !== undefined));
}
function __threadErrorParts(error, depth = 0) {
  if (!(error instanceof Error)) return __threadValueParts(error);
  const type = __threadErrorTypes.find((name) => error instanceof globalThis[name]) || 'Error';
  const parts = { type, message: String(error.message), stack: String(error.stack), own: __threadOwnParts(error) };
  if (Object.hasOwn(error, 'cause') && depth < 8) parts.cause = __threadErrorParts(error.cause, depth + 1);
  return parts;
}

// What keeps a worker alive, as what is active and referenced keeps libuv's loop. A worker that
// waits for less than Node ends too early, and one that waits for more hangs.
function __threadTimerHolds(timer, pollers) { return timer.gen === __loop.gen && timer.spec.ref && !pollers.includes(timer.id); }
function __threadTimersHold() {
  const pollers = __loop.pollers.map((poller) => poller());
  return __loop.internal.some((timer) => !timer.loose) || __loop.macro.some((timer) => __threadTimerHolds(timer, pollers));
}
const __threadPortHolds = ({ owner }) => owner.hasRef();
let __threadCompiling = 0;
const __threadHolds = [
  () => __loop.nextTicks.length > 0 || __poolBusy() || __threadCompiling > 0,
  __threadTimersHold,
  () => __asyncChildHasRefed(),
  () => __tcpReferenced(),
  () => [...__fsWatchers.values()].some((sharing) => [...sharing].some((watcher) => watcher._refed)),
  () => [...__portEndpoints.values()].some(__threadPortHolds),
  () => [...__threadWorkers.values()].some((thread) => thread.refed),
];
globalThis.__ttWorkerBusy = () => __threadHolds.some((holds) => holds());
// V8 compiles in the background, which nothing in the loop shows.
function __threadCountCompiling() {
  for (const name of ['compile', 'instantiate']) {
    const original = WebAssembly[name];
    const counted = { [name](...args) {
      const result = original.apply(this, args);
      const done = () => { __threadCompiling--; };
      __threadCompiling++;
      result.then(done, done);
      return result;
    } }[name];
    Object.defineProperty(counted, 'length', { value: original.length, configurable: true });
    Object.defineProperty(WebAssembly, name, { value: counted, writable: true, configurable: true });
  }
}

let __threadLeaving = false;
let __threadUnsettled = false;
function __threadTellExit(code) {
  if (__threadLeaving) return;
  __threadLeaving = true;
  process.exitCode = code;
  process.emit('exit', code);
}
const __threadCode = () => Number(process.exitCode ?? 0) | 0;
globalThis.__ttWorkerBeforeExit = () => { if (!__threadUnsettled) process.emit('beforeExit', __threadCode()); };
globalThis.__ttWorkerExit = () => {
  // as Node: the top-level await of the entry can never settle
  if (__threadUnsettled) process.exitCode = 13;
  __threadTellExit(__threadCode());
  return __threadCode();
};
// The error that ends the worker. Its creator hears of it after what the listeners of 'exit' send.
let __threadFailure = null;
// The interrupt comes at the next turn of a loop at the latest: nothing after the call runs.
function __threadLeave(code) {
  if (__threadFailure) __threadSend(0, 'error', __threadFailure);
  globalThis.__ttThreadLeave(code);
  for (;;);
}
function __threadProcessExit(code) {
  if (code !== undefined) process.exitCode = code;
  __threadTellExit(__threadCode());
  __threadLeave(__threadCode());
}
function __threadUncaught(error) {
  __threadFailure = __threadErrorParts(error);
  try { __threadTellExit(1); } finally { __threadLeave(1); }
}

class __ThreadOutput extends __Writable {
  constructor(kind, fd) { super({ decodeStrings: true }); this.fd = fd; this._kind = kind; this._isStdio = true; }
  _write(chunk, encoding, callback) { __threadSend(0, this._kind, new Uint8Array(chunk)); callback(); }
}
function __threadRefused(name) {
  return () => { throw __workerCoded(TypeError, 'ERR_WORKER_UNSUPPORTED_OPERATION', `${name} is not supported in workers`); };
}
// What would change the whole process, the test and the files after it too.
function __threadGuardProcess() {
  for (const name of ['chdir', 'abort', 'setuid', 'setgid', 'seteuid', 'setegid', 'setgroups', 'initgroups']) process[name] = __threadRefused(`process.${name}()`);
  const { umask } = process;
  const refuse = __threadRefused('Setting process.umask()');
  process.umask = Object.defineProperty((mask) => (mask === undefined ? umask() : refuse()), 'name', { value: 'umask' });
}
// The file of the entry, as process.argv names it. A data: URL has none.
function __threadEntryName({ file, url, options }) {
  if (options.eval) return '[worker eval]';
  return url?.startsWith('file:') ? globalThis.__fileURLToPath(url) : file;
}
function __threadArguments(start) {
  const { options, execPath } = start;
  const name = __threadEntryName(start);
  process.argv = [execPath, ...(name === undefined ? [] : [name]), ...(options.argv ?? [])];
  process.execArgv = options.execArgv ?? [...process.execArgv];
  if (process.execArgv.includes('--no-warnings')) process.removeAllListeners('warning');
}
function __threadProcess(start) {
  const { options, cwd } = start;
  for (const name of Object.keys(process.env)) delete process.env[name];
  Object.assign(process.env, options.env);
  globalThis.__cwd = cwd;
  const stdin = new __Readable({ read() {} });
  if (!options.stdin) stdin.push(null);
  const streams = { stdin, stdout: new __ThreadOutput('stdout', 1), stderr: new __ThreadOutput('stderr', 2) };
  for (const [name, value] of Object.entries(streams)) Object.defineProperty(process, name, { value, enumerable: true, configurable: true });
  Object.assign(process, { exit: __threadProcessExit, reallyExit: __threadProcessExit });
  __threadArguments(start);
  __threadGuardProcess();
  globalThis.console = new __nodeConsole.Console({ stdout: process.stdout, stderr: process.stderr });
  return stdin;
}
// The port to the creator: what goes out leaves by the link, and what comes in waits in its queue.
function __threadParentPort(stdin) {
  const port = __portCreate(__portSequence++, null);
  const record = __portEndpoint(port);
  const arrive = {
    message: (value, ports) => { record.queue.push({ data: __threadCodecOf().decode(value), ports }); __portSchedule(record); },
    broadcast: (value) => __broadcastHear(__threadCodecOf().decode(value), __broadcast.creator),
    channel: (value) => __broadcastName(__threadCodecOf().decode(value), __broadcast.creator),
    stdin: (bytes) => stdin.push(Buffer.from(bytes)),
    stdinEnd: () => stdin.push(null),
  };
  __workerInbox = () => __threadTurn(0, globalThis.__ttThreadTake, ([kind, ...what]) => arrive[kind](...what));
  __portAttachWire(record, { post: (value, transfer) => __threadSend(0, 'message', new __ThreadPacked(value, transfer)), hear: __workerInbox, close() {} });
  return port;
}
// The names of the test framework are not Node's.
function __threadPlainGlobals() {
  globalThis.__ttHideFramework();
  for (const name of ['vi', 'vitest', 'jest', 'suite', 'bench', 'assert', 'chai', 'onTestFinished', 'onTestFailed', 'expectTypeOf', 'assertType']) delete globalThis[name];
  // declared by the runtime, so they cannot be deleted
  globalThis.it = globalThis.describe = undefined;
  globalThis.__ttApplyConfig({ zeroDelayTimers: false });
  __loop.outside = true;
  __threadCountCompiling();
}
function __threadEval(code) {
  const file = __path.join(process.cwd(), '[worker eval]');
  const module = { exports: {}, filename: file, id: '[worker eval]', loaded: false };
  const load = (specifier, fn, attributes) => globalThis.__ttNativeImport(file, specifier, attributes);
  __vmHostImports.add(load);
  const run = __vm.compileFunction(code, ['exports', 'require', 'module', '__filename', '__dirname'], { filename: '[worker eval]', importModuleDynamically: load });
  run.call(module.exports, module.exports, __module.createRequire(file), module, '[worker eval]', '.');
}
function __threadRealPath(path) {
  try { return __fs.realpathSync(path); } catch { return path; }
}
// A CommonJS module of the worker, before it runs: Node names the first one the main module.
globalThis.__ttThreadModule = (module, require, filename) => {
  const isMain = filename === globalThis.__ttMainFile;
  Object.assign(module, { id: isMain ? '.' : filename, filename });
  if (isMain) { process.mainModule = module; module.parent = null; }
  require.main = process.mainModule;
};
function __threadRunEntry(start) {
  const { file, url, options } = start;
  if (options.eval) return __threadEval(file);
  const path = __threadEntryName(start);
  if (!path) return __threadImport(url);
  globalThis.__ttMainFile = __threadRealPath(path);
  return globalThis.__ttThreadIsModule(path) ? __threadImport(path) : void __module.createRequire(path)(path);
}
function __threadImport(entry) {
  __threadUnsettled = true;
  const done = () => { __threadUnsettled = false; };
  globalThis.__ttWorkerImport(entry).then(done, (error) => { done(); __ttReportUnhandledException(error); });
}
globalThis.__ttWorkerStart = () => {
  const start = __threadCodecOf().decode(globalThis.__ttThreadTake(0)[1]);
  const { options, threadId, environmentData, channels } = start;
  __broadcast.names = new Set(channels);
  __broadcast.creator = (type, value) => __threadSend(0, type, new __ThreadPacked(value, []));
  const stdin = __threadProcess(start);
  __ttUncaughtSink = __threadUncaught;
  __threadPlainGlobals();
  const parentPort = __threadParentPort(stdin);
  __workerCount = threadId;
  for (const [key, value] of environmentData) __envData.set(key, value);
  Object.assign(__worker_threads, { isMainThread: false, parentPort, threadId, threadName: options.name, workerData: options.workerData ?? null, resourceLimits: __workerLimits(options.resourceLimits) });
  __threadSend(0, 'online', {});
  try { __threadRunEntry(start); } catch (error) { __ttReportUnhandledException(error); }
};
