/* __TT_NODE_JSON__ */
// Minimal test runtime injected before a test module loads.
// PLACEHOLDER for the real @vitest/* framework, which gets baked into the V8 snapshot
// at M3 (compatible-by-construction). This M1 version exists only to run the
// non-timer/non-DOM logic subset of the gauntlet end-to-end and report pass/fail.

// the classes of the language itself, before the runtime adds its own
const __builtInNames = new Set(Object.getOwnPropertyNames(globalThis).filter((name) => /^[A-Z][a-zA-Z0-9]+$/.test(name) && name !== 'SharedArrayBuffer')); // (nor does Node count that one)
// proxies of the runtime that stand for another object: what they show is that object, not their target
const __standIns = new WeakSet();
const __standIn = (proxy) => { __standIns.add(proxy); return proxy; };

// ---- console shim (V8 contexts have none; Node/browser provide it) ----
// `--silent` (host → globalThis.__TT_SILENT): suppress test console output entirely. Checked at
// call time, not eval time — the host injects __TT_SILENT AFTER this module is snapshot-evaluated.
const __noop = () => {};
// The arguments are formatted as Node's util.format (turbo-test#93). With vitest's reporters
// (`__TT_CAPTURE_LOGS`: junit, default, verbose; turbo-test#81, #94) the output is recorded
// instead (__ttLog), on the test, suite or file it belongs to, as vitest's console does.
const __emit = (tag) => (...a) => {
  if (globalThis.__TT_SILENT) return;
  if (globalThis.__TT_CAPTURE_LOGS) return __ttLog(tag === '[error]' || tag === '[warn]' ? 'stderr' : 'stdout', __nodeFormatWith({ colors: !!globalThis.__TT_COLORS }, ...a) + '\n');
  globalThis.log(tag, __nodeFormat(...a));
};
// The console output: [type, content, tick] entries of the running test (junit) and
// [type, content, tick, task] entries of the file (the human reporters; `task` is the test's or
// suite's name path, '' for the file itself). vitest buffers each stream of each task and
// flushes it once no write came for a macrotask, so writes with no macrotask between them form
// one entry; each beforeEach / afterEach hook, test function and onTestFinished / onTestFailed
// handler call starts one too (runSuite bumps the tick before each).
let __ttTestLogs = null;
let __ttFileLogs = [];
let __ttLogTask = '';
const __ttGrowLog = (entry, tick, content) => {
  if (!entry || entry[2] !== tick) return false;
  entry[1] += content;
  return true;
};
function __ttLog(type, content) {
  const tick = __loop.ticks;
  // a live reporter has printed the open entry when it says that this write starts a new one
  const starts = globalThis.__ttLiveLog?.(type, __ttLogTask, content, tick);
  const ofTest = __ttTestLogs?.findLast((l) => l[0] === type);
  if (__ttTestLogs && !__ttGrowLog(ofTest, tick, content)) __ttTestLogs.push([type, content, tick]);
  const ofFile = __ttFileLogs.findLast((l) => l[0] === type && l[3] === __ttLogTask);
  if (starts || !__ttGrowLog(ofFile, tick, content)) __ttFileLogs.push([type, content, tick, __ttLogTask]);
}
globalThis.console = {
  log: __emit('[log]'),
  info: __emit('[info]'),
  warn: __emit('[warn]'),
  error: __emit('[error]'),
  debug: __noop,
  trace: __noop,
  group: __noop,
  groupEnd: __noop,
  table: __noop,
  dir: __noop,
  assert: __noop,
  count: __noop,
  time: __noop,
  timeEnd: __noop,
};

// ---- process shim (no Node in our embedding) ----
// platform/arch come from the host binary (Rust injects __ttPlatform/__ttArch/__ttGlibc
// from its compile-time target). They MUST be the real host values: turbo-dom's index.js
// loader switches on process.platform/arch to require the matching prebuilt .node, and
// its isMusl() reads process.report().header.glibcVersionRuntime to pick gnu vs musl.
// Hardcoding 'darwin'/'arm64' made every non-mac host load the macOS .node -> dlopen fails.
/* __TT_RUNTIME_SHARED_SLOTS__ */
globalThis.process = {
  // vitest's own variables, in its order: TEST, VITEST, NODE_ENV (when the host has none), vite's
  // PROD / DEV / BASE_URL / MODE, VITEST_MODE, FORCE_TTY, VITEST_POOL_ID / VITEST_WORKER_ID and
  // SSR ('' under a DOM environment). The runner puts the host environment underneath
  // (install_host_env, turbo-test#143), sets PROD / DEV from NODE_ENV and FORCE_TTY, and the
  // per-file SSR / VITEST_POOL_ID / VITEST_WORKER_ID (set_file_env, turbo-test#123, #156).
  env: { TEST: 'true', VITEST: 'true', NODE_ENV: 'test', PROD: '', DEV: '1', BASE_URL: '/', MODE: 'test', VITEST_MODE: 'RUN', FORCE_TTY: '', VITEST_POOL_ID: '1', VITEST_WORKER_ID: '0', SSR: '1' },
  platform: globalThis.__ttPlatform || 'darwin',
  arch: globalThis.__ttArch || 'arm64',
  // glibcVersionRuntime truthy => glibc (gnu); falsy => musl. __ttGlibc is the glibc
  // version for a gnu build, '' for a musl build.
  report: { getReport: () => __processReport() },
  version: 'v24.0.0',
  release: { name: 'node' },
  // napi: the Node-API version the native host implements (src/napi_host.rs NAPI_VERSION)
  versions: { node: '24.0.0', v8: '12.0.0', modules: '127', napi: '10' },
  // argv, argv0 and the reported version are completed per run (process_compat::identity_js)
  argv: ['node'],
  argv0: 'node',
  execArgv: [],
  title: 'node',
  execPath: undefined, // (of the run, see process_compat::identity_js)
  cwd: () => globalThis.__ttProcessCwd || globalThis.__cwd || '/',
  chdir: (directory) => __processChdir(directory),
  dlopen: (module, filename) => __ttProcessDlopen(module, filename),
  nextTick(callback, ...a) {
    __requireCallback(callback);
    __loop.nextTicks.push(__captureAsyncContext(() => callback(...a)));
  },
  getBuiltinModule: (id) => __getBuiltinModule(id),
  // the real clock (real time plus the drive loop's jumps) since the runtime started
  // (turbo-test#178; it was a constant [0, 0])
  hrtime: __realHrtime,
  exit: (code) => __processExit(code),
  on: () => globalThis.process,
  off: () => globalThis.process,
  once: () => globalThis.process,
  emit: () => false,
  // stdin, stdout and stderr: node_stdio.js
};

// ===========================================================================
// Event loop + timers (M2). Native macro/micro/nextTick ordering.
//   - microtasks: native V8 Promise jobs, drained by Rust (perform_microtask_checkpoint)
//   - process.nextTick: own queue, drained BEFORE microtasks each turn (Node priority)
//   - macrotasks (setTimeout/Interval/Immediate): virtual-clock queue
// Real mode: Rust drive loop interleaves the three (no actual sleeping; the clock jumps
// to the next due timer — deterministic, order-preserving). Fake mode (turbo-test#168): a timer
// set while fake timers are on goes on the FAKE clock (`fmacro` / `fnow`), which only vi.*
// moves; the drive loop never fires it. Timers set before useFakeTimers and the internal ones
// (test timeout) stay on the real clock, which advancing the fake clock does not move — as
// @sinonjs/fake-timers under vitest (shouldAdvanceTime off).
// ===========================================================================
/* __TT_NODE_UNHANDLED__ */
function __reportUncaught(e, callback) {
  __ttReportUnhandledException(e, callback);
  if (__ttUncaughtSink) return;
  try { globalThis.console.error('uncaught', (e && e.message) || e); } catch {}
}
// Node reports what an event listener throws as an uncaught exception on the next tick; the
// other listeners still run.
const __throwLater = (error) => __realJobs.nextTick(() => { throw error; });
// one native event of a transport's batch: what its listeners throw is reported, and the
// events after it are still delivered
function __deliverHostEvent(fn, ...args) {
  try { __hostCallback(fn, ...args); } catch (error) { __reportUncaught(error); }
}
// the native host (napi_fatal_exception, an exception left by an async native callback)
// reports through the same path
globalThis.__reportUncaught = __reportUncaught;
// Timers by the order they run in, the next one first. A turn of the loop looks at the first one, and
// sets and clears some, however many wait: sorted and filtered as a list, thousands of them take
// longer than the work. `before(a, b)`: a runs first, never the same for (b, a).
// A test may spy on or replace any method of a prototype while its timers run, those of Map and
// Array too, so this uses none: only objects, indexes and `length`.
class __TimerHeap {
  constructor(before) { this._before = before; this._items = []; this._ids = Object.create(null); this._oldest = this._newest = undefined; }
  get size() { return this._items.length; }
  first() { return this._items[0]; }
  // whatever timers come before it
  firstImmediate() { return this._oldest; }
  // in no order
  each(visit) { for (let at = 0; at < this._items.length; at++) visit(this._items[at]); }
  some(test) {
    for (let at = 0; at < this._items.length; at++) if (test(this._items[at])) return true;
    return false;
  }
  withId(id) { return this._ids[id]; }
  add(timer) {
    this._ids[timer.id] = timer;
    if (timer.immediate) this._link(timer);
    this._place(timer, this._items.length);
    this._rise(timer);
  }
  // whatever its id says: a timer that has run must not stay the first one
  remove(timer) {
    if (timer === undefined || this._items[timer.at] !== timer) return;
    if (this._ids[timer.id] === timer) delete this._ids[timer.id];
    if (timer.immediate) this._unlink(timer);
    const last = this._items[this._items.length - 1];
    this._items.length--;
    if (last === timer) return;
    this._place(last, timer.at);
    this.moved(last);
  }
  // `timer` is in the heap, and its time has changed
  moved(timer) { this._rise(timer); this._sink(timer); }
  keep(test) {
    const gone = [];
    this.each((timer) => { if (!test(timer)) gone[gone.length] = timer; });
    for (let at = 0; at < gone.length; at++) this.remove(gone[at]);
  }
  // the immediates in the order in which they were set
  _link(timer) {
    timer.older = this._newest;
    if (this._newest) this._newest.newer = timer;
    else this._oldest = timer;
    this._newest = timer;
  }
  _unlink({ older, newer }) {
    if (older) older.newer = newer;
    else this._oldest = newer;
    if (newer) newer.older = older;
    else this._newest = older;
  }
  // The first one that `skipped` does not name: those after a timer that is not skipped are later.
  firstBut(skipped, at = 0) {
    const timer = this._items[at];
    if (timer === undefined || !skipped(timer)) return timer;
    const left = this.firstBut(skipped, 2 * at + 1);
    const right = this.firstBut(skipped, 2 * at + 2);
    return !left || (right && this._before(right, left)) ? right : left;
  }
  _place(timer, at) { this._items[at] = timer; timer.at = at; }
  _rise(timer) {
    while (timer.at > 0) {
      const at = timer.at;
      const up = this._items[(at - 1) >> 1];
      if (!this._before(timer, up)) return;
      this._place(timer, up.at);
      this._place(up, at);
    }
  }
  _sink(timer) {
    for (;;) {
      const at = timer.at;
      const next = this._earlier(2 * at + 1);
      if (next === undefined || !this._before(next, timer)) return;
      this._place(timer, next.at);
      this._place(next, at);
    }
  }
  // the earlier one of the two from `at` on
  _earlier(at) {
    const left = this._items[at];
    const right = this._items[at + 1];
    return right !== undefined && this._before(right, left) ? right : left;
  }
}
const __loop = {
  // real-clock user timers {id, due, ord, seq, cb, interval, gen}
  macro: new __TimerHeap((a, b) => a.ord < b.ord || (a.ord === b.ord && a.seq < b.seq)),
  fmacro: [],      // fake-clock user timers (set while `fake`), due on `fnow`
  // Internal one-shot timers (test-timeout enforcement). Kept SEPARATE from `macro` so they are
  // invisible to the fake-timer API (getTimerCount / runAllTimers / advance / clearAllTimers) —
  // otherwise a test's `vi.runAllTimers()` would fire the timeout reject. Driven only by the
  // real-mode drive loop (stepMacro) so a genuinely hung async test still times out.
  internal: new __TimerHeap((a, b) => a.due < b.due || (a.due === b.due && a.id < b.id)), // {id, due, cb, gen}
  nextTicks: [],
  fjobs: [],
  fjobHead: 0,
  legacyJobs: false,
  realJobFunctions: null,
  seq: 1,
  handing: [],     // results that come in one turn, see __settleComputed
  handed: 0,       // how many of them have been
  phase: null,     // the timers phase that runs: {end, seq}, see __ttTimerPhase
  ready: null,     // what was ready at the last look at the handles, see __readyNow
  finished: false, // finished work has been told, see __takeFinished
  now: 0,          // logical (real) clock (ms)
  turn: 0,         // `now` when the running timer or immediate began
  inImmediate: false,
  firing: undefined, // the real timer whose callback runs
  fakeClock: 0, // counts the fake clocks that have ended
  fnow: 0,         // fake clock (ms): only vi.advanceTimersByTime / runAllTimers / ... move it
  gen: 0,          // file generation (isolate-reuse): timers from a prior file are dropped, unrun
  droppedGen: 0,   // last generation whose stale timers were purged
  fake: false,
  faked: new Set(),  // what the current fake clock fakes (`toFake`)
  fstart: 0,       // fnow when the fake clock was installed (performance.now / hrtime count from it)
  epoch0: 0,       // the fake clock's start (epoch ms): performance.timeOrigin, frame boundaries
  realPerf: null,  // the global `performance` property / process.hrtime the fake ones replaced
  realHrtime: null,
  pacedSince: null, // real time up to which `now` counts while the loop waits on a handle
  advanceId: null, // shouldAdvanceTime's real-clock interval
  tickMode: 'manual', // vi.setTimerTickMode's (sinon's tick mode), its delta and a counter that
  tickDelta: undefined, // ends a 'nextAsync' loop when the mode changes
  tickCounter: 0,
  systemTime: 0,   // wall-clock base used by Date when faking (Date.now() = systemTime + fnow)
  RealDate: Date,
  realNow: Date.now.bind(Date),
  // ms the real-mode drive loop jumped its clock instead of sleeping: a duration is the real
  // time plus the jumps in it, what the code would take on Node (turbo-test#95)
  waited: 0,
  outside: false, // the file has met another clock (a process, a file's times): waits take real time
  lastWall: Date.now(),
  elapsed() { return __loop.realNow() + __loop.waited; },
};
// the real clock's origin (performance.timeOrigin): when the process started, as in Node. The runtime is
// evaluated into the cached framework snapshot, so the runner resets it at each run through
// __ttRunStart (#448); a value captured here alone would be the snapshot's creation time.
let __perfOrigin = __loop.realNow();
let __uptimeAtOrigin = 0;
// seconds since the origin: by Date until a run starts (the snapshot is made without natives), then
// the native, kept because `document.open()` empties the window it is on
let __uptime = () => (__loop.realNow() - __perfOrigin) / 1000;
// What is worked out when it is read is a plain property in Node: a test can put its own in the place.
const __overwrite = (owner, name, value) => Object.defineProperty(owner, name, { value, writable: true, enumerable: true, configurable: true });
globalThis.__ttRunStart = (started) => {
  __loop.lastWall = __loop.realNow();
  __perfOrigin = started ?? __loop.lastWall;
  __uptime = globalThis.__ttUptime;
  __uptimeAtOrigin = started === undefined ? __uptime() * 1000 : 0;
  __perfReset();
};
// The ms since the origin and their fraction, for performance.now() and process.hrtime(). Timers go
// by whole ms, as Node's do.
function __preciseNow() { return __uptime() * 1000 - __uptimeAtOrigin + __loop.waited; }
// process.hrtime on the real clock (Node's [seconds, nanoseconds]; `prev` gives the difference)
function __hrtimeOf(ms, prev) {
  const secs = Math.floor(ms / 1000);
  const nanos = Math.round((ms - secs * 1e3) * 1e6);
  if (Array.isArray(prev)) {
    if (prev[1] > 1e9) throw new TypeError("Number of nanoseconds can't exceed a billion");
    let nanoDiff = nanos - prev[1];
    let secDiff = secs - prev[0];
    if (nanoDiff < 0) { nanoDiff += 1e9; secDiff -= 1; }
    return [secDiff, nanoDiff];
  }
  return [secs, nanos];
}
function __realHrtime(prev) { return __hrtimeOf(__preciseNow(), prev); }
__realHrtime.bigint = () => { const [s, n] = __realHrtime(); return BigInt(s) * 1000000000n + BigInt(n); };
// One scheduled timer: where it runs (`fake` clock or real), its delay, interval and captured
// callback. A Node-style handle (Timeout / Immediate, below) keeps it so refresh() can re-arm it.
// sinon: a timer of 0 ms or an immediate set while the clock ticks is due 1 ms later, so that a chain
// of them moves one step at each ms of the clock. jest's legacy timers know no such step.
const __fakeDelay = (delay) => Math.max(0, delay | 0) || (__loop.duringTick && !__jestLegacy ? 1 : 0);
function __arm(s) {
  // `immediate`: a setImmediate (jest's legacy runAllImmediates)
  if (s.fake) __loop.fmacro.push({ id: s.id, seq: __loop.seq++, due: __loop.fnow + __fakeDelay(s.delay), cb: s.cb, interval: s.interval, gen: __loop.gen, immediate: s.immediate });
  else {
    __catchUpClock();
    // an immediate is due when its turn began: before every timer the turn sets, however slow it is
    // One set by another immediate comes in the next round, after the timers that are due by now.
    const turn = __loop.inImmediate ? __loop.now : __loop.turn;
    const due = s.immediate ? turn : __loop.now + Math.max(0, s.delay | 0);
    // `ord`: where the timer runs. A zero-delay timer (`clamped`) is due now but runs where Node's
    // 1 ms timer does, after the immediates and messages queued alongside it (turbo-test#237)
    __loop.macro.add({ id: s.id, seq: __loop.seq++, due, ord: s.clamped ? due + 1 : due, spec: s, cb: s.cb, interval: s.interval, gen: __loop.gen, immediate: s.immediate, ready: __readyAt(s.immediate ? 0 : s.delay | 0) });
  }
}
// `due` counts whole ms, which can be up to 1 ms more than the time that has passed. By `ready`, on
// the precise clock, no timer runs before its whole delay is over.
const __readyAt = (delay) => (delay > 0 ? __preciseNow() + delay : 0);
const __notReadyFor = (m) => (m.ready > 0 ? Math.max(0, Math.ceil(m.ready - __preciseNow())) : 0);
// The spec of the timer __schedule armed last: __newTimer reads it right after the call, so the
// async-hooks wrapper that replaces __schedule (node_async_hooks.js) still sees every timer.
let __lastSpec = null;
function __schedule(cb, delay, interval, fake, immediate, clamped) {
  const spec = { id: __loop.seq++, cb: __captureAsyncContext(cb), delay, interval, fake, immediate, clamped, ref: true, clock: __loop.fakeClock };
  __arm(spec);
  __lastSpec = spec;
  return spec.id;
}
function __newTimer(cb, delay, interval, fake, immediate, clamped) {
  __schedule(cb, delay, interval, fake, immediate, clamped);
  const spec = __lastSpec;
  __lastSpec = null;
  return spec;
}
// Isolate-reuse: drop timers left over from a PRIOR file (gen < current) WITHOUT running them.
// A finished file's leaked setInterval / self-rescheduling setTimeout would otherwise fire in the
// next file and re-arm itself → the loop never settles → the 2M guard spins (run crawls/hangs).
// Dropping at fire-time (not at reset) lets the CURRENT file keep its own pending one-shots
// (clearing those broke ~40 async tests).
function __dropStaleTimers() {
  if (__loop.droppedGen === __loop.gen) return;
  __loop.droppedGen = __loop.gen;
  __loop.macro.keep((t) => t.gen >= __loop.gen);
  if (__loop.fmacro.length && __loop.fmacro.some((t) => t.gen < __loop.gen)) {
    __loop.fmacro = __loop.fmacro.filter((t) => t.gen >= __loop.gen);
  }
  __loop.internal.keep((t) => t.gen >= __loop.gen);
}
function __clearTimer(id) {
  __loop.macro.remove(__loop.macro.withId(id));
  __dropFakeTimer(id);
}
function __dropFakeTimer(id) {
  const at = __loop.fmacro.findIndex((timer) => timer.id === id);
  if (at >= 0) __loop.fmacro.splice(at, 1);
}
// Internal one-shot timer (test-timeout). Separate queue → invisible to the fake-timer API.
// `loose`: it keeps no worker alive
function __scheduleInternal(cb, delay, loose = false) {
  const id = __loop.seq++;
  __catchUpClock();
  __loop.internal.add({ id, due: __loop.now + Math.max(0, delay | 0), cb, gen: __loop.gen, loose });
  return id;
}
// A timer of the runtime's own that keeps no worker alive.
function __looseTimer(id) {
  const timer = __loop.macro.withId(id);
  if (timer) timer.spec.ref = false;
  return id;
}
function __clearInternal(id) { __loop.internal.remove(__loop.internal.withId(id)); }
function __dueSorted(upto) {
  return __loop.fmacro.filter((t) => t.due <= upto).sort((a, b) => a.due - b.due || a.seq - b.seq);
}
const __byDue = (a, b) => a.due - b.due || a.seq - b.seq;
// one real-clock macrotask (sinon's `originalSetTimeout(…, 0)`): what the *Async fake-timer
// functions yield between timers so promise callbacks run and can set more timers
const __realTick = () => new Promise((resolve) => __scheduleInternal(resolve, 0));
// fire one fake timer at its due time (the fake clock moves there)
function __fireFake(t) {
  __loop.fnow = Math.max(__loop.fnow, t.due);
  if (t.interval == null) __dropFakeTimer(t.id);
  else t.due = __loop.fnow + t.interval;
  // a callback's error goes to the advance call (sinon rethrows it, turbo-test#177)
  t.cb();
}
// sinon's duringTick: code that the moving clock runs, its jobs included. It ends with the call that
// moved the clock, also when that call threw.
function __whileTicking(run) {
  __loop.duringTick = true;
  try { return run(); } finally { __loop.duringTick = false; }
}
// sinon's next: one timer and the jobs it leaves
function __fireFakeAndJobs(t) { __whileTicking(() => { __fireFake(t); __loop.drainFakeJobs(); }); }
__loop.drainNextTicks = function () {
  let ran = false;
  while (__loop.nextTicks.length) {
    const q = __loop.nextTicks; __loop.nextTicks = [];
    for (const f of q) { ran = true; try { f(); } catch (e) { __reportUncaught(e, f); } }
  }
  return ran;
};
// Fake nextTick and queueMicrotask share the clock's strict, separately owned job queue.
// Real host ticks keep their own error-reporting path and are never flushed by fake APIs.
function __fakeJob(callback, args) {
  if (typeof callback !== 'function') throw new TypeError('Callback must be a function');
  __loop.fjobs.push(__captureAsyncContext(() => callback(...args)));
}
function __fakeNextTick(callback, ...args) { __fakeJob(callback, args); }
function __fakeQueueMicrotask(callback) { __fakeJob(callback, []); }
__fakeNextTick.clock = __fakeQueueMicrotask.clock = __loop;
__loop.drainFakeJobs = function () {
  if (__loop.legacyJobs) return __drainLegacyFakeJobs();
  for (let i = 0; i < __loop.fjobs.length; i++) {
    __loop.fjobs[i]();
    if (i > __loop.loopLimit) throw __loopLimitError();
  }
  __loop.fjobs = [];
};
function __automaticFakeStep() {
  try {
    __loop.drainFakeJobs();
    const next = __loop.fmacro.slice().sort(__byDue)[0];
    if (next) __fireFakeAndJobs(next);
  } catch (error) { __reportUncaught(error); }
  __loop.drainNextTicks();
}
function __fakeTimerCount() { return __loop.fmacro.length + __loop.fjobs.length - __loop.fjobHead; }
function __drainLegacyFakeJobs() {
  let count = 0;
  try {
    while (__loop.fjobHead < __loop.fjobs.length) {
      if (count++ >= __loop.loopLimit) throw __loopLimitError();
      __loop.fjobs[__loop.fjobHead++]();
    }
  } finally { __loop.fjobs.splice(0, __loop.fjobHead); __loop.fjobHead = 0; }
}
function __legacyNextTick(real) {
  const fake = (callback, ...args) => {
    let pending = true;
    const invoke = __captureAsyncContext(() => { if (!pending) return; pending = false; callback(...args); });
    __loop.fjobs.push(invoke);
    real(invoke);
  };
  fake.clock = __loop;
  return fake;
}
function __jestFakeJobs(legacy) {
  __loop.legacyJobs = legacy;
  if (legacy) globalThis.process.nextTick = __legacyNextTick(__loop.realJobFunctions.nextTick);
}
function __installFakeJobs() {
  const saved = {};
  __loop.fjobs = [];
  __loop.fjobHead = 0;
  __loop.legacyJobs = false;
  if (__loop.faked.has('nextTick')) {
    saved.process = globalThis.process;
    saved.nextTick = saved.process.nextTick;
    saved.process.nextTick = __fakeNextTick;
  }
  if (__loop.faked.has('queueMicrotask')) {
    saved.queueMicrotask = globalThis.queueMicrotask;
    globalThis.queueMicrotask = __fakeQueueMicrotask;
  }
  __loop.realJobFunctions = saved;
}
function __restoreFakeJobs() {
  const saved = __loop.realJobFunctions;
  if (!saved) return;
  if (saved.process) saved.process.nextTick = __realJobs.nextTick;
  if (Object.hasOwn(saved, 'queueMicrotask')) globalThis.queueMicrotask = saved.queueMicrotask;
  __loop.realJobFunctions = null;
}
// A host pump delivers each native event (socket, child pipe, HTTP) in a callback scope: as
// Node's InternalCallbackScope closes, the outermost one runs the event's nextTicks, then its
// promise jobs, until both are empty, before the next event (processTicksAndRejections).
__loop.callbackDepth = 0;
function __processTicksAndRejections() {
  do { __loop.drainNextTicks(); globalThis.__ttRunMicrotasks(); } while (__loop.nextTicks.length);
}
function __hostCallback(fn, ...args) {
  __loop.callbackDepth++;
  try { return fn(...args); } finally {
    if (--__loop.callbackDepth === 0) __processTicksAndRejections();
  }
}
// Real mode: run the single earliest-due macrotask (Rust drains micro/nextTick around it).
// Considers BOTH the user macro queue and the internal test-timeout queue, firing whichever is
// due first — so a hung test (no user timers) still advances to its timeout and rejects.
__loop.ticks = 0;
function __fireInternalTimer(it) {
  __loop.turn = __loop.now = Math.max(__loop.now, it.due);
  __loop.internal.remove(it);
  __loop.finished = true;
  try { it.cb(); } catch (e) { __reportUncaught(e, it.cb); }
}
function __fireMacroTimer(m) {
  __loop.turn = __loop.now = Math.max(__loop.now, m.due);
  if (m.interval == null) __loop.macro.remove(m);
  else { m.ord = m.due = __loop.now + m.interval; m.ready = __readyAt(m.interval); __loop.macro.moved(m); }
  __loop.inImmediate = m.immediate;
  const { firing } = __loop;
  __loop.firing = m;
  try { m.cb(); } catch (e) { __reportUncaught(e, m.cb); } finally { __loop.inImmediate = false; __loop.firing = firing; }
}
function __internalTimerFirst(m, it) {
  // The earliest due wins, and the user's timer on a tie. An immediate, or a timer of 0 ms, goes in
  // the order of the calls: Node polls for finished I/O between two immediates, so a program that
  // sets one after the other does not hold up its file operations.
  if (!m || it.due < m.due) return true;
  const inCallOrder = m.immediate || m.ord > m.due;
  return inCallOrder && it.due === m.due && it.id < m.seq;
}
function __stepMacroPick(m, it) {
  if (!m && !it) return null;
  const useInternal = it && __internalTimerFirst(m, it);
  return { useInternal, due: useInternal ? it.due : m.due, left: () => (useInternal ? 0 : __notReadyFor(m)) };
}
// While the drive loop waits on a real handle (a socket, a child process) the clock follows real
// time and never jumps: true while the next timer is not due yet.
globalThis.__ttPaced = () => {
  __loop.pacedSince ??= __loop.lastWall;
  __loop.paced = true;
};
// The next wait of a file that has met the real clock, in ms, for the drive loop to sleep; -1 when
// the clock may jump, or already follows a handle this turn. A jumped clock runs ahead of the times
// the system gives to files and processes, which the file could compare with its own. The threads of
// V8 that compile WebAssembly (`compiling`) take real time too.
__loop.compiling = 0;
globalThis.__ttRealWait = () => ((__loop.outside || __loop.compiling) && !__loop.paced ? globalThis.__ttNextMacroDelay() : -1);
function __followRealClock() {
  if (!__loop.paced) { __loop.pacedSince = null; return false; }
  __loop.paced = false;
  // all the real time since the last turn, past the next timer too: with a 1 ms poll timer
  // always pending, a clock stopping at the next due time would count 1 ms per turn
  const real = __loop.realNow();
  __loop.now += Math.max(0, real - __loop.pacedSince);
  __loop.pacedSince = real;
  return true;
}
// A timer is set: the work done since the last turn counts for the timers already set, not for this
// one.
function __catchUpClock() {
  const real = __loop.realNow();
  __loop.now += Math.max(0, real - (__loop.pacedSince ?? __loop.lastWall));
  if (__loop.pacedSince !== null) __loop.pacedSince = real;
  __loop.lastWall = real;
}
// A test or hook starts: the time before it does not count for its own timeout.
function __startClockHere() {
  __catchUpClock();
  __loop.lastWall = __loop.realNow();
}
// The wall time since the last turn; none on a paced turn, where __followRealClock counts it.
function __wallSinceLastTurn() {
  const wall = __loop.realNow();
  const delta = Math.max(0, wall - __loop.lastWall);
  __loop.lastWall = wall;
  return __loop.paced ? 0 : delta;
}
__loop.stepMacro = function () {
  __loop.ticks++;
  const wallDelta = __wallSinceLastTurn();
  __dropStaleTimers();
  const m = __loop.macro.first();
  const it = __loop.internal.first();
  const pick = __stepMacroPick(m, it);
  if (!pick) return false;
  const followed = __followRealClock();
  // The clock is the real time plus the waits it jumps over. The work since the last turn counts
  // first, so a chain of short timers cannot hold up the timers already due; only what is then
  // left of the wait is a jump.
  __loop.now += wallDelta;
  if (__stepReady()) return true;
  const wait = Math.max(0, pick.due - __loop.now);
  if (followed && wait + pick.left() > 0) return true;
  __loop.waited += wait;
  // (what is left once that has counted)
  __loop.waited += pick.left();
  __firePicked(pick, m, it);
  return true;
};
// What a stream has to send off, a last write or its end. In Node it goes before the immediates of the
// same turn. What an immediate itself ends goes before those that are set after it.
__loop.toSend = new Map();
const __sendsSoon = (key, send) => { __loop.toSend.set(key, { send, after: __loop.inImmediate ? __loop.seq : 0 }); };
// One that makes the next one due does not hold up the immediates: they come after 8, as with libuv.
__loop.sentInRow = 0;
function __sendOff(before) {
  const due = __loop.sentInRow < 8 ? [...__loop.toSend].filter(([, { after }]) => after <= before) : [];
  __loop.sentInRow = due.length ? __loop.sentInRow + 1 : 0;
  for (const [key, { send }] of due) { __loop.toSend.delete(key); send(); }
  return due.length > 0;
}
function __firePicked({ useInternal }, timer, work) {
  if (useInternal) __fireInternalTimer(work);
  else __fireInPhase(timer);
}
function __fireInPhase(m) {
  if (m.immediate && __sendOff(m.seq)) return;
  if (!m.immediate) __loop.phase ??= { end: __loop.now, seq: __loop.seq };
  __fireMacroTimer(m);
}
const __isOfPhase = (timer, { end, seq }) => !timer.immediate && timer.due <= end && timer.seq < seq && __notReadyFor(timer) === 0;
// Timers due by `end` and set before `seq`, immediates set before `immediates`, work asked for before `work`.
const __readyNow = () => ({ end: __loop.now, seq: __loop.seq, immediates: __loop.seq, work: __loop.seq });
// What was ready at the last look at the handles: immediates, due timers and finished work. All of it
// runs before the next look, so a reply that has come since does not overtake it. The runtime's own timers that look at the handles
// are none of it.
function __nextReady() {
  const { ready } = __loop;
  if (!ready) return null;
  const timer = __readyTimer(ready), work = __readyWork(ready);
  const pick = __stepMacroPick(timer, work);
  if (!pick) __loop.ready = null;
  return pick && { timer, work, pick };
}
const __isPoller = (id) => __loop.pollers.some((poller) => poller() === id);
const __isHeldBack = (timer) => (timer.due <= __loop.ready.end && __notReadyFor(timer) > 0) || __isPoller(timer.id);
function __readyTimer({ end, seq, immediates }) {
  const timer = __loop.macro.firstBut(__isHeldBack);
  if (timer && !timer.immediate && timer.due <= end && timer.seq < seq) return timer;
  // (it can stand behind a timer that is not ready)
  const immediate = __loop.macro.firstImmediate();
  return immediate && immediate.seq < immediates ? immediate : undefined;
}
function __readyWork({ end, work }) {
  const first = __loop.internal.first();
  return first && first.due <= end && first.id < work ? first : undefined;
}
// Node tells finished work (a hash, a file) while it looks at its handles, so the immediates that its
// callbacks and promises have set come before the next look. New work does not: a chain of it would
// hold up the sockets. Nor does a timer of 0 ms that was set just now: Node's takes 1 ms.
function __takeFinished() {
  if (!__loop.finished) return;
  __loop.finished = false;
  if (__loop.ready) __loop.ready.immediates = __loop.seq;
  else __loop.ready = { ...__readyNow(), end: __loop.now - 1, work: 0 };
}
globalThis.__ttFinished = () => { __loop.finished = true; };
// A timer that looks at the handles: what their callbacks have made ready comes before the next look.
const __lookingAt = (poll) => () => {
  poll();
  __ttLooked();
};
globalThis.__ttLooked = () => {
  __catchUpClock();
  __loop.ready = __readyNow();
};
function __stepReady() {
  // (a turn that goes on with due timers has not asked for it yet)
  if (__loop.ready) __takeFinished();
  __loop.ready ??= __readyNow();
  __loop.finished = false;
  const next = __nextReady();
  if (!next) return false;
  __firePicked(next.pick, next.timer, next.work);
  return true;
}
// Node runs all the timers that are due before it looks at its handles again. True while one is left of
// those that were set and due when the first of them ran; one set since waits for the next round, and
// so does one whose whole delay is not over yet: the loop then sleeps for it.
// The same goes for the rest that was ready, see __nextReady.
globalThis.__ttTimerPhase = () => {
  const { phase } = __loop;
  if (__loop.handing.length) return true;
  __dropStaleTimers();
  const next = phase && __loop.macro.first();
  if (next && __isOfPhase(next, phase)) return true;
  __loop.phase = null;
  __takeFinished();
  return __nextReady() !== null;
};
// Fake mode: advance the fake clock, firing the fake timers in order (synchronous).
// sinon's tick: every timer due in the range runs, also when one throws; the first error is
// rethrown once the clock reached the target (turbo-test#177)
__loop.advance = (ms) => __whileTicking(() => {
  __dropStaleTimers();
  const target = __loop.fnow + Math.max(0, ms | 0);
  __loop.drainFakeJobs();
  let guard = 0;
  let first = null;
  while (guard++ < 1e6) {
    const next = __dueSorted(target)[0];
    if (!next) break;
    try { __fireFake(next); } catch (e) { if (!first) first = { e }; }
    __loop.drainFakeJobs();
  }
  __loop.fnow = target;
  if (first) throw first.e;
});
// sinon's tickAsync: a real macrotask before the first timer and after each one, so the
// promise callbacks a timer starts run (and may set timers due within the range)
__loop.advanceAsync = async function (ms) {
  await __realTick();
  __dropStaleTimers();
  const target = __loop.fnow + Math.max(0, ms | 0);
  __loop.duringTick = true;
  try { await __advanceTo(target); } finally { __loop.duringTick = false; }
};
async function __advanceTo(target) {
  __loop.drainFakeJobs();
  let guard = 0;
  let first = null;
  while (guard++ < 1e6) {
    const next = __dueSorted(target)[0];
    if (!next) break;
    try { __fireFake(next); } catch (e) { if (!first) first = { e }; }
    await __realTick();
    __loop.drainFakeJobs();
  }
  __loop.fnow = Math.max(__loop.fnow, target);
  if (first) throw first.e;
}
// sinon's runAll / runAllAsync: fire the earliest timer until none is left, at most `loopLimit`
// of them (vitest's default 10000, `useFakeTimers({ loopLimit })`): a timer chain or an
// interval that never ends aborts (turbo-test#172)
__loop.loopLimit = 10000;
const __loopLimitError = () => new Error(`Aborting after running ${__loop.loopLimit} timers, assuming an infinite loop!`);
__loop.runAll = function () {
  __dropStaleTimers();
  __loop.drainFakeJobs();
  for (let i = 0; i < __loop.loopLimit; i++) {
    if (!__loop.fmacro.length) return;
    __fireFakeAndJobs(__loop.fmacro.sort(__byDue)[0]);
  }
  if (__loop.fmacro.length) throw __loopLimitError();
};
__loop.runAllAsync = async function () {
  for (let i = 0; i < __loop.loopLimit; i++) {
    await __realTick();
    __dropStaleTimers();
    __loop.drainFakeJobs();
    if (!__loop.fmacro.length) return;
    __fireFakeAndJobs(__loop.fmacro.sort(__byDue)[0]);
  }
  await __realTick();
  if (__loop.fmacro.length) throw __loopLimitError();
};
// sinon's runToLast: tick to the latest timer pending now — every timer due up to it runs,
// intervals and timers set on the way included (turbo-test#177)
__loop.runOnlyPending = function () {
  const last = __loop.fmacro.slice().sort(__byDue).pop();
  if (last) __loop.advance(last.due - __loop.fnow);
  else __loop.drainFakeJobs();
};
// sinon's runToLastAsync: tickAsync to the latest timer pending now
__loop.runOnlyPendingAsync = async function () {
  await __realTick();
  const last = __loop.fmacro.slice().sort(__byDue).pop();
  if (last) await __loop.advanceAsync(last.due - __loop.fnow);
  else __loop.drainFakeJobs();
};
// sinon's next() (+ vitest's tick(0)): the fake clock moves to the earliest fake timer and
// fires every timer due then
// (next() throws the timer's error before tick(0) runs the others)
__loop.toNext = function () {
  __loop.drainFakeJobs();
  const n = __loop.fmacro.slice().sort(__byDue)[0];
  if (!n) return;
  __fireFakeAndJobs(n);
  __loop.advance(0);
};
__loop.toNextAsync = async function () {
  await __realTick();
  const n = __loop.fmacro.slice().sort(__byDue)[0];
  if (!n) { await __loop.advanceAsync(0); return; }
  let err = null;
  try { __whileTicking(() => __fireFake(n)); } catch (e) { err = { e }; }
  await __realTick();
  if (err) throw err.e;
  __loop.advance(0);
};
// drop the fake clock's timers (useRealTimers / a fresh useFakeTimers: sinon's uninstall)
__loop.dropFake = function (jobs = true) { __loop.fmacro = []; if (jobs) { __loop.fjobs = []; __loop.fjobHead = 0; } };
// sinon's runToFrame: to the next 16ms frame since the clock was installed
__loop.toFrame = function () {
  const since = __loop.systemTime + __loop.fnow - __loop.epoch0;
  __loop.advance(16 - (((since % 16) + 16) % 16));
};

// timer globals (bare V8 has none). `fake` picks the clock: vi.useFakeTimers swaps the globals
// for the fake-clock set and useRealTimers puts the real ones back (sinon's hijack /
// uninstall), so a reference taken before (node:timers, a library's captured setImmediate)
// stays on the real clock, as in vitest (turbo-test#168).
// zeroDelayTimers (on by default; --no-zero-delay-timers, TURBO_ZERO_DELAY_TIMERS=0 or
// `test.zeroDelayTimers: false` turn it off): a real timer's delay below 1 ms stays 0 ms of the
// clock, as in turbo-test 0.4.2 (faster for timer-heavy suites), but keeps the order of Node's
// 1 ms timer (turbo-test#237). Off, it is Node's 1 ms clamp (turbo-test#212).
let __ttZeroDelay = true;
const __nodeDelay = (d) => { const n = Number(d); return n >= 1 && n <= 2147483647 ? n : __ttZeroDelay ? 0 : 1; };
// a real timer zeroDelayTimers took below Node's 1 ms clamp: it keeps Node's order (__schedule)
const __clamped = (d) => __ttZeroDelay && !(Number(d) >= 1 && Number(d) <= 2147483647);
// Node-style timer handles (turbo-test returns what Node returns from the timer functions: a
// Timeout or an Immediate, Node >= 12.19 / 14.9 for the numeric id, all of it in Node 22 LTS):
// in every environment, as under Vitest, whose jsdom and happy-dom keep Node's timers on the global
// (the runner's own timers and requestAnimationFrame keep numeric ids).
// ref()/unref()/hasRef() only keep the flag: a test run does not stay alive for a timer the way a
// Node process does, so unref() never changes whether or when a callback fires.
const __handleSpecs = new WeakMap();
const [__Timeout, __Immediate] = (() => {
  class Handle {
    constructor(spec) { __handleSpecs.set(this, spec); }
    ref() { __handleSpecs.get(this).ref = true; return this; }
    unref() { __handleSpecs.get(this).ref = false; return this; }
    hasRef() { return __handleSpecs.get(this).ref; }
  }
  // `_onTimeout` and `_onImmediate` have the names of Node's fields. No two timers share the function,
  // so no two handles are equal, which an assertion about one of them needs.
  class Timeout extends Handle {
    constructor(spec) { super(spec); this._onTimeout = spec.cb; }
    // restarts the timer with the same delay
    refresh() { __refreshTimer(__handleSpecs.get(this)); return this; }
    close() { __cancelTimer(this); return this; }
    [Symbol.toPrimitive]() { return __handleSpecs.get(this).id; }
  }
  class Immediate extends Handle {
    constructor(spec) { super(spec); this._onImmediate = spec.cb; }
  }
  if (Symbol.dispose) {
    Timeout.prototype[Symbol.dispose] = function () { __cancelTimer(this); };
    Immediate.prototype[Symbol.dispose] = Timeout.prototype[Symbol.dispose];
  }
  return [Timeout, Immediate];
})();
// refresh() re-arms the same timer (same id, callback and async resource) with a new order, as Node
// and @sinonjs/fake-timers do: also one that already fired, or from inside its own callback. It
// never goes through __clearTimer, which the async hooks wrap to destroy the resource. One that was
// cleared stays so in Node; @sinonjs/fake-timers starts it again.
// (a fake clock that has ended runs nothing more; a real timer that a loaded package keeps works in the next file)
const __isOver = (s) => (s.fake ? s.clock !== __loop.fakeClock : s.cleared);
function __refreshTimer(s) {
  if (__isOver(s)) return;
  s.renew?.();
  if (s.fake) __loop.fmacro = __loop.fmacro.filter((t) => t.id !== s.id);
  else __loop.macro.remove(__loop.macro.withId(s.id));
  __arm(s);
}
// clearTimeout and the others: they take the handle, or its id as a number or a string
function __cancelTimer(x) {
  const handle = __isTimerObject(x) ? __handleSpecs.get(x) : undefined;
  if (handle) { handle.cleared = true; __clearTimer(handle.id); return; }
  const id = typeof x === 'string' ? Number(x) : x;
  if (typeof id === 'number') __cancelTimerById(id);
}
function __cancelTimerById(id) {
  // (the one that runs now can still be refreshed)
  const known = __loop.firing?.id === id ? __loop.firing : __loop.macro.withId(id);
  if (known) known.spec.cleared = true;
  __clearTimer(id);
}
// Node leaves a timer alone that is cleared as one of the other kind (an immediate, or not); the fake
// clock (sinon) refuses it.
// (an immediate has no id that a test can know)
function __clearsTimer(immediate) {
  return (x) => { if (!__isTimerObject(x) ? !immediate : (x instanceof __Immediate) === immediate) __cancelTimer(x); };
}
const __isTimerObject = (x) => x !== null && typeof x === 'object';
function __waitingFakeTimer(x) {
  if (__loop.legacyJobs) return undefined;
  const id = Number(__isTimerObject(x) ? __handleSpecs.get(x)?.id : x);
  return __loop.fmacro.find((timer) => timer.id === id);
}
function __fakeTimerMaker({ immediate, interval }) {
  if (immediate) return 'setImmediate';
  return interval == null ? 'setTimeout' : 'setInterval';
}
function __clearsFakeTimer(immediate, name) {
  return (x) => {
    const timer = __waitingFakeTimer(x);
    if (timer && Boolean(timer.immediate) !== immediate) {
      throw new Error(`Cannot clear timer: timer created with ${__fakeTimerMaker(timer)}() but cleared with ${name}()`);
    }
    __cancelTimer(x);
  };
}
function __requireFakeCallback(callback) {
  if (callback === undefined) throw new Error('Callback must be provided to timer calls');
  if (typeof callback !== 'function') throw new TypeError(`[ERR_INVALID_CALLBACK]: Callback must be a function. Received ${callback} of type ${typeof callback}`);
}
const __timerApply = Reflect.apply;
function __timerFns(fake, handles) {
  const out = (spec, Handle) => (handles ? new Handle(spec) : spec.id);
  const clears = fake ? __clearsFakeTimer : handles ? __clearsTimer : () => __cancelTimer;
  const requires = fake ? __requireFakeCallback : __requireCallback;
  // Node calls a callback with its handle as `this`, the fake clock (sinon) without one
  const start = (Handle, cb, a, ...how) => {
    requires(cb);
    if (fake || !handles) return out(__newTimer(() => cb(...a), ...how), Handle);
    const handle = out(__newTimer(() => __timerApply(cb, handle, a), ...how), Handle);
    return handle;
  };
  return {
    // Node makes a real timer's delay below 1 ms (0, NaN, negative) 1 ms, so a setImmediate or a
    // MessageChannel message queued after a setTimeout(fn, 0) runs first (turbo-test#212); that
    // clamp applies with zeroDelayTimers off (above). The fake clock (sinon) keeps 0
    setTimeout: (cb, d, ...a) => start(__Timeout, cb, a, fake ? d : __nodeDelay(d), null, fake, false, !fake && __clamped(d)),
    setInterval: (cb, d, ...a) => start(__Timeout, cb, a, fake ? d : __nodeDelay(d), Math.max(1, d | 0), fake, false, !fake && __clamped(d)),
    setImmediate: (cb, ...a) => start(__Immediate, cb, a, 0, null, fake, true),
    clearTimeout: clears(false, 'clearTimeout'),
    clearInterval: clears(false, 'clearInterval'),
    clearImmediate: clears(true, 'clearImmediate'),
  };
}
// the runner's own timers (numeric ids), the global and node:timers ones, and the fake clock's
const __realTimers = __timerFns(false, false);
const __globalTimers = __timerFns(false, true);
const __fakeTimers = __timerFns(true, true);
// @testing-library's jestFakeTimersAreEnabled() checks `setTimeout.clock` (sinon sets it on
// every faked function)
for (const k of Object.keys(__fakeTimers)) __fakeTimers[k].clock = __loop;
function __installTimers(set) {
  for (const k of Object.keys(set)) globalThis[k] = set[k];
}
__installTimers(__globalTimers);
// for the runner: the real clock, whatever a test does to the globals
Object.defineProperty(globalThis, '__ttSetImmediate', { value: __realTimers.setImmediate });
// Fake `process.hrtime` / `performance` (turbo-test#172): sinon's, counting the fake clock's
// time since install (setSystemTime does not move them).
function __fakeHrtime(prev) { return __hrtimeOf(__loop.fnow - __loop.fstart, prev); }
__fakeHrtime.bigint = () => { const [s, n] = __fakeHrtime(); return BigInt(s) * 1000000000n + BigInt(n); };
__fakeHrtime.clock = __loop;
// sinon's fake performance: `now()` on the fake clock, `timeOrigin` the clock's start, the other
// methods no-ops (`getEntries*` return [], `mark` / `measure` a bare entry)
function __collectPerfMethodNames(real) {
  const names = new Set();
  for (let o = real; o && o !== Object.prototype; o = Object.getPrototypeOf(o)) {
    for (const k of Object.getOwnPropertyNames(o)) names.add(k);
  }
  names.delete('constructor');
  names.delete('now');
  return names;
}
function __stubPerfMethod(real, k) {
  let v;
  try { v = real[k]; } catch (e) { return null; }
  if (typeof v !== 'function') return null;
  return k.indexOf('getEntries') === 0 ? () => [] : () => {};
}
function __fakePerformance(real) {
  const perf = Object.create(null);
  for (const k of __collectPerfMethodNames(real)) {
    const stub = __stubPerfMethod(real, k);
    if (stub) perf[k] = stub;
  }
  const entry = (name, entryType, startTime, duration) => ({ name, entryType, startTime, duration, toJSON() { return { name, entryType, startTime, duration }; } });
  perf.mark = (name) => entry(name, 'mark', 0, 0);
  perf.measure = (name) => entry(name, 'measure', 0, 100);
  perf.now = () => { const [s, n] = __fakeHrtime(); return s * 1000 + n / 1e6; };
  perf.timeOrigin = __loop.epoch0;
  return perf;
}
// vitest's default `toFake`: every timer @sinonjs/fake-timers knows but nextTick and
// queueMicrotask (requestAnimationFrame & co. and Intl are not faked here)
const __TO_FAKE = ['setTimeout', 'clearTimeout', 'setImmediate', 'clearImmediate', 'setInterval', 'clearInterval', 'Date', 'hrtime', 'performance', 'Intl', 'Temporal'];
const __epochOf = (t) => (t == null ? 0 : typeof t === 'number' ? t : t instanceof __loop.RealDate || (t && typeof t.getTime === 'function') ? t.getTime() : Number(t) || 0);
// vitest's runtime config, as far as the runtime reads it (vi.setConfig / vi.resetConfig):
// `fakeTimers` is vitest's default (`loopLimit: 10_000`, `shouldClearNativeTimers`) under the
// project's `test.fakeTimers` (turbo-test#180); `clearMocks` / `mockReset` / `restoreMocks` /
// `unstubEnvs` / `unstubGlobals` undo mocks and stubs before each test (turbo-test#183). The
// runner applies the project's config per file (__ttApplyConfig).
const __ttConfigDefaults = () => ({ expect: {}, dangerouslyIgnoreUnhandledErrors: false, fakeTimers: { loopLimit: 10000, shouldClearNativeTimers: true }, get clearMocks() { return !globalThis.__ttJestProject; }, set clearMocks(value) { Object.defineProperty(this, 'clearMocks', {value,writable:true,enumerable:true,configurable:true}); }, mockReset: false, restoreMocks: false, unstubEnvs: false, unstubGlobals: false });
let __ttConfig = __ttConfigDefaults();
let __ttConfigSaved = null;
// An explicit `globals: false` hides Vitest's globals from the file: the runtime uses these.
const __GLOBAL_APIS = ['suite', 'test', 'describe', 'it', 'chai', 'expect', 'assert', 'expectTypeOf', 'assertType', 'vitest', 'vi', 'beforeAll', 'afterAll', 'beforeEach', 'afterEach', 'onTestFinished', 'onTestFailed', 'aroundEach', 'aroundAll', 'jest'];
let __hiddenApis = null;
const __vi = () => __hiddenApis?.vi ?? globalThis.vi;
const __expect = () => __hiddenApis?.expect ?? globalThis.expect;
globalThis.__ttVi = __vi;
globalThis.__ttExpect = __expect;
globalThis.__ttHideGlobals = () => {
  __hiddenApis ??= { vi: globalThis.vi, expect: globalThis.expect };
  for (const name of __GLOBAL_APIS) delete globalThis[name];
};
// Under isolate reuse the worker's config once its setup files ran (__ttCaptureConfigBaseline):
// vitest `isolate: false` re-runs the setup files per file, so their vi.setConfig holds for each.
let __ttConfigBaseline = null;
const __ttCloneConfig = (c) => Object.assign({}, c, { fakeTimers: Object.assign({}, c.fakeTimers) });
globalThis.__ttCaptureConfigBaseline = () => {
  __ttConfigBaseline = { config: __ttCloneConfig(__ttConfig), saved: __ttConfigSaved && __ttCloneConfig(__ttConfigSaved), zero: __ttZeroDelay };
};
function __ttApplyJestFields(cfg) {
  const { jestFakeTimers, jestAutomock, jestTestTimeout } = cfg;
  __jestApplyConfig(jestFakeTimers);
  if (jestAutomock === true) __ttAutomockOn = true;
  if (typeof jestTestTimeout === 'number' && globalThis.__TT_DEFAULT_TIMEOUT === undefined) globalThis.__TT_DEFAULT_TIMEOUT = jestTestTimeout;
}
globalThis.__ttApplyConfig = (cfg) => {
  if (!cfg || typeof cfg !== 'object') return;
  const { fakeTimers, zeroDelayTimers, jestFakeTimers, jestAutomock, jestTestTimeout, limits, ...rest } = cfg;
  // (`testTimeout`, `hookTimeout` and `maxConcurrency` of the file's project; a flag wins)
  globalThis.__ttLimits = limits;
  __ttApplyJestFields(cfg);
  if (typeof zeroDelayTimers === 'boolean') __ttZeroDelay = zeroDelayTimers;
  if (fakeTimers && typeof fakeTimers === 'object') __ttConfig.fakeTimers = Object.assign(__ttConfigDefaults().fakeTimers, fakeTimers);
  Object.assign(__ttConfig, rest);
  // the pattern of the project of this file, not of the one before
  __tt._np = undefined;
};
// jest setupFiles pre-framework phase (turbo-test#344): temporarily hide test globals so
// typeof expect === 'undefined' during setupFiles, matching Jest's two-phase lifecycle.
let __hiddenFramework;
globalThis.__ttHideFramework = () => {
  __hiddenFramework = {};
  for (const k of ['expect', 'test', 'it', 'describe', 'beforeAll', 'afterAll', 'beforeEach', 'afterEach']) {
    if (k in globalThis) { __hiddenFramework[k] = globalThis[k]; delete globalThis[k]; }
  }
};
globalThis.__ttRestoreFramework = () => {
  if (__hiddenFramework) { Object.assign(globalThis, __hiddenFramework); __hiddenFramework = undefined; }
};
// vitest's clearModuleMocks (onBeforeTryTask): before each attempt of a test, its beforeEach too
function __clearModuleMocks() {
  const vi = __vi();
  if (__ttConfig.restoreMocks) vi.restoreAllMocks();
  if (__ttConfig.mockReset) vi.resetAllMocks();
  if (__ttConfig.clearMocks) vi.clearAllMocks();
  if (__ttConfig.unstubEnvs) vi.unstubAllEnvs();
  if (__ttConfig.unstubGlobals) vi.unstubAllGlobals();
}
// vi.useFakeTimers(config): a fresh fake clock (sinon's install with vitest's `now: Date.now()`);
// a config without `loopLimit` (vi.setConfig replaced the default one) gets sinon's 1000
// Vitest fakes every timer @sinonjs/fake-timers finds on the global but nextTick and
// queueMicrotask: under a DOM environment that includes the frame and idle callbacks.
const __FRAME_TIMERS = ['requestAnimationFrame', 'cancelAnimationFrame', 'requestIdleCallback', 'cancelIdleCallback'];
function __fakeToFake(c) {
  const defaults = __TO_FAKE.concat(__FRAME_TIMERS.filter((name) => typeof globalThis[name] === 'function'));
  const selected = Array.isArray(c.toFake) && c.toFake.length ? c.toFake : defaults;
  const excluded = new Set(c.toNotFake || []);
  return selected.filter(name => !excluded.has(name));
}
function __fakeStart(c) {
  return c.now !== undefined ? __epochOf(c.now) : globalThis.Date.now();
}
function __applyFakeDate() {
  if (__loop.faked.has('Date')) __installFakeDate();
  else __restoreDate();
}
function __saveRealTimers() {
  const saved = {};
  for (const k of Object.keys(__fakeTimers)) {
    saved[k] = Object.getOwnPropertyDescriptor(globalThis, k);
  }
  __loop.savedTimers = saved;
}
function __restoreSavedTimers() {
  const saved = __loop.savedTimers;
  if (!saved) return;
  for (const k of Object.keys(__fakeTimers)) {
    const desc = saved[k];
    if (desc) Object.defineProperty(globalThis, k, desc);
    else globalThis[k] = __globalTimers[k];
  }
  __loop.savedTimers = null;
}
function __installFake(cfg) {
  const c = Object.assign({}, cfg || {});
  const start = __fakeStart(c);
  if (__loop.fake) __uninstallFake();
  __saveRealTimers();
  __loop.dateMocked = false;
  __loop.fake = true;
  __loop.duringTick = false;
  __loop.faked = new Set(__fakeToFake(c));
  __loop.loopLimit = c.loopLimit || 1000;
  __loop.systemTime = start - __loop.fnow;
  __loop.fstart = __loop.fnow;
  __loop.epoch0 = start;
  __applyFakeDate();
  if (__loop.faked.has('Temporal')) __v5InstallTemporal();
  __swapFakeTimers();
  __installFakeFrames();
  __installFakeJobs();
  __installFakeIntl();
  __installFakeClocks();
  // shouldAdvanceTime: a real-clock interval ticks the fake clock by advanceTimeDelta (20ms)
  if (c.shouldAdvanceTime === true) __setTickMode('interval', c.advanceTimeDelta);
}
function __swapFakeTimers() {
  for (const k of Object.keys(__fakeTimers)) {
    if (__loop.faked.has(k)) {
      globalThis[k] = __fakeTimers[k];
    } else if (__loop.savedTimers && __loop.savedTimers[k]) {
      Object.defineProperty(globalThis, k, __loop.savedTimers[k]);
    } else {
      globalThis[k] = __globalTimers[k];
    }
  }
}
// sinon's fake requestAnimationFrame / requestIdleCallback (and their cancels): frames at the
// next 16 ms boundary since install, called with the fake performance.now(); an idle callback
// runs after 0 ms, or 50 ms while other fake timers are pending (capped by options.timeout).
function __installFakeFrames() {
  __loop.realFrames = {};
  const fake = {
    requestAnimationFrame: (cb) => Number(__schedule(() => cb((__loop.fnow - __loop.fstart)), 16 - ((__loop.fnow - __loop.fstart) % 16), null, true, false)),
    cancelAnimationFrame: (id) => __clearTimer(id),
    requestIdleCallback: (cb, options) => {
      const idle = __loop.fmacro.length > 0 ? 50 : 0;
      const delay = options && options.timeout ? Math.min(options.timeout, idle) : idle;
      return Number(__schedule(() => cb({ didTimeout: false, timeRemaining: () => 0 }), delay, null, true, false));
    },
    cancelIdleCallback: (id) => __clearTimer(id),
  };
  for (const name of __FRAME_TIMERS) {
    if (!__loop.faked.has(name)) continue;
    __loop.realFrames[name] = Object.getOwnPropertyDescriptor(globalThis, name);
    Object.defineProperty(globalThis, name, { value: fake[name], writable: true, configurable: true, enumerable: true });
  }
}
function __restoreFakeFrames() {
  for (const [name, descriptor] of Object.entries(__loop.realFrames || {})) {
    if (descriptor) Object.defineProperty(globalThis, name, descriptor);
    else delete globalThis[name];
  }
  __loop.realFrames = null;
}
// the faked performance / process.hrtime of __installFake
// sinon's Intl, of the real one whatever a test has put in its place: a DateTimeFormat that is given
// no date formats the fake time.
const __realIntl = Object.defineProperties({}, Object.getOwnPropertyDescriptors(globalThis.Intl)); // (a spy of a test goes into the global one)
function __fakeIntl() {
  const real = __realIntl;
  const fake = {};
  for (const name of Object.getOwnPropertyNames(real)) fake[name] = real[name];
  fake.DateTimeFormat = function (...args) {
    const formatter = new real.DateTimeFormat(...args);
    const own = {};
    for (const name of ['formatRange', 'formatRangeToParts', 'resolvedOptions']) own[name] = formatter[name].bind(formatter);
    for (const name of ['format', 'formatToParts']) own[name] = (date) => formatter[name](date || (__loop.systemTime + __loop.fnow));
    return own;
  };
  fake.DateTimeFormat.prototype = Object.create(real.DateTimeFormat.prototype);
  fake.DateTimeFormat.supportedLocalesOf = real.DateTimeFormat.supportedLocalesOf;
  return fake;
}
function __installFakeIntl() {
  if (!__loop.faked.has('Intl')) return;
  __loop.realIntl = Object.getOwnPropertyDescriptor(globalThis, 'Intl');
  globalThis.Intl = __fakeIntl();
}
function __restoreFakeIntl() {
  if (__loop.realIntl) Object.defineProperty(globalThis, 'Intl', __loop.realIntl);
  __loop.realIntl = null;
}
function __installFakeClocks() {
  if (__loop.faked.has('performance') && globalThis.performance) {
    __loop.realPerf = Object.getOwnPropertyDescriptor(globalThis, 'performance');
    Object.defineProperty(globalThis, 'performance', { value: __fakePerformance(globalThis.performance), writable: true, configurable: true, enumerable: !!(__loop.realPerf && __loop.realPerf.enumerable) });
  }
  if (__loop.faked.has('hrtime') && globalThis.process && typeof globalThis.process.hrtime === 'function') {
    __loop.realHrtime = globalThis.process.hrtime;
    globalThis.process.hrtime = __fakeHrtime;
  }
}
// sinon's setTickMode (vi.setTimerTickMode, shouldAdvanceTime): 'interval' is a real-clock
// interval moving the fake clock by `delta` (20ms) each time; 'nextAsync' fires the next fake
// timer after each real macrotask until the mode changes; 'manual' stops both
function __setTickMode(mode, delta) {
  if (mode === __loop.tickMode && delta === __loop.tickDelta) return;
  if (__loop.advanceId != null) { __realTimers.clearInterval(__loop.advanceId); __loop.advanceId = null; }
  const counter = ++__loop.tickCounter;
  __loop.tickMode = mode;
  __loop.tickDelta = delta;
  if (mode === 'interval') {
    const d = delta || 20;
    __loop.advanceId = __realTimers.setInterval(() => __loop.advance(d), d);
  } else if (mode === 'nextAsync') {
    (async () => {
      while (__loop.tickCounter === counter) {
        await __realTick();
        await __realTick();
        if (__loop.tickCounter !== counter) return;
        __automaticFakeStep();
      }
    })();
  }
}
// sinon's uninstall: the real functions back, the fake clock's pending timers dropped
function __uninstallFake() {
  const wasFake = __loop.fake;
  __v5RestoreTemporal();
  __loop.fake = false;
  __loop.fakeClock++;
  __loop.duringTick = false;
  __loop.dateMocked = false;
  __loop.dropFake();
  __restoreFakeJobs();
  __restoreFakeFrames();
  __restoreDate();
  if (wasFake) __restoreSavedTimers();
  __restoreFakeIntl();
  if (__loop.realPerf) { Object.defineProperty(globalThis, 'performance', __loop.realPerf); __loop.realPerf = null; }
  if (__loop.realHrtime) { globalThis.process.hrtime = __loop.realHrtime; __loop.realHrtime = null; }
  __setTickMode('manual');
  __loop.loopLimit = 10000;
}
// vitest's _checkFakeTimers (turbo-test#171)
function __checkFake() {
  if (!__loop.fake) throw new Error('A function to advance timers was called but the timers APIs are not mocked. Call `vi.useFakeTimers()` in the test file first.');
}
if (typeof globalThis.queueMicrotask !== 'function') {
  globalThis.queueMicrotask = function queueMicrotask(callback) {
    __requireCallback(callback);
    Promise.resolve().then(callback);
  };
}

const __realJobs = { nextTick: process.nextTick, queueMicrotask: globalThis.queueMicrotask };
// Date faking
// The body of the runner's Date constructors (the virtual and the fake one): called, the clock's
// time as a string; under `new`, a real Date built for new.target (Reflect.construct), so a
// `class X extends Date` instance keeps X's prototype and methods (@date-fns/tz's TZDate:
// turbo-test#416); without arguments it holds the clock's time.
function __dateConstruct(Real, target, args, now) {
  if (!target) return new Real(now()).toString();
  return Reflect.construct(Real, args.length ? args : [now()], target);
}
function __installFakeDate() {
  const Real = __loop.RealDate;
  function FakeDate(...args) {
    return __dateConstruct(Real, new.target, args, () => __loop.systemTime + __loop.fnow);
  }
  Object.defineProperty(FakeDate, 'name', { value: 'Date', configurable: true });
  FakeDate.prototype = Real.prototype;
  FakeDate.now = () => __loop.systemTime + __loop.fnow;
  FakeDate.UTC = Real.UTC;
  FakeDate.parse = Real.parse;
  globalThis.Date = FakeDate;
}
// Default clock: a Date whose now() is the real wall clock plus the waits the drive loop jumped
// instead of sleeping (__loop.elapsed(), as performance.now / hrtime). So `const t=Date.now();
// await sleep(100); Date.now()-t` reports ~100 even though the sleep was skipped, time moves in
// synchronous code, and the clock is read live rather than from the cached snapshot (#447).
// Only `now()` and arg-less `new Date()` read it; `new Date(args)` and the prototype stay real.
// one VDate for the run: restoring the real Date gives back the same function, as Node's
let __vdate = null;
function __installVirtualDate() {
  if (__vdate) { globalThis.Date = __vdate; return; }
  const Real = __loop.RealDate;
  function VDate(...args) {
    return __dateConstruct(Real, new.target, args, () => __loop.elapsed());
  }
  Object.defineProperty(VDate, 'name', { value: 'Date', configurable: true });
  VDate.prototype = Real.prototype;
  VDate.now = () => __loop.elapsed();
  VDate.UTC = Real.UTC;
  VDate.parse = Real.parse;
  __vdate = VDate;
  globalThis.Date = VDate;
}
function __restoreDate() { __installVirtualDate(); }
__installVirtualDate();

// A vi.mock/doMock factory that threw (or rejected): the module is registered as this stand-in,
// and importing it throws the factory's error (vitest wraps it, with the cause; jest rethrows it
// as is) instead of silently falling back to the real module. The native loader asks
// __ttMockFactoryError(exports) on each import of a mocked path; any other access to the
// stand-in throws the same error.
const __ttMockErrors = new WeakMap();
globalThis.__ttFactoryError = (e) => new Error('[vitest] There was an error when mocking a module. If you are using "vi.mock" factory, '
  + 'make sure there are no top level variables inside, since this call is hoisted to top of the file. '
  + 'Read more: https://vitest.dev/api/vi.html#vi-mock Caused by: ' + String(e), { cause: e });
function __ttFactoryErrorMock(e, vitest) {
  const err = vitest ? globalThis.__ttFactoryError(e) : e;
  const stand = new Proxy({}, { get: (t, k) => { if (typeof k === 'symbol' || k === 'then') return undefined; throw err; } });
  __ttMockErrors.set(stand, err);
  return stand;
}
globalThis.__ttFactoryErrorMock = __ttFactoryErrorMock;
// A module's own hoisted vi.mock whose factory reads a binding still in its temporal dead zone
// (`const m = {...}` below the call: vitest hoists the call, but runs the factory on the first
// import, turbo-test#205): the module is registered as this stand-in, which runs the factory on
// its first use, as vitest does; a factory that still throws then throws vitest's error.
const __ttLazyMocks = new WeakMap();
function __ttLazyFactoryMock(run, vitest) {
  let done = false;
  let value;
  const resolve = () => {
    if (!done) {
      try { value = run(); } catch (e) { throw __ttMockErrors.get(__ttFactoryErrorMock(e, vitest)); }
      done = true;
    }
    return value;
  };
  const target = () => { const v = resolve(); return v !== null && typeof v === 'object' ? v : {}; };
  const lazy = new Proxy({}, {
    get: (_, k) => (typeof k === 'symbol' || k === 'then') && !done ? undefined : Reflect.get(target(), k),
    has: (_, k) => k in target(),
    ownKeys: () => { try { return Reflect.ownKeys(target()); } catch (e) { return []; } },
    getOwnPropertyDescriptor: (_, k) => {
      const d = Reflect.getOwnPropertyDescriptor(target(), k);
      return d && { ...d, configurable: true };
    },
    set: (_, k, v) => Reflect.set(target(), k, v),
    defineProperty: (_, k, d) => Reflect.defineProperty(target(), k, d),
    deleteProperty: (_, k) => Reflect.deleteProperty(target(), k),
  });
  __ttLazyMocks.set(__standIn(lazy), resolve);
  return lazy;
}
globalThis.__ttMockFactoryError = (m) => {
  const lazy = __ttLazyMocks.get(__ttStrictMocks.get(m)?.target ?? m);
  if (lazy) {
    try { lazy(); return undefined; } catch (e) { return e; }
  }
  return __ttMockErrors.get(m);
};

// await any async mock-factory results before the native loader drains them; a rejected factory
// registers the error stand-in
function __ttSettlePendingMock(m) {
  if (!m.exports || typeof m.exports.then !== 'function') return;
  return m.settled ||= __ttSettleMade(m); // (the queue and the end of the factory both ask)
}
async function __ttSettleMade(m) {
  try { m.exports = __ttStrictMock(await m.exports, m.key, m.spec, m.vitest !== false); }
  catch (e) {
    if (m.early?.factory && __ttEarlyReads.has(e)) __ttDeferMock(m.early);
    else m.exports = __ttFactoryErrorMock(e, m.vitest !== false);
  }
}
const __ttIsTooEarly = (e) => e instanceof ReferenceError && / before initialization$/.test(e.message);
// The errors of reading a variable of the file before the file has run.
const __ttEarlyReads = new WeakSet();
// (each on its own: one that never finishes holds up no other)
// Without one it has settled at the return: a module that loads from a promise job asks for this too,
// and no other job runs before that one ends.
// A factory of the prepass is waited for only where the file imports its module statically. The
// others are left running, for the import() that wants them: the test itself may have to let one go on.
globalThis.__resolvePendingMocks = () => {
  const needed = __ttNeededMocks.splice(0);
  // (one of the test file itself runs at the import: its variables are not there before)
  for (const key of needed) if (!__ttDeferredMocks.has(key) || __ttDeferredMocks.get(key).setup) __ttStartDeferred(key, true);
  const waiting = (globalThis.__pendingMocks || [])
    .filter((m) => typeof m.exports?.then === 'function' && (!m.early || needed.includes(m.early.making)));
  if (!waiting.length) return Promise.resolve();
  __ttNeededNow = needed;
  return Promise.all(waiting.map(__ttSettled)).finally(() => { __ttNeededNow = []; });
};
const __ttSettled = (m) => (m.early ? __ttAsyncFactories.get(m.early.making)?.done : __ttSettlePendingMock(m));
const __ttNeededMocks = [];
globalThis.__ttNeedMocksOf = (file) => {
  __ttNeededMocks.push(...globalThis.__ttMocksBelow(globalThis.__dirnameOf(file), file));
};
// The queue without what a module's own calls put there: a factory of the prepass stays.
globalThis.__ttDropOwnMocks = () => {
  globalThis.__pendingMocks = (globalThis.__pendingMocks || []).filter((m) => m.early);
};

// hooks for the Rust drive loop
globalThis.__drainNextTicks = () => __loop.drainNextTicks();
// Run one due macrotask (used while pumping the loop to resolve async vi.mock factories that
// `await import(...)` — dynamic imports can resolve across macrotask turns, not just microtasks).
globalThis.__hasNextTicks = () => __loop.nextTicks.length > 0;
globalThis.__stepMacro = () => __handOver() || __loop.stepMacro();
// ms until the earliest macrotask (user or internal) is due, -1 when none is queued: how long
// the Rust drive loop waits for native addon work before firing it
globalThis.__ttNextMacroDelay = () => __nextMacroDelay(() => false);
// The same without the timers that only look at handles: the drive loop waits for those itself.
// Each entry gives the id of such a timer.
__loop.pollers = [];
globalThis.__ttNextWait = () => {
  const ids = __loop.pollers.map((poller) => poller());
  return __nextMacroDelay((timer) => ids.includes(timer.id));
};
const __waitOfDue = (timer, due) => (timer?.due === due ? __notReadyFor(timer) : 0);
function __nextMacroDelay(skipped) {
  __dropStaleTimers();
  const timer = __loop.macro.firstBut(skipped);
  const due = Math.min(timer?.due ?? Infinity, __loop.internal.first()?.due ?? Infinity);
  if (due === Infinity) return -1;
  return due > __loop.now ? due - __loop.now : __waitOfDue(timer, due);
}

// ---- TextEncoder/TextDecoder (host globals; bare V8 has none) ----
// WHATWG Encoding, checked row by row against Node 26 (turbo-test#118): lone surrogates encode
// as U+FFFD, invalid UTF-8 decodes to U+FFFD per maximal subpart (or throws with `fatal`), a
// leading BOM is stripped unless `ignoreBOM`, `stream` keeps a partial sequence. TextDecoder's
// other encodings (turbo-test#119) decode natively through encoding_rs (src/text_decoder.rs).
const __codecError = (Ctor, code, msg) => { const e = new Ctor(msg); e.code = code; return e; };
// a UTF-8 lead byte's [continuation count, its code point bits, first continuation's bounds]
// (null: not a lead byte)
function __utf8Lead3(c) { return [2, c & 0xf, c === 0xe0 ? 0xa0 : 0x80, c === 0xed ? 0x9f : 0xbf]; }
function __utf8Lead4(c) { return [3, c & 0x7, c === 0xf0 ? 0x90 : 0x80, c === 0xf4 ? 0x8f : 0xbf]; }
function __utf8Lead(c) {
  if (c >= 0xc2 && c <= 0xdf) return [1, c & 0x1f, 0x80, 0xbf];
  if (c >= 0xe0 && c <= 0xef) return __utf8Lead3(c);
  if (c >= 0xf0 && c <= 0xf4) return __utf8Lead4(c);
  return null;
}
// a code point as its UTF-16 code units
function __utf16Units(cp, unit) {
  if (cp < 0x10000) { unit(cp); return; }
  cp -= 0x10000; unit(0xd800 + (cp >> 10)); unit(0xdc00 + (cp & 0x3ff));
}
// The one WHATWG UTF-8 decoder (turbo-test#121): b[start..end) (any indexable bytes) to a string,
// one U+FFFD per maximal invalid subpart (or `onBad()`'s throw, for `fatal`). With `stream`, an
// incomplete-but-valid sequence at the end is left undecoded; returns [string, where it starts].
// Consume UTF-8 continuation bytes after the lead. Returns [j, cp]: j is the position past the
// last accepted byte (equals end if we ran out mid-sequence), cp is the accumulated code point.
function __utf8ContRun(b, i, end, need, cp, lo, hi) {
  let j = i + 1;
  for (; j <= i + need && j < end; j++) {
    if (b[j] < lo || b[j] > hi) break;
    cp = (cp << 6) | (b[j] & 0x3f); lo = 0x80; hi = 0xbf;
  }
  return [j, cp];
}
function __utf8Run(b, start, end, stream, onBad) {
  const units = []; let out = '';
  const unit = (u) => { units.push(u); if (units.length >= 8192) { out += String.fromCharCode.apply(null, units); units.length = 0; } };
  const bad = () => { if (onBad) onBad(); unit(0xfffd); };
  let i = start;
  while (i < end) {
    const c = b[i];
    if (c < 0x80) { unit(c); i++; continue; }
    const lead = __utf8Lead(c);
    if (!lead) { bad(); i++; continue; }
    const [need, cp0, lo, hi] = lead;
    const [j, cp] = __utf8ContRun(b, i, end, need, cp0, lo, hi);
    if (j > i + need) __utf16Units(cp, unit);
    else if (j === end && stream) break; // valid so far: wait for more
    else bad(); // one U+FFFD for the maximal subpart b[i..j)
    i = j;
  }
  return [out + String.fromCharCode.apply(null, units), i];
}
// src/buffer_text.rs converts whole strings at once. It is not there yet while the startup snapshot
// is made: the loops serve until then.
const __textEncodings = { utf8: 0, latin1: 1, ascii: 2, utf16: 3, strictUtf8: 4, hex: 5, base64: 6 };
// Node's error for a text longer than V8's string limit (turbo-test#187)
const __textTooLong = () => __codecError(Error, 'ERR_STRING_TOO_LONG', 'Cannot create a string longer than 0x1fffffe8 characters');
function __bytesToText(bytes, encoding, loop) {
  if (!globalThis.__ttBytesToText) return loop(bytes);
  const text = globalThis.__ttBytesToText(bytes, encoding);
  if (text === undefined) throw __textTooLong();
  return text;
}
const __textToBytes = (text, encoding, limit, loop) =>
  globalThis.__ttTextToBytes ? globalThis.__ttTextToBytes(text, encoding, limit) : loop(text, limit);
// UTF-8 decode without BOM handling (Buffer#toString, querystring, URLSearchParams, StringDecoder);
// some callers have a plain array of bytes
const __utf8Loop = (b) => __utf8Run(b, 0, b.length, false, null)[0];
const __utf8Decode = (b) => (ArrayBuffer.isView(b) ? __bytesToText(b, __textEncodings.utf8, __utf8Loop) : __utf8Loop(b));
// Where the character starts that the next chunk has to complete (the length when there is none)
function __utf8Complete(b) {
  const tail = __utf8Tail(b);
  return tail ? __utf8Run(b, b.length - tail, b.length, true, null)[1] : b.length;
}
if (typeof globalThis.TextEncoder === 'undefined') {
  // Write one code point as `len` UTF-8 bytes into out starting at j; returns new j.
  const writeCp = (out, j, c, len) => {
    if (len === 1) { out[j++] = c; return j; }
    if (len === 2) { out[j++] = 0xc0 | (c >> 6); out[j++] = 0x80 | (c & 0x3f); return j; }
    if (len === 3) { out[j++] = 0xe0 | (c >> 12); out[j++] = 0x80 | ((c >> 6) & 0x3f); out[j++] = 0x80 | (c & 0x3f); return j; }
    out[j++] = 0xf0 | (c >> 18); out[j++] = 0x80 | ((c >> 12) & 0x3f); out[j++] = 0x80 | ((c >> 6) & 0x3f); out[j++] = 0x80 | (c & 0x3f); return j;
  };
  // Resolve a surrogate at s[i] to [codePoint, codeUnitsConsumed]: a lone surrogate becomes U+FFFD.
  const surrogateCp = (c, s, i, n) => {
    const d = c < 0xdc00 && i + 1 < n ? s.charCodeAt(i + 1) : 0;
    if (d >= 0xdc00 && d <= 0xdfff) return [0x10000 + ((c - 0xd800) << 10) + (d - 0xdc00), 2];
    return [0xfffd, 1];
  };
  const cpLen = (c) => c < 0x80 ? 1 : c < 0x800 ? 2 : c < 0x10000 ? 3 : 4;
  // UTF-8 bytes of s[i..] into out[j..] while they fit; returns [code units read, bytes written]
  const encodeTo = (s, out) => {
    const n = s.length; const max = out.length; let i = 0; let j = 0;
    while (i < n) {
      let c = s.charCodeAt(i); let units = 1;
      if (c >= 0xd800 && c <= 0xdfff) [c, units] = surrogateCp(c, s, i, n);
      const len = cpLen(c);
      if (j + len > max) break;
      j = writeCp(out, j, c, len);
      i += units;
    }
    return [i, j];
  };
  const encodeLoop = (s) => {
    const out = new Uint8Array(s.length * 3);
    return out.slice(0, encodeTo(s, out)[1]);
  };
  globalThis.TextEncoder = class TextEncoder {
    get encoding() { return 'utf-8'; }
    encode(input = '') {
      if (!(this instanceof TextEncoder)) throw new TypeError('Receiver must be an instance of class TextEncoder');
      return __textToBytes(`${input}`, __textEncodings.utf8, Infinity, encodeLoop);
    }
    encodeInto(src, dest) {
      if (!(this instanceof TextEncoder)) throw new TypeError('Receiver must be an instance of class TextEncoder');
      if (typeof src !== 'string') throw __codecError(TypeError, 'ERR_INVALID_ARG_TYPE', 'The "src" argument must be of type string');
      if (!(dest instanceof Uint8Array)) throw __codecError(TypeError, 'ERR_INVALID_ARG_TYPE', 'The "dest" argument must be an instance of Uint8Array');
      if (globalThis.__ttFastBytesEnabled) { const count = globalThis.__ttFastAscii(src, dest); if (count >= 0) return { read: count, written: count }; }
      const [read, written] = (globalThis.__ttEncodeInto || encodeTo)(src, dest);
      return { read, written };
    }
  };
  Object.defineProperty(globalThis.TextEncoder.prototype, Symbol.toStringTag, { value: 'TextEncoder', configurable: true });
}
if (typeof globalThis.TextDecoder === 'undefined') {
  const LABELS = ['unicode-1-1-utf-8', 'unicode11utf8', 'unicode20utf8', 'utf-8', 'utf8', 'x-unicode20utf8'];
  const abLen = Object.getOwnPropertyDescriptor(ArrayBuffer.prototype, 'byteLength').get;
  // SharedArrayBuffer is looked up per call: it may be installed after this file runs
  const sabLen = () => typeof SharedArrayBuffer === 'function' && Object.getOwnPropertyDescriptor(SharedArrayBuffer.prototype, 'byteLength').get;
  const isBuffer = (x, get) => { if (!get) return false; try { get.call(x); return true; } catch { return false; } };
  const bytesOf = (input) => {
    if (input === undefined) return new Uint8Array(0);
    if (ArrayBuffer.isView(input)) return new Uint8Array(input.buffer, input.byteOffset, input.byteLength);
    if (isBuffer(input, abLen) || isBuffer(input, sabLen())) return new Uint8Array(input);
    throw __codecError(TypeError, 'ERR_INVALID_ARG_TYPE', 'The "input" argument must be an instance of SharedArrayBuffer, ArrayBuffer or ArrayBufferView.');
  };
  const options = (o) => {
    if (o == null) return {};
    if (typeof o !== 'object' && typeof o !== 'function') throw __codecError(TypeError, 'ERR_INVALID_ARG_TYPE', 'The "options" argument must be of type object.');
    return o;
  };
  const state = new WeakMap();
  const self = (d) => {
    const st = state.get(d);
    if (!st) throw __codecError(TypeError, 'ERR_INVALID_THIS', 'Value of "this" must be of type TextDecoder');
    return st;
  };
  // Apply the per-stream BOM strip (once at the start of a stream unless `ignoreBOM`) and reset
  // `bomSeen` at end of stream — a partial sequence already became U+FFFD above.
  const stripBom = (st, out, stream) => {
    if (!st.ignoreBOM && !st.bomSeen && out.length > 0) {
      st.bomSeen = true;
      if (out.charCodeAt(0) === 0xfeff) out = out.slice(1);
    }
    if (!stream) st.bomSeen = false;
    return out;
  };
  // the UTF-8 decode of TextDecoder#decode: a pending partial sequence first, BOM per stream
  const decodeUtf8 = (st, b, stream) => {
    if (st.pending) { const m = new Uint8Array(st.pending.length + b.length); m.set(st.pending); m.set(b, st.pending.length); b = m; st.pending = null; }
    const fail = () => { st.pending = null; st.bomSeen = false; throw __codecError(TypeError, 'ERR_ENCODING_INVALID_ENCODED_DATA', 'The encoded data was not valid for encoding utf-8'); };
    const end = stream ? __utf8Complete(b) : b.length;
    const encoding = st.fatal ? __textEncodings.strictUtf8 : __textEncodings.utf8;
    const decoded = __bytesToText(b.subarray(0, end), encoding, (bytes) => __utf8Run(bytes, 0, end, false, st.fatal ? fail : null)[0]);
    if (decoded === null) fail();
    if (end < b.length) st.pending = b.slice(end);
    return stripBom(st, decoded, stream);
  };
  globalThis.TextDecoder = class TextDecoder {
    constructor(label = 'utf-8', opts = undefined) {
      const name = `${label}`.replace(/^[\t\n\f\r ]+|[\t\n\f\r ]+$/g, '').replace(/[A-Z]+/g, (c) => c.toLowerCase());
      // UTF-8 here; any other WHATWG label names its encoding natively (undefined: not a label)
      const encoding = LABELS.includes(name) ? 'utf-8' : globalThis.__ttTextEncoding(name);
      if (encoding === undefined) throw __codecError(RangeError, 'ERR_ENCODING_NOT_SUPPORTED', `The "${label}" encoding is not supported`);
      if (encoding === 'replacement') throw __codecError(RangeError, 'ERR_ENCODING_NOT_SUPPORTED', 'The "replacement" encoding is not supported');
      const o = options(opts);
      const id = encoding === 'utf-8' ? 0 : globalThis.__ttTextDecoderId();
      state.set(this, { encoding, id, fatal: !!o.fatal, ignoreBOM: !!o.ignoreBOM, pending: null, bomSeen: false });
    }
    get encoding() { return self(this).encoding; }
    get fatal() { return self(this).fatal; }
    get ignoreBOM() { return self(this).ignoreBOM; }
    decode(input = undefined, opts = undefined) {
      const st = self(this);
      const b = bytesOf(input);
      const stream = !!options(opts).stream;
      if (st.id) {
        const text = globalThis.__ttTextDecode(st.id, st.encoding, st.ignoreBOM, st.fatal, stream, b);
        if (text === null) throw __codecError(TypeError, 'ERR_ENCODING_INVALID_ENCODED_DATA', `The encoded data was not valid for encoding ${st.encoding}`);
        if (text === undefined) throw __textTooLong();
        return text;
      }
      return decodeUtf8(st, b, stream);
    }
  };
  Object.defineProperty(globalThis.TextDecoder.prototype, Symbol.toStringTag, { value: 'TextDecoder', configurable: true });
}

// ---- Web platform globals (bare V8 lacks these) ----
// structuredClone refuses a URL and a URLSearchParams. The native half is not there yet when the
// startup snapshot is made, so the first object marks both classes.
const __copiedClasses = new Set();
// structuredClone copies the instances of `Class` with `copy`; the first instance marks the class
function __copiesItself(Class, copy) {
  if (__copiedClasses.has(Class) || !globalThis.__ttMarkUncloneable) return;
  __copiedClasses.add(Class);
  globalThis.__ttMarkUncloneable(Class.prototype, copy);
}
let __urlsMarked = false;
function __markUrlsUncloneable() {
  if (__urlsMarked || !globalThis.__ttMarkUncloneable) return;
  __urlsMarked = true;
  for (const { prototype } of [__nodeURL, __nodeURLSearchParams]) globalThis.__ttMarkUncloneable(prototype, true);
}
if (typeof globalThis.URLSearchParams === 'undefined') {
  // WHATWG URLSearchParams, checked row by row against Node 26 (turbo-test#117). Names and values
  // are USVStrings: String() (a Symbol throws TypeError), lone surrogates -> U+FFFD.
  const usv = (v) => {
    if (typeof v === 'symbol') throw new TypeError('Cannot convert a Symbol value to a string');
    return String(v).toWellFormed();
  };
  const need = (n, got, what) => { if (got < n) throw new TypeError(`The ${what} must be specified`); };
  // percent-decode (a `%` not followed by two hex digits stays as written), then UTF-8 decode.
  // Raw characters are whole UTF-8 sequences, so each run of %XX bytes decodes on its own.
  const pctDecode = (s) => s.replace(/(?:%[0-9A-Fa-f]{2})+/g, (run) => {
    const b = [];
    for (let i = 0; i < run.length; i += 3) b.push(parseInt(run.slice(i + 1, i + 3), 16));
    return __utf8Decode(b);
  });
  // application/x-www-form-urlencoded parser: pairs split on '&' (empty ones dropped), name and
  // value at the first '=', '+' is a space
  const parse = (s) => s.split('&').filter(Boolean).map((p) => {
    const i = p.indexOf('=');
    const dec = (x) => pctDecode(x.replace(/\+/g, ' '));
    return [dec(i < 0 ? p : p.slice(0, i)), dec(i < 0 ? '' : p.slice(i + 1))];
  });
  // form-urlencoded serializer: only ASCII alphanumerics and *-._ stay; space is '+'; everything
  // else is its UTF-8 bytes as %XX (encodeURIComponent also leaves !'()~, so those are escaped)
  const enc = (s) => encodeURIComponent(s)
    .replace(/[!'()~]/g, (c) => '%' + c.charCodeAt(0).toString(16).toUpperCase()).replace(/%20/g, '+');
  const IterProto = Object.create(Object.getPrototypeOf(Object.getPrototypeOf([][Symbol.iterator]())));
  // live, index-based iterator over the list (as Node's): pairs added later are still visited
  Object.defineProperties(IterProto, {
    next: {
      value: function next() {
        const list = this._p._;
        if (this._i >= list.length) return { done: true, value: undefined };
        const [k, v] = list[this._i++];
        return { done: false, value: this._k === 'keys' ? k : this._k === 'values' ? v : [k, v] };
      },
      writable: true, configurable: true,
    },
    [Symbol.toStringTag]: { value: 'URLSearchParams Iterator', configurable: true },
  });
  const iter = (p, k) => Object.defineProperties(Object.create(IterProto), {
    _p: { value: p }, _k: { value: k }, _i: { value: 0, writable: true },
  });
  // sequence<sequence<USVString>>: every pair is an iterable of exactly two
  const fromPairs = (list, init, m) => {
    if (typeof m !== 'function') throw new TypeError('Query pairs must be iterable');
    for (const pair of { [Symbol.iterator]: () => m.call(init) }) {
      if ((typeof pair !== 'object' || pair === null) && typeof pair !== 'function') {
        throw new TypeError('Each query pair must be an iterable [name, value] tuple');
      }
      const kv = [...pair];
      if (kv.length !== 2) throw new TypeError('Each query pair must be an iterable [name, value] tuple');
      list.push([usv(kv[0]), usv(kv[1])]);
    }
  };
  // record<USVString, USVString>: own enumerable keys; a key repeated after conversion keeps its
  // first position and takes the last value
  const fromRecord = (list, init) => {
    const rec = new Map();
    for (const key of Reflect.ownKeys(init)) {
      const d = Reflect.getOwnPropertyDescriptor(init, key);
      if (d && d.enumerable) rec.set(usv(key), usv(init[key]));
    }
    for (const kv of rec) list.push(kv);
  };
  const initObjectLike = (init) => (typeof init === 'object' && init !== null) || typeof init === 'function';
  const fillFromObjectLike = (list, init) => {
    const m = init[Symbol.iterator];
    if (m !== undefined && m !== null) fromPairs(list, init, m);
    else fromRecord(list, init);
  };
  const joinPairs = (name, pairs, breakLength) => {
    if (!pairs.length) return `${name} {}`;
    const length = pairs.reduce((n, pair) => n + __stripAnsi(pair).length + 2, -2);
    return length > breakLength ? `${name} {\n  ${pairs.join(',\n  ')} }` : `${name} { ${pairs.join(', ')} }`;
  };
  globalThis.URLSearchParams = class URLSearchParams {
    constructor(init = undefined) {
      // list of [name, value] pairs; not enumerable, as a real URLSearchParams has no own keys
      // (pretty-format prints `URLSearchParams {}`)
      Object.defineProperty(this, '_', { value: [], writable: true, enumerable: false, configurable: true });
      __markUrlsUncloneable();
      if (init === undefined) return;
      if (initObjectLike(init)) { fillFromObjectLike(this._, init); return; }
      const s = usv(init);
      this._ = parse(s.startsWith('?') ? s.slice(1) : s);
    }
    get size() { return this._.length; }
    get(name) { need(1, arguments.length, '"name" argument'); const n = usv(name); const e = this._.find((p) => p[0] === n); return e ? e[1] : null; }
    getAll(name) { need(1, arguments.length, '"name" argument'); const n = usv(name); return this._.filter((p) => p[0] === n).map((p) => p[1]); }
    has(name, value = undefined) {
      need(1, arguments.length, '"name" argument');
      const n = usv(name);
      if (value === undefined) return this._.some((p) => p[0] === n);
      const v = usv(value);
      return this._.some((p) => p[0] === n && p[1] === v);
    }
    // the first pair of the name takes the value in place and the others go; a new name is
    // appended (WHATWG; turbo-test#116)
    set(name, value) {
      need(2, arguments.length, '"name" and "value" arguments');
      const n = usv(name); const v = usv(value);
      const i = this._.findIndex((p) => p[0] === n);
      if (i < 0) this._.push([n, v]);
      else { this._[i][1] = v; this._ = this._.filter((p, j) => j <= i || p[0] !== n); }
      this._update();
    }
    append(name, value) { need(2, arguments.length, '"name" and "value" arguments'); this._.push([usv(name), usv(value)]); this._update(); }
    delete(name, value = undefined) {
      need(1, arguments.length, '"name" argument');
      const n = usv(name);
      if (value === undefined) this._ = this._.filter((p) => p[0] !== n);
      else { const v = usv(value); this._ = this._.filter((p) => p[0] !== n || p[1] !== v); }
      this._update();
    }
    // live: pairs appended during the walk are visited, a deleted one shifts the rest (Node)
    forEach(callback, thisArg = undefined) {
      if (typeof callback !== 'function') throw new TypeError('The "callback" argument must be of type function');
      for (let i = 0; i < this._.length; i++) { const [k, v] = this._[i]; callback.call(thisArg, v, k, this); }
    }
    keys() { return iter(this, 'keys'); }
    values() { return iter(this, 'values'); }
    entries() { return iter(this, 'entries'); }
    // stable, by UTF-16 code units (Array#sort is stable and `<` compares code units)
    sort() { this._.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0)); this._update(); }
    // tells the URL of a searchParams that its query is out of date
    _update() { if (this._changed) this._changed(); }
    toString() { return this._.map(([k, v]) => `${enc(k)}=${enc(v)}`).join('&'); }
    get [Symbol.toStringTag]() { return 'URLSearchParams'; }
    // Node's util.inspect rendering (vitest's loupe hands it the value): `URLSearchParams { 'a' => '1' }`,
    // one pair per line past `breakLength`.
    [Symbol.for('nodejs.util.inspect.custom')](depth, opts) {
      if (!this._) return this; // the prototype
      const o = __inspectCustomOpts(opts);
      if (typeof depth === 'number') {
        if (depth < 0) return __sty(o, '[Object]', 'special');
        o.depth = depth - 1;
      }
      const out = this._.map(([k, v]) => `${__nodeInspect(k, o)} => ${__nodeInspect(v, o)}`);
      return joinPairs((this.constructor && this.constructor.name) || 'URLSearchParams', out, o.breakLength);
    }
  };
  Object.defineProperty(globalThis.URLSearchParams.prototype, Symbol.iterator, {
    value: globalThis.URLSearchParams.prototype.entries, writable: true, configurable: true,
  });
}
const __nodeURLSearchParams = globalThis.URLSearchParams;
if (typeof globalThis.URL === 'undefined') {
  const URLSearchParams = __nodeURLSearchParams, serialize = URLSearchParams.prototype.toString;
  const missing = (got) => { if (got < 1) throw __urlError('ERR_MISSING_ARGS', 'The "url" argument must be specified'); };
  const text = (value) => (value === undefined ? undefined : `${value}`);
  // [href, ...offsets of its parts] from the native parser (src/whatwg_url.rs)
  const parse = (input, base) => {
    const parts = globalThis.__ttUrlParse(input, base);
    if (parts) return parts;
    const error = Object.assign(new TypeError('Invalid URL'), { code: 'ERR_INVALID_URL', input: input.toWellFormed() });
    throw base === undefined ? error : Object.assign(error, { base: base.toWellFormed() });
  };
  // the parts of a parse, by their place in it
  const HREF = 0, SCHEME_END = 1, USER_START = 2, USER_END = 3, HOST_START = 4, HOST_END = 5, PORT_END = 6, PATH_START = 7, PATH_END = 8, QUERY_END = 9;
  const HREF_START = 10, HREF_END = 11; // no such places: a slice from or to there is open
  // `?` or `#` alone reads as empty
  const marked = (part) => (part.length > 1 ? part : '');
  const blobOrigin = (path) => {
    const inner = /^https?:/i.test(path) && globalThis.__ttUrlParse(path);
    return inner ? inner[HREF].slice(0, inner[SCHEME_END]) + '//' + inner[HREF].slice(inner[HOST_START], inner[PORT_END]) : 'null';
  };
  let isUrl;
  // As Node's URL: a parse in a private field, so there are no own keys, and getters that slice it.
  class URL {
    #parts;
    #params;
    // searchParams changed after the parse: the query is written when the URL is next read
    #stale = false;
    static { isUrl = (value) => #parts in value; }
    constructor(url, base = undefined) {
      missing(arguments.length);
      this.#parts = parse(`${url}`, text(base));
      __markUrlsUncloneable();
    }
    #read() {
      if (this.#stale) this.#writeQuery(serialize.call(this.#params));
      return this.#parts;
    }
    #writeQuery(query) {
      const parts = [...this.#parts], href = parts[HREF];
      const head = href.slice(0, parts[PATH_END]) + (query && '?' + query);
      parts[HREF] = head + href.slice(parts[QUERY_END]);
      parts[QUERY_END] = head.length;
      this.#parts = parts;
      this.#stale = false;
    }
    #slice(from, to) {
      const parts = this.#read();
      return parts[HREF].slice(parts[from], parts[to]);
    }
    #set(member, value) {
      const text = `${value}`, parts = this.#read();
      this.#parts = globalThis.__ttUrlSet(parts[HREF], member, text) || parts;
    }
    #search() { return marked(this.#slice(PATH_END, QUERY_END)); }
    // the searchParams object stays the same for the URL's lifetime
    #refreshParams() { if (this.#params) this.#params._ = new URLSearchParams(this.#search())._; }
    toString() { return this.#read()[HREF]; }
    get href() { return this.#read()[HREF]; }
    set href(value) {
      this.#parts = parse(`${value}`);
      this.#stale = false;
      this.#refreshParams();
    }
    get origin() {
      const protocol = this.#slice(HREF_START, SCHEME_END);
      if (/^(https?|wss?|ftp):$/.test(protocol)) return protocol + '//' + this.host;
      return protocol === 'blob:' ? blobOrigin(this.#slice(PATH_START, PATH_END)) : 'null';
    }
    get protocol() { return this.#slice(HREF_START, SCHEME_END); }
    set protocol(value) { this.#set('protocol', value); }
    get username() { return this.#slice(USER_START, USER_END); }
    set username(value) { this.#set('username', value); }
    // between the `:` after the username and the `@` before the host
    get password() { return this.#slice(USER_END, HOST_START).slice(1, -1); }
    set password(value) { this.#set('password', value); }
    get host() { return this.#slice(HOST_START, PORT_END); }
    set host(value) { this.#set('host', value); }
    get hostname() { return this.#slice(HOST_START, HOST_END); }
    set hostname(value) { this.#set('hostname', value); }
    get port() { return this.#slice(HOST_END, PORT_END).slice(1); }
    set port(value) { this.#set('port', value); }
    get pathname() { return this.#slice(PATH_START, PATH_END); }
    set pathname(value) { this.#set('pathname', value); }
    get search() { return this.#search(); }
    set search(value) {
      this.#set('search', value);
      this.#refreshParams();
    }
    get searchParams() {
      if (!this.#params) {
        this.#params = new URLSearchParams(this.#search());
        Object.defineProperty(this.#params, '_changed', { value: () => { this.#stale = true; } });
      }
      return this.#params;
    }
    get hash() { return marked(this.#slice(QUERY_END, HREF_END)); }
    set hash(value) { this.#set('hash', value); }
    // JSON.stringify and pretty-format (vitest's diffs) show the href
    toJSON() { return this.#read()[HREF]; }
    static canParse(url, base = undefined) {
      missing(arguments.length);
      return globalThis.__ttUrlParse(`${url}`, text(base)) !== undefined;
    }
    static parse(url, base = undefined) {
      missing(arguments.length);
      const input = `${url}`, against = text(base);
      return globalThis.__ttUrlParse(input, against) ? new URL(input, against) : null;
    }
    static createObjectURL() { return 'blob:mock'; }
    static revokeObjectURL() {}
  }
  // the members are enumerable, as Web IDL has them
  for (const target of [URL, URL.prototype]) {
    for (const name of Object.getOwnPropertyNames(target)) {
      if (!/^(constructor|length|name|prototype)$/.test(name)) Object.defineProperty(target, name, { enumerable: true });
    }
  }
  Object.defineProperties(URL.prototype, {
    // `[object URL]`: chai's objDisplay keeps the rendering instead of summarising it
    [Symbol.toStringTag]: { value: 'URL', configurable: true },
    // Node's util.inspect rendering (vitest's loupe hands it the value, turbo-test#112):
    // `URL { href: …, origin: …, …, searchParams: URLSearchParams {…}, hash: … }`.
    [Symbol.for('nodejs.util.inspect.custom')]: {
      value(depth, opts) {
        if (!isUrl(this) || (typeof depth === 'number' && depth < 0)) return this; // (not a URL: the prototype)
        const name = (this.constructor && this.constructor.name) || 'URL';
        const obj = {
          href: this.href, origin: this.origin, protocol: this.protocol, username: this.username, password: this.password,
          host: this.host, hostname: this.hostname, port: this.port, pathname: this.pathname, search: this.search,
          searchParams: this.searchParams, hash: this.hash,
        };
        return `${name} ${__nodeInspect(obj, opts)}`;
      },
      writable: true, configurable: true,
    },
  });
  globalThis.URL = URL;
}
// node:url's own classes, whatever a test or a window puts in their place
const __nodeURL = globalThis.URL;
if (globalThis.URL && typeof globalThis.URL.parse !== 'function') {
  globalThis.URL.parse = (url, base) => { try { return new globalThis.URL(url, base); } catch { return null; } };
  globalThis.URL.canParse = (url, base) => { try { new globalThis.URL(url, base); return true; } catch { return false; } };
}
if (typeof globalThis.DOMException === 'undefined') {
  // WebIDL's legacy codes: a name's code is its place in this list; the later names have none
  const codes = ['', 'IndexSizeError', '', 'HierarchyRequestError', 'WrongDocumentError', 'InvalidCharacterError', '', 'NoModificationAllowedError', 'NotFoundError', 'NotSupportedError',
    'InUseAttributeError', 'InvalidStateError', 'SyntaxError', 'InvalidModificationError', 'NamespaceError', 'InvalidAccessError', '', 'TypeMismatchError', 'SecurityError', 'NetworkError',
    'AbortError', 'URLMismatchError', 'QuotaExceededError', 'TimeoutError', 'InvalidNodeTypeError', 'DataCloneError'];
  // `name`, `message` and `code` are on the prototype: only the stack is the error's own
  const copyOf = (error) => {
    const copy = new DOMException(error.message, error.name);
    copy.stack = error.stack;
    return copy;
  };
  globalThis.DOMException = class DOMException extends Error {
    #name;
    #message;
    constructor(message = '', options = 'Error') {
      super();
      const { name = 'Error', ...rest } = options !== null && typeof options === 'object' ? options : { name: options };
      this.#message = `${message}`;
      this.#name = `${name}`;
      if ('cause' in rest) Object.defineProperty(this, 'cause', { value: rest.cause, writable: true, enumerable: false, configurable: true });
      Error.captureStackTrace(this, new.target);
      __copiesItself(DOMException, copyOf);
    }
    get name() { return #name in this ? this.#name : 'Error'; }
    get message() { return #name in this ? this.#message : ''; }
    get code() { return Math.max(0, codes.indexOf(this.name)); }
  };
  const legacy = ['INDEX_SIZE_ERR', 'DOMSTRING_SIZE_ERR', 'HIERARCHY_REQUEST_ERR', 'WRONG_DOCUMENT_ERR', 'INVALID_CHARACTER_ERR', 'NO_DATA_ALLOWED_ERR', 'NO_MODIFICATION_ALLOWED_ERR', 'NOT_FOUND_ERR',
    'NOT_SUPPORTED_ERR', 'INUSE_ATTRIBUTE_ERR', 'INVALID_STATE_ERR', 'SYNTAX_ERR', 'INVALID_MODIFICATION_ERR', 'NAMESPACE_ERR', 'INVALID_ACCESS_ERR', 'VALIDATION_ERR', 'TYPE_MISMATCH_ERR', 'SECURITY_ERR',
    'NETWORK_ERR', 'ABORT_ERR', 'URL_MISMATCH_ERR', 'QUOTA_EXCEEDED_ERR', 'TIMEOUT_ERR', 'INVALID_NODE_TYPE_ERR', 'DATA_CLONE_ERR'];
  const { prototype } = globalThis.DOMException;
  for (const name of ['name', 'message', 'code']) Object.defineProperty(prototype, name, { enumerable: true });
  legacy.forEach((name, at) => { for (const target of [globalThis.DOMException, prototype]) Object.defineProperty(target, name, { value: at + 1, enumerable: true }); });
  Object.defineProperty(prototype, Symbol.toStringTag, { value: 'DOMException', configurable: true });
  Object.defineProperty(globalThis.DOMException, 'length', { value: 0, configurable: true });
}
globalThis.__STATUS_TEXT = globalThis.__STATUS_TEXT || {
  200: 'OK', 201: 'Created', 202: 'Accepted', 204: 'No Content', 301: 'Moved Permanently',
  302: 'Found', 304: 'Not Modified', 400: 'Bad Request', 401: 'Unauthorized', 403: 'Forbidden',
  404: 'Not Found', 405: 'Method Not Allowed', 409: 'Conflict', 422: 'Unprocessable Entity',
  429: 'Too Many Requests', 500: 'Internal Server Error', 501: 'Not Implemented',
  502: 'Bad Gateway', 503: 'Service Unavailable', 504: 'Gateway Timeout',
};
/* __TT_NODE_EVENT_TARGET__ */
/* __TT_NODE_ABORT__ */
// Blob / File as Node 26's (turbo-test#120, #128): the parts' bytes are copied at construction
// (strings as UTF-8, `endings: 'native'` turning CR / CRLF into LF), one chunk per non-empty
// part, nested Blobs contributing their chunks; size / type / name / lastModified are prototype
// accessors; slice() takes [Clamp]ed, negative-relative bounds and its own type.
let __blobBytes = null; // the bytes of a Blob at once, for a worker's message
if (typeof globalThis.Blob === 'undefined') {
  const thisErr = (what) => __codecError(TypeError, 'ERR_INVALID_THIS', 'Value of "this" must be of type ' + what);
  // a type with any character outside U+0020..U+007E is '', otherwise it is lower-cased
  const normType = (t) => { const s = String(t); return /^[\x20-\x7e]*$/.test(s) ? s.toLowerCase() : ''; };
  // WebIDL [Clamp] long long: NaN -> 0, ties to even
  const clamp = (v) => {
    const n = Number(v);
    if (Number.isNaN(n)) return 0;
    if (!Number.isFinite(n)) return n;
    const f = Math.floor(n), d = n - f;
    return d < 0.5 ? f : d > 0.5 ? f + 1 : (f % 2 === 0 ? f : f + 1);
  };
  const received = (v) => typeof v === 'string' ? `type string ('${v}')` : `type ${typeof v} (${String(v)})`;
  const concat = (chunks, size) => {
    const out = new Uint8Array(size);
    let at = 0;
    for (const c of chunks) { out.set(c, at); at += c.length; }
    return out;
  };
  // `blobParts` must be undefined or an iterable (object-ish with Symbol.iterator)
  const isIterableParts = (bp) => {
    if (bp === undefined) return true;
    if (bp === null) return false;
    if (typeof bp !== 'object' && typeof bp !== 'function') return false;
    return typeof bp[Symbol.iterator] === 'function';
  };
  const isDictLike = (v) => v == null || typeof v === 'object' || typeof v === 'function';
  const blobEndings = (o) => {
    const endings = o.endings === undefined ? 'transparent' : String(o.endings);
    if (endings !== 'transparent' && endings !== 'native')
      throw __codecError(TypeError, 'ERR_INVALID_ARG_VALUE', `The property 'options.endings' is invalid. Received '${endings}'`);
    return endings;
  };
  // the Blob constructor's argument checks; returns [options, endings]
  const blobOptions = (blobParts, options) => {
    if (!isIterableParts(blobParts))
      throw __codecError(TypeError, 'ERR_INVALID_ARG_TYPE', 'Value cannot be converted to sequence.');
    if (options != null && !isDictLike(options))
      throw __codecError(TypeError, 'ERR_INVALID_ARG_TYPE', 'The "options" argument must be a dictionary. Received ' + received(options));
    const o = options == null ? {} : options;
    return [o, blobEndings(o)];
  };
  globalThis.Blob = class Blob {
    #chunks = [];
    #size = 0;
    #type = '';
    static { __blobBytes = (blob) => concat(blob.#chunks, blob.#size); }
    constructor(blobParts = undefined, options = undefined) {
      const [o, endings] = blobOptions(blobParts, options);
      this.#type = o.type === undefined ? '' : normType(o.type);
      const add = (c) => { if (c.length) { this.#chunks.push(c); this.#size += c.length; } };
      for (const p of blobParts === undefined ? [] : blobParts) Blob.#addPart(p, endings, add);
    }
    static #isArrayBufferLike(p) {
      return p instanceof ArrayBuffer || (typeof SharedArrayBuffer !== 'undefined' && p instanceof SharedArrayBuffer);
    }
    static #addStringPart(p, endings, add) {
      let s = String(p);
      if (endings === 'native') s = s.replace(/\r\n?/g, '\n');
      add(new globalThis.TextEncoder().encode(s));
    }
    // one blob part's bytes, to `add`
    static #addPart(p, endings, add) {
      if (Blob.#isArrayBufferLike(p)) add(new Uint8Array(p.slice(0)));
      else if (ArrayBuffer.isView(p)) add(new Uint8Array(p.buffer, p.byteOffset, p.byteLength).slice());
      else if (p !== null && typeof p === 'object' && #chunks in p) p.#chunks.forEach(add);
      else Blob.#addStringPart(p, endings, add);
    }
    get type() { if (!(#chunks in this)) throw thisErr('Blob'); return this.#type; }
    get size() { if (!(#chunks in this)) throw thisErr('Blob'); return this.#size; }
    #sliceRel(v, dflt) {
      if (v === undefined) return dflt;
      const n = clamp(v);
      return n < 0 ? Math.max(this.#size + n, 0) : Math.min(n, this.#size);
    }
    #appendSliceChunk(out, c, lo, hi) {
      out.#chunks.push(lo === 0 && hi === c.length ? c : c.subarray(lo, hi));
      out.#size += hi - lo;
    }
    slice(start, end, contentType) {
      if (!(#chunks in this)) throw thisErr('Blob');
      const from = this.#sliceRel(start, 0), to = this.#sliceRel(end, this.#size);
      const out = new Blob([], contentType === undefined ? undefined : { type: contentType });
      let at = 0;
      for (const c of this.#chunks) {
        const lo = Math.max(from - at, 0), hi = Math.min(to - at, c.length);
        if (lo < hi) this.#appendSliceChunk(out, c, lo, hi);
        at += c.length;
      }
      return out;
    }
    arrayBuffer() {
      if (!(#chunks in this)) return Promise.reject(thisErr('Blob'));
      return Promise.resolve(concat(this.#chunks, this.#size).buffer);
    }
    // WHATWG "UTF-8 decode" of all the bytes at once (turbo-test#120): a sequence split across
    // parts is one character and one leading BOM is stripped, as Node's
    text() {
      if (!(#chunks in this)) return Promise.reject(thisErr('Blob'));
      return Promise.resolve(new globalThis.TextDecoder().decode(concat(this.#chunks, this.#size)));
    }
    bytes() {
      if (!(#chunks in this)) return Promise.reject(thisErr('Blob'));
      return Promise.resolve(concat(this.#chunks, this.#size));
    }
    // a byte stream of one Uint8Array (a copy) per chunk, which nothing reads ahead
    stream() {
      if (!(#chunks in this)) throw thisErr('Blob');
      const chunks = this.#chunks;
      let i = 0;
      return new __WebReadableStream({
        type: 'bytes',
        pull(c) {
          if (i < chunks.length) c.enqueue(new Uint8Array(chunks[i++]));
          if (i >= chunks.length) __webEndStream(c);
        },
      });
    }
    // the chunks UTF-8-decoded as one stream (a sequence split across chunks is one character),
    // empty pieces skipped
    textStream() {
      if (!(#chunks in this)) throw thisErr('Blob');
      const chunks = this.#chunks;
      const dec = new globalThis.TextDecoder();
      let i = 0;
      return new globalThis.ReadableStream({
        pull(c) {
          while (i < chunks.length) {
            const s = dec.decode(chunks[i++], { stream: true });
            if (s) { c.enqueue(s); if (i < chunks.length) return; }
          }
          const rest = dec.decode();
          if (rest) c.enqueue(rest);
          c.close();
        },
      });
    }
  };
  Object.defineProperty(globalThis.Blob.prototype, Symbol.toStringTag, { value: 'Blob', configurable: true });
}
if (typeof globalThis.File === 'undefined') {
  globalThis.File = class File extends globalThis.Blob {
    #name;
    #lastModified;
    constructor(fileBits, fileName, options = undefined) {
      if (arguments.length < 2) throw __codecError(TypeError, 'ERR_MISSING_ARGS', 'The "fileBits" and "fileName" arguments must be specified');
      super(fileBits, options);
      this.#name = String(fileName);
      const lm = options == null ? undefined : options.lastModified;
      this.#lastModified = lm === undefined ? Date.now() : Number(lm);
    }
    get name() { if (!(#name in this)) throw __codecError(TypeError, 'ERR_INVALID_THIS', 'Value of "this" must be of type File'); return this.#name; }
    get lastModified() { if (!(#name in this)) throw __codecError(TypeError, 'ERR_INVALID_THIS', 'Value of "this" must be of type File'); return this.#lastModified; }
  };
  Object.defineProperty(globalThis.File.prototype, Symbol.toStringTag, { value: 'File', configurable: true });
}
// Pure base64 (no btoa<->Buffer interdependency — turbo-dom's btoa calls Buffer.from, so
// Buffer.toString('base64') must NOT call back into btoa or it infinitely recurses).
const __B64CHARS = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
globalThis.__b64encodeBytes = (bytes) => {
  let out = '';
  for (let i = 0; i < bytes.length; i += 3) {
    const b0 = bytes[i], b1 = i + 1 < bytes.length ? bytes[i + 1] : 0, b2 = i + 2 < bytes.length ? bytes[i + 2] : 0;
    out += __B64CHARS[b0 >> 2] + __B64CHARS[((b0 & 3) << 4) | (b1 >> 4)];
    out += i + 1 < bytes.length ? __B64CHARS[((b1 & 15) << 2) | (b2 >> 6)] : '=';
    out += i + 2 < bytes.length ? __B64CHARS[b2 & 63] : '=';
  }
  return out;
};
globalThis.__b64decodeToBytes = (str) => {
  str = String(str).replace(/[^A-Za-z0-9+/]/g, '');
  const bytes = [];
  for (let i = 0; i < str.length; i += 4) {
    const n = (__B64CHARS.indexOf(str[i]) << 18) | (__B64CHARS.indexOf(str[i + 1]) << 12) | ((str[i + 2] ? __B64CHARS.indexOf(str[i + 2]) : 0) << 6) | (str[i + 3] ? __B64CHARS.indexOf(str[i + 3]) : 0);
    bytes.push((n >> 16) & 255);
    if (i + 2 < str.length) bytes.push((n >> 8) & 255);
    if (i + 3 < str.length) bytes.push(n & 255);
  }
  return bytes;
};
if (typeof globalThis.btoa === 'undefined') {
  const invalid = (message) => new DOMException(message, 'InvalidCharacterError');
  const missing = () => Object.assign(new TypeError('The "input" argument must be specified'), { code: 'ERR_MISSING_ARGS' });
  globalThis.btoa = function btoa(input) {
    if (arguments.length === 0) throw missing();
    const text = `${input}`;
    if (/[^\0-\xff]/.test(text)) throw invalid('Invalid character');
    return __bufferBase64String(__bufferLatin1Bytes(text, Infinity));
  };
  globalThis.atob = function atob(input) {
    if (arguments.length === 0) throw missing();
    let text = `${input}`.replace(/[\t\n\f\r ]/g, '');
    if (text.length % 4 === 0) text = text.replace(/={1,2}$/, '');
    if (/[^A-Za-z0-9+/]/.test(text)) throw invalid('Invalid character');
    if (text.length % 4 === 1) throw invalid('The string to be decoded is not correctly encoded.');
    return __bufferLatin1String(__bufferBase64Bytes(text, Infinity));
  };
}
if (typeof globalThis.fetch === 'undefined') {
/* __TT_PLUGIN_MOCKS__ */
/* __TT_NODE_FETCH_HEADERS__ */
/* __TT_NODE_FETCH_BODY__ */
/* __TT_NODE_FETCH__ */
}
/* __TT_NODE_FORMDATA__ */
if (typeof globalThis.structuredClone === 'undefined') {
  // V8's structured clone (src/structured_clone.rs), with Node's argument checks: the ArrayBuffers
  // of `transfer` move to the clone
  const __isIterableValue = (t) => {
    if (t === null) return false;
    if (typeof t !== 'object' && typeof t !== 'function') return false;
    return typeof t[Symbol.iterator] === 'function';
  };
  globalThis.structuredClone = function structuredClone(value, options) {
    if (arguments.length === 0) throw new TypeError('The "The value argument must be specified" argument must be specified');
    const t = options == null ? undefined : options.transfer;
    let transfer = [];
    if (t !== undefined) {
      if (!__isIterableValue(t)) throw new TypeError("Failed to execute 'structuredClone': transfer in Options cannot be converted to sequence.");
      transfer = [...t];
    }
    return globalThis.__ttStructuredClone(value, transfer);
  };
}
if (typeof globalThis.global === 'undefined') globalThis.global = globalThis;
// Tell React it's in a test act() environment: concurrent work defers to the act queue instead
// of the real (MessageChannel) scheduler, so act() flushing doesn't re-enter React's work loop
// ("Should not already be working"). @testing-library/react sets this; our env must too.
/* __TT_WEB_STREAM_CORE__ */
/* __TT_WEB_STREAM_READABLE__ */
/* __TT_WEB_STREAM_READABLE_BYTES__ */
/* __TT_WEB_STREAM_READABLE_OPS__ */
/* __TT_WEB_STREAM_WRITABLE__ */
/* __TT_WEB_STREAM_TRANSFORM__ */
/* __TT_NODE_BUFFER_BYTE_LENGTH__ */
/* __TT_NODE_BUFFER_OPS__ */
/* __TT_NODE_BUFFER_CLASS__ */
if (typeof globalThis.Buffer === 'undefined') {
  class FastBuffer extends Uint8Array {
    // Instance byte operations live in node_buffer_ops.js (turbo-test#408, #409).
    equals(other) { return __bufferCompareWhole(this, __bufferUint8Arg(other, 'otherBuffer')) === 0; }
    compare(target, targetStart, targetEnd, sourceStart, sourceEnd) { return __bufferCompare(this, target, targetStart, targetEnd, sourceStart, sourceEnd); }
    copy(target, targetStart, sourceStart, sourceEnd) { return __bufferCopy(this, target, targetStart, sourceStart, sourceEnd); }
    write(string, offset, length, encoding) { return __bufferWrite(this, string, offset, length, encoding); }
    fill(value, offset, end, encoding) { return __bufferFill(this, value, offset, end, encoding); }
    indexOf(value, byteOffset, encoding) { return __bufferIndexOf(this, value, byteOffset, encoding, true); }
    lastIndexOf(value, byteOffset, encoding) { return __bufferIndexOf(this, value, byteOffset, encoding, false); }
    includes(value, byteOffset, encoding) { return this.indexOf(value, byteOffset, encoding) !== -1; }
    // Node's slice shares the memory, unlike Uint8Array's.
    slice(start, end) { return this.subarray(start, end); }
    toString(encoding, start, end) { return __bufferToString(this, encoding, start, end); }
    toJSON() { return { type: 'Buffer', data: Array.from(this) }; }
    inspect() { return __util.inspect(this); }
  }
  const Buffer = __bufferClass(FastBuffer);
  __bufferInstallMethods(Buffer, FastBuffer.prototype);
  __bufferInstallIntOps(Buffer.prototype);
  __bufferInstallInternalOps(Buffer.prototype);
  __bufferInstallSwaps(Buffer.prototype);
  globalThis.Buffer = Buffer;
}
/* __TT_NODE_PORTS__ */
/* __TT_NODE_PERF__ */

// ---- node builtin shims (so turbo-dom's loader reaches its native .node) ----
// node:url's fileURLToPath / pathToFileURL (Node 26, posix; turbo-test#84)
const __urlError = (code, message) => { const e = new TypeError(message); e.code = code; return e; };
// win32 (turbo-test#199): native drive-letter / UNC paths, like Node's `{ windows: true }`; the
// platform is read at call time.
const __ttWin = () => globalThis.__ttPlatform === 'win32';
globalThis.__ttIsAbsolutePath = (p) => (__ttWin() ? /^([a-zA-Z]:)?[\\/]/.test(p) : String(p).startsWith('/'));
const __fileURLToPathWin = (url) => {
  if (/%2f|%5c/i.test(url.pathname)) throw __urlError('ERR_INVALID_FILE_URL_PATH', 'File URL path must not include encoded \\ or / characters');
  const path = decodeURIComponent(url.pathname).replace(/\//g, '\\');
  if (url.hostname !== '') return `\\\\${url.hostname}${path}`;
  if (!/^\\[a-zA-Z]:/.test(path)) throw __urlError('ERR_INVALID_FILE_URL_PATH', 'File URL path must be absolute');
  return path.slice(1);
};
const __fileURLToPathPosix = (url) => {
  if (url.hostname !== '') throw __urlError('ERR_INVALID_FILE_URL_HOST', `File URL host must be "localhost" or empty on ${globalThis.__ttPlatform || 'darwin'}`);
  if (/%2f/i.test(url.pathname)) throw __urlError('ERR_INVALID_FILE_URL_PATH', 'File URL path must not include encoded / characters');
  return decodeURIComponent(url.pathname);
};
globalThis.__fileURLToPath = (u) => {
  const url = typeof u === 'string' ? new __nodeURL(u) : u;
  if (url.protocol !== 'file:') throw __urlError('ERR_INVALID_URL_SCHEME', 'The URL must be of scheme file');
  return __ttWin() ? __fileURLToPathWin(url) : __fileURLToPathPosix(url);
};
// win32: [host, root ('/C:' or ''), rest] with `/` separators, made absolute against the cwd
const __ttWinSplit = (p) => {
  let path = String(p).replace(/\\/g, '/');
  const unc = /^\/\/([^/]+)(\/.*)?$/.exec(path);
  if (unc) return [unc[1], '', unc[2] || '/'];
  if (!/^[a-zA-Z]:\//.test(path)) {
    const cwd = String(globalThis.process.cwd()).replace(/\\/g, '/');
    path = path.startsWith('/') ? cwd.slice(0, 2) + path : cwd + '/' + path;
  }
  return ['', '/' + path.slice(0, 2), path.slice(2)];
};
const __ttNormSegs = (path) => {
  const out = [];
  for (const seg of path.split('/')) { if (seg === '..') out.pop(); else if (seg && seg !== '.') out.push(seg); }
  return out;
};
globalThis.__pathToFileURL = (p) => {
  let host = '';
  let root = '';
  let path = String(p);
  // Node keeps a trailing separator only when the given path ends in one ('' is the cwd)
  const trailing = /\/$/.test(path) || (__ttWin() && path.endsWith('\\')) ? '/' : '';
  if (__ttWin()) [host, root, path] = __ttWinSplit(path);
  else if (!path.startsWith('/')) path = globalThis.process.cwd() + '/' + path;
  const out = __ttNormSegs(path);
  const resolved = root + '/' + out.join('/') + (out.length ? trailing : '');
  const url = new __nodeURL(`file://${host}/`);
  // Node's set: controls, space, "#%<>?[\]^`{|}~ and DEL (the setter encodes non-ASCII)
  url.pathname = resolved.replace(/[\x00-\x20"#%<>?[\\\]^`{|}~\x7f]/g, (c) => '%' + c.charCodeAt(0).toString(16).toUpperCase().padStart(2, '0'));
  return url;
};
function __posixDirname(p) {
  const raw = String(p);
  const s = raw.replace(/\/+$/, '');
  if (s === '') return raw.startsWith('/') ? '/' : '.';
  const i = s.lastIndexOf('/');
  if (i < 0) return '.';
  return i === 0 ? '/' : s.slice(0, i);
}
globalThis.__dirnameOf = (p) => {
  if (!__ttWin()) return __posixDirname(p);
  // path.win32.dirname for drive paths: the root (`C:\`) is its own dirname
  const s = String(p);
  const rootLen = /^[a-zA-Z]:[\\/]/.test(s) ? 3 : /^[\\/]/.test(s) ? 1 : 0;
  const t = s.replace(/[\\/]+$/, '');
  const i = Math.max(t.lastIndexOf('/'), t.lastIndexOf('\\'));
  return i < rootLen ? (rootLen ? s.slice(0, rootLen) : '.') : t.slice(0, i);
};
// import.meta (turbo-test#123): the module runner's CJS output (native emit + dep bundler, esbuild
// transforms) calls __ttImportMeta(<module path>) where the source said `import.meta` — one object
// per module path, like vitest's; the ESM graph's host callback fills V8's object with
// __ttFillImportMeta. vitest's import.meta.env: process.env, read and written live, DEV / PROD /
// SSR as booleans (vitest module-evaluator createImportMetaEnvProxy).
const __ttMetaBool = ['DEV', 'PROD', 'SSR'];
globalThis.__ttImportMetaEnv = __standIn(new Proxy({}, {
  get: (_, k) => (typeof k !== 'string' ? undefined : __ttMetaBool.includes(k) ? !!globalThis.process.env[k] : globalThis.process.env[k]),
  set: (_, k, v) => {
    if (typeof k === 'string') globalThis.process.env[k] = __ttMetaBool.includes(k) ? (v ? '1' : '') : v;
    return true;
  },
  has: (_, k) => k in globalThis.process.env,
  deleteProperty: (_, k) => delete globalThis.process.env[k],
  ownKeys: () => Reflect.ownKeys(globalThis.process.env),
  getOwnPropertyDescriptor: (_, k) => {
    if (!Object.prototype.hasOwnProperty.call(globalThis.process.env, k)) return undefined;
    return { value: globalThis.__ttImportMetaEnv[k], writable: true, enumerable: true, configurable: true };
  },
}));
// vitest 4.1.12's members (vite createNodeImportMeta, turbo-test#130), in its order: filename,
// dirname, url, env, resolve (Node's import.meta.resolve from the module), glob (vite replaces a
// full-name call at transform time, src/import_glob.rs; any other call throws), main (false), and
// in the test file the non-enumerable `vitest` getter (in-source testing's vitest module).
const __ttMetaGlob = { glob() { throw new Error('[module runner] "import.meta.glob" is statically replaced during file transformation. Make sure to reference it by the full name.'); } }.glob;
// Node's import.meta.resolve(specifier, parent): relative / absolute specifiers and URLs against
// the parent URL (no file check), builtins as `node:` URLs, packages by the ESM conditions.
// Node's `Cannot find package 'X' imported from Y` for a package name we couldn't resolve.
const __ttMetaMissing = (spec, from) => {
  const refused = __refusalError(globalThis.__ttPackageRefusal(spec, from, true));
  if (refused) return refused;
  const pkg = spec.startsWith('@') ? spec.split('/').slice(0, 2).join('/') : spec.split('/')[0];
  const e = new Error(`Cannot find package '${pkg}' imported from ${from}`);
  e.code = 'ERR_MODULE_NOT_FOUND';
  return e;
};
// Relative or bare-URL specifiers resolve without going through the Node resolver.
const __ttMetaTrivial = (spec, parent) => {
  if (/^\.{0,2}\//.test(spec) || spec === '.' || spec === '..') return new globalThis.URL(spec, parent).href;
  if (/^[a-zA-Z][a-zA-Z\d+.-]*:/.test(spec) && !spec.startsWith('node:')) {
    try { return new globalThis.URL(spec).href; } catch (e) { /* not a URL: a package name */ }
  }
  return null;
};
const __ttMetaFrom = (parent) => {
  try { return globalThis.__fileURLToPath(parent); } catch (e) { return String(parent); }
};
const __ttMetaFormatResolved = (r, spec) => {
  if (typeof r !== 'string') return null;
  if (globalThis.__ttIsAbsolutePath(r)) return globalThis.__pathToFileURL(r).href;
  if (spec !== 'vitest' && spec !== '@jest/globals') return 'node:' + r.replace(/^node:/, '');
  return null;
};
const __ttMetaResolve = globalThis.__ttMetaResolve = (specifier, importer) => {
  const spec = String(specifier), parent = String(importer); // (a URL can be the importer)
  const hooked = parent.includes('/node_modules/') && __ttHooksResolve(spec, parent, 'import');
  if (hooked) return hooked;
  const trivial = __ttMetaTrivial(spec, parent);
  if (trivial !== null) return trivial;
  const from = __ttMetaFrom(parent);
  const r = globalThis.__ttRequireResolve(globalThis.__dirnameOf(from), spec, true);
  const resolved = __ttMetaFormatResolved(r, spec);
  if (resolved !== null) return resolved;
  throw __ttMetaMissing(spec, from);
};
globalThis.__ttFillImportMeta = (m, filename, nodeUrl) => {
  const inUrl = filename.startsWith('data:'); // the module is its URL, there is no file
  const url = inUrl ? filename : nodeUrl || globalThis.__pathToFileURL(filename).href;
  if (url.startsWith('file:')) {
    m.filename = filename;
    m.dirname = globalThis.__dirnameOf(filename);
  }
  m.url = url;
  m.env = globalThis.__ttImportMetaEnv;
  m.resolve = { resolve(specifier, parent) { return __ttMetaResolve(specifier, parent ?? url); } }.resolve;
  m.glob = __ttMetaGlob;
  m.main = filename === globalThis.__ttMainFile; // (the entry of a worker's thread)
  __ttMetas.set(nodeUrl || filename, m);
  return __ttMetaVitest(m, filename);
};
// the test file's `vitest`, for tests inside a source file
const __ttMetaVitest = (m, filename) => {
  if (filename === globalThis.__ttEntryFile && !Object.prototype.hasOwnProperty.call(m, 'vitest')) {
    Object.defineProperty(m, 'vitest', { get: () => globalThis.__nativeRequire(m.dirname, 'vitest', true) });
  }
  return m;
};
const __ttMetas = new Map();
globalThis.__ttImportMeta = (filename, nodeUrl) => __ttMetaVitest(__ttMetas.get(nodeUrl || filename) || globalThis.__ttFillImportMeta({}, filename, nodeUrl), filename);
// Rust gives [interface, address] pairs in the system's order.
function __networkInterfaces() {
  const interfaces = {};
  for (const [name, address] of JSON.parse(globalThis.__ttNetworkInterfaces())) (interfaces[name] ??= []).push(address);
  return interfaces;
}
const __os = {
  platform: () => globalThis.__ttPlatform || 'darwin', arch: () => globalThis.__ttArch || 'arm64', type: () => globalThis.__ttOsType || 'Darwin', release: () => '23.0.0',
  version: () => 'Darwin Kernel', EOL: '\n', tmpdir: () => globalThis.__ttTmpdir || '/tmp', homedir: () => globalThis.__ttHomedir || '/', hostname: () => 'localhost',
  cpus: () => [{ model: 'cpu', speed: 1, times: { user: 0, nice: 0, sys: 0, idle: 0, irq: 0 } }],
  totalmem: () => 16 * 1024 * 1024 * 1024, freemem: () => 8 * 1024 * 1024 * 1024, uptime: () => 0,
  loadavg: () => [0, 0, 0], endianness: () => 'LE', networkInterfaces: __networkInterfaces,
  userInfo: () => ({ username: 'user', uid: -1, gid: -1, shell: null, homedir: '/' }), availableParallelism: () => 4,
  constants: { signals: {}, errno: {} },
};
// Node's posix path (lib/path.js): `..`/`.` collapse, resolve against the cwd from the right,
// relative by common segments, and Node's basename/extname/format edge cases.
const __normStrStep = (out, seg, absolute) => {
  if (seg === '' || seg === '.') return;
  if (seg !== '..') { out.push(seg); return; }
  if (out.length && out[out.length - 1] !== '..') out.pop();
  else if (!absolute) out.push('..');
};
const __normStr = (p, absolute) => {
  const out = [];
  for (const seg of p.split('/')) __normStrStep(out, seg, absolute);
  return out.join('/');
};
const __normalize = (p) => {
  p = String(p);
  if (p === '') return '.';
  const abs = p.startsWith('/');
  let r = __normStr(p, abs);
  if (r === '' && !abs) r = '.';
  if (r !== '' && p.endsWith('/')) r += '/';
  return abs ? '/' + r : r;
};
const __resolveCwd = () => String(globalThis.process && globalThis.process.cwd ? globalThis.process.cwd() : '/');
const __resolve = (...a) => {
  let r = '';
  for (let i = a.length - 1; i >= -1 && !r.startsWith('/'); i--) {
    const seg = i >= 0 ? String(a[i]) : __resolveCwd();
    if (seg === '') continue;
    r = seg + (r ? '/' + r : '');
  }
  return '/' + __normStr(r, true);
};
const __extname = (p) => { const b = __basename(p); const i = b.lastIndexOf('.'); return i <= 0 ? '' : b.slice(i); };
const __basename = (p, ext) => {
  let b = String(p).replace(/\/+$/, '');
  b = b.slice(b.lastIndexOf('/') + 1);
  if (ext !== undefined && b !== ext && b.endsWith(ext)) b = b.slice(0, -ext.length);
  return b;
};
const __pathFormatExt = (ext) => (ext ? (ext.startsWith('.') ? '' : '.') + ext : '');
const __pathFormatBase = (o) => o.base || ((o.name || '') + __pathFormatExt(o.ext));
const __pathFormat = (opt) => {
  const o = opt || {};
  const dir = o.dir || o.root;
  const base = __pathFormatBase(o);
  if (!dir) return base;
  return dir === o.root ? dir + base : dir + '/' + base;
};
const __path = {
  sep: '/',
  join: (...a) => { const j = a.map(String).filter((x) => x !== '').join('/'); return j === '' ? '.' : __normalize(j); },
  resolve: __resolve,
  dirname: (p) => globalThis.__dirnameOf(p),
  basename: __basename,
  extname: __extname,
  isAbsolute: (p) => String(p).startsWith('/'),
  relative: (f, t) => {
    f = __resolve(f); t = __resolve(t);
    if (f === t) return '';
    const fs = f === '/' ? [] : f.slice(1).split('/');
    const ts = t === '/' ? [] : t.slice(1).split('/');
    let i = 0;
    while (i < fs.length && i < ts.length && fs[i] === ts[i]) i++;
    return [...fs.slice(i).map(() => '..'), ...ts.slice(i)].join('/');
  },
  normalize: __normalize,
  parse: (p) => { const s = String(p); const dir = globalThis.__dirnameOf(s); const base = __basename(s); const ext = __extname(base); return { root: s.startsWith('/') ? '/' : '', dir, base, ext, name: ext ? base.slice(0, -ext.length) : base }; },
  format: (o) => __pathFormat(o),
  // POSIX: a path is already its namespaced form (Node returns non-strings unchanged too).
  toNamespacedPath: (p) => p,
  delimiter: ':',
};
// The exported aliases retain Node's public function names, including its bound formatter.
for (const name of ['resolve', 'normalize', 'basename', 'extname']) {
  Object.defineProperty(__path[name], 'name', { value: name, configurable: true });
}
Object.defineProperty(__path.format, 'name', { value: 'bound _format', configurable: true });
// glob-parent and others reach for path.posix / path.win32; expose both (posix is our default).
__path.posix = __path;
__path.win32 = Object.assign({}, __path, { sep: '\\', delimiter: ';' });
/* __TT_NODE_PATH_GLOB__ */
// Paths are strings in here, also where a name is not UTF-8 (src/fs_path.rs says how). A test file
// gets the name in the encoding it asked for: text, bytes, or the bytes as another text.
const __fsIsBytes = (value) => Buffer.isBuffer(value) || value instanceof Uint8Array;
function __fsBytes(name) {
  if (name.isWellFormed()) return Buffer.from(name);
  const { buffer, byteLength } = globalThis.__ttPathBytes(name);
  return Buffer.from(buffer, 0, byteLength);
}
const __fsText = (name) => (typeof name !== 'string' || name.isWellFormed() ? name : __fsBytes(name).toString());
function __fsNamed(name, encoding) {
  if (!encoding || encoding === 'utf8' || encoding === 'utf-8') return __fsText(name);
  const bytes = __fsBytes(name);
  return encoding === 'buffer' ? bytes : __hashOutput(bytes, encoding);
}
// A path argument as Node takes it: a `file:` URL (fileURLToPath), a Buffer, or a string.
const __fsPathValue = (p) => {
  if (__fsIsBytes(p)) return globalThis.__ttPathOfBytes(p);
  if (p !== null && typeof p === 'object' && typeof p.href === 'string' && typeof p.protocol === 'string') return globalThis.__fileURLToPath(p);
  return String(p);
};
const __fsPath = (p) => {
  const path = __fsPathValue(p);
  if (path.includes('\0')) throw __argValueError('path', 'must be a string, Uint8Array, or URL without null bytes', p);
  return globalThis.__ttChdirActive ? __fsFromFolder(path) : path;
};
// A path from the working directory of the test. That one has no links, so the dots at the start are
// resolved here. What follows is the system's: `link/..` is the folder above the one the link leads to.
function __fsFromFolder(path) {
  if (path === '' || __path.isAbsolute(path)) return path;
  const [dots] = /^(?:\.{1,2}(?:\/+|$))*/.exec(path), rest = path.slice(dots.length);
  const start = __path.resolve(globalThis.__ttProcessCwd, dots);
  return __readdirJoin(start, rest || '.'); // (the dot: the folder itself, not what has its name by now)
}
// Vitest's: a test that ends its process has failed. (Jest ends the run there, which is not done here.)
function __processExit(code = globalThis.process.exitCode || 0) {
  if (globalThis.__ttJestProject) return;
  const file = globalThis.__ttFile;
  throw new Error(`process.exit unexpectedly called with "${code}"${file ? ` (test file: ${file})` : ''}`);
}
function __processChdir(directory) {
  if (typeof directory !== 'string') throw Object.assign(new TypeError('The directory argument must be a string'), { code: 'ERR_INVALID_ARG_TYPE' });
  const path = __fsFromFolder(directory);
  const stat = __stat(path, undefined, false);
  if (!stat.isDirectory()) throw Object.assign(new Error('ENOTDIR: not a directory, chdir ' + path), { code: 'ENOTDIR', syscall: 'chdir', path });
  globalThis.__ttProcessCwd = globalThis.__ttChdir(path);
  globalThis.__ttChdirActive = true;
}
// Node's Dirent / Stats: the kind is the S_IFMT bits (a Dirent keeps them under a symbol, so
// its own keys are `name` and `parentPath`; Stats reads them from `mode`).
const __S_IFMT = 0o170000;
const __kType = Symbol('type');
const __kinds = { isFile: 0o100000, isDirectory: 0o040000, isBlockDevice: 0o060000, isCharacterDevice: 0o020000, isSymbolicLink: 0o120000, isFIFO: 0o010000, isSocket: 0o140000 };
class Dirent {
  constructor(name, type, parentPath) { this.name = name; this.parentPath = parentPath; this[__kType] = type; }
}
class StatsBase {}
for (const [name, bits] of Object.entries(__kinds)) {
  Object.defineProperty(Dirent.prototype, name, { value: function () { return this[__kType] === bits; }, writable: true, configurable: true });
  Object.defineProperty(StatsBase.prototype, name, { value: function () { return (Number(this.mode) & __S_IFMT) === bits; }, writable: true, configurable: true });
}
const __statFields = ['dev', 'mode', 'nlink', 'uid', 'gid', 'rdev', 'blksize', 'ino', 'size', 'blocks', 'atimeMs', 'mtimeMs', 'ctimeMs', 'birthtimeMs'];
class Stats extends StatsBase {
  constructor(values) { super(); __loop.outside = true; __statFields.forEach((k, i) => { this[k] = values[i]; }); }
}
for (const t of ['atime', 'mtime', 'ctime', 'birthtime']) {
  Object.defineProperty(Stats.prototype, t, { get() { return new Date(Math.round(this[t + 'Ms'])); }, configurable: true, enumerable: false });
}
// `{ bigint: true }`: exact integers, and the times in nanoseconds too
class BigIntStats extends StatsBase {
  constructor(values) {
    super();
    __loop.outside = true;
    const times = __statFields.slice(10);
    __statFields.slice(0, 10).forEach((k, i) => { this[k] = values[i]; });
    times.forEach((k, i) => { this[k] = values[10 + i] / 1000000n; });
    times.forEach((k, i) => { this[k.replace('Ms', 'Ns')] = values[10 + i]; });
  }
}
for (const t of ['atime', 'mtime', 'ctime', 'birthtime']) {
  Object.defineProperty(BigIntStats.prototype, t, { get() { return new Date(Number(this[t + 'Ms'])); }, configurable: true, enumerable: false });
}
const __statBigint = (options) => Boolean(options && options.bigint);
const __fdStat = (fd, options) => (__statBigint(options) ? new BigIntStats(__fdOp('fstat', fd, 1)) : new Stats(__fdOp('fstat', fd)));
// statSync / lstatSync: `throwIfNoEntry: false` gives undefined for a missing entry.
const __stat = (p, options, lstat) => {
  const bigint = __statBigint(options);
  try { return new (bigint ? BigIntStats : Stats)(globalThis.__fs_stat(__fsPath(p), lstat, bigint)); }
  catch (e) { if (__statMissing(e, options)) return undefined; throw e; }
};
const __statMissing = (e, options) => Boolean(options) && options.throwIfNoEntry === false && (e.code === 'ENOENT' || e.code === 'ENOTDIR');
// readdirSync: sorted names, or Dirents with `withFileTypes`; `recursive` walks breadth-first
// as Node does (names relative to the base; a symlink to a directory is descended too).
// readdir recursive: a dirent is a directory when its mode is S_IFDIR directly, or it's a symlink
// whose target is a directory (statSync's throw on a broken link falls through as non-directory).
const __readdirIsDir = (full, type) => {
  if (type === 0o040000) return true;
  if (type === 0o120000) {
    try { return (globalThis.__fs_stat(full, false)[1] & __S_IFMT) === 0o040000; } catch (e) {}
  }
  return false;
};
const __readdirJoin = (dir, name) => (dir.endsWith('/') ? dir + name : dir + '/' + name);
// the entries [name, type, folder] under `base`
// (readdir goes into a link to a folder; opendir does not, nor before Node 26 does fs.promises.readdir with file types)
const __readdirEntries = (base, recursive, links = true) => {
  if (!recursive) return globalThis.__fs_readdir(base).map(([name, type]) => [name, type, base]);
  const out = [], queue = [base];
  for (let i = 0; i < queue.length; i++) {
    const dir = queue[i];
    for (const [name, type] of globalThis.__fs_readdir(dir)) {
      out.push([name, type, dir]);
      const full = __readdirJoin(dir, name);
      if (links ? __readdirIsDir(full, type) : type === 0o040000) queue.push(full);
    }
  }
  return out;
};
const __readdirNames = (path) => globalThis.__fs_readdir(path).map(([name]) => name);
// The folder of a Dirent: the path as it was given, or one that starts with it, and bytes below one of bytes or for names of bytes.
function __readdirFolder(dir, base, given, encoding) {
  const path = __fsPathValue(given);
  if (dir === base) return __fsIsBytes(given) ? given : __fsText(path);
  return __fsNamed(__path.join(path, dir.slice(base.length)), __fsIsBytes(given) || encoding === 'buffer' ? 'buffer' : undefined);
}
function __readdirDirents(entries, base, given, encoding) {
  const folders = new Map();
  return entries.map(([name, type, dir]) => {
    if (!folders.has(dir)) folders.set(dir, __readdirFolder(dir, base, given, encoding));
    return new Dirent(__fsNamed(name, encoding), type, folders.get(dir));
  });
}
const __readdir = (p, options) => __readdirOf(p, __fsGiven(options), true);
// (of all forms only this one, with file types, stays out of links to folders, until Node 26)
const __readdirPromised = (p, options) => {
  const given = __fsGiven(options);
  return __readdirOf(p, given, !given.withFileTypes || globalThis.__ttNodeFeatures >= 26);
};
const __readdirOf = (p, { recursive, withFileTypes, encoding }, links) => {
  const base = __fsPath(p);
  const entries = __readdirEntries(base, recursive, links);
  if (withFileTypes) return __readdirDirents(entries, base, p, encoding);
  const cut = base.length + (base.endsWith('/') ? 0 : 1);
  return entries.map(([name, , dir]) => __fsNamed(dir === base ? name : __readdirJoin(dir, name).slice(cut), encoding));
};
// readFileSync / writeFileSync / appendFileSync / mkdirSync / rmSync / rmdirSync / unlinkSync
// with Node's errors and options (turbo-test#86): a string with an encoding, else a Buffer; no
// implicit parent directories; mkdir `recursive`, rm `recursive` / `force`.
const __encodingOf = (o) => (typeof o === 'string' ? o : o && o.encoding) || null;
// A plain read is one native call; another flag than 'r' goes through a descriptor.
const __readWithFlag = (p, given) => {
  const fd = __openSync(p, given.flag);
  try { return __fdReadAll(fd, given); } finally { __fs.closeSync(fd); }
};
const __readFile = (p, options) => {
  const given = __fsGiven(options);
  if (typeof p === 'number') return __fdReadAll(__fdChecked(p), given);
  return (given.flag ?? 'r') === 'r' ? __readPlain(p, given.encoding) : __readWithFlag(p, given);
};
const __readPlain = (p, enc) => {
  const utf8 = enc === 'utf8' || enc === 'utf-8';
  const data = globalThis.__fs_readFile(__fsPath(p), utf8);
  if (utf8) return data;
  const buf = globalThis.Buffer.from(data.buffer, data.byteOffset, data.byteLength);
  return enc ? buf.toString(enc) : buf;
};
// the creation mode of a file written with { mode } (the umask applies, as for open)
const __writeMode = (options) => __fsFileMode(options !== null && typeof options === 'object' ? options.mode : undefined, 'mode');
// fs.promises takes a FileHandle where the other forms take its descriptor
const __fsHandleFd = (p) => {
  if (p instanceof FileHandle) {
    if (p.fd < 0) throw __fileClosed('open');
    return p.fd;
  }
  if (typeof p === 'number') __fsPathArg(p);
  return p;
};
const __writeFile = (p, data, append, options) => {
  const given = __fsGiven(options);
  __fsCheckData(data);
  if (typeof p === 'number') { __fdWriteAll(__fdChecked(p), data, given); return; }
  if (__writeNeedsFd(given)) return __writeThroughFd(p, data, append, given);
  return globalThis.__fs_writeFile(__fsPath(p), data, append, __writeMode(given));
};
// mkdir(path, mode) or mkdir(path, { recursive, mode })
const __mkdirMode = (options) => __fsFileMode(options !== null && typeof options === 'object' ? options.mode : options, 'mode');
const __mkdir = (p, options) => __fsText(globalThis.__fs_mkdir(__fsPath(p), !!(options && typeof options === 'object' && options.recursive), __mkdirMode(options)));
const __rm = (p, options) => {
  const path = __fsPath(p), o = options || {};
  const st = __rmStatOrNull(path, o);
  if (st === null) return;
  if ((st[1] & __S_IFMT) !== 0o040000) return globalThis.__fs_remove(path, 'unlink');
  if (!o.recursive) throw __rmEisDir(path);
  __rmWithRetry(path, o);
};
// Resolve the target's stat for __rm. Returns null when force+ENOENT (skip), rethrows
// otherwise.
const __rmStatOrNull = (path, o) => {
  try { return globalThis.__fs_stat(path, true); }
  catch (e) { if (o.force && e.code === 'ENOENT') return null; throw e; }
};
// Build Node's `rm` EISDIR SystemError for a directory passed without recursive.
const __rmEisDir = (path) => {
  path = __fsText(path);
  const e = new Error(`Path is a directory: rm returned EISDIR (is a directory) ${path}`);
  Object.defineProperty(e, 'name', { value: 'SystemError', configurable: true, writable: true });
  Object.assign(e, { code: 'ERR_FS_EISDIR', errno: 21, syscall: 'rm', path });
  return e;
};
// Retry transient OS races (mongodb-memory-server#455: mongod's shutdown flushes data
// files between its 'exit' event and the kernel releasing its file locks on macOS).
// Node's own fs.rm exposes maxRetries/retryDelay; apply a small default for
// recursive+force so library code that didn't set options still succeeds the way it
// does under Jest's isolate teardown.
const __rmWithRetry = (path, o) => {
  const maxRetries = typeof o.maxRetries === 'number' ? o.maxRetries : (o.force ? 5 : 0);
  const retryDelay = typeof o.retryDelay === 'number' ? o.retryDelay : 100;
  for (let attempt = 0; attempt <= maxRetries; attempt += 1) {
    const error = __rmOnce(path);
    if (!error) return;
    if (!__rmShouldRetry(error, attempt, maxRetries)) throw error;
    __busySleepMs(retryDelay * (attempt + 1));
  }
};
// One rm attempt; returns the caught error or null on success.
const __rmOnce = (path) => {
  try { globalThis.__fs_remove(path, 'rm'); return null; }
  catch (e) { return e; }
};
// Whether `error` is one of Node's retryable rm codes AND more attempts remain.
const __rmShouldRetry = (error, attempt, maxRetries) => attempt < maxRetries
  && __rmRetryableCodes.has(error.code);
const __rmRetryableCodes = new Set(['EBUSY', 'EMFILE', 'ENFILE', 'ENOTEMPTY', 'EPERM']);
// Synchronous sleep for rm-retry inter-attempt wait. Node's fs.rmSync spin-waits the
// same way; the backoff cap in __rm keeps total wait bounded (sum of 1..N * delay).
const __busySleepMs = (ms) => {
  const end = Date.now() + ms;
  while (Date.now() < end) { /* spin */ }
};
// An fs.promises operation is done at the call, and its promise settles from the event loop, as in
// Node: a loop that awaits file operations lets timers, sockets and watchers have their turn. They
// settle in their order, a few in one turn: Node's pool hands them over as its threads finish them,
// so what a program does after each never adds up to one long turn.
const __fsSettledPerTurn = 16;
let __fsSettling = [];
function __settleSome() {
  const jobs = __fsSettling.splice(0, __fsSettledPerTurn);
  if (__fsSettling.length) __scheduleInternal(__settleSome, 0);
  for (const next of jobs) next();
}
function __settleLater(job) {
  if (__fsSettling.push(job) === 1) __scheduleInternal(__settleSome, 0);
}
// What Node's pool computes, a hash or a signature, takes it microseconds: all that is asked for in
// one turn comes back together in the next. Each result has its promise jobs done before the next one
// is handed over.
let __computed = [];
function __settleComputed(job) {
  if (__computed.push(job) > 1) return;
  __scheduleInternal(() => {
    for (const result of __computed) __loop.handing.push(result);
    __computed = [];
    __handOver();
  }, 0);
}
function __handOver() {
  const { handing } = __loop, next = handing[__loop.handed];
  if (!next) return false;
  handing[__loop.handed++] = undefined;
  if (__loop.handed === handing.length) __dropHanding();
  next();
  return true;
}
function __dropHanding() { __loop.handing = []; __loop.handed = 0; }
// Callbacks that Node's pool calls and that are still to come.
let __poolCalls = 0;
const __poolBusy = () => __fsSettling.length + __computed.length + __loop.handing.length + __poolCalls + __fsWaiting.size > 0;
function __poolReset() {
  __fsSettling = []; __computed = []; __poolCalls = 0; __loop.phase = null;
  __dropHanding();
  __fsWaiting.clear();
}
// The file operations and hashes that a test left running settle before the file's result is told, so that an
// error of theirs counts. The bounds are for a program that never stops starting new ones: a loop
// that reads a large file has long turns.
const __leftFilesMs = 250;
async function __settleLeftFiles() {
  const end = __loop.realNow() + __leftFilesMs;
  for (let turn = 0; __poolBusy() && turn < 1000 && __loop.realNow() < end; turn++) await __realTick();
}
const __promisedCall = (operation) => new Promise((resolve, reject) => {
  try { const value = operation(); __settleLater(() => resolve(value)); }
  catch (error) { __settleLater(() => reject(error)); }
});
const __promised = (f) => (...a) => __promisedCall(() => f(...a));
const __fsArgumentError = (code, message, Type = TypeError) => Object.assign(new Type(message), { code });
const __fsCheckedPath = (value, name) => {
  const valid = typeof value === 'string' || __fsIsBytes(value) || value instanceof URL;
  if (!valid) throw __fsArgumentError('ERR_INVALID_ARG_TYPE', `The "${name}" argument must be of type string or an instance of Buffer or URL.` + __usageReceived(value));
  const path = __fsPath(value);
  if (path.includes('\0')) throw __fsArgumentError('ERR_INVALID_ARG_VALUE', `The "${name}" argument must not contain null bytes`);
  return path;
};
const __fsDeferred = (operation, callback) => {
  if (typeof callback !== 'function') throw __fsArgumentError('ERR_INVALID_ARG_TYPE', 'The callback argument must be a function');
  __realJobs.queueMicrotask(() => {
    let error = null, value;
    try { value = operation(); } catch (e) { error = e; }
    callback(error, value);
  });
};
const __tempOptions = (options) => {
  if (options != null && typeof options !== 'string' && typeof options !== 'object') throw __fsArgumentError('ERR_INVALID_ARG_TYPE', 'The options argument must be a string or object');
};
const __tempEncoding = (options) => {
  __tempOptions(options);
  const encoding = __encodingOf(options) || 'utf8';
  if (encoding !== 'buffer' && (typeof encoding !== 'string' || !__hashEncoding(encoding))) throw __fsArgumentError('ERR_INVALID_ARG_VALUE', `Invalid encoding: ${encoding}`);
  return encoding;
};
const __tempOperation = (prefix, options, sync) => {
  __fsCheckedPath(prefix, 'prefix');
  const encoding = __tempEncoding(options), given = __fsPathValue(prefix);
  // the prefix is the start of a name, and no path: nothing in it is resolved
  const relative = globalThis.__ttChdirActive && !__path.isAbsolute(given);
  const full = relative ? __readdirJoin(globalThis.__ttProcessCwd, given) : given;
  return () => __fsNamed(given + globalThis.__fs_mkdtemp(full, sync).slice(full.length), encoding);
};
const __mkdtempSync = (prefix, options) => __tempOperation(prefix, options, true)();
const __mkdtemp = (prefix, options, callback) => {
  if (typeof options === 'function') { callback = options; options = undefined; }
  return __fsDeferred(__tempOperation(prefix, options, false), callback);
};
const __copyMode = (mode) => {
  if (mode == null) return 0;
  if (typeof mode !== 'number') throw __fsArgumentError('ERR_INVALID_ARG_TYPE', 'The mode argument must be a number');
  if (!Number.isFinite(mode) || mode < 0 || mode > 7) throw __fsArgumentError('ERR_OUT_OF_RANGE', 'The mode argument must be between 0 and 7', RangeError);
  return mode | 0;
};
const __copyOperation = (source, destination, mode) => {
  const src = __fsCheckedPath(source, 'src'), dest = __fsCheckedPath(destination, 'dest'), flags = __copyMode(mode);
  return () => globalThis.__fs_copyFile(src, dest, flags);
};
const __realpathNative = (value, options) => {
  const path = __fsCheckedPath(value, 'path'), encoding = __tempEncoding(options);
  return __fsNamed(globalThis.__fs_realpath(path), encoding);
};
const __realpathSync = (value, options) => {
  const path = __fsIsBytes(value) || value instanceof URL ? value : String(value) || process.cwd();
  return __realpathNative(path, options);
};
__realpathSync.native = __realpathNative;
const __copyFileSync = (source, destination, mode) => __copyOperation(source, destination, mode)();
const __copyFile = (source, destination, mode, callback) => {
  if (typeof mode === 'function') { callback = mode; mode = undefined; }
  return __fsDeferred(__copyOperation(source, destination, mode), callback);
};
const __fs = {
  Dirent,
  Stats,
  existsSync: (p) => {
    let path;
    try { path = __fsPath(p); } catch { return false; } // not a path, so nothing is there
    return globalThis.__fs_existsSync(path);
  },
  realpathSync: __realpathSync,
  readFileSync: __readFile,
  writeFileSync: (p, data, options) => __writeFileSync(p, data, options),
  // a real append (O_APPEND on the Rust side), not read + rewrite: parallel workers appending to
  // one file would otherwise overwrite each other's lines.
  appendFileSync: (p, data, options) => __appendFileSync(p, data, options),
  mkdirSync: __mkdir,
  mkdtempSync: __mkdtempSync,
  mkdtemp: __mkdtemp,
  copyFileSync: __copyFileSync,
  copyFile: __copyFile,
  rmSync: __rm,
  rmdirSync: (p) => globalThis.__fs_remove(__fsPath(p), 'rmdir'),
  unlinkSync: (p) => globalThis.__fs_remove(__fsPath(p), 'unlink'),
  statSync: (p, options) => __stat(p, options, false),
  lstatSync: (p, options) => __stat(p, options, true),
  readdirSync: __readdir,
  symlinkSync: (target, p) => globalThis.__fs_symlinkSync(__fsPathValue(target), __fsPath(p)),
  promises: {
    symlink: __promised((target, p) => __fs.symlinkSync(target, p)),
    readFile: __promised((p, options) => {
      const { encoding, flag } = __fsGiven(options);
      return __readFile(__fsHandleFd(p), { encoding, flag: flag || 'r' });
    }),
    writeFile: __promised((p, data, options) => __writeFile(__fsHandleFd(p), data, false, options)),
    appendFile: __promised((p, data, options) => __writeFile(__fsHandleFd(p), data, true, options)),
    mkdir: __promised(__mkdir),
    mkdtemp: __promised((prefix, options) => __tempOperation(prefix, options, false)()),
    copyFile: __promised(__copyFileSync),
    rm: __promised(__rm),
    rmdir: __promised((p) => globalThis.__fs_remove(__fsPath(p), 'rmdir')),
    unlink: __promised((p) => globalThis.__fs_remove(__fsPath(p), 'unlink')),
    readdir: __promised(__readdirPromised),
    stat: __promised((p, options) => __stat(p, options, false)),
    lstat: __promised((p, options) => __stat(p, options, true)),
  },
};
/* __TT_NODE_FS_WALK__ */
/* __TT_NODE_FS_HANDLES__ */
/* __TT_NODE_FS_DIR__ */
/* __TT_NODE_FS_MORE__ */
/* __TT_NODE_FS_CALLBACKS__ */
/* __TT_NODE_FS_ABORT__ */
const __module = {
  // a require(): the `require` export condition (turbo-test#134)
  createRequire: (url) => {
    const file = String(url).startsWith('file:') ? globalThis.__fileURLToPath(url) : String(url);
    return globalThis.__mkRequire(globalThis.__dirnameOf(file), false, undefined, file);
  },
  Module: function () {},
  builtinModules: [],
};
/* __TT_NODE_MODULE_STRIP__ */
let __seedCtr = 1;
function __pseudoRandomBytes(n) {
  const b = new Uint8Array(n);
  for (let i = 0; i < n; i++) { __seedCtr = (__seedCtr * 1103515245 + 12345) & 0x7fffffff; b[i] = (__seedCtr >> 16) & 255; }
  return b;
}
function __hashError(message, code) { return Object.assign(new Error(message), { code }); }
function __hashEncoding(enc) {
  const name = String(enc || 'utf8').toLowerCase().replace(/-/g, '');
  const aliases = { binary: 'latin1', 'ucs2': 'utf16le' };
  const normalized = aliases[name] || name;
  if (!['utf8', 'hex', 'base64', 'base64url', 'ascii', 'latin1', 'utf16le'].includes(normalized)) return undefined;
  return normalized;
}
function __hashHexBytes(data) {
  if (data.length % 2) throw __codecError(TypeError, 'ERR_INVALID_ARG_VALUE', `The argument 'encoding' is invalid for data of length ${data.length}. Received 'hex'`);
  const bytes = [];
  for (let i = 0; i < data.length; i += 2) {
    const pair = data.slice(i, i + 2);
    if (!/^[0-9a-f]{2}$/i.test(pair)) break;
    bytes.push(parseInt(pair, 16));
  }
  return new Uint8Array(bytes);
}
function __hashUtf16Output(bytes) {
  let output = '';
  for (let i = 0; i + 1 < bytes.length; i += 2) output += String.fromCharCode(bytes[i] | (bytes[i + 1] << 8));
  return output;
}
function __hashLatinBytes(data) {
  const bytes = new Uint8Array(data.length);
  for (let i = 0; i < data.length; i++) bytes[i] = data.charCodeAt(i) & 255;
  return bytes;
}
function __hashStringBytes(data, encoding) {
  const enc = __hashEncoding(encoding) || 'utf8';
  if (enc === 'hex') return __hashHexBytes(data);
  if (enc === 'ascii' || enc === 'latin1') return __hashLatinBytes(data);
  if (enc !== 'utf16le') return globalThis.Buffer.from(data, enc);
  const bytes = new Uint8Array(data.length * 2);
  for (let i = 0; i < data.length; i++) { const c = data.charCodeAt(i); bytes[i * 2] = c & 255; bytes[i * 2 + 1] = c >>> 8; }
  return bytes;
}
function __hashBytes(data, encoding) {
  if (typeof data === 'string') return __hashStringBytes(data, encoding);
  if (!ArrayBuffer.isView(data)) throw __usageTypeError('data', 'argument', 'string or an instance of Buffer, TypedArray, or DataView', data);
  return new Uint8Array(new Uint8Array(data.buffer, data.byteOffset, data.byteLength));
}
function __hashOutput(bytes, encoding) {
  const enc = encoding && __hashEncoding(encoding);
  bytes = globalThis.Buffer.from(bytes);
  if (!enc) return bytes;
  if (enc === 'latin1') return Array.from(bytes, (b) => String.fromCharCode(b)).join('');
  if (enc === 'ascii') return Array.from(bytes, (b) => String.fromCharCode(b & 127)).join('');
  if (enc === 'utf16le') return __hashUtf16Output(bytes);
  return bytes.toString(enc);
}
function __hashDigest(name, bytes) {
  if (name === 'sha1') return globalThis.__ttSha1(bytes);
  if (name === 'sha256') return globalThis.__ttSha256(bytes);
  return globalThis.__ttCryptoHashes('hash-' + name, new Uint8Array(), bytes, 0, 0);
}
// WebCrypto SubtleCrypto uses the native keyed-hash, AES-GCM and entropy backends.
const __subtleKeyMaterial = new WeakMap();
function __subtleAlgoName(algorithm) {
  const name = typeof algorithm === 'string' ? algorithm : algorithm && algorithm.name;
  if (typeof name !== 'string') throw new TypeError('Algorithm name must be a string');
  return name.toUpperCase();
}
function __subtleBytes(data) {
  if (data instanceof ArrayBuffer) return new Uint8Array(data.slice(0));
  if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer.slice(data.byteOffset, data.byteOffset + data.byteLength));
  throw new TypeError('The data argument must be an ArrayBuffer or ArrayBufferView');
}
// WebCrypto's HMAC and digest hashes, by the native digest's name.
const __subtleHmacHashes = { 'SHA-1': 'sha1', 'SHA-256': 'sha256', 'SHA-384': 'sha384', 'SHA-512': 'sha512' };
// an HMAC key's default length: the hash's block size
const __subtleHmacBlockBits = { sha1: 512, sha256: 512, sha384: 1024, sha512: 1024 };
function __subtleHmacHash(algorithm) {
  const hash = algorithm && algorithm.hash;
  const name = (typeof hash === 'string' ? hash : hash && hash.name || '').toUpperCase();
  const mapped = __subtleHmacHashes[name];
  if (mapped) return mapped;
  throw new DOMException(`Unsupported HMAC hash: ${__shownText(name || hash)}`, 'NotSupportedError');
}
function __subtleSecret(algorithm, extractable, usages, material) {
  return __subtleMakeKey('secret', algorithm, extractable, usages, material);
}
function __subtleHmacKey(bytes, hash, extractable, usages, length = bytes.length * 8) {
  const algorithm = { name: 'HMAC', hash: { name: hash.replace('sha', 'SHA-') }, length };
  return __subtleSecret(algorithm, extractable, usages, { bytes, hash });
}
function __subtleAesKey(name, bytes, extractable, usages) {
  const keys = __subtleAesUsages(name, usages);
  if (![16, 24, 32].includes(bytes.length)) throw new DOMException('Invalid key length', 'DataError');
  return __subtleSecret({ name, length: bytes.length * 8 }, extractable, keys, { bytes, aes: name });
}
function __subtleGenerationUsages(usages, supported) {
  const keys = Array.from(new Set(usages));
  if (keys.length === 0 || keys.some(usage => !supported.includes(usage))) {
    throw new DOMException('Invalid key usages', 'SyntaxError');
  }
  return keys;
}
function __subtleGenerateHmac(algorithm, extractable, usages) {
  const hash = __subtleHmacHash(algorithm);
  const length = algorithm.length === undefined ? __subtleHmacBlockBits[hash] : Number(algorithm.length);
  if (!Number.isInteger(length) || length < 0 || length > 0xffffffff) throw new TypeError('Invalid HMAC key length');
  if (length === 0) throw new DOMException('HMAC key length cannot be zero', 'OperationError');
  const keys = __subtleGenerationUsages(usages, ['sign', 'verify']);
  const bytes = globalThis.__ttRandomBytes(Math.ceil(length / 8));
  if (length % 8) bytes[bytes.length - 1] &= 0xff << (8 - length % 8);
  return __subtleHmacKey(bytes, hash, extractable, keys, length);
}
function __subtleGenerateAes(algorithm, extractable, usages) {
  const length = Number(__subtleMember(algorithm, 'length', 'AesKeyGenParams'));
  if (![128, 192, 256].includes(length)) throw new DOMException('AES key length must be 128, 192, or 256 bits', 'OperationError');
  const keys = __subtleGenerationUsages(usages, ['encrypt', 'decrypt', 'wrapKey', 'unwrapKey']);
  return __subtleAesKey(__subtleAlgoName(algorithm), globalThis.__ttRandomBytes(length / 8), extractable, keys);
}
function __subtleCryptoBufferOf(bytes) {
  const copy = new Uint8Array(bytes);
  return copy.buffer;
}
function __subtleUsage(material, usage) {
  if (!material?.usages.has(usage)) throw new DOMException(`Key cannot be used for ${usage}`, 'InvalidAccessError');
}
function __subtleHmacDigest(material, data) {
  return new Uint8Array(globalThis.__ttCryptoHashes('hmac-' + material.hash, material.bytes, __subtleBytes(data), 0, 0));
}
function __subtleAesParams(params) {
  if (!params?.iv) throw new TypeError('AES-GCM requires an iv');
  const iv = __subtleBytes(params.iv);
  if (iv.length !== 12) throw new DOMException('AES-GCM currently requires a 12-byte IV', 'OperationError');
  const aad = params.additionalData ? __subtleBytes(params.additionalData) : new Uint8Array(0);
  const tagLength = params.tagLength == null ? 16 : (params.tagLength / 8) | 0;
  return { iv, aad, tagLength };
}
function __subtleEnsureAesBackend() {
  if (typeof globalThis.__ttAesGcm !== 'function') __runtimeEnsureBackend();
  if (typeof globalThis.__ttAesGcm !== 'function') throw new DOMException('AES-GCM backend unavailable', 'NotSupportedError');
}
function __subtleAesCrypt(decrypt, key, params, data) {
  const { iv, aad, tagLength } = __subtleAesParams(params);
  __subtleEnsureAesBackend();
  try { return globalThis.__ttAesGcm(decrypt, key.bytes, iv, data, aad, tagLength); }
  catch (e) { throw new DOMException(e && e.message || String(e), 'OperationError'); }
}
/* __TT_NODE_WEBCRYPTO_KEYS__ */
/* __TT_NODE_WEBCRYPTO_PBKDF2__ */
/* __TT_NODE_WEBCRYPTO_HKDF__ */
const __subtleCrypto = {
  async digest(algorithm, data) {
    const name = __subtleAlgoName(algorithm);
    const bytes = __subtleBytes(data);
    const hash = __subtleHmacHashes[name];
    if (hash) return __subtleCryptoBufferOf(__hashDigest(hash, bytes));
    throw new DOMException(`Unrecognized algorithm name: ${__shownText(name)}`, 'NotSupportedError');
  },
  async importKey(format, keyData, algorithm, extractable, usages) {
    const name = __subtleAlgoName(algorithm);
    const backend = __subtleBackendOf(name);
    if (backend) return backend.importKey(format, keyData, name, extractable, usages, algorithm);
    if (format !== 'raw') throw new DOMException(`Unsupported key format: ${__shownText(format)}`, 'NotSupportedError');
    return __subtleSecretImport(name, __subtleBytes(keyData), algorithm, extractable, usages);
  },
  async generateKey(algorithm, extractable, usages) {
    const name = __subtleAlgoName(algorithm);
    const backend = __subtleBackendOf(name);
    if (backend) return backend.generate(name, extractable, usages, algorithm);
    if (name === 'HMAC') return __subtleGenerateHmac(algorithm, extractable, usages);
    if (__subtleAesNames.includes(name)) return __subtleGenerateAes(algorithm, extractable, usages);
    throw new DOMException(`Unsupported key generation algorithm: ${__shownText(name)}`, 'NotSupportedError');
  },
  async deriveBits(algorithm, key, length) { return __subtleKeyBits(algorithm, key, length, 'deriveBits'); },
  deriveKey: __subtleDeriveKey,
  exportKey: __subtleExportKey,
  async sign(algorithm, key, data) {
    const backend = __subtleSignerOf(__subtleAlgoName(algorithm));
    if (backend) return backend.sign(algorithm, key, data);
    const material = __subtleHmacMaterial(algorithm, key, 'sign');
    return __subtleCryptoBufferOf(__subtleHmacDigest(material, data));
  },
  async verify(algorithm, key, signature, data) {
    const backend = __subtleSignerOf(__subtleAlgoName(algorithm));
    if (backend) return backend.verify(algorithm, key, signature, data);
    const material = __subtleHmacMaterial(algorithm, key, 'verify');
    const expected = __subtleHmacDigest(material, data);
    const got = __subtleBytes(signature);
    if (got.length !== expected.length) return false;
    let r = 0;
    for (let i = 0; i < expected.length; i++) r |= expected[i] ^ got[i];
    return r === 0;
  },
  async encrypt(algorithm, key, data) {
    if (__subtleAlgoName(algorithm) === 'RSA-OAEP') return __subtleRsaEc().encrypt(algorithm, key, data);
    return __subtleAesOperation(false, algorithm, key, data);
  },
  async decrypt(algorithm, key, data) {
    if (__subtleAlgoName(algorithm) === 'RSA-OAEP') return __subtleRsaEc().decrypt(algorithm, key, data);
    return __subtleAesOperation(true, algorithm, key, data);
  },
};
// Node does these in its pool, so timers and sockets have their turn before a result is there. An
// argument that is wrong rejects at once.
for (const name of ['digest', 'sign', 'verify', 'encrypt', 'decrypt', 'deriveBits', 'deriveKey', 'generateKey']) {
  const run = __subtleCrypto[name];
  __subtleCrypto[name] = { async [name](...args) {
    const result = await run.apply(this, args);
    return new Promise((resolve) => __settleComputed(() => resolve(result)));
  } }[name];
}
for (const name of ['wrapKey', 'unwrapKey']) {
  __subtleCrypto[name] = async () => { throw new DOMException(`${name} is not supported`, 'NotSupportedError'); };
}

/* __TT_NODE_CRYPTO_HASHES__ */
/* __TT_NODE_RANDOM__ */
const __randomArrayFields = Object.getOwnPropertyDescriptors(Object.getPrototypeOf(Uint8Array.prototype));
const __randomIntegerArrayNames = new Set(['Int8Array', 'Uint8Array', 'Uint8ClampedArray', 'Int16Array', 'Uint16Array', 'Int32Array', 'Uint32Array', 'BigInt64Array', 'BigUint64Array']);
function __getRandomValues(array) {
  if (!ArrayBuffer.isView(array)) throw new TypeError('The data argument must be an ArrayBufferView');
  const name = __randomArrayFields[Symbol.toStringTag].get.call(array);
  if (!__randomIntegerArrayNames.has(name)) throw new DOMException('The data argument must be an integer-type TypedArray', 'TypeMismatchError');
  const length = __randomArrayFields.byteLength.get.call(array);
  if (length > 65536) throw new DOMException('The requested length exceeds 65536 bytes', 'QuotaExceededError');
  const bytes = new Uint8Array(__randomArrayFields.buffer.get.call(array), __randomArrayFields.byteOffset.get.call(array), length);
  bytes.set(globalThis.__ttRandomBytes(length));
  return array;
}
// The `length` bytes of `view` from `start`; a range outside it is Node's out-of-range error.
function __viewRange(view, start, length) {
  if (!(start >= 0 && length >= 0 && start + length <= view.byteLength)) throw Object.assign(new RangeError('The value of "size + offset" is out of range'), { code: 'ERR_OUT_OF_RANGE' });
  return new Uint8Array(view.buffer, view.byteOffset + start, length);
}
// crypto.randomFillSync (Node 7.10 and later): `offset` and `size` count the view's elements.
function __randomFillSync(target, offset = 0, size) {
  const view = ArrayBuffer.isView(target) ? target : new Uint8Array(target);
  const unit = view.BYTES_PER_ELEMENT || 1;
  const length = size === undefined ? view.byteLength - offset * unit : size * unit;
  __viewRange(view, offset * unit, length).set(__secureRandomBytes(length));
  return target;
}
function __timingSafeBytes(name, value) {
  if (ArrayBuffer.isView(value)) return new Uint8Array(value.buffer, value.byteOffset, value.byteLength);
  if (value instanceof ArrayBuffer || value instanceof SharedArrayBuffer) return new Uint8Array(value);
  throw __codecError(TypeError, 'ERR_INVALID_ARG_TYPE', `The "${name}" argument must be an instance of ArrayBuffer, Buffer, TypedArray, or DataView.`);
}
function __timingSafeEqual(a, b) {
  if (a.length !== b.length) throw __codecError(RangeError, 'ERR_CRYPTO_TIMING_SAFE_EQUAL_LENGTH', 'Input buffers must have the same byte length');
  let difference = 0;
  for (let i = 0; i < a.length; i++) difference |= a[i] ^ b[i];
  return difference === 0;
}
const __crypto = {
  randomUUID: () => {
    const b = __secureRandomBytes(16);
    b[6] = (b[6] & 0x0f) | 0x40; b[8] = (b[8] & 0x3f) | 0x80;
    const h = Array.from(b, (x) => x.toString(16).padStart(2, '0'));
    return `${h[0]}${h[1]}${h[2]}${h[3]}-${h[4]}${h[5]}-${h[6]}${h[7]}-${h[8]}${h[9]}-${h[10]}${h[11]}${h[12]}${h[13]}${h[14]}${h[15]}`;
  },
  randomBytes: __secureRandomBytes,
  randomFillSync: __randomFillSync,
  getRandomValues: __getRandomValues,
  randomInt: (min, max) => { if (max === undefined) { max = min; min = 0; } return min + (__pseudoRandomBytes(4).reduce((a, x) => a * 256 + x, 0) % (max - min)); },
  // Backend-only capabilities stay explicit errors in the lean DOM profile.
  createCipheriv: __runtimeBackendUnavailable('crypto.createCipheriv'),
  createDecipheriv: __runtimeBackendUnavailable('crypto.createDecipheriv'),
  createSign: __runtimeBackendUnavailable('crypto.createSign'),
  createVerify: __runtimeBackendUnavailable('crypto.createVerify'),
  pbkdf2Sync: __runtimeBackendUnavailable('crypto.pbkdf2Sync'),
  scryptSync: __runtimeBackendUnavailable('crypto.scryptSync'),
  timingSafeEqual: (buf1, buf2) => __timingSafeEqual(__timingSafeBytes('buf1', buf1), __timingSafeBytes('buf2', buf2)),
};
Object.assign(__crypto, __nodeCryptoHashes); // Hash and Hmac: src/node_crypto_classes.js
for (const name of ['generateKeyPairSync', 'generateKeyPair', 'pbkdf2', 'hkdfSync', 'hkdf', 'scrypt', 'createSecretKey', 'createECDH', 'createPrivateKey', 'createPublicKey', 'X509Certificate']) {
  __crypto[name] = __runtimeBackendUnavailable('crypto.' + name);
}
// Empty metadata is safe to enumerate for shared HMAC imports; RSA constants are backend-only.
__crypto.constants = Object.freeze(Object.create(null));
if (typeof globalThis.crypto === 'undefined' || !globalThis.crypto.randomUUID) {
  globalThis.crypto = Object.assign(globalThis.crypto || {}, { randomUUID: __crypto.randomUUID, getRandomValues: __crypto.getRandomValues });
}
// WebCrypto subtle covers DOM and node envs identically (turbo-test#462). The DOM env sets
// globalThis.crypto first; replace any partial subtle from it with the full implementation.
globalThis.crypto.subtle = __subtleCrypto;
__crypto.webcrypto = globalThis.crypto;
__crypto.subtle = globalThis.crypto.subtle;
function __unhandledEventError(value) {
  if (value instanceof Error) throw value;
  const error = new Error('Unhandled error.' + (value === undefined ? '' : ' (' + String(value) + ')'));
  error.code = 'ERR_UNHANDLED_ERROR';
  error.context = value;
  throw error;
}
const __eventState = (emitter) => emitter._ev || (emitter._ev = Object.create(null));
const __eventListeners = (emitter, event) => (emitter._ev && emitter._ev[event]) || [];
// A function constructor, as Node's: legacy subclasses (readable-stream's Stream, turbo-test#404)
// initialise through EventEmitter.call(this). Like Node's init, a receiver whose listener state
// is missing or only inherited gets its own.
function __EventEmitter(options) {
  'use strict'; // a call without a receiver throws, as Node's
  if (this._ev === undefined || this._ev === Object.getPrototypeOf(this)._ev) this._ev = Object.create(null);
  if (options?.captureRejections !== undefined) __eventCaptures(this, options.captureRejections);
  else if (__EventEmitter.prototype[__kCapture]) __eventCaptures(this, true); // stays when the default changes
}
const __kCapture = Symbol('kCapture');
function __eventCaptures(emitter, on) {
  if (typeof on !== 'boolean') throw __usageTypeError('options.captureRejections', 'property', 'boolean', on);
  Object.defineProperty(emitter, __kCapture, { value: on, writable: true, configurable: true });
}
// With `captureRejections` the rejection of a listener goes to the emitter: to its method of that
// name, or as an 'error' that is not captured again.
function __eventRejected(emitter, error, event, args) {
  const own = emitter[Symbol.for('nodejs.rejection')];
  if (typeof own === 'function') { own.call(emitter, error, event, ...args); return; }
  const before = emitter[__kCapture];
  __eventCaptures(emitter, false);
  try { emitter.emit('error', error); } finally { __eventCaptures(emitter, before); }
}
function __eventCaptured(emitter, event, args, result) {
  try {
    const then = result === null || typeof result !== 'object' ? undefined : result.then;
    if (typeof then === 'function') then.call(result, undefined, (error) => __realJobs.nextTick(() => __eventRejected(emitter, error, event, args)));
  } catch (error) { emitter.emit('error', error); }
}
// 'newListener' and 'removeListener' name the function that was given, not its once() wrapper
function __eventTold(emitter, state, told, name, listener) {
  if (state[told]?.length) emitter.emit(told, name, listener?.listener ?? listener);
}
function __eventOnce(emitter, name, listener) {
  function once(...args) { emitter.removeListener(name, once); return listener.apply(this, args); }
  once.listener = listener;
  return once;
}
// with a 'removeListener' listener each removal is told, that listener's own last
function __eventRemoveEach(emitter, name) {
  const names = name === undefined ? emitter.eventNames().filter((one) => one !== 'removeListener').concat('removeListener') : [name];
  for (const one of names) for (const listener of emitter.rawListeners(one).reverse()) emitter.removeListener(one, listener);
}
class __EventEmitterMethods {
  on(e, f) {
    __eventTold(this, __eventState(this), 'newListener', e, f);
    const state = __eventState(this); // read again: the 'newListener' listener may have replaced it
    (state[e] || (state[e] = [])).push(f);
    return this;
  }
  once(e, f) { return this.on(e, __eventOnce(this, e, f)); }
  // the one added last goes, when it was added more than once
  removeListener(e, f) {
    const list = __eventListeners(this, e);
    const at = list.findLastIndex((x) => x === f || x.listener === f);
    if (at < 0) return this;
    if (list.length === 1) delete this._ev[e];
    else this._ev[e] = list.toSpliced(at, 1);
    __eventTold(this, this._ev, 'removeListener', e, f);
    return this;
  }
  removeAllListeners(e) {
    if (!this._ev) return this;
    if (__eventListeners(this, 'removeListener').length) { __eventRemoveEach(this, e); return this; }
    if (e !== undefined) delete this._ev[e];
    else this._ev = Object.create(null);
    return this;
  }
  emit(e, ...a) {
    const listeners = __eventListeners(this, e).slice();
    if (e === 'error' && listeners.length === 0) __unhandledEventError(a[0]);
    if (this[__kCapture]) for (const listener of listeners) __eventCaptured(this, e, a, listener.apply(this, a));
    else listeners.forEach((f) => f.apply(this, a));
    return listeners.length > 0;
  }
  listeners(e) { return __eventListeners(this, e).map((f) => f.listener || f); }
  listenerCount(e) { return __eventListeners(this, e).length; }
  setMaxListeners(n) { this._maxListeners = n; return this; }
  getMaxListeners() { return this._maxListeners ?? __EventEmitter.defaultMaxListeners; }
  prependListener(e, f) {
    __eventTold(this, __eventState(this), 'newListener', e, f);
    const state = __eventState(this);
    (state[e] || (state[e] = [])).unshift(f);
    return this;
  }
  prependOnceListener(e, f) { return this.prependListener(e, __eventOnce(this, e, f)); }
  rawListeners(e) { return __eventListeners(this, e).slice(); }
  eventNames() { return Reflect.ownKeys(this._ev || {}).filter((name) => this._ev[name].length); }
}
// Node exposes enumerable prototype methods; libraries such as Mongoose copy them with for-in.
for (const name of Object.getOwnPropertyNames(__EventEmitterMethods.prototype).filter((name) => name !== 'constructor')) {
  const method = Object.getOwnPropertyDescriptor(__EventEmitterMethods.prototype, name);
  Object.defineProperty(__EventEmitter.prototype, name, { ...method, enumerable: true });
}
// As in Node, the aliases are the same functions: an alias that dispatched through `this` would
// recurse when a subclass aliases its override and calls the original from it (readable-stream
// v4's removeListener / off, turbo-test#404).
__EventEmitter.prototype.addListener = __EventEmitter.prototype.on;
__EventEmitter.prototype.off = __EventEmitter.prototype.removeListener;
Object.defineProperty(__EventEmitter.prototype, __kCapture, { value: false, writable: true, configurable: true });
/* __TT_NODE_FS_WATCH__ */
/* __TT_NODE_WARNINGS__ */
/* __TT_NODE_PROCESS_USAGE__ */
/* __TT_NODE_PROCESS_IDS__ */
// Node's AbortError is a class of its own, which `error.constructor.name` and inspect() tell.
const { AbortError: __AbortError } = { AbortError: class extends Error {
  constructor(message = 'The operation was aborted', options = undefined) {
    super(message, options);
    this.code = 'ABORT_ERR';
    this.name = 'AbortError';
  }
} };
// events.once / events.on as Node's: an 'error' event rejects (unless 'error' is awaited), an
// aborted signal rejects with an AbortError, EventTarget sources use addEventListener.
const __eventsAbortError = (signal) => new __AbortError(undefined, { cause: signal?.reason });
function __eventsListen(emitter, name, listener) {
  if (typeof emitter?.on === 'function') { emitter.on(name, listener); return () => emitter.removeListener(name, listener); }
  if (typeof emitter?.addEventListener !== 'function') throw __targetTypeError('emitter', 'an instance of EventEmitter', emitter);
  emitter.addEventListener(name, listener);
  return () => emitter.removeEventListener(name, listener);
}
function __eventsOnce(emitter, name, options = {}) {
  const signal = options.signal;
  if (signal?.aborted) return Promise.reject(__eventsAbortError(signal));
  return new Promise((resolve, reject) => {
    const cleanups = [];
    const done = () => cleanups.forEach((f) => f());
    cleanups.push(__eventsListen(emitter, name, (...args) => { done(); resolve(typeof emitter.on === 'function' ? args : [args[0]]); }));
    if (name !== 'error' && typeof emitter.on === 'function') cleanups.push(__eventsListen(emitter, 'error', (error) => { done(); reject(error); }));
    if (signal) {
      const abort = () => { done(); reject(__eventsAbortError(signal)); };
      signal.addEventListener('abort', abort, __abortListenOptions);
      cleanups.push(() => signal.removeEventListener('abort', abort));
    }
  });
}
function __eventsOn(emitter, name, options = {}) {
  const signal = options.signal;
  if (signal?.aborted) throw __eventsAbortError(signal);
  const queue = [], waiting = [];
  let error = null, finished = false;
  const settle = () => {
    while (waiting.length && (queue.length || error || finished)) {
      const { resolve, reject } = waiting.shift();
      if (queue.length) resolve({ value: queue.shift(), done: false });
      else if (error) { reject(error); error = null; finished = true; }
      else resolve({ value: undefined, done: true });
    }
  };
  const cleanups = [__eventsListen(emitter, name, (...args) => { queue.push(args); settle(); })];
  if (name !== 'error' && typeof emitter.on === 'function') cleanups.push(__eventsListen(emitter, 'error', (e) => { error = e; stop(); settle(); }));
  const stop = () => { cleanups.forEach((f) => f()); cleanups.length = 0; };
  if (signal) {
    const abort = () => { error = __eventsAbortError(signal); stop(); settle(); };
    signal.addEventListener('abort', abort, __abortListenOptions);
    cleanups.push(() => signal.removeEventListener('abort', abort));
  }
  return {
    next() {
      if (queue.length) return Promise.resolve({ value: queue.shift(), done: false });
      if (error) { const e = error; error = null; finished = true; return Promise.reject(e); }
      if (finished) return Promise.resolve({ value: undefined, done: true });
      return new Promise((resolve, reject) => waiting.push({ resolve, reject }));
    },
    return() { stop(); finished = true; settle(); return Promise.resolve({ value: undefined, done: true }); },
    throw(e) { stop(); error = e; settle(); return Promise.reject(e); },
    [Symbol.asyncIterator]() { return this; },
  };
}
// A target of the DOM environment keeps its listeners to itself: it has no limit and none are listed.
const __isForeignTarget = (value) => typeof value?.addEventListener === 'function';
const __eventsSourceError = (name, value) => __targetTypeError(name, 'an instance of EventEmitter or EventTarget', value);
function __setTargetLimit(target, n) {
  if (__isTarget(target)) { target[__kMaxListeners] = n; target[__kMaxListenersWarned] = false; }
  else if (typeof target?.setMaxListeners === 'function') target.setMaxListeners(n);
  else if (!__isForeignTarget(target)) throw __eventsSourceError('eventTargets', target);
}
function __eventsSetMaxListeners(n = __EventEmitter.defaultMaxListeners, ...targets) {
  if (typeof n !== 'number') throw __targetTypeError('setMaxListeners', 'of type number', n);
  if (!(n >= 0)) throw __codecError(RangeError, 'ERR_OUT_OF_RANGE', `The value of "setMaxListeners" is out of range. It must be >= 0. Received ${n}`);
  if (!targets.length) __EventEmitter.defaultMaxListeners = n;
  targets.forEach((target) => __setTargetLimit(target, n));
}
function __eventsGetListeners(emitter, name) {
  if (typeof emitter?.listeners === 'function') return emitter.listeners(name);
  if (!__isForeignTarget(emitter)) throw __eventsSourceError('emitter', emitter);
  const list = [];
  for (let entry = emitter[__kEvents]?.get(name)?.next; entry !== undefined; entry = entry.next) list.push(entry.original);
  return list;
}
function __eventsListenerCount(emitter, name) {
  if (typeof emitter?.listenerCount === 'function') return emitter.listenerCount(name);
  return __eventsGetListeners(emitter, name).length;
}
const __events = Object.assign(__EventEmitter, { EventEmitter: __EventEmitter, default: __EventEmitter, once: __eventsOnce, on: __eventsOn,
  errorMonitor: Symbol('events.errorMonitor'), captureRejectionSymbol: Symbol.for('nodejs.rejection'), defaultMaxListeners: 10, addAbortListener: __addAbortListener,
  setMaxListeners: __eventsSetMaxListeners, getEventListeners: __eventsGetListeners, listenerCount: __eventsListenerCount });
/* __TT_NODE_STREAMS__ */
/* __TT_NODE_FS_STREAMS__ */
/* __TT_NODE_DIAGNOSTICS_CHANNEL__ */
// ---- Node's util.inspect / util.format (Node 26; turbo-test#93) ----
// The shape of Node's formatValue / formatRaw / reduceToSingleString / groupArrayElements:
// depth 2, breakLength 80, compact 3, maxArrayLength 100; console.log formats through it.
// `colors` (vitest's console under its coloured reporters, turbo-test#94) stylizes as Node's
// stylizeWithColor with inspect.styles, RegExps through Node's highlightRegExp.
const __inspectStyles = Object.assign(Object.create(null), { special: 'cyan', number: 'yellow', bigint: 'yellow', boolean: 'yellow', undefined: 'grey', null: 'bold', string: 'green', symbol: 'green',
  date: 'magenta', regexp: 'red', module: 'underline' });
const __inspectDefaults = Object.seal({ showHidden: false, depth: 2, colors: false, customInspect: true, showProxy: false, maxArrayLength: 100, maxStringLength: 10000, breakLength: 80, compact: 3, sorted: false,
  getters: false, numericSeparator: false });
// inspect.styles names the colour of a type, inspect.colors its codes; both can be changed
function __styleWithColor(str, type) {
  const style = __inspectStyles[type];
  // (one of a class of its own begins with the name of that)
  if (type === 'regexp' && style === 'red' && str[0] === '/') return __highlightRegExp(str);
  const codes = __util.inspect.colors[style];
  return codes === undefined ? str : `\x1b[${codes[0]}m${str}\x1b[${codes[1]}m`;
}
function __sty(ctx, str, type) {
  if (ctx.stylize) return ctx.stylize(str, type);
  return ctx.colors ? __styleWithColor(str, type) : str;
}
const __stripAnsi = (s) => s.replace(/\x1b\[[0-9;]*m/g, '');
// Node's highlightRegExp: the pattern's parts in the depth palette green, red, yellow, cyan,
// magenta (groups, classes, quantifiers, escapes, assertions), the flags after the closing `/`.
function __highlightRegExp(re) {
  const palette = [[32, 39], [31, 39], [33, 39], [36, 39], [35, 39]];
  let out = '';
  let i = 0;
  let depth = 0;
  let inClass = false;
  const write = (str) => { const c = palette[depth % palette.length] ?? palette[0]; out += `\x1b[${c[0]}m${str}\x1b[${c[1]}m`; };
  const writeDepth = (str, incDepth, incI) => { depth += incDepth; write(str); depth -= incDepth; i += incI; };
  const writeGroup = (start, end, decreaseDepth = 1) => {
    let seq = '';
    i++;
    while (i < re.length && re[i] !== end) seq += re[i++];
    if (i < re.length) {
      depth -= decreaseDepth;
      write(start);
      writeDepth(seq, 1, 1);
      write(end);
      depth += decreaseDepth;
    } else {
      writeDepth(start, 1, -seq.length);
    }
  };
  const readDigits = () => {
    let digits = '';
    while (i < re.length && re[i] >= '0' && re[i] <= '9') digits += re[i++];
    return digits;
  };
  // `\u{..}`/`\p{..}`/`\P{..}` inside a class: a composite form rendered as a group. Returns
  // true if handled and the caller should return early.
  const classEscapeComposite = (next, seq) => {
    if (re[i] !== '{') return false;
    if (next === 'u' || next === 'p' || next === 'P') { writeGroup(`${seq}{`, '}', 0); return true; }
    return false;
  };
  // inside a character class
  const classEscape = () => {
    let seq = '\\';
    i++;
    if (i < re.length) {
      seq += re[i++];
      const next = seq[1];
      if (classEscapeComposite(next, seq)) return;
      if (next === 'x') { seq += re.slice(i, i + 2); i += 2; }
    }
    write(seq);
  };
  const isRangeDash = (ch) => ch === '-' && re[i - 1] !== '[' && i + 1 < re.length && re[i + 1] !== ']';
  const classChar = (ch) => {
    if (ch === '\\') { classEscape(); return; }
    if (ch === ']') { depth--; write(']'); i++; inClass = false; return; }
    if (isRangeDash(ch)) { writeDepth('-', 1, 1); return; }
    write(ch); i++;
  };
  const namedGroup = () => {
    i++;
    const start = i;
    while (i < re.length && re[i] !== '>') i++;
    const name = re.slice(start, i);
    if (i < re.length && re[i] === '>') {
      depth--; write('?<'); writeDepth(name, 1, 0); write('>'); depth++; i++;
    } else {
      writeDepth('?<', -1, 0); write(name);
    }
  };
  // after `(?`
  const GROUP_PREFIX = new Set([':', '=', '!']);
  const GROUP_LOOKBEHIND = new Set(['=', '!']);
  const groupModifier = () => {
    const a = i < re.length ? re[i] : '';
    if (GROUP_PREFIX.has(a)) { writeDepth(`?${a}`, -1, 1); return; }
    if (a !== '<') { write('?'); return; }
    const b = i + 1 < re.length ? re[i + 1] : '';
    if (GROUP_LOOKBEHIND.has(b)) writeDepth(`?<${b}`, -1, 2);
    else namedGroup();
  };
  const openGroup = () => {
    write('('); depth++; i++;
    if (i < re.length && re[i] === '?') {
      i++;
      groupModifier();
    }
  };
  // Follow-up for `\<next>` when `next` opens a composite form (\u{..}, \xNN, \1.., \k<..>,
  // \p{..}, \P{..}); returns the updated `seq` or null if nothing special, and writes directly
  // for the forms that emit a writeGroup (returning 'done' then).
  const BRACE_ESCAPE = new Set(['u', 'p', 'P']);
  const escapeTailBrace = (seq, next) => {
    if (BRACE_ESCAPE.has(next) && re[i] === '{') { writeGroup(`${seq}{`, '}', 0); return true; }
    if (next === 'k' && re[i] === '<') { writeGroup(`${seq}<`, '>'); return true; }
    return false;
  };
  const escapeTail = (seq, next) => {
    if (next === 'x') { seq += re.slice(i, i + 2); i += 2; return seq; }
    if (next >= '0' && next <= '9') return seq + readDigits();
    if (escapeTailBrace(seq, next)) return 'done';
    return seq;
  };
  const escape = () => {
    let seq = '\\';
    i++;
    if (i < re.length) {
      seq += re[i++];
      if (i < re.length) {
        const r = escapeTail(seq, seq[1]);
        if (r === 'done') return;
        seq = r;
      }
    }
    writeDepth(seq, 1, 0);
  };
  // Close out a `{...}` quantifier: emit the closing brace if present, then a lazy '?' modifier.
  const closeQuantifier = () => {
    if (i < re.length && re[i] === '}') { depth--; write('}'); i++; }
    if (i < re.length && re[i] === '?') writeDepth('?', 3, 1);
  };
  const quantifier = () => {
    i++;
    const digits = readDigits();
    if (digits) { write('{'); depth++; writeDepth(digits, 1, 0); }
    if (i < re.length) {
      if (re[i] === ',') {
        if (!digits) { write('{'); depth++; }
        write(','); i++;
      } else if (!digits) {
        depth += 1; write('{'); depth -= 1;
        return;
      }
    }
    const digits2 = readDigits();
    if (digits2) writeDepth(digits2, 1, 0);
    closeQuantifier();
  };
  // A one-char token that writes at a lifted depth (operators |+*?,^$ at 3,1; '.' at 2,1).
  const stepLifted = '|+*?,^$';
  const stepSimple = { '(': openGroup, ')': () => { depth--; write(')'); i++; }, '\\': escape, '{': quantifier };
  const step = (ch) => {
    if (ch === '[') { write('['); depth++; i++; inClass = true; return; }
    const fn = stepSimple[ch];
    if (fn) return fn();
    if (stepLifted.indexOf(ch) !== -1) return writeDepth(ch, 3, 1);
    if (ch === '.') return writeDepth(ch, 2, 1);
    writeDepth(ch, 1, 1);
  };
  write('/');
  depth++;
  i = 1;
  while (i < re.length) {
    const ch = re[i];
    if (inClass) classChar(ch);
    else if (ch === '/') break;
    else step(ch);
  }
  writeDepth('/', -1, 1);
  if (i < re.length) write(re.slice(i));
  return out;
}
const __inspectMeta = ['\\x00', '\\x01', '\\x02', '\\x03', '\\x04', '\\x05', '\\x06', '\\x07', '\\b', '\\t', '\\n', '\\x0B', '\\f', '\\r', '\\x0E', '\\x0F', '\\x10', '\\x11', '\\x12', '\\x13', '\\x14', '\\x15', '\\x16', '\\x17', '\\x18', '\\x19', '\\x1A', '\\x1B', '\\x1C', '\\x1D', '\\x1E', '\\x1F'];
function __strEscapeQuote(str) {
  if (!str.includes("'")) return "'";
  if (!str.includes('"')) return '"';
  if (!str.includes('`') && !str.includes('${')) return '`';
  return "'";
}
function __strEscapeChar(ch, c, quote) {
  if (ch === quote || ch === '\\') return '\\' + ch;
  if (c < 0x20) return __inspectMeta[c];
  if (c === 0x7f) return '\\x7F';
  return ch.isWellFormed() ? ch : `\\u${c.toString(16)}`;
}
function __strEscape(str) {
  const quote = __strEscapeQuote(str);
  let out = '';
  for (const ch of str) out += __strEscapeChar(ch, ch.charCodeAt(0), quote);
  return quote + out + quote;
}
function __inspectKey(key) {
  if (typeof key === 'symbol') return key.toString();
  return /^[a-zA-Z_][a-zA-Z_0-9]*$/.test(key) ? key : __strEscape(key);
}
// A long string that spans newlines is rendered as a joined per-line sequence with the indent
// of the surrounding value; anything else stays as a single escaped literal.
function __inspectStrLines(v, ctx, sty) {
  const more = v.length - ctx.maxStringLength;
  if (more > 0) return __inspectStrLines(v.slice(0, ctx.maxStringLength), ctx, sty) + `... ${more} more character${more > 1 ? 's' : ''}`;
  if (ctx.compact !== true && v.length > 16 && v.length > ctx.breakLength - ctx.indentationLvl - 4) {
    const parts = v.split(/(?<=\n)/);
    if (parts.length > 1) return parts.map((l) => sty(__strEscape(l), 'string')).join(` +\n${' '.repeat(ctx.indentationLvl + 2)}`);
  }
  return sty(__strEscape(v), 'string');
}
// `numericSeparator`: 1_234_567.123_4
const __digitGroups = (digits) => digits.replace(/\B(?=(\d{3})+$)/g, '_');
function __inspectDigits(v, ctx) {
  const text = Object.is(v, -0) ? '-0' : String(v);
  const [, sign, whole, rest] = (ctx.numericSeparator && /^(-?)(\d+)(?:\.(\d+))?$/.exec(text)) || [];
  if (whole === undefined) return text;
  return sign + __digitGroups(whole) + (rest === undefined ? '' : '.' + rest.replace(/(\d{3})(?=\d)/g, '$1_'));
}
// formatPrimitive; `plain` is Node's stylizeNoColor (boxed primitives)
function __inspectPrimitiveSimple(v, sty, ctx) {
  switch (typeof v) {
    case 'number': return sty(__inspectDigits(v, ctx), 'number');
    case 'bigint': return sty(`${__inspectDigits(v, ctx)}n`, 'bigint');
    case 'boolean': return sty(String(v), 'boolean');
    case 'undefined': return sty('undefined', 'undefined');
    case 'symbol': return sty(v.toString(), 'symbol');
  }
  return null;
}
function __inspectPrimitive(v, ctx, plain) {
  const sty = (str, type) => (plain ? str : __sty(ctx, str, type));
  if (typeof v === 'string') return __inspectStrLines(v, ctx, sty);
  const simple = __inspectPrimitiveSimple(v, sty, ctx);
  return simple !== null ? simple : String(v);
}
const __customInspectOf = (ctx, value) => (ctx.customInspect === false ? undefined : value[Symbol.for('nodejs.util.inspect.custom')]);
// (a class puts the method on its prototype, which is no instance)
const __isPrototypeObject = (value) => Object.getOwnPropertyDescriptor(value, 'constructor')?.value?.prototype === value;
// `shown`: the proxy in place of `value`, or `value` itself
function __formatCustomInspect(ctx, value, shown, recurseTimes) {
  const custom = __customInspectOf(ctx, value);
  if (typeof custom !== 'function' || custom === __util.inspect || __isPrototypeObject(value)) return null;
  // the first argument is the depth left here, the option the depth the whole call was given
  const r = custom.call(shown, ctx.depth === null ? null : ctx.depth - recurseTimes, __inspectOptionsOf(ctx), __util.inspect);
  if (r === shown) return null;
  // a multi-line result is indented to where it is printed, as Node does
  return typeof r === 'string' ? r.replace(/\n/g, `\n${' '.repeat(ctx.indentationLvl)}`) : __formatValue(ctx, r, recurseTimes);
}
// what a [util.inspect.custom] method gets: every option, and how a text is coloured
function __inspectOptionsOf(ctx) {
  const options = { stylize: (str, type) => __sty(ctx, `${str}`, type) };
  for (const name in __inspectDefaults) options[name] = ctx[name];
  return Object.assign(options, ctx.given);
}
// `ofView`: `value` is the buffer of a view that is printed
function __formatValue(ctx, value, recurseTimes, ofView) {
  if (typeof value !== 'object' && typeof value !== 'function') return __inspectPrimitive(value, ctx);
  if (value === null) return __sty(ctx, 'null', 'null');
  const kind = __inspectKinds[globalThis.__ttInspectKind(value)];
  if (kind !== 'Proxy' || __standIns.has(value)) return __formatObject(ctx, value, value, recurseTimes, kind, ofView);
  return __formatBehindProxy(ctx, value, recurseTimes);
}
// The traps of a proxy never run: its target is printed, or with `showProxy` both of its objects.
function __formatBehindProxy(ctx, shown, recurseTimes) {
  let value = shown, kind = 'Proxy';
  // (the runner's stand-in for a module is the module)
  while (kind === 'Proxy' && !__standIns.has(value)) {
    const proxy = globalThis.__ttInspectParts(value);
    if (proxy === undefined) return __sty(ctx, '<Revoked Proxy>', 'special');
    if (ctx.showProxy) return __formatProxy(ctx, proxy, recurseTimes);
    [value] = proxy;
    kind = __inspectKinds[globalThis.__ttInspectKind(value)];
  }
  return __formatObject(ctx, value, shown, recurseTimes, kind);
}
function __formatObject(ctx, value, shown, recurseTimes, kind, ofView) {
  // a [util.inspect.custom](depth, options, inspect) method formats its own value
  const custom = __formatCustomInspect(ctx, value, shown, recurseTimes);
  if (custom !== null) return custom;
  if (ctx.seen.includes(value)) return __sty(ctx, `[Circular *${__trackCircular(ctx, value)}]`, 'special');
  return __formatRaw(ctx, value, recurseTimes, kind, ofView);
}
// On the first circular hit for `value`, assign it a fresh 1-based index; later hits reuse it.
function __trackCircular(ctx, value) {
  if (ctx.circular === undefined) { ctx.circular = new Map(); ctx.circular.set(value, 1); return 1; }
  let index = ctx.circular.get(value);
  if (index === undefined) { index = ctx.circular.size + 1; ctx.circular.set(value, index); }
  return index;
}
// `getters`: true for all of them, 'get' for those without a setter, 'set' for those with one
const __inspectReads = ({ getters }, { set }) => getters === true || getters === (set === undefined ? 'get' : 'set');
function __formatGetter(ctx, value, recurseTimes, desc, label) {
  const special = (text) => __sty(ctx, text, 'special');
  if (!__inspectReads(ctx, desc)) return special(`[${label}]`);
  const inside = (result) => __inspectIndented(ctx, () => __formatValue(ctx, result, recurseTimes));
  try {
    const result = desc.get.call(value), text = inside(result);
    return (result !== null && typeof result === 'object') || typeof result === 'function' ? `${special(`[${label}]`)} ${text}` : `${special(`[${label}:`)} ${text}${special(']')}`;
  } catch (error) { return `${special(`[${label}:`)} <Inspection threw (${inside(error)})>${special(']')}`; }
}
function __formatOwnValue(ctx, value, recurseTimes, dense) {
  const diff = dense ? 3 : 2;
  ctx.indentationLvl += diff;
  const str = __formatValue(ctx, value, recurseTimes);
  // one that is too long for its line starts on the next
  const below = dense && ctx.breakLength < (ctx.colors ? __stripAnsi(str) : str).length ? `\n${' '.repeat(ctx.indentationLvl)}` : '';
  ctx.indentationLvl -= diff;
  return below + str;
}
// The styled value side of __formatProperty: the data / accessor shape of desc.
function __formatPropertyValue(ctx, value, recurseTimes, type, desc) {
  if (desc.value !== undefined) return __formatOwnValue(ctx, desc.value, recurseTimes, ctx.compact === true && type === 0);
  if (desc.get !== undefined) return __formatGetter(ctx, value, recurseTimes, desc, desc.set !== undefined ? 'Getter/Setter' : 'Getter');
  if (desc.set !== undefined) return __sty(ctx, '[Setter]', 'special');
  return __sty(ctx, 'undefined', 'undefined');
}
// The styled key side of __formatProperty (never called for array entries).
function __formatPropertyKey(ctx, key, { enumerable }) {
  const name = __formatKeyName(ctx, key);
  return enumerable === false ? `[${name}]` : name;
}
function __formatKeyName(ctx, key) {
  if (typeof key === 'symbol') return __sty(ctx, key.toString(), 'symbol');
  if (key === '__proto__') return "['__proto__']";
  return /^[a-zA-Z_][a-zA-Z_0-9]*$/.test(key) ? __sty(ctx, key, 'name') : __sty(ctx, __strEscape(key), 'string');
}
function __formatProperty(ctx, value, recurseTimes, key, type, desc) {
  desc = desc || Object.getOwnPropertyDescriptor(value, key) || { value: value[key], enumerable: true };
  const str = __formatPropertyValue(ctx, value, recurseTimes, type, desc);
  if (type === 1) return str; // an array element (2: an array's extra key)
  return `${__formatPropertyKey(ctx, key, desc)}:${str[0] === '\n' ? '' : ' '}${str}`;
}
// groupArrayElements: each column's width (the widest entry in it, plus the separator)
function __groupColumnWidths(output, dataLen, columns, separatorSpace) {
  const maxLineLength = [];
  for (let i = 0; i < columns; i++) {
    let lineLength = 0;
    for (let j = i; j < output.length; j += columns) if (dataLen[j] > lineLength) lineLength = dataLen[j];
    maxLineLength.push(lineLength + separatorSpace);
  }
  return maxLineLength;
}
// groupArrayElements: numbers (and bigints) are right-aligned
function __groupPadStart(value, output) {
  if (value === undefined) return true;
  for (let i = 0; i < output.length; i++) {
    if (typeof value[i] !== 'number' && typeof value[i] !== 'bigint') return false;
  }
  return true;
}
// groupArrayElements: the rows of `columns` entries
function __groupRows(output, outputLength, dataLen, columns, separatorSpace, value) {
  const tmp = [];
  const maxLineLength = __groupColumnWidths(output, dataLen, columns, separatorSpace);
  const padStart = __groupPadStart(value, output);
  for (let i = 0; i < outputLength; i += columns) {
    const max = Math.min(i + columns, outputLength);
    let str = '';
    let j = i;
    for (; j < max - 1; j++) {
      const padding = maxLineLength[j - i] + output[j].length - dataLen[j];
      str += padStart ? `${output[j]}, `.padStart(padding, ' ') : `${output[j]}, `.padEnd(padding, ' ');
    }
    if (padStart) {
      const padding = maxLineLength[j - i] + output[j].length - dataLen[j] - separatorSpace;
      str += output[j].padStart(padding, ' ');
    } else {
      str += output[j];
    }
    tmp.push(str);
  }
  return tmp;
}
function __groupMeasure(ctx, output, outputLength, separatorSpace) {
  let totalLength = 0;
  let maxLength = 0;
  const dataLen = new Array(outputLength);
  for (let i = 0; i < outputLength; i++) {
    const len = ctx.colors ? __stripAnsi(output[i]).length : output[i].length;
    dataLen[i] = len;
    totalLength += len + separatorSpace;
    if (maxLength < len) maxLength = len;
  }
  return { totalLength, maxLength, dataLen };
}
function __groupColumns(ctx, totalLength, outputLength, actualMax) {
  const averageBias = Math.sqrt(actualMax - totalLength / outputLength);
  const biasedMax = Math.max(actualMax - 3 - averageBias, 1);
  return Math.min(
    Math.round(Math.sqrt(2.5 * biasedMax * outputLength) / biasedMax),
    Math.floor((ctx.breakLength - ctx.indentationLvl) / actualMax),
    ctx.compact * 4,
    15,
  );
}
function __groupArrayElements(ctx, output, value) {
  let outputLength = output.length;
  if (ctx.maxArrayLength < output.length) outputLength--;
  const separatorSpace = 2;
  const { totalLength, maxLength, dataLen } = __groupMeasure(ctx, output, outputLength, separatorSpace);
  const actualMax = maxLength + separatorSpace;
  if (!(actualMax * 3 + ctx.indentationLvl < ctx.breakLength)) return output; // also without a length
  if (!(totalLength / actualMax > 5 || maxLength <= 6)) return output;
  const columns = __groupColumns(ctx, totalLength, output.length, actualMax);
  if (columns <= 1) return output;
  const tmp = __groupRows(output, outputLength, dataLen, columns, separatorSpace, value);
  if (ctx.maxArrayLength < output.length) tmp.push(output[outputLength]);
  return tmp;
}
function __isBelowBreakLength(ctx, output, start, base) {
  let totalLength = output.length + start;
  if (totalLength + output.length > ctx.breakLength) return false;
  for (let i = 0; i < output.length; i++) {
    totalLength += ctx.colors ? __stripAnsi(output[i]).length : output[i].length;
    if (totalLength > ctx.breakLength) return false;
  }
  return base === '' || !base.includes('\n');
}
// reduceToSingleString with a numeric `compact`: [the (grouped) output, its one-line form or
// undefined when it does not fit on one line]
function __reduceOneLine(ctx, output, base, braces, entries, recurseTimes) {
  if (ctx.currentDepth - recurseTimes >= ctx.compact || entries !== output.length) return undefined;
  const start = output.length + ctx.indentationLvl + braces[0].length + base.length + 10;
  if (!__isBelowBreakLength(ctx, output, start, base)) return undefined;
  const joined = output.join(', ');
  if (joined.includes('\n')) return undefined;
  return `${base ? `${base} ` : ''}${braces[0]} ${joined} ${braces[1]}`;
}
function __reduceCompactNumber(ctx, output, base, braces, extrasType, recurseTimes, value) {
  const entries = output.length;
  if (extrasType === 2 && entries > 6) output = __groupArrayElements(ctx, output, value);
  return [output, __reduceOneLine(ctx, output, base, braces, entries, recurseTimes)];
}
// The multi-line branch of __reduceToSingleString (ctx.compact !== true): entries one per line,
// with a numeric `compact` first trying the one-line grouped form from __reduceCompactNumber.
function __reduceExpanded(ctx, output, base, braces, extrasType, recurseTimes, value) {
  if (typeof ctx.compact === 'number' && ctx.compact >= 1) {
    const [grouped, line] = __reduceCompactNumber(ctx, output, base, braces, extrasType, recurseTimes, value);
    if (line !== undefined) return line;
    output = grouped;
  }
  const indentation = `\n${' '.repeat(ctx.indentationLvl)}`;
  return `${base ? `${base} ` : ''}${braces[0]}${indentation}  ${output.join(`,${indentation}  `)}${indentation}${braces[1]}`;
}
function __reduceToSingleString(ctx, output, base, braces, extrasType, recurseTimes, value) {
  if (ctx.compact !== true) return __reduceExpanded(ctx, output, base, braces, extrasType, recurseTimes, value);
  if (__isBelowBreakLength(ctx, output, 0, base)) return `${braces[0]}${base ? ` ${base}` : ''} ${output.join(', ')} ${braces[1]}`;
  const indentation = ' '.repeat(ctx.indentationLvl);
  const ln = base === '' && braces[0].length === 1 ? ' ' : `${base ? ` ${base}` : ''}\n${indentation}  `;
  return `${braces[0]}${ln}${output.join(`,\n${indentation}  `)} ${braces[1]}`;
}
/* __TT_NODE_INSPECT_KINDS__ */
// The options a [util.inspect.custom] method passes on to its inner inspect calls (Node's
// `breakLength` 80 when the caller gives none).
const __inspectCustomOpts = (opts) => ({ breakLength: 80, ...opts });
// `given` are the options that are no defaults of inspect, for the custom methods
function __nodeInspectCtx(opts) {
  const ctx = { options: opts, seen: [], indentationLvl: 0, currentDepth: 0, circular: undefined, given: undefined, ...__inspectDefaults };
  if (opts) for (const name of Object.keys(opts)) __inspectTake(ctx, name, opts[name]);
  for (const name of ['maxArrayLength', 'maxStringLength']) ctx[name] ??= Infinity;
  return ctx;
}
function __inspectTake(ctx, name, value) {
  if (name === 'stylize' || Object.hasOwn(__inspectDefaults, name)) ctx[name] = value;
  else (ctx.given ??= {})[name] = value;
}
function __nodeInspect(value, opts) {
  return __formatValue(__nodeInspectCtx(opts), value, 0);
}
// util.format: %s %d %i %f %j %o %O %c %%, the rest inspected (strings as they are)
function __nodeFormat(...args) {
  return __nodeFormatWith({}, ...args);
}
// util.formatWithOptions: `o.colors` colours %o / %O and the inspected rest (not %s / %d / …)
// util.format's %s: strings as they are, objects inspected one level deep; a plain-tag object
// with its own (non-Object.prototype) toString is rendered via String(value) as Node does
// (jest-each #449; preserves Node behaviour for Error / Date / RegExp, which keep inspect).
const __methodAt = (value, name) => {
  for (let at = value; at !== null; at = Object.getPrototypeOf(at)) if (Object.hasOwn(at, name)) return at;
};
// whether the text of an object is only what a class of the language makes of it
function __hasBuiltInToString(value) {
  const names = ['toString', Symbol.toPrimitive].filter((name) => typeof value[name] === 'function');
  const owners = names.map((name) => __methodAt(value, name));
  if (owners.includes(value)) return false;
  return owners.length === 0 || __isBuiltInPrototype(owners.find((owner) => owners.every((other) => other === owner || Object.prototype.isPrototypeOf.call(other, owner))));
}
const __behindProxies = (value) => {
  let at = value;
  while (at && globalThis.__ttIsProxy(at)) at = globalThis.__ttInspectParts(at)?.[0];
  return at;
};
function __formatSpecSObject(a, options) {
  const target = __behindProxies(a);
  if (target && !__hasBuiltInToString(target)) return String(a);
  return __nodeInspect(a, { ...options, depth: 0, colors: false, compact: 3 });
}
function __formatSpecS(a, options) {
  if (typeof a === 'string') return a;
  if (typeof a === 'symbol') return String(a);
  if (typeof a === 'object' && a !== null) return __formatSpecSObject(a, options);
  return __formatSpecDigits(a, options);
}
// a number or bigint as inspect writes it, anything else as a string
function __formatSpecDigits(a, options) {
  if (typeof a !== 'number' && typeof a !== 'bigint') return String(a);
  return __inspectDigits(a, options ?? __inspectDefaults) + (typeof a === 'bigint' ? 'n' : '');
}
// util.format's numeric specifiers %d, %i, %f
function __formatSpecNum(c, a, options) {
  if (typeof a === 'symbol') return 'NaN';
  if (c === 'f') return __formatSpecDigits(parseFloat(a), options);
  if (typeof a === 'bigint') return __formatSpecDigits(a, options);
  return __formatSpecDigits(c === 'i' ? parseInt(a) : Number(a), options);
}
function __formatSpecJ(a) {
  try { return JSON.stringify(a); } catch (error) {
    if (error instanceof TypeError && error.message.startsWith('Converting circular structure')) return '[Circular]';
    throw error;
  }
}
const __NUM_SPECS = new Set(['d', 'i', 'f']);
// one util.format specifier (sdifjoOc) applied to its argument
function __formatSpec(c, a, options) {
  if (c === 's') return __formatSpecS(a, options);
  if (__NUM_SPECS.has(c)) return __formatSpecNum(c, a, options);
  if (c === 'j') return __formatSpecJ(a);
  if (c === 'o') return __nodeInspect(a, { ...options, depth: 4, showHidden: true, showProxy: true });
  if (c === 'O') return __nodeInspect(a, options);
  return '';
}
// Returns { out, lastAdvance, consumed: true|false } for the %-handling at position p.
function __nodeFormatStep(first, p, args, i, options, last) {
  const c = first[p + 1];
  if (c === '%') return { chunk: first.slice(last, p) + '%', nextLast: p + 2, iDelta: 0 };
  if (i >= args.length || !'sdifjoOc'.includes(c)) return null;
  const s = __formatSpec(c, args[i], options);
  return { chunk: first.slice(last, p) + s, nextLast: p + 2, iDelta: 1 };
}
function __nodeFormatWith(o, ...args) {
  const first = args[0];
  const insp = (v) => (typeof v === 'string' ? v : __nodeInspect(v, o));
  if (typeof first !== 'string') return args.map(insp).join(' ');
  let i = 1;
  let out = '';
  let last = 0;
  for (let p = 0; p < first.length - 1; p++) {
    if (first[p] !== '%') continue;
    const step = __nodeFormatStep(first, p, args, i, o, last);
    if (!step) continue;
    out += step.chunk; last = step.nextLast; i += step.iDelta; p++;
  }
  out += first.slice(last);
  for (; i < args.length; i++) out += ' ' + insp(args[i]);
  return out;
}
const __utilDateGetTime = Date.prototype.getTime;
const __utilIsDate = (value) => {
  try { __utilDateGetTime.call(value); return true; } catch { return false; }
};
const __utilPromisifyArgs = new WeakMap();
__utilPromisifyArgs.set(__crypto.generateKeyPair, ['publicKey', 'privateKey']);
const __utilReflectApply = Reflect.apply;
function __utilPromisify(original) {
  'use strict';
  const names = __utilPromisifyArgs.get(original);
  return function (...args) {
    return new Promise((resolve, reject) => {
      const callback = names
        ? (error, ...values) => error ? reject(error) : resolve(Object.fromEntries(names.map((name, index) => [name, values[index]])))
        : (error, value) => error ? reject(error) : resolve(value);
      __utilReflectApply(original, this, [...args, callback]);
    });
  };
}
/* __TT_NODE_PARSE_ARGS__ */
/* __TT_NODE_STYLE_TEXT__ */
function __envAssignment(text) {
  let line = text.trim();
  if (!line || line.startsWith('#')) return null;
  if (line.startsWith('export ') || line.startsWith('export\t')) line = line.slice(6).trim();
  const eq = line.indexOf('=');
  if (eq <= 0) return null;
  const key = line.slice(0, eq).trim();
  if (!key) return null;
  return [key, line.slice(eq + 1).trim()];
}
function __envQuote(c) {
  return c === '"' || c === "'" || c === '`';
}
function __quotedEnvValue(val, lines, i) {
  const q = val[0];
  let end = val.indexOf(q, 1);
  while (end < 0 && i + 1 < lines.length) {
    val += '\n' + lines[++i];
    end = val.indexOf(q, 1);
  }
  val = end >= 0 ? val.slice(1, end) : val.slice(1);
  if (q === '"') val = val.replace(/\\n/g, '\n').replace(/\\r/g, '\r').replace(/\\t/g, '\t').replace(/\\"/g, '"').replace(/\\\\/g, '\\');
  return [val, i];
}
function __parseEnv(content) {
  const result = Object.create(null);
  const lines = String(content).replace(/\r\n?/g, '\n').split('\n');
  for (let i = 0; i < lines.length; i++) {
    const pair = __envAssignment(lines[i]);
    if (!pair) continue;
    const key = pair[0];
    let val = pair[1];
    if (val.length >= 2 && __envQuote(val[0])) {
      [val, i] = __quotedEnvValue(val, lines, i);
    } else {
      const hash = val.indexOf('#');
      if (hash >= 0) val = val.slice(0, hash).trim();
    }
    result[key] = val;
  }
  return result;
}
const __vtControlRe = /[\u001b\u009b][[\]()#;?]*(?:(?:(?:(?:;[-a-zA-Z\d/#&.:=?%@~_]+)*|[a-zA-Z\d]+(?:;[-a-zA-Z\d/#&.:=?%@~_]*)*)?(?:\u0007|\u001b\\|\u009c))|(?:(?:\d{1,4}(?:;\d{0,4})*)?[\dA-PR-TZcf-nq-uy=><~]))/g;
function __stripVTControlCharacters(str) {
  if (typeof str !== 'string') throw new TypeError('The "str" argument must be of type string.');
  return str.replace(__vtControlRe, '');
}
const __util = {
  parseArgs: (config) => __parseArgs(config),
  parseEnv: (content) => __parseEnv(content),
  stripVTControlCharacters: (str) => __stripVTControlCharacters(str),
  styleText: (format, text, options) => __styleText(format, text, options),
  inherits(ctor, superCtor) { if (ctor && ctor.prototype && superCtor && superCtor.prototype) { ctor.super_ = superCtor; Object.setPrototypeOf(ctor.prototype, superCtor.prototype); } },
  promisify: (f) => f[Symbol.for('nodejs.util.promisify.custom')] || __utilPromisify(f),
  callbackify: (f) => (...args) => { const cb = args.pop(); Promise.resolve(f(...args)).then((v) => cb(null, v), (e) => cb(e)); },
  // inspect(value, showHidden, depth, colors) is the older form
  inspect: function inspect(value, opts) {
    if (arguments.length < 2) return __nodeInspect(value);
    if (typeof opts !== 'boolean') return __nodeInspect(value, opts);
    const [, showHidden, depth, colors] = arguments;
    return __nodeInspect(value, { showHidden, ...(depth !== undefined && { depth }), ...(colors !== undefined && { colors }) });
  },
  format: (...a) => __nodeFormat(...a),
  formatWithOptions: (o, ...a) => __nodeFormatWith(o, ...a),
  deprecate: (fn, _msg) => fn,
  debuglog: () => (() => {}),
  // assert.deepStrictEqual's comparison (turbo-test#422): key order never matters
  isDeepStrictEqual: (a, b) => __deepEq(a, b, true),
  types: { isPromise: (x) => x && typeof x.then === 'function', isDate: __utilIsDate, isRegExp: (x) => x instanceof RegExp, isNativeError: (x) => x instanceof Error, isArrayBuffer: (x) => x instanceof ArrayBuffer, isTypedArray: (x) => ArrayBuffer.isView(x), isKeyObject: (x) => __keyRecords.has(x), isCryptoKey: (x) => __cryptoKeys.has(x), isUint8Array: (x) => x instanceof Uint8Array },
  TextEncoder: globalThis.TextEncoder,
  TextDecoder: globalThis.TextDecoder,
};
__util.inspect.custom = Symbol.for('nodejs.util.inspect.custom');
__util.inspect.colors = __styleTextColors;
__util.inspect.styles = __inspectStyles;
Object.defineProperty(__util.inspect, 'defaultOptions', {
  get: () => __inspectDefaults,
  set(options) {
    if (options === null || typeof options !== 'object') throw __usageTypeError('options', 'argument', 'object', options);
    Object.assign(__inspectDefaults, options);
  },
});
__util.promisify.custom = Symbol.for('nodejs.util.promisify.custom');
// ---- querystring (Node's legacy API, per its docs; verified against Node's results) ----
function __qsUnescapeBytes(s) {
  const bytes = [];
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    if (c === 37 && /^[0-9a-fA-F]{2}$/.test(s.substr(i + 1, 2))) { bytes.push(parseInt(s.substr(i + 1, 2), 16)); i += 2; }
    else if (c < 0x80) bytes.push(c);
    else for (const b of new globalThis.TextEncoder().encode(s[i])) bytes.push(b);
  }
  return bytes;
}
const __qsUnescape = (s) => {
  try { return decodeURIComponent(s); } catch (e) {
    // malformed %-sequences: decode the valid %XX bytes, keep the rest, then UTF-8 decode
    return __utf8Decode(__qsUnescapeBytes(s));
  }
};
const __qsPrim = (v) => {
  if (typeof v === 'string') return v;
  if (typeof v === 'number' && isFinite(v)) return '' + v;
  if (typeof v === 'bigint') return '' + v;
  if (typeof v === 'boolean') return v ? 'true' : 'false';
  return '';
};
// querystring.parse: a repeated key collects its values in an array
function __qsAdd(obj, k, v) {
  if (!(k in obj)) obj[k] = v;
  else if (Array.isArray(obj[k])) obj[k].push(v);
  else obj[k] = [obj[k], v];
}
// querystring.parse: split qs by sep, honoring options.maxKeys (default 1000; non-positive disables)
function __qsSplit(qs, sep, options) {
  const maxKeys = options && typeof options.maxKeys === 'number' ? options.maxKeys : 1000;
  const parts = qs.split(sep);
  return maxKeys > 0 && parts.length > maxKeys ? parts.slice(0, maxKeys) : parts;
}
// querystring.parse: options.decodeURIComponent or the default __querystring.unescape
function __qsDecoder(options) {
  return options && typeof options.decodeURIComponent === 'function' ? options.decodeURIComponent : __querystring.unescape;
}
function __qsEncoder(options) {
  return options && typeof options.encodeURIComponent === 'function' ? options.encodeURIComponent : __querystring.escape;
}
function __qsParsePart(obj, part, eq, dec) {
  if (part.length === 0) return;
  const i = part.indexOf(eq);
  const k = dec((i >= 0 ? part.slice(0, i) : part).replace(/\+/g, ' '));
  const v = i >= 0 ? dec(part.slice(i + eq.length).replace(/\+/g, ' ')) : '';
  __qsAdd(obj, k, v);
}
function __qsStringifyEntry(out, k, v, eq, enc) {
  const ks = enc(__qsPrim(k)) + eq;
  if (Array.isArray(v)) { for (const x of v) out.push(ks + enc(__qsPrim(x))); return; }
  out.push(ks + enc(__qsPrim(v)));
}
const __querystring = {
  unescape: __qsUnescape,
  escape: (s) => encodeURIComponent(typeof s === 'string' ? s : String(s)),
  stringify(obj, sep, eq, options) {
    if (obj === null || typeof obj !== 'object') return '';
    const s = sep || '&', e = eq || '=';
    const enc = __qsEncoder(options);
    const out = [];
    for (const k of Object.keys(obj)) __qsStringifyEntry(out, k, obj[k], e, enc);
    return out.join(s);
  },
  parse(qs, sep, eq, options) {
    const obj = Object.create(null);
    if (typeof qs !== 'string' || qs.length === 0) return obj;
    const s = sep || '&', e = eq || '=';
    const dec = __qsDecoder(options);
    for (const part of __qsSplit(qs, s, options)) __qsParsePart(obj, part, e, dec);
    return obj;
  },
};
__querystring.decode = __querystring.parse;
__querystring.encode = __querystring.stringify;
// Legacy url.parse keeps its historical host spelling (unlike WHATWG URL) and is used by
// connection-string consumers such as Sequelize. Query values follow node:querystring.
function __legacyAuthorityWithoutAuth(result, authority) {
  const at = authority.lastIndexOf('@');
  if (at < 0) return authority;
  result.auth = decodeURIComponent(authority.slice(0, at));
  return authority.slice(at + 1);
}
function __legacyHostName(host) {
  if (host.startsWith('[')) return host.slice(1, -1);
  return globalThis.__ttIdnaToAscii?.(host) ?? host;
}
function __legacyUrlAuthority(result, authority) {
  authority = __legacyAuthorityWithoutAuth(result, authority);
  const match = /^(\[[^\]]+\]|[^:]*)(?::(\d*))?$/.exec(authority);
  if (!match) throw Object.assign(new TypeError('Invalid URL'), { code: 'ERR_INVALID_URL' });
  const host = match[1].toLowerCase();
  result.hostname = __legacyHostName(host);
  result.port = match[2] || null;
  result.host = (host.startsWith('[') ? host : result.hostname) + (result.port ? ':' + result.port : '');
}
function __legacyUrlParts(input) {
  const match = /^([a-z][a-z0-9+.-]*:)?(\/\/)?([^?#]*)(\?[^#]*)?(#.*)?$/i.exec(input);
  if (!match) throw Object.assign(new TypeError('Invalid URL'), { code: 'ERR_INVALID_URL' });
  return match;
}
function __legacyUrlAuthText(auth) {
  return auth === null ? '' : encodeURIComponent(auth).replace(/%3A/gi, ':') + '@';
}
function __legacyAuthorityPath(result, body) {
  const slash = body.indexOf('/');
  __legacyUrlAuthority(result, slash < 0 ? body : body.slice(0, slash));
  return slash < 0 ? null : body.slice(slash);
}
function __legacyDefaultPath(result, pathname) {
  if (!pathname && result.slashes && /^(https?|wss?|ftp):$/.test(result.protocol || '')) return '/';
  return pathname;
}
function __legacyUrlPath(result, match) {
  if (result.slashes) return __legacyDefaultPath(result, __legacyAuthorityPath(result, match[3]));
  if (match[2]) return '//' + match[3];
  return match[3] || null;
}
function __legacyUrlQuery(result, parseQueryString) {
  const query = result.search === null ? null : result.search.slice(1);
  return parseQueryString ? __querystring.parse(query || '') : query;
}
function __legacyUrlPathAndSearch(result) {
  if (result.pathname === null && result.search === null) return null;
  return (result.pathname || '') + (result.search || '');
}
function __legacyUrlHref(result) {
  const authority = result.slashes ? '//' + __legacyUrlAuthText(result.auth) + result.host : '';
  return (result.protocol || '') + authority + (result.pathname || '') + (result.search || '') + (result.hash || '');
}
function __legacyUrlSlashes(match, protocol, slashesDenoteHost) {
  return (!!match[2] && (!!protocol || !!slashesDenoteHost)) || null;
}
function __legacyUrlFields(match, slashesDenoteHost) {
  const protocol = match[1]?.toLowerCase() || null;
  return Object.assign(new Url(), { protocol, slashes: __legacyUrlSlashes(match, protocol, slashesDenoteHost),
    hash: match[5] || null, search: match[4] || null, href: '' });
}
function __legacyUrlParse(input, parseQueryString = false, slashesDenoteHost = false) {
  if (typeof input !== 'string') throw __argTypeError('url', 'of type string', input);
  const match = __legacyUrlParts(input.trim()), result = __legacyUrlFields(match, slashesDenoteHost);
  result.pathname = __legacyUrlPath(result, match);
  result.query = __legacyUrlQuery(result, parseQueryString);
  result.path = __legacyUrlPathAndSearch(result);
  result.href = __legacyUrlHref(result);
  return result;
}
// Legacy formatting is used by Node redirect clients even with WHATWG URL parsing.
const __urlFormatSlashed = new Set(['http:', 'https:', 'ftp:', 'gopher:', 'ws:', 'wss:']);
function __urlFormatProtocol(value) {
  const protocol = value || '';
  return protocol && !protocol.endsWith(':') ? protocol + ':' : protocol;
}
function __urlFormatHost(value) {
  if (value.host) return String(value.host);
  if (value.hostname == null) return '';
  let host = String(value.hostname);
  if (host.includes(':') && !host.startsWith('[')) host = '[' + host + ']';
  return host + (value.port ? ':' + value.port : '');
}
function __urlFormatNeedsSlashes(value, protocol, host) {
  return Boolean(value.slashes) || protocol === 'file:' || (__urlFormatSlashed.has(protocol) && Boolean(host));
}
function __urlFormatPath(pathname, slashes) {
  const path = (pathname || '').replace(/[?#]/g, (character) => encodeURIComponent(character));
  return slashes && path && !path.startsWith('/') ? '/' + path : path;
}
function __urlFormatPrefix(value, prefix) {
  const text = value || '';
  return text && !text.startsWith(prefix) ? prefix + text : text;
}
function __urlFormatQuery(query) { return typeof query === 'object' ? __querystring.stringify(query) : ''; }
function __legacyUrlFormatObject(value) {
  const protocol = __urlFormatProtocol(value.protocol), host = __urlFormatHost(value);
  const slashes = __urlFormatNeedsSlashes(value, protocol, host);
  const auth = value.auth ? __legacyUrlAuthText(value.auth) : '';
  const authority = host ? auth + host : '';
  const search = __urlFormatPrefix(value.search || __urlFormatQuery(value.query), '?').replace(/#/g, '%23');
  return protocol + (slashes ? '//' : '') + authority + __urlFormatPath(value.pathname, slashes) + search + __urlFormatPrefix(value.hash, '#');
}
function __urlFormatOptions(options) {
  if (options === null || typeof options !== 'object') throw __urlError('ERR_INVALID_ARG_TYPE', 'URL format options must be an object');
}
function __whatwgUrlFormat(value, options = {}) {
  __urlFormatOptions(options);
  const copy = new __nodeURL(value.href);
  if (options.auth === false) { copy.username = ''; copy.password = ''; }
  if (options.fragment === false) copy.hash = '';
  if (options.search === false) copy.search = '';
  return options.unicode ? __unicodeHref(copy) : copy.href;
}
function __unicodeHref({ protocol, username, password, hostname, href }) {
  if (!hostname) return href;
  const credentials = username + (password && ':' + password);
  const start = protocol.length + 2 + (credentials && credentials + '@').length;
  return href.slice(0, start) + globalThis.__ttIdnaToUnicode(hostname) + href.slice(start + hostname.length);
}
function __legacyUrlFormat(value, options) {
  if (typeof value === 'string') value = __legacyUrlParse(value);
  if (value instanceof __nodeURL) return __whatwgUrlFormat(value, options);
  if (!value || typeof value !== 'object') throw __urlError('ERR_INVALID_ARG_TYPE', 'URL must be an object or string');
  return __legacyUrlFormatObject(value);
}
// Length of the incomplete-but-valid UTF-8 sequence at the end of b (0 if none).
// Continuation bytes a lead byte needs (0 for non-leads / disallowed bytes).
function __utf8LeadNeed(c) {
  if (c >= 0xc2 && c <= 0xdf) return 1;
  if (c >= 0xe0 && c <= 0xef) return 2;
  if (c >= 0xf0 && c <= 0xf4) return 3;
  return 0;
}
function __utf8Tail(b) {
  for (let back = 1; back <= 3 && back <= b.length; back++) {
    const c = b[b.length - back];
    if ((c & 0xc0) === 0x80) continue; // continuation byte: keep looking for the lead
    const need = __utf8LeadNeed(c);
    return need >= back ? back : 0;
  }
  return 0;
}
const __sdEncodings = { utf8: 'utf8', 'utf-8': 'utf8', utf16le: 'utf16le', 'utf-16le': 'utf16le', ucs2: 'utf16le', 'ucs-2': 'utf16le', latin1: 'latin1', binary: 'latin1', ascii: 'ascii', hex: 'hex', base64: 'base64', base64url: 'base64url' };
// the bytes that wait for the rest of their character: [how many are missing, how many it has]
function __decoderState({ encoding, _rest: { length } }, first) {
  if (length === 0) return [0, 0];
  const total = { utf8: __utf8LeadNeed(first) + 1, utf16le: length > 1 ? 4 : 2 }[encoding] ?? 3;
  return [total - length, total];
}
class __StringDecoder {
  constructor(encoding) {
    const enc = encoding == null ? 'utf8' : __sdEncodings[String(encoding).toLowerCase()];
    if (!enc) { const e = new TypeError('Unknown encoding: ' + encoding); e.code = 'ERR_UNKNOWN_ENCODING'; throw e; }
    this.encoding = enc;
    this._rest = new Uint8Array(0);
  }
  _bytes(buf) {
    const b = typeof buf === 'string' ? new globalThis.TextEncoder().encode(buf) : ArrayBuffer.isView(buf) ? new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength) : new Uint8Array(0);
    if (!this._rest.length) return b;
    const all = new Uint8Array(this._rest.length + b.length);
    all.set(this._rest); all.set(b, this._rest.length);
    return all;
  }
  _decodeUtf8(b, final) {
    const keep = final ? 0 : __utf8Tail(b);
    this._rest = b.slice(b.length - keep);
    return __utf8Decode(b.subarray(0, b.length - keep));
  }
  _decodeSingleByte(b) {
    this._rest = new Uint8Array(0);
    return __bufferStringDecoder(this.encoding)(b);
  }
  _decode(b, final) {
    if (this.encoding === 'utf8') return this._decodeUtf8(b, final);
    if (this.encoding === 'utf16le') return this._utf16(b, final);
    if (this.encoding === 'base64' || this.encoding === 'base64url') return this._base64(b, final);
    return this._decodeSingleByte(b);
  }
  _utf16(b, final) {
    let n = b.length - (b.length % 2);
    if (!final && n >= 2) { const last = b[n - 2] | (b[n - 1] << 8); if (last >= 0xd800 && last <= 0xdbff) n -= 2; }
    this._rest = final ? new Uint8Array(0) : b.slice(n);
    return __bufferUtf16String(b.subarray(0, n));
  }
  _base64(b, final) {
    const n = final ? b.length : b.length - (b.length % 3);
    this._rest = b.slice(n);
    return __bufferStringDecoder(this.encoding)(b.subarray(0, n));
  }
  write(buf) { return this._decode(this._bytes(buf), false); }
  // decodes `buf` from `offset` on, without what waited
  text(buf, offset) { this._rest = new Uint8Array(0); return this.write(buf.slice(offset)); }
  get lastChar() { const kept = Buffer.alloc(4); kept.set(this._rest); return kept; }
  get lastNeed() { return __decoderState(this, this._rest[0])[0]; }
  get lastTotal() { return __decoderState(this, this._rest[0])[1]; }
  end(buf) { const s = this._decode(this._bytes(buf === undefined ? new Uint8Array(0) : buf), true); this._rest = new Uint8Array(0); return s; }
}
// ---- assert / assert/strict ----
function __fmtv(v) { try { return typeof v === 'string' ? JSON.stringify(v) : typeof v === 'bigint' ? v + 'n' : (v && typeof v === 'object') ? JSON.stringify(v) : String(v); } catch (e) { return __fmtOdd(v); } }
// what has no JSON (a cycle, a toJSON that throws) prints as util.inspect has it, and never throws
function __fmtOdd(v) { try { return __nodeInspect(v); } catch { return Object.prototype.toString.call(v); } }
/* __TT_NODE_DEEP_EQUAL__ */
class __AssertionError extends Error {
  constructor(options) {
    options = options || {};
    super(options.message != null ? String(options.message) : 'Failed');
    this.name = 'AssertionError';
    this.code = 'ERR_ASSERTION';
    this.actual = options.actual;
    this.expected = options.expected;
    this.operator = options.operator;
    this.generatedMessage = options.message == null;
  }
}
function __mkAssert(strict) {
  const fail = (actual, expected, message, operator, generated) => {
    if (message instanceof Error) throw message;
    throw new __AssertionError({ actual, expected, operator, message: message != null ? message : generated });
  };
  const okFn = (...args) => {
    if (args.length === 0) throw new __AssertionError({ message: 'No value argument passed to `assert.ok()`', operator: '==' });
    if (!args[0]) fail(args[0], true, args[1], '==', 'The expression evaluated to a falsy value:\n\n  assert.ok(' + __fmtv(args[0]) + ')\n');
  };
  const looseEq = (a, b) => a == b || (a !== a && b !== b);
  const matchesFnErrorClass = (expected) => Error.isPrototypeOf(expected) || expected === Error;
  // error validation for throws/rejects: a class, a RegExp, a validation function or an object
  const matchesFn = (err, expected, message, operator) => {
    if (expected.prototype !== undefined && err instanceof expected) return;
    if (matchesFnErrorClass(expected)) fail(err, expected, message, operator, 'The error is expected to be an instance of "' + expected.name + '". Received "' + (err && err.constructor && err.constructor.name) + '"');
    const res = expected.call({}, err);
    if (res !== true) fail(err, expected, message, operator, 'The validation function is expected to return "true". Received ' + __fmtv(res));
  };
  const matchesObj = (err, expected, message, operator) => {
    for (const k of Object.keys(expected)) {
      const want = expected[k], got = err == null ? undefined : err[k];
      const ok = want instanceof RegExp && typeof got === 'string' ? want.test(got) : __deepEq(got, want, true);
      if (!ok) fail(err, expected, message, operator, 'Expected values to be strictly deep-equal: ' + k + ' ' + __fmtv(got) + ' !== ' + __fmtv(want));
    }
  };
  const matches = (err, expected, message, operator) => {
    if (expected === undefined) return;
    if (typeof expected === 'function') { matchesFn(err, expected, message, operator); return; }
    if (expected instanceof RegExp) { if (expected.test(String(err))) return; fail(err, expected, message, operator, 'The input did not match the regular expression ' + String(expected) + '. Input:\n\n' + __fmtv(String(err)) + '\n'); }
    if (expected && typeof expected === 'object') matchesObj(err, expected, message, operator);
  };
  // Does `e` match the doesNotThrow / doesNotReject `expected` — a class, a RegExp, or a predicate?
  const unwantedHit = (e, expected) => {
    if (expected instanceof RegExp) return expected.test(String(e));
    if (expected.prototype !== undefined && e instanceof expected) return true;
    return !Error.isPrototypeOf(expected) && expected !== Error && expected.call({}, e) === true;
  };
  // doesNotThrow / doesNotReject: an error that does not match `expected` propagates as is
  const unwanted = (e, expected, message, operator, what) => {
    if (expected !== undefined) {
      if (typeof expected !== 'function' && !(expected instanceof RegExp)) { const t = new TypeError('The "expected" argument must be of type function or an instance of RegExp'); t.code = 'ERR_INVALID_ARG_TYPE'; throw t; }
      if (!unwantedHit(e, expected)) throw e;
    }
    fail(e, expected, message, operator, 'Got unwanted ' + what + (message ? ': ' + message : '.') + '\nActual message: "' + (e && e.message) + '"');
  };
  const split = (expected, message) => (typeof expected === 'string' && message === undefined ? [undefined, expected] : [expected, message]);
  const a = function assert(...args) { okFn(...args); };
  Object.assign(a, {
    ok: okFn,
    fail: (message) => { if (message instanceof Error) throw message; throw new __AssertionError({ message: message === undefined ? 'Failed' : message, operator: 'fail' }); },
    equal: (x, y, m) => { if (!(strict ? Object.is(x, y) : looseEq(x, y))) fail(x, y, m, strict ? 'strictEqual' : '==', __fmtv(x) + (strict ? ' !== ' : ' == ') + __fmtv(y)); },
    notEqual: (x, y, m) => { if (strict ? Object.is(x, y) : looseEq(x, y)) fail(x, y, m, strict ? 'notStrictEqual' : '!=', __fmtv(x) + (strict ? ' === ' : ' != ') + __fmtv(y)); },
    strictEqual: (x, y, m) => { if (!Object.is(x, y)) fail(x, y, m, 'strictEqual', 'Expected values to be strictly equal: ' + __fmtv(x) + ' !== ' + __fmtv(y)); },
    notStrictEqual: (x, y, m) => { if (Object.is(x, y)) fail(x, y, m, 'notStrictEqual', 'Expected "actual" to be strictly unequal to: ' + __fmtv(y)); },
    deepEqual: (x, y, m) => { if (!__deepEq(x, y, strict)) fail(x, y, m, strict ? 'deepStrictEqual' : 'deepEqual', 'Expected values to be ' + (strict ? 'strictly ' : 'loosely ') + 'deep-equal: ' + __fmtv(x) + ' vs ' + __fmtv(y)); },
    notDeepEqual: (x, y, m) => { if (__deepEq(x, y, strict)) fail(x, y, m, strict ? 'notDeepStrictEqual' : 'notDeepEqual', 'Expected "actual" not to be ' + (strict ? 'strictly ' : 'loosely ') + 'deep-equal to: ' + __fmtv(y)); },
    deepStrictEqual: (x, y, m) => { if (!__deepEq(x, y, true)) fail(x, y, m, 'deepStrictEqual', 'Expected values to be strictly deep-equal: ' + __fmtv(x) + ' vs ' + __fmtv(y)); },
    notDeepStrictEqual: (x, y, m) => { if (__deepEq(x, y, true)) fail(x, y, m, 'notDeepStrictEqual', 'Expected "actual" not to be strictly deep-equal to: ' + __fmtv(y)); },
    match: (s, re, m) => { if (typeof s !== 'string' || !re.test(s)) fail(s, re, m, 'match', 'The input did not match the regular expression ' + String(re) + '. Input:\n\n' + __fmtv(s) + '\n'); },
    doesNotMatch: (s, re, m) => { if (typeof s !== 'string' || re.test(s)) fail(s, re, m, 'doesNotMatch', 'The input was expected to not match the regular expression ' + String(re) + '. Input:\n\n' + __fmtv(s) + '\n'); },
    ifError: (v) => { if (v !== null && v !== undefined) throw new __AssertionError({ actual: v, expected: null, operator: 'ifError', message: 'ifError got unwanted exception: ' + (v instanceof Error ? v.message : __fmtv(v)) }); },
    throws: (fn, expected, message) => {
      [expected, message] = split(expected, message);
      let threw = false, err;
      try { fn(); } catch (e) { threw = true; err = e; }
      if (!threw) fail(undefined, expected, message, 'throws', 'Missing expected exception' + (message ? ': ' + message : '.'));
      matches(err, expected, message, 'throws');
    },
    doesNotThrow: (fn, expected, message) => {
      [expected, message] = split(expected, message);
      try { fn(); } catch (e) { unwanted(e, expected, message, 'doesNotThrow', 'exception'); }
    },
    rejects: async (p, expected, message) => {
      [expected, message] = split(expected, message);
      let threw = false, err;
      try { await (typeof p === 'function' ? p() : p); } catch (e) { threw = true; err = e; }
      if (!threw) fail(undefined, expected, message, 'rejects', 'Missing expected rejection' + (message ? ': ' + message : '.'));
      matches(err, expected, message, 'rejects');
    },
    doesNotReject: async (p, expected, message) => {
      [expected, message] = split(expected, message);
      try { await (typeof p === 'function' ? p() : p); } catch (e) { unwanted(e, expected, message, 'doesNotReject', 'rejection'); }
    },
    AssertionError: __AssertionError,
  });
  return a;
}
const __assert = __mkAssert(false);
const __assertStrict = __mkAssert(true);
__assert.strict = __assertStrict;
__assertStrict.strict = __assertStrict;
// ---- buffer / fs/promises / process / timers ----
// Buffer subclasses Uint8Array; limits come from this binary's linked V8, not host Node.
const __bufferEngineLimits = { /* __TT_NODE_BUFFER_LIMITS__ */ };
const __buffer = {
  Buffer: globalThis.Buffer,
  kMaxLength: __bufferEngineLimits.MAX_LENGTH,
  kStringMaxLength: __bufferEngineLimits.MAX_STRING_LENGTH,
  atob: (s) => globalThis.atob(s),
  btoa: (s) => globalThis.btoa(s),
  get Blob() { return globalThis.Blob; },
  set Blob(value) { __overwrite(this, 'Blob', value); },
  get File() { return globalThis.File; },
  set File(value) { __overwrite(this, 'File', value); },
};
Object.defineProperty(__buffer, 'constants', {
  value: Object.defineProperties({}, {
    MAX_LENGTH: { value: __bufferEngineLimits.MAX_LENGTH, enumerable: true },
    MAX_STRING_LENGTH: { value: __bufferEngineLimits.MAX_STRING_LENGTH, enumerable: true },
  }),
  enumerable: true,
});
// fs.constants: the values that are the same everywhere, then the host's own (O_CREAT and others
// differ between Linux, macOS and Windows; Rust injects them)
const __platformConstants = globalThis.__ttPlatformConstants || { fs: {}, signals: {} };
const __fsConstants = {
  F_OK: 0, R_OK: 4, W_OK: 2, X_OK: 1, O_RDONLY: 0, O_WRONLY: 1, O_RDWR: 2,
  S_IFMT: 0o170000, S_IFREG: 0o100000, S_IFDIR: 0o040000, S_IFLNK: 0o120000, S_IFCHR: 0o020000, S_IFBLK: 0o060000, S_IFIFO: 0o010000, S_IFSOCK: 0o140000,
  S_IRWXU: 0o700, S_IRUSR: 0o400, S_IWUSR: 0o200, S_IXUSR: 0o100, S_IRWXG: 0o070, S_IRGRP: 0o040, S_IWGRP: 0o020, S_IXGRP: 0o010, S_IRWXO: 0o007, S_IROTH: 0o004, S_IWOTH: 0o002, S_IXOTH: 0o001,
  UV_FS_SYMLINK_DIR: 1, UV_FS_SYMLINK_JUNCTION: 2, UV_DIRENT_UNKNOWN: 0, UV_DIRENT_FILE: 1, UV_DIRENT_DIR: 2, UV_DIRENT_LINK: 3, UV_DIRENT_FIFO: 4, UV_DIRENT_SOCKET: 5, UV_DIRENT_CHAR: 6, UV_DIRENT_BLOCK: 7,
  UV_FS_O_FILEMAP: 0, UV_FS_COPYFILE_EXCL: 1, UV_FS_COPYFILE_FICLONE: 2, UV_FS_COPYFILE_FICLONE_FORCE: 4,
  COPYFILE_EXCL: 1, COPYFILE_FICLONE: 2, COPYFILE_FICLONE_FORCE: 4, ...__platformConstants.fs,
};
__fs.constants = __fsConstants;
__fs.promises.constants = __fsConstants;
// os.constants: libuv's priorities everywhere; the host's signals; the errno numbers of Linux and
// macOS (left empty on Windows, whose numbering differs)
__os.constants = {
  priority: { PRIORITY_LOW: 19, PRIORITY_BELOW_NORMAL: 10, PRIORITY_NORMAL: 0, PRIORITY_ABOVE_NORMAL: -7, PRIORITY_HIGH: -14, PRIORITY_HIGHEST: -20 },
  signals: __platformConstants.signals,
  errno: {},
};
if ((globalThis.__ttPlatform || 'darwin') !== 'win32') {
  const names = ['EPERM', 'ENOENT', 'ESRCH', 'EINTR', 'EIO', 'ENXIO', 'E2BIG', 'ENOEXEC', 'EBADF', 'ECHILD', null, 'ENOMEM', 'EACCES', 'EFAULT', null, 'EBUSY', 'EEXIST', 'EXDEV', 'ENODEV', 'ENOTDIR', 'EISDIR', 'EINVAL', 'ENFILE', 'EMFILE', 'ENOTTY', 'ETXTBSY', 'EFBIG', 'ENOSPC', 'ESPIPE', 'EROFS', 'EMLINK', 'EPIPE', 'EDOM', 'ERANGE'];
  names.forEach((n, i) => { if (n) __os.constants.errno[n] = i + 1; });
  const differing = { // [Linux, macOS]
    EAGAIN: [11, 35], EWOULDBLOCK: [11, 35], EDEADLK: [35, 11], ENAMETOOLONG: [36, 63], ENOLCK: [37, 77],
    ENOSYS: [38, 78], ENOTEMPTY: [39, 66], ELOOP: [40, 62], ENOMSG: [42, 91], EIDRM: [43, 90], ENOSTR: [60, 99],
    ENODATA: [61, 96], ETIME: [62, 101], ENOSR: [63, 98], ENOLINK: [67, 97], EPROTO: [71, 100], EMULTIHOP: [72, 95],
    EBADMSG: [74, 94], EOVERFLOW: [75, 84], EILSEQ: [84, 92], ENOTSOCK: [88, 38], EDESTADDRREQ: [89, 39],
    EMSGSIZE: [90, 40], EPROTOTYPE: [91, 41], ENOPROTOOPT: [92, 42], EPROTONOSUPPORT: [93, 43], EOPNOTSUPP: [95, 102],
    ENOTSUP: [95, 45], EAFNOSUPPORT: [97, 47], EADDRINUSE: [98, 48], EADDRNOTAVAIL: [99, 49], ENETDOWN: [100, 50],
    ENETUNREACH: [101, 51], ENETRESET: [102, 52], ECONNABORTED: [103, 53], ECONNRESET: [104, 54], ENOBUFS: [105, 55],
    EISCONN: [106, 56], ENOTCONN: [107, 57], ETIMEDOUT: [110, 60], ECONNREFUSED: [111, 61], EHOSTUNREACH: [113, 65],
    EALREADY: [114, 37], EINPROGRESS: [115, 36], ESTALE: [116, 70], EDQUOT: [122, 69], ECANCELED: [125, 89],
  };
  const column = globalThis.__ttPlatform === 'linux' ? 0 : 1;
  for (const [name, numbers] of Object.entries(differing)) __os.constants.errno[name] = numbers[column];
}
const __constants = Object.assign({}, __os.constants.errno, __os.constants.priority, __os.constants.signals, __fsConstants);
// the global timers (vi.useFakeTimers drives these same functions)
const __abortError = (signal) => new __AbortError(undefined, signal?.reason === undefined ? undefined : { cause: signal.reason });
const __timerPromise = (schedule, clear, value, options) => new Promise((resolve, reject) => {
  const signal = options && options.signal;
  if (signal && signal.aborted) { reject(__abortError(signal)); return; }
  const onAbort = () => { clear(id); reject(__abortError(signal)); };
  const id = schedule(() => { if (signal) signal.removeEventListener('abort', onAbort); resolve(value); });
  if (signal) signal.addEventListener('abort', onAbort);
});
const __timersPromises = {
  // on the real clock: node:timers/promises is never faked (turbo-test#168)
  setTimeout: (delay, value, options) => __timerPromise((cb) => __realTimers.setTimeout(cb, delay), (id) => __realTimers.clearTimeout(id), value, options),
  setImmediate: (value, options) => __timerPromise((cb) => __realTimers.setImmediate(cb), (id) => __realTimers.clearImmediate(id), value, options),
  // async iterator yielding `value` once per tick (ticks the consumer hasn't taken yet queue up)
  setInterval: (delay, value, options) => {
    const signal = options && options.signal;
    let ticks = 0, wake = null, done = false, error = null;
    const notify = () => { if (wake) { const w = wake; wake = null; w(); } };
    const id = __realTimers.setInterval(() => { ticks++; notify(); }, delay);
    const finish = () => { done = true; __realTimers.clearInterval(id); if (signal) signal.removeEventListener('abort', onAbort); };
    const onAbort = () => { error = __abortError(signal); finish(); notify(); };
    if (signal) { if (signal.aborted) onAbort(); else signal.addEventListener('abort', onAbort); }
    return {
      [Symbol.asyncIterator]() { return this; },
      async next() {
        while (!ticks && !done) await new Promise((r) => { wake = r; });
        if (error) { const e = error; error = null; throw e; }
        if (done) return { done: true, value: undefined };
        ticks--;
        return { done: false, value };
      },
      async return() { finish(); return { done: true, value: undefined }; },
    };
  },
  scheduler: {
    wait: (delay, options) => __timersPromises.setTimeout(delay, undefined, options),
    yield: () => __timersPromises.setImmediate(),
  },
};
// util.promisify of a timer function: on the clock that the function is on, as in Node and sinon
const __promisified = Symbol.for('nodejs.util.promisify.custom');
const __hidePromisified = (timer, value) => Object.defineProperty(timer, __promisified, { value, enumerable: false, configurable: true, writable: true });
__hidePromisified(__globalTimers.setTimeout, __timersPromises.setTimeout);
__hidePromisified(__globalTimers.setImmediate, __timersPromises.setImmediate);
__hidePromisified(__fakeTimers.setTimeout, (delay, value) => new Promise((resolve) => { __fakeTimers.setTimeout(resolve, delay, value); }));
__hidePromisified(__fakeTimers.setImmediate, (value) => new Promise((resolve) => { __fakeTimers.setImmediate(resolve, value); }));
const __timers = {
  // node:timers is never faked (vitest fakes the globals only)
  ...__globalTimers,
  promises: __timersPromises,
};
// ---- vm / worker_threads / inspector: owned host capabilities; unsupported operations throw ----
const __unavailable = (what, why) => () => { throw new Error('turbo-test: ' + what + ' is not available (' + why + ')'); };
const __envData = new Map();
const __untransferable = new WeakSet();
const __worker_threads = {
  isMainThread: true,
  parentPort: null,
  threadId: 0,
  workerData: null,
  resourceLimits: {},
  SHARE_ENV: Symbol.for('nodejs.worker_threads.SHARE_ENV'),
  // the backend's (node_worker.js); a DOM context installs it on first use
  Worker: __runtimeBackendUnavailable('worker_threads.Worker'),
  MessageChannel: __NodeMessageChannel,
  MessagePort: __NodeMessagePort,
  receiveMessageOnPort: __receiveMessageOnPort,
  getEnvironmentData: (k) => __envData.get(k),
  setEnvironmentData: (k, v) => { if (v === undefined) __envData.delete(k); else __envData.set(k, v); },
  // Node 22.10.0 (in 24 and 26): structuredClone and postMessage of the object, or of anything
  // holding it, throw
  markAsUncloneable: (o) => { globalThis.__ttMarkUncloneable(o); },
  markAsUntransferable: (o) => { if (o !== null && (typeof o === 'object' || typeof o === 'function')) __untransferable.add(o); },
  isMarkedAsUntransferable: (o) => o !== null && (typeof o === 'object' || typeof o === 'function') && __untransferable.has(o),
};
/* __TT_NODE_WEB_STREAMS__ */
/* __TT_WEB_STREAM_ADAPTERS__ */
/* __TT_NODE_STREAM_PIPELINE__ */
/* __TT_NODE_CONSUMERS__ */
// node:stream/web (Node 16.5, stable 21; Node 22 baseline): the web stream classes are the same
// objects as the globals, so re-export the ones this runtime provides.
const __streamWeb = {};
for (const name of ['ReadableStream', 'ReadableStreamDefaultReader', 'ReadableStreamBYOBReader', 'ReadableStreamBYOBRequest', 'ReadableByteStreamController', 'ReadableStreamDefaultController', 'TransformStream', 'TransformStreamDefaultController', 'WritableStream', 'WritableStreamDefaultWriter', 'WritableStreamDefaultController', 'ByteLengthQueuingStrategy', 'CountQueuingStrategy', 'TextEncoderStream', 'TextDecoderStream', 'CompressionStream', 'DecompressionStream']) {
  if (typeof globalThis[name] === 'function') __streamWeb[name] = globalThis[name];
}
/* __TT_NODE_CONSOLE_TABLE__ */
/* __TT_NODE_CONSOLE__ */
globalThis.__nodeBuiltins = {
  fs: __fs,
  'node:fs': __fs,
  path: __path,
  'node:path': __path,
  'path/posix': __path.posix,
  'node:path/posix': __path.posix,
  'path/win32': __path.win32,
  'node:path/win32': __path.win32,
  module: __module,
  'node:module': __module,
  os: __os,
  'node:os': __os,
  url: { fileURLToPath: globalThis.__fileURLToPath, pathToFileURL: globalThis.__pathToFileURL, URL: globalThis.URL, URLSearchParams: globalThis.URLSearchParams, parse: __legacyUrlParse, format: __legacyUrlFormat },
  util: __util,
  'node:util': __util,
  sys: __util,
  'node:sys': __util,
  'util/types': __util.types,
  'node:util/types': __util.types,
  crypto: __crypto,
  'node:crypto': __crypto,
  events: __events,
  'node:events': __events,
  stream: __stream,
  'node:stream': __stream,
  'stream/consumers': __streamConsumers,
  'node:stream/consumers': __streamConsumers,
  'stream/web': __streamWeb,
  'node:stream/web': __streamWeb,
  console: __nodeConsole,
  'node:console': __nodeConsole,
  'stream/promises': __streamPromises,
  'node:stream/promises': __streamPromises,
  diagnostics_channel: __dc,
  'node:diagnostics_channel': __dc,
  assert: __assert,
  'assert/strict': __assertStrict,
  perf_hooks: { performance: globalThis.performance || { now: () => 0 }, monitorEventLoopDelay: __monitorEventLoopDelay,
    PerformanceEntry: __PerformanceEntry, PerformanceMark: __PerformanceMark, PerformanceMeasure: __PerformanceMeasure, PerformanceResourceTiming: __PerformanceResourceTiming,
    PerformanceObserver: __PerformanceObserver, PerformanceObserverEntryList: __PerformanceObserverEntryList },
  buffer: __buffer,
  'fs/promises': __fs.promises,
  get process() { return globalThis.process; },
  timers: __timers,
  'timers/promises': __timersPromises,
  worker_threads: __worker_threads,
  querystring: __querystring,
  string_decoder: { StringDecoder: __StringDecoder },
  constants: __constants,
};

// process.getBuiltinModule(id) (Node 22.3 and 20.16): the module `require` returns for a builtin
// name, spelled with or without `node:`; undefined for any other id.
function __getBuiltinModule(id) {
  if (typeof id !== 'string') throw __fsArgumentError('ERR_INVALID_ARG_TYPE', 'The "id" argument must be of type string.' + __usageReceived(id));
  const name = id.startsWith('node:') ? id.slice(5) : id;
  const known = !name.startsWith('node:') && Object.hasOwn(globalThis.__nodeBuiltins, name);
  return known ? globalThis.__nodeBuiltins[name] : undefined;
}
// the global `navigator` of Node's node environment (Node 21.0): userAgent, language(s), platform
// and hardwareConcurrency, an enumerable accessor on globalThis as in Node. language is the Intl
// default locale. A DOM environment brings its own (setup_dom removes this one first).
const __navigatorLinuxArch = { ia32: 'i686', x64: 'x86_64' };
const __navigatorPlatforms = {
  darwin: () => 'MacIntel',
  win32: () => 'Win32',
  linux: () => 'Linux ' + (__navigatorLinuxArch[process.arch] || process.arch),
};
const __navigatorToken = Symbol('navigator');
// (an expression: a class declared here would hide a DOM environment's own `Navigator`)
const __NodeNavigator = class Navigator {
  #languages;
  constructor(token) {
    if (token !== __navigatorToken) throw Object.assign(new TypeError('Illegal constructor'), { code: 'ERR_ILLEGAL_CONSTRUCTOR' });
  }
  get hardwareConcurrency() { return __os.availableParallelism(); }
  get language() { return new Intl.DateTimeFormat().resolvedOptions().locale; }
  get languages() { return (this.#languages ??= Object.freeze([this.language])); }
  get platform() {
    const known = __navigatorPlatforms[process.platform];
    return known ? known() : process.platform[0].toUpperCase() + process.platform.slice(1);
  }
  get userAgent() { return 'Node.js/' + process.version.slice(1).split('.')[0]; }
};
for (const name of ['hardwareConcurrency', 'language', 'languages', 'platform', 'userAgent']) Object.defineProperty(__NodeNavigator.prototype, name, { enumerable: true });
const __navigator = new __NodeNavigator(__navigatorToken);
Object.defineProperty(globalThis, 'Navigator', { value: __NodeNavigator, writable: true, configurable: true });
Object.defineProperty(globalThis, 'navigator', { get: () => __navigator, enumerable: true, configurable: true });

// Module imports fail explicitly instead of initializing backend code in a DOM context.
for (const name of ['child_process', 'http', 'https', 'net', 'tls', 'zlib', 'tty', 'dns', 'http2', 'dgram', 'readline', 'readline/promises', 'v8', 'async_hooks', 'vm', 'inspector', 'inspector/promises', 'cluster', 'trace_events', 'wasi', 'sqlite']) {
  __runtimeBackendSlot(globalThis.__nodeBuiltins, name);
  __runtimeBackendSlot(globalThis.__nodeBuiltins, 'node:' + name);
}
__runtimeBackendSlot(globalThis.__nodeBuiltins, 'dns/promises');
__runtimeBackendSlot(globalThis.__nodeBuiltins, 'node:dns/promises');
/* __TT_NODE_URL_RESOLVE__ */
/* __TT_NODE_SURFACE__ */
/* __TT_NODE_MODULE_HOOKS__ */
/* __TT_NODE_SURFACE_MORE__ */
/* __TT_NODE_SMALL_NAMES__ */

// ---- loader helpers (used by the CJS wrapper) ----
globalThis.__keys = (o) =>
  o && (typeof o === 'object' || typeof o === 'function') ? Object.keys(o) : [];
// Node's MODULE_NOT_FOUND error for `spec`: the message lists the require stack (the requiring
// module, the modules loading it, the test file)
// (require.resolve() looks for a file, also of an unknown `node:` module)
const __resolveNotFound = (spec, importer, dir) => (spec.startsWith('node:') ? __notFoundFrom : globalThis.__ttModuleNotFound)(spec, importer, dir);
const __refusalError = (refusal) => refusal && Object.assign(new Error(refusal[0]), { code: refusal[1] });
const __requireRefusal = (spec, from) => __refusalError(globalThis.__ttPackageRefusal(spec, from || globalThis.__ttFile || '', false));
// (`dir`: the folder of the require, where it has no importer: createRequire)
globalThis.__ttModuleNotFound = (spec, importer, dir) => __requireRefusal(spec, dir || importer) || __notFoundFrom(spec, importer);
const __requireStack = (importer) => {
  const stack = [];
  const add = (p) => { if (p && !stack.includes(p)) stack.push(p); };
  add(importer);
  for (const p of globalThis.__ttRequireStack()) add(p);
  add(globalThis.__ttFile);
  return stack;
};
const __requireStackText = (stack) => (stack.length ? `\nRequire stack:\n- ${stack.join('\n- ')}` : '');
const __notFoundFrom = (spec, importer) => {
  const requireStack = __requireStack(importer);
  return Object.assign(new Error(`Cannot find module '${spec}'${__requireStackText(requireStack)}`), { code: 'MODULE_NOT_FOUND', requireStack });
};
globalThis.__ttRequireAsync = (path, importer) => {
  const requireStack = __requireStack(importer);
  const text = 'require() cannot be used on an ESM graph with top-level await. Use import() instead. To see where the top-level await comes from, use --experimental-print-required-tla.';
  return Object.assign(new Error(`${text}\nRequired module: ${path}${__requireStackText(requireStack)}`), { code: 'ERR_REQUIRE_ASYNC_MODULE', requireStack });
};
// require.cache, shared by every require (Node's Module._cache): a module loaded from a file,
// by its path; deleting one makes the next require() load it again
const __requireCacheEntries = new Map();
function __requireCacheEntry(path) {
  if (globalThis.__ttCache('get', path) === undefined) { __requireCacheEntries.delete(path); return undefined; }
  let e = __requireCacheEntries.get(path);
  if (!e) {
    e = { id: path, filename: path, loaded: true, children: [], paths: [] };
    Object.defineProperty(e, 'exports', {
      get: () => globalThis.__ttCache('get', path),
      set: (v) => globalThis.__ttCache('set', path, v),
      enumerable: true,
      configurable: true,
    });
    __requireCacheEntries.set(path, e);
  }
  return e;
}
const __requireCache = __standIn(new Proxy({}, {
  get: (_t, k) => (typeof k === 'string' ? __requireCacheEntry(k) : undefined),
  has: (_t, k) => typeof k === 'string' && __requireCacheEntry(k) !== undefined,
  set: (_t, k, v) => { if (typeof k === 'string') globalThis.__ttCache('set', k, v && v.exports); return true; },
  deleteProperty: (_t, k) => {
    if (typeof k === 'string') { globalThis.__ttCache('delete', k); __requireCacheEntries.delete(k); }
    return true;
  },
  ownKeys: () => globalThis.__ttCache('keys'),
  getOwnPropertyDescriptor: (_t, k) => {
    const e = typeof k === 'string' ? __requireCacheEntry(k) : undefined;
    return e && { value: e, writable: true, enumerable: true, configurable: true };
  },
}));
// an app ES module's namespace in vitest's order (turbo-test#141) -> the V8 namespace
const __ttOrderedTargets = new WeakMap();
const __ttOrderedViews = new WeakMap();
// The ESM graph's view of an app ES module's namespace: its names in `order` (source order),
// then the others (`export *`'s) as V8 sorts them. Reads and writes are the namespace's.
globalThis.__ttOrderedNs = (ns, order) => {
  let v = __ttOrderedViews.get(ns);
  if (!v) {
    const at = new Map(order.map((k, i) => [k, i]));
    const rank = (k) => (at.has(k) ? at.get(k) : order.length);
    v = __standIn(new Proxy(ns, {
      ownKeys: (t) => {
        const keys = Reflect.ownKeys(t);
        const names = keys.filter((k) => typeof k === 'string');
        // a stable sort keeps V8's order among the names `order` does not know
        names.sort((a, b) => rank(a) - rank(b));
        return [...names, ...keys.filter((k) => typeof k !== 'string')];
      },
    }));
    __ttOrderedViews.set(ns, v);
    __ttOrderedTargets.set(v, ns);
  }
  return v;
};
const __ttNsTarget = (ns) => __ttOrderedTargets.get(ns) || ns;
// Spy-able ESM-graph namespaces (esm_spy.rs, turbo-test#131, #146), as vitest's exports objects:
// an app module registers its namespace (its own export names, its re-exports by name and its
// `export *` sources); vi.spyOn sets an override (__ttNsSet) that importers' reads (__ttR) and
// namespace views (__ttNs) see, while the module's own references keep the original binding.
const __ttNsInfo = new WeakMap();
const __ttNsViews = new WeakMap();
const __ttNsRaw = new WeakMap();
// keyed by the V8 namespace: a module reaches it through J5's ordered view (turbo-test#141) or
// as V8's own (__ttNsTarget)
globalThis.__ttNsRegister = (ns, own, re, stars) => {
  const t = __ttNsTarget(ns);
  if (!__ttNsInfo.has(t)) __ttNsInfo.set(t, { over: new Map(), own: new Set(own), re, stars });
};
// a name the namespace does not list (a CommonJS source's `__esModule`) is not re-exported
const __ttNsLookupKey = (info, ns, k) => {
  const r = Object.prototype.hasOwnProperty.call(info.re, k) ? info.re[k] : undefined;
  if (r !== undefined) return { v: globalThis.__ttR(r[0], r[1]) };
  if (k !== 'default') for (const s of info.stars) if (k in s) return { v: globalThis.__ttR(s, k) };
  return undefined;
};
const __ttNsLookup = (ns, k) => {
  const info = __ttNsInfo.get(__ttNsTarget(ns));
  if (info === undefined || typeof k !== 'string') return undefined;
  if (info.over.has(k)) return { v: info.over.get(k) };
  if (!info.own.has(k) && k in ns) return __ttNsLookupKey(info, ns, k);
  return undefined;
};
globalThis.__ttR = (ns, k) => {
  const found = __ttNsLookup(ns, k);
  return found === undefined ? ns[k] : found.v;
};
globalThis.__ttNs = (ns) => {
  if (ns === null || typeof ns !== 'object' || !__ttNsInfo.has(__ttNsTarget(ns))) return ns;
  let view = __ttNsViews.get(ns);
  if (view === undefined) {
    view = __standIn(new Proxy(ns, {
      get: (t, k) => globalThis.__ttR(t, k),
      getOwnPropertyDescriptor: (t, k) => {
        const d = Reflect.getOwnPropertyDescriptor(t, k);
        if (d !== undefined && 'value' in d) d.value = globalThis.__ttR(t, k);
        return d;
      },
    }));
    __ttNsViews.set(ns, view);
    __ttNsRaw.set(view, ns);
  }
  return view;
};
// set export `k` of a registered namespace (or its view) to `v`; false when `ns` is not one or
// has no such export. Setting the module's own value back drops the override.
const __ttNsRawOf = (ns) => (ns !== null && typeof ns === 'object' && __ttNsRaw.get(ns)) || ns;
const __ttNsInfoOf = (raw) => (raw !== null && typeof raw === 'object' ? __ttNsInfo.get(__ttNsTarget(raw)) : undefined);
globalThis.__ttNsSet = (ns, k, v) => {
  const raw = __ttNsRawOf(ns);
  const info = __ttNsInfoOf(raw);
  if (info === undefined || typeof k !== 'string' || !(k in raw)) return false;
  info.over.delete(k);
  if (globalThis.__ttR(raw, k) !== v) info.over.set(k, v);
  return true;
};
// require() of an ES module from CommonJS (`isEsm` false) gives Node's require(esm) object: one
// with a default export and no `__esModule` of its own reads an enumerable `__esModule: true`
// (turbo-test#133).
const __ttRequireEsmTag = (m) => m && typeof m === 'object' && m[Symbol.for('turbo-test.esm')] && 'default' in m;
const __ttRequireEsm = (m) => {
  if (!__ttRequireEsmTag(m)) return m;
  const d = Object.getOwnPropertyDescriptor(m, '__esModule');
  if (d && d.configurable && !d.enumerable) Object.defineProperty(m, '__esModule', { value: true, enumerable: true, configurable: true });
  return m;
};
// jest automock (turbo-test#184): when enabled, a `require('./x')` of a local module whose
// spec was not explicitly mocked or unmocked returns a generated mock of the real exports.
// State is file-scoped (reset in __ttResetForNextFile, like __TT_JEST_TIMEOUT), per jest.
let __ttAutomockOn = false;
// The generator (`jest.onGenerateMock(factory)`): `(exports) => mockedExports`. Default:
// `vi.mockObject(exports)` (same deep automocker vitest's factory-less vi.mock uses).
const __ttAutomockDefaultGen = (_path, exports) => __automock(exports, 0);
let __ttAutomockGenerator = __ttAutomockDefaultGen;
// Specs the file has explicitly mocked or unmocked (jest.mock/doMock/unmock/setMock/vi.mock
// /vi.unmock), by their resolved key: these skip automock interception.
const __ttAutomockExplicit = new Set();
// Per-file (dir, spec) → resolved absolute path cache so __ttAutomockShould doesn't cross the
// JS→Rust boundary for every require. Cleared in __ttResetForNextFile.
const __ttAutomockResolveCache = new Map();
function __ttAutomockResolve(dir, spec) {
  const k = dir + '\0' + spec;
  let v = __ttAutomockResolveCache.get(k);
  if (v === undefined) {
    v = globalThis.__ttRequireResolve(dir, spec, true) || '';
    __ttAutomockResolveCache.set(k, v);
  }
  return v;
}
function __ttSpecKey(dir, spec) {
  const s = String(spec);
  return (dir && __ttAutomockResolve(dir, s)) || '\0' + s;
}
function __ttAutomockMark(dir, spec) {
  __ttAutomockExplicit.add(__ttSpecKey(dir, spec));
}
globalThis.__ttAutomockMark = __ttAutomockMark;
// Specs with a registered mock (jest.mock/doMock/setMock, vi.mock) not unmocked since, by their
// resolved key: jest.requireMock returns that mock, else the colocated __mocks__/<name> manual
// mock, else an automock of the real module (jest's moduleRegistry.requireMock).
const __ttMockedKeys = new Set();
const __ttGeneratedMockKeys = new Set();
function __ttMarkMockKind(dir, spec, factory) {
  const key = __ttSpecKey(dir, spec);
  __ttMockedKeys.add(key);
  if (__ttIsGenerated(factory)) __ttGeneratedMockKeys.add(key);
  else __ttGeneratedMockKeys.delete(key);
}
function __ttRequireMock(p) {
  const dir = globalThis.__ttDir || globalThis.__ttEntryDir;
  if (__ttMockedKeys.has(__ttSpecKey(dir, p))) return globalThis.__nativeRequire(dir, String(p));
  const manual = __ttManualMockPath(dir, p);
  if (manual) return globalThis.__ttImportActual(globalThis.__dirnameOf(manual), './' + __basename(manual));
  return __automock(__jestApi.requireActual(p));
}
// importMock shares the mock registry, but an unregistered module is explicitly automocked.
// Load errors remain rejected promises; a fabricated empty namespace would hide broken imports.
async function __viImportMock(p) {
  const dir = __ttMockDir(), spec = String(p);
  await globalThis.__ttImportReady(dir, spec);
  const key = __ttSpecKey(dir, spec);
  if (__ttMockedKeys.has(key) && !__ttGeneratedMockKeys.has(key)) return globalThis.__ttToESM(globalThis.__nativeRequire(dir, spec));
  const manual = __ttManualMockPath(dir, spec);
  if (manual) return globalThis.__ttToESM(globalThis.__ttImportActual(globalThis.__dirnameOf(manual), './' + __basename(manual)));
  return __automock(globalThis.__ttToESM(globalThis.__ttImportActual(dir, spec)));
}
// A specifier that automock may touch: relative ('./x', '../x') or absolute ('/x') only —
// never a bare package ('react') or node: builtin. Bare specifiers always fall through.
function __ttAutomockLocalSpec(s) {
  const first = s.charCodeAt(0);
  return (first === 46 /* . */ || first === 47 /* / */) && !s.startsWith('node:');
}
// Whether a `require(spec)` from `dir` should be auto-mocked: automock is on, the spec is
// local, the resolved module is not under node_modules, and it has not been explicitly
// mocked / unmocked.
function __ttAutomockShould(dir, spec) {
  if (!__ttAutomockOn) return false;
  const s = String(spec);
  if (!__ttAutomockLocalSpec(s)) return false;
  const resolved = dir ? __ttAutomockResolve(dir, s) : '';
  if (!resolved || resolved.includes('/node_modules/')) return false;
  return !__ttAutomockExplicit.has(resolved);
}
// Check for a colocated `__mocks__/<basename>` manual mock next to the resolved module path.
// Jest loads the manual mock when present, even for a factory-less `jest.mock('./x')`.
function __ttManualMockPath(dir, spec) {
  const resolved = dir ? __ttAutomockResolve(dir, String(spec)) : '';
  if (!resolved) return '';
  const d = globalThis.__dirnameOf(resolved);
  const b = __basename(resolved);
  const candidate = d + '/__mocks__/' + b;
  return globalThis.__fs_existsSync(candidate) ? candidate : '';
}
// Do NOT swallow onGenerateMock errors: jest surfaces them to the test (a broken generator
// must fail loudly, not silently return the real module and hide the bug).
function __ttAutomockApply(exports, resolvedPath) {
  return __ttAutomockGenerator(resolvedPath, exports);
}
function __ttAutomockResetForNextFile() {
  __ttAutomockOn = false;
  __ttAutomockGenerator = __ttAutomockDefaultGen;
  __ttAutomockExplicit.clear();
  __ttMockedKeys.clear();
  __ttGeneratedMockKeys.clear();
  __ttAutomockResolveCache.clear();
}
const __ttRequireModes = new WeakMap();
// `caller`: the module it belongs to, where that is not the importer that an error names
globalThis.__mkRequire = (dir, isEsm, importer, caller = importer) => {
  const req = (spec) => {
    __ttJestLazyRun && __ttJestLazyRun(dir, spec);
    const raw = globalThis.__nativeRequire(dir, spec, isEsm, importer, caller);
    const real = isEsm === false ? __ttRequireEsm(raw) : raw;
    if (!__ttAutomockShould(dir, spec)) return real;
    const mp = __ttManualMockPath(dir, spec);
    if (mp) return globalThis.__nativeRequire(globalThis.__dirnameOf(mp), './' + __basename(mp), isEsm, importer);
    return __ttAutomockApply(real, __ttAutomockResolve(dir, String(spec)));
  };
  // as Node: the resolved path (a builtin stays its name); MODULE_NOT_FOUND when nothing resolves
  req.resolve = (spec) => {
    const hooked = caller && __ttHooksResolve(String(spec), caller, 'require');
    if (hooked) return hooked;
    const r = globalThis.__ttRequireResolve(dir, String(spec), isEsm === undefined ? true : !!isEsm);
    if (r === undefined) throw __resolveNotFound(String(spec), importer, dir);
    return r;
  };
  req.cache = __requireCache;
  req.extensions = {};
  req.main = undefined;
  __ttRequireModes.set(req, isEsm);
  return req;
};
// The `require` of a file inside a package bundle: as the bundle's, from the file's own folder.
globalThis.__ttRequireFrom = (req, dir, file, id = file) => globalThis.__mkRequire(dir, __ttRequireModes.get(req), file, id);

// ---- asymmetric matchers: @vitest/expect's classes (turbo-test#140, #153, #154, #155) ----
// The members are vitest 4.1.12's: `$$typeof` (Symbol.for('jest.asymmetricMatcher')), `sample`,
// `inverse`, getMatcherContext, asymmetricMatch(other, customTesters), toString (the printed
// name), getExpectedType (the diff's expected type) and, where vitest has it, toAsymmetricMatcher.
// `equals` takes any object with an asymmetricMatch method as one (vitest's isAsymmetric).
class Asymmetric {
  constructor(sample, inverse = false) {
    this.$$typeof = Symbol.for('jest.asymmetricMatcher');
    this.sample = sample;
    this.inverse = inverse;
  }
  getMatcherContext() {
    return { ...__ttMatcherExpect().getState(), equals: __equals, isNot: this.inverse, customTesters: __customTesters, utils: __matcherUtilsFull() };
  }
}
class __StringContaining extends Asymmetric {
  constructor(sample, inverse = false) {
    if (!__isA('String', sample)) throw new Error('Expected is not a string');
    super(sample, inverse);
  }
  asymmetricMatch(other) { const r = __isA('String', other) && other.includes(this.sample); return this.inverse ? !r : r; }
  toString() { return `String${this.inverse ? 'Not' : ''}Containing`; }
  getExpectedType() { return 'string'; }
}
class __Anything extends Asymmetric {
  asymmetricMatch(other) { return other != null; }
  toString() { return 'Anything'; }
  toAsymmetricMatcher() { return 'Anything'; }
}
// Equality testers __ObjectContaining.asymmetricMatch runs per key (turbo-test#442):
// in a jest project it drops iterableEquality / subsetEquality so Jest 30 semantics apply.
function __objectContainingTesters(customTesters) {
  if (!globalThis.__ttJestProject) return customTesters;
  return (customTesters || []).filter((t) => t !== __iterableEquality && t !== __subsetEquality);
}
class __ObjectContaining extends Asymmetric {
  constructor(sample, inverse = false) { super(sample, inverse); }
  getPrototype(obj) {
    if (Object.getPrototypeOf) return Object.getPrototypeOf(obj);
    if (obj.constructor.prototype === obj) return null;
    return obj.constructor.prototype;
  }
  hasProperty(obj, property) {
    if (!obj) return false;
    if (Object.hasOwn(obj, property)) return true;
    return this.hasProperty(this.getPrototype(obj), property);
  }
  getProperties(obj) {
    return [...Object.keys(obj), ...Object.getOwnPropertySymbols(obj).filter((s) => Object.getOwnPropertyDescriptor(obj, s)?.enumerable)];
  }
  asymmetricMatch(other, customTesters) {
    if (typeof this.sample !== 'object') throw new TypeError(`You must provide an object to ${this.toString()}, not '${typeof this.sample}'.`);
    // Jest 30 (turbo-test#442): ObjectContaining's per-key equality uses only user-added
    // custom testers (getCustomEqualityTesters), so iterableEquality is NOT in play — two
    // Sets, with no own enumerable keys, always compare equal.
    const testers = __objectContainingTesters(customTesters);
    let result = true;
    for (const property of this.getProperties(this.sample)) {
      if (!this.hasProperty(other, property) || !__equals(this.sample[property], other[property], testers)) { result = false; break; }
    }
    return this.inverse ? !result : result;
  }
  toString() { return `Object${this.inverse ? 'Not' : ''}Containing`; }
  getExpectedType() { return 'object'; }
}
class __ArrayContaining extends Asymmetric {
  constructor(sample, inverse = false) { super(sample, inverse); }
  asymmetricMatch(other, customTesters) {
    if (!Array.isArray(this.sample)) throw new TypeError(`You must provide an array to ${this.toString()}, not '${typeof this.sample}'.`);
    const r = this.sample.length === 0 || (Array.isArray(other) && this.sample.every((item) => other.some((another) => __equals(item, another, customTesters))));
    return this.inverse ? !r : r;
  }
  toString() { return `Array${this.inverse ? 'Not' : ''}Containing`; }
  getExpectedType() { return 'array'; }
}
// Builtin constructors handled specially by __Any#asymmetricMatch: constructor -> [typeof tag,
// wrapper constructor or null]. Function/Object have no wrapper form (typeof check only).
const __anyMatchTable = new Map([
  [String, ['string', String]],
  [Number, ['number', Number]],
  [Function, ['function', null]],
  [Boolean, ['boolean', Boolean]],
  [BigInt, ['bigint', BigInt]],
  [Symbol, ['symbol', Symbol]],
  [Object, ['object', null]],
]);
class __Any extends Asymmetric {
  constructor(sample) {
    if (typeof sample === 'undefined') throw new TypeError('any() expects to be passed a constructor function. Please pass one or use anything() to match any object.');
    super(sample);
  }
  fnNameFor(func) {
    if (func.name) return func.name;
    const m = Function.prototype.toString.call(func).match(/^(?:async)?\s*function\s*(?:\*\s*)?([\w$]+)\s*\(/);
    return m ? m[1] : '<anonymous>';
  }
  asymmetricMatch(other) {
    const s = this.sample;
    // sample -> [typeof tag, boxed constructor or null]; boxed is null for Function/Object (no wrapper form)
    const row = __anyMatchTable.get(s);
    if (row) return typeof other == row[0] || (row[1] !== null && other instanceof row[1]);
    return other instanceof s;
  }
  toString() { return 'Any'; }
  getExpectedType() {
    const s = this.sample;
    if (s === String) return 'string';
    if (s === Number) return 'number';
    if (s === Function) return 'function';
    if (s === Object) return 'object';
    if (s === Boolean) return 'boolean';
    return this.fnNameFor(s);
  }
  toAsymmetricMatcher() { return `Any<${this.fnNameFor(this.sample)}>`; }
}
class __StringMatching extends Asymmetric {
  constructor(sample, inverse = false) {
    if (!__isA('String', sample) && !__isA('RegExp', sample)) throw new Error('Expected is not a String or a RegExp');
    super(new RegExp(sample), inverse);
  }
  asymmetricMatch(other) { const r = __isA('String', other) && this.sample.test(other); return this.inverse ? !r : r; }
  toString() { return `String${this.inverse ? 'Not' : ''}Matching`; }
  getExpectedType() { return 'string'; }
}
class __CloseTo extends Asymmetric {
  constructor(sample, precision = 2, inverse = false) {
    if (!__isA('Number', sample)) throw new Error('Expected is not a Number');
    if (!__isA('Number', precision)) throw new Error('Precision is not a Number');
    super(sample);
    this.precision = undefined;
    this.inverse = inverse;
    this.precision = precision;
  }
  asymmetricMatch(other) {
    if (!__isA('Number', other)) return false;
    let r = false;
    if (other === Infinity && this.sample === Infinity) r = true;
    else if (other === -Infinity && this.sample === -Infinity) r = true;
    else r = Math.abs(this.sample - other) < 10 ** -this.precision / 2;
    return this.inverse ? !r : r;
  }
  toString() { return `Number${this.inverse ? 'Not' : ''}CloseTo`; }
  getExpectedType() { return 'number'; }
  toAsymmetricMatcher() { return [this.toString(), this.sample, `(${this.precision} digit${this.precision === 1 ? '' : 's'})`].join(' '); }
}
// a Standard Schema (`~standard.validate`), synchronous only, as vitest's schemaMatching
const __isStandardSchema = (o) => !!o && (typeof o === 'object' || typeof o === 'function') && o['~standard'] && typeof o['~standard'].validate === 'function';
class __SchemaMatching extends Asymmetric {
  constructor(sample, inverse = false) {
    if (!__isStandardSchema(sample)) throw new TypeError('SchemaMatching expected to receive a Standard Schema.');
    super(sample, inverse);
    this.result = undefined;
  }
  asymmetricMatch(other) {
    const result = this.sample['~standard'].validate(other);
    if (result instanceof Promise) throw new TypeError('Async schema validation is not supported in asymmetric matchers.');
    this.result = result;
    const pass = !this.result.issues || this.result.issues.length === 0;
    return this.inverse ? !pass : pass;
  }
  toString() { return `Schema${this.inverse ? 'Not' : ''}Matching`; }
  getExpectedType() { return 'object'; }
  toAsymmetricMatcher() {
    const issues = (this.result && this.result.issues) || [];
    return issues.length > 0 ? `${this.toString()} ${__pf(this.result, { maxDepth: 10, escape: false, basic: false })}` : this.toString();
  }
}
// The asymmetric form vitest gives every jest-style matcher (expect.extend's and the built-in
// toSatisfy / toBeOneOf): expect.<name>(...sample) / expect.not.<name>(...sample) run the matcher
// against the other value with its matcher context.
function __customAsymmetric(name, matcher) {
  return class CustomMatcher extends Asymmetric {
    constructor(inverse = false, ...sample) { super(sample, inverse); }
    asymmetricMatch(other) {
      const { pass } = matcher.call(this.getMatcherContext(), other, ...this.sample);
      return this.inverse ? !pass : pass;
    }
    toString() { return `${this.inverse ? 'not.' : ''}${name}`; }
    getExpectedType() { return 'any'; }
    toAsymmetricMatcher() { return `${this.toString()}<${this.sample.map((item) => __stringify(item)).join(', ')}>`; }
  };
}
// vitest's isAsymmetric: any object with an asymmetricMatch method
function __isAsym(o) { return !!o && typeof o === 'object' && 'asymmetricMatch' in o && typeof o.asymmetricMatch === 'function'; }
// @vitest/utils getType: the Object.prototype.toString class name
function __getType(v) { return Object.prototype.toString.apply(v).slice(8, -1); }
// @vitest/expect isA: the Object.prototype.toString class
function __isA(type, v) { return Object.prototype.toString.apply(v) === `[object ${type}]`; }

// vitest's jest-style built-in matchers (selectively ported from jest-extended): called with the
// matcher state as `this`, they return { pass, message } as an expect.extend matcher does.
const __jestMatchers = {
  toSatisfy(actual, expected, message) {
    const pass = expected(actual);
    return {
      pass,
      message: () => (pass
        ? `expect(received).not.toSatisfy()\n\nExpected value to not satisfy:\n${message || __stringify(expected)}\nReceived:\n${__stringify(actual)}`
        : `expect(received).toSatisfy()\n\nExpected value to satisfy:\n${message || __stringify(expected)}\n\nReceived:\n${__stringify(actual)}`),
    };
  },
  // vitest's toBeOneOf (turbo-test#140): `actual` equals one of an array's / Set's items (a Set by
  // `has` first) with `equals` and the custom testers; an empty array / Set always passes.
  toBeOneOf(actual, expected) {
    const { equals, customTesters } = this;
    let pass;
    if (Array.isArray(expected)) pass = expected.length === 0 || expected.some((item) => equals(item, actual, customTesters));
    else if (expected instanceof Set) pass = expected.size === 0 || expected.has(actual) || [...expected].some((item) => equals(item, actual, customTesters));
    else throw new TypeError(`You must provide an array or set to expect(received).toBeOneOf(expected), not '${typeof expected}'.`);
    return {
      pass,
      message: () => (pass
        ? `expect(received).not.toBeOneOf()\n\nExpected value to not be one of:\n${__stringify(expected)}\nReceived:\n${__stringify(actual)}`
        : `expect(received).toBeOneOf()\n\nExpected value to be one of:\n${__stringify(expected)}\n\nReceived:\n${__stringify(actual)}`),
    };
  },
};

// ---- deep equality: @vitest/expect's `equals` and its testers (turbo-test#103) ----
// `equals(a, b, testers, strictCheck)` is jasmine's `eq` as vitest runs it: asymmetric matchers,
// then the custom testers (the first defined answer wins), URLs by href, Object.is, the
// `Object.prototype.toString` class (boxed primitives by value, Dates by time — invalid Dates are
// equal —, RegExps by source and flags), DOM nodes by isEqualNode, circular structures (equal
// when both cycle at the same depth), Errors by name / message / cause / AggregateError errors /
// enumerable properties, then enumerable own string keys and enumerable symbol keys. Without
// `strictCheck` an own key whose value is `undefined` counts as absent (string keys only).
// Each matcher passes vitest's testers: toEqual and the spy matchers [iterableEquality];
// toStrictEqual adds typeEquality, sparseArrayEquality, arrayBufferEquality with strictCheck;
// toMatchObject [iterableEquality, subsetEquality]; toContainEqual / toHaveProperty none.
function __hasKey(o, k) { return Object.prototype.hasOwnProperty.call(o, k); }
function __hasDefinedKey(o, k) { return __hasKey(o, k) && o[k] !== undefined; }
function __eqKeys(o, hasKey) {
  const out = [];
  for (const k in o) if (hasKey(o, k)) out.push(k);
  return out.concat(Object.getOwnPropertySymbols(o).filter((s) => Object.getOwnPropertyDescriptor(o, s).enumerable));
}
function __isError(v) {
  if (typeof Error.isError === 'function') return Error.isError(v);
  const t = Object.prototype.toString.call(v);
  return t === '[object Error]' || t === '[object Exception]' || t === '[object DOMException]' || v instanceof Error;
}
function __hasTypedKey(o, k, type) {
  return k in o && typeof o[k] === type;
}
function __isDomNode(o) {
  // `in` first, as vitest: a mocked module's namespace throws on a read of a missing export
  if (o === null || typeof o !== 'object') return false;
  return __hasTypedKey(o, 'nodeType', 'number') && __hasTypedKey(o, 'nodeName', 'string') && __hasTypedKey(o, 'isEqualNode', 'function');
}
function __equals(a, b, testers, strictCheck) {
  return __eq(a, b, [], [], testers || [], strictCheck ? __hasKey : __hasDefinedKey);
}
// __eq's "no answer yet" (an asymmetric matcher or tester may answer anything else)
const __EQ_NEXT = Symbol('eq-next');
// __eq custom-tester chain: the first non-undefined result wins; __EQ_NEXT if none answered.
function __eqTesters(a, b, testers) {
  const ctx = { equals: __equals };
  for (const t of testers) {
    const r = t.call(ctx, a, b, testers);
    if (r !== undefined) return r;
  }
  return __EQ_NEXT;
}
// A side-only asymmetric matcher runs its own equality.
function __eqAsym(a, b, asymA, testers) {
  if (asymA) return a.asymmetricMatch(b, testers);
  return b.asymmetricMatch(a, testers);
}
const __eqBothUrl = (a, b) => typeof URL === 'function' && a instanceof URL && b instanceof URL;
// __eq before the structural walk: asymmetric matchers, custom testers, URLs, identity, null
function __eqPre(a, b, testers) {
  const asymA = __isAsym(a), asymB = __isAsym(b);
  if (asymA !== asymB) return __eqAsym(a, b, asymA, testers);
  const t = __eqTesters(a, b, testers);
  if (t !== __EQ_NEXT) return t;
  if (__eqBothUrl(a, b)) return a.href === b.href;
  if (Object.is(a, b)) return true;
  if (a === null || b === null) return a === b;
  return __EQ_NEXT;
}
// Dates are equal when they hold the same timestamp (NaN === NaN is also equal).
function __eqDate(a, b) {
  const x = +a, y = +b;
  return x === y || (Number.isNaN(x) && Number.isNaN(y));
}
const __EQ_PRIMITIVE_TAGS = new Set(['[object Boolean]', '[object String]', '[object Number]']);
function __eqPrimitiveClass(a, b) {
  if (typeof a !== typeof b) return false;
  if (typeof a !== 'object') return Object.is(a, b);
  return Object.is(a.valueOf(), b.valueOf());
}
// __eq of booleans, strings, numbers (boxed or not), dates and regexps (undefined: other classes)
function __eqByClass(a, b, cls) {
  if (__EQ_PRIMITIVE_TAGS.has(cls)) return __eqPrimitiveClass(a, b);
  if (cls === '[object Date]') return __eqDate(a, b);
  if (cls === '[object RegExp]') return a.source === b.source && a.flags === b.flags;
  return undefined;
}
// __eq's cycle check: a pair already on the stacks (undefined: not there)
function __eqCycle(a, b, aStack, bStack) {
  for (let i = aStack.length; i--;) {
    if (aStack[i] === a) return bStack[i] === b;
    if (bStack[i] === b) return false;
  }
  return undefined;
}
function __eqErrorShape(a, b) {
  return Object.prototype.toString.call(a) === Object.prototype.toString.call(b) && a.name === b.name && a.message === b.message;
}
function __eqErrorExtras(a, b, aStack, bStack, testers, hasKey) {
  if (typeof b.cause !== 'undefined' && !__eq(a.cause, b.cause, aStack, bStack, testers, hasKey)) return false;
  if (a instanceof AggregateError && b instanceof AggregateError && !__eq(a.errors, b.errors, aStack, bStack, testers, hasKey)) return false;
  return __eq({ ...a }, { ...b }, aStack, bStack, testers, hasKey);
}
function __eqError(a, b, aStack, bStack, testers, hasKey) {
  try {
    // Jest 30 (@jest/expect-utils equals, turbo-test#443): two Error instances compare equal
    // when their messages do; name, cause, own enumerable props and subclass do not matter.
    if (globalThis.__ttJestProject) return a.message === b.message;
    return __eqErrorShape(a, b) && __eqErrorExtras(a, b, aStack, bStack, testers, hasKey);
  } finally {
    aStack.pop();
    bStack.pop();
  }
}
function __eqOwnKeys(a, b, aStack, bStack, testers, hasKey) {
  const aKeys = __eqKeys(a, hasKey);
  if (__eqKeys(b, hasKey).length !== aKeys.length) return false;
  for (let i = aKeys.length; i--;) {
    const k = aKeys[i];
    if (!(hasKey(b, k) && __eq(a[k], b[k], aStack, bStack, testers, hasKey))) return false;
  }
  return true;
}
// __eq fast-path before the stack push: class/byClass/DOM/cycle. Returns __EQ_NEXT when the
// caller must continue with the structural walk; any other value is the final answer.
function __eqFastObject(a, b, aStack, bStack) {
  if (__isDomNode(a) && __isDomNode(b)) return a.isEqualNode(b);
  const cycle = __eqCycle(a, b, aStack, bStack);
  return cycle !== undefined ? cycle : __EQ_NEXT;
}
function __eqFast(a, b, aStack, bStack, cls) {
  if (cls !== Object.prototype.toString.call(b)) return false;
  const byClass = __eqByClass(a, b, cls);
  if (byClass !== undefined) return byClass;
  if (typeof a !== 'object' || typeof b !== 'object') return false;
  return __eqFastObject(a, b, aStack, bStack);
}
// Whether two arrays of different lengths are unequal: always in vitest's `equals`; in Jest's only
// under strictCheck (toStrictEqual), otherwise the extra items are compared as keys, so an
// undefined one is ignored like an undefined property (turbo-test#423).
const __arrayLengthChecked = (hasKey) => hasKey === __hasKey || !globalThis.__ttJestProject;
function __eqWalk(a, b, aStack, bStack, testers, hasKey, cls) {
  aStack.push(a);
  bStack.push(b);
  if (cls === '[object Array]' && a.length !== b.length && __arrayLengthChecked(hasKey)) return false;
  if (__isError(a) && __isError(b)) return __eqError(a, b, aStack, bStack, testers, hasKey);
  if (!__eqOwnKeys(a, b, aStack, bStack, testers, hasKey)) return false;
  aStack.pop();
  bStack.pop();
  return true;
}
function __eq(a, b, aStack, bStack, testers, hasKey) {
  const pre = __eqPre(a, b, testers);
  if (pre !== __EQ_NEXT) return pre;
  const cls = Object.prototype.toString.call(a);
  const fast = __eqFast(a, b, aStack, bStack, cls);
  if (fast !== __EQ_NEXT) return fast;
  return __eqWalk(a, b, aStack, bStack, testers, hasKey, cls);
}
const __isComparableIter = (v) => v != null && typeof v === 'object' && !Array.isArray(v) && !!v[Symbol.iterator];
const __bothIterable = (a, b) => __isComparableIter(a) && __isComparableIter(b);
// iterableEquality of two Sets: every member of `a` is in `b` or deep-equals one there
function __iterSetEq(a, b, inner) {
  for (const av of a) {
    if (!b.has(av)) {
      let has = false;
      for (const bv of b) if (__equals(av, bv, inner) === true) has = true;
      if (!has) return false;
    }
  }
  return true;
}
// iterableEquality of two Maps: every entry of `a` is in `b` or deep-equals one there
function __iterMapHit(ak, av, b, inner) {
  for (const [bk, bv] of b) if (__equals(ak, bk, inner) === true && __equals(av, bv, inner) === true) return true;
  return false;
}
function __iterMapEq(a, b, inner) {
  for (const [ak, av] of a) {
    if (b.has(ak) && __equals(av, b.get(ak), inner)) continue;
    if (!__iterMapHit(ak, av, b, inner)) return false;
  }
  return true;
}
// iterableEquality of other iterables: in iteration order, then their enumerable own entries
function __iterOrderedEq(a, b, inner) {
  const bi = b[Symbol.iterator]();
  for (const av of a) {
    const nb = bi.next();
    if (nb.done || !__equals(av, nb.value, inner)) return false;
  }
  if (!bi.next().done) return false;
  return !!__equals(Object.entries(a), Object.entries(b), inner);
}
// iterableEquality's sized branch (Set/Map). Returns a boolean answer, or __EQ_NEXT when the
// value is sized but needs the ordered fallthrough (same-constructor Sets without a toString
// of [object Set], etc.).
function __iterSizedEq(a, b, inner) {
  if (a.size !== b.size) return false;
  const tag = Object.prototype.toString.call(a);
  if (tag === '[object Set]') return __iterSetEq(a, b, inner);
  if (tag === '[object Map]') return __iterMapEq(a, b, inner);
  return __EQ_NEXT;
}
// The structural comparison inside __iterableEquality, once both values are on the stacks:
// tries the Set / Map sized path first, then the ordered iteration fallback, popping on success.
function __iterableEqualityCompare(a, b, testers, aStack, bStack) {
  const withStack = (x, y) => __iterableEquality(x, y, [...testers], [...aStack], [...bStack]);
  const inner = [...testers.filter((t) => t !== __iterableEquality), withStack];
  const sized = a.size !== undefined ? __iterSizedEq(a, b, inner) : __EQ_NEXT;
  if (sized !== __EQ_NEXT) { aStack.pop(); bStack.pop(); return sized; }
  if (!__iterOrderedEq(a, b, inner)) return false;
  aStack.pop();
  bStack.pop();
  return true;
}
// vitest iterableEquality: two non-array iterables of the same constructor — Sets by members and
// Maps by entries (in any order, deep-equal members match), others in iteration order plus their
// enumerable own entries.
function __iterStackHit(a, b, aStack, bStack) {
  for (let i = aStack.length; i--;) if (aStack[i] === a) return bStack[i] === b;
  return __EQ_NEXT;
}
function __iterableEquality(a, b, testers = [], aStack = [], bStack = []) {
  if (!__bothIterable(a, b)) return undefined;
  if (a.constructor !== b.constructor) return false;
  const seen = __iterStackHit(a, b, aStack, bStack);
  if (seen !== __EQ_NEXT) return seen;
  aStack.push(a);
  bStack.push(b);
  return __iterableEqualityCompare(a, b, testers, aStack, bStack);
}
// vitest typeEquality: toStrictEqual tells apart values whose `constructor` differs (a class
// instance never strictly equals a plain object; turbo-test#98).
function __typeEquality(a, b) {
  return a == null || b == null || a.constructor === b.constructor ? undefined : false;
}
// vitest sparseArrayEquality: a hole is not an `undefined` element under toStrictEqual.
function __sparseArrayEquality(a, b, testers = []) {
  if (!Array.isArray(a) || !Array.isArray(b)) return undefined;
  return __equals(a, b, testers.filter((t) => t !== __sparseArrayEquality), true) && __equals(Object.keys(a), Object.keys(b));
}
function __arrayBufferViews(a, b) {
  if (a instanceof DataView && b instanceof DataView) return [a, b];
  if (!(a instanceof ArrayBuffer) || !(b instanceof ArrayBuffer)) return null;
  try { return [new DataView(a), new DataView(b)]; } catch { return null; }
}
// vitest arrayBufferEquality: ArrayBuffers / DataViews by their bytes.
function __arrayBufferEquality(a, b) {
  const views = __arrayBufferViews(a, b);
  if (views === null) return undefined;
  const [x, y] = views;
  if (x.byteLength !== y.byteLength) return false;
  for (let i = 0; i < x.byteLength; i++) if (x.getUint8(i) !== y.getUint8(i)) return false;
  return true;
}
// vitest subsetEquality (toMatchObject, snapshot property matchers): every key of an object
// subset is a property of the object (own or inherited, short of Object.prototype) whose value
// matches, recursively.
function __subsetEquality(object, subset, testers = []) {
  const inner = testers.filter((t) => t !== __subsetEquality);
  const inObj = (o, k) => !!o && typeof o === 'object' && o !== Object.prototype && (__hasKey(o, k) || inObj(Object.getPrototypeOf(o), k));
  const isPlainSubsetTarget = (sub) => sub !== null && typeof sub === 'object' && !__isError(sub) && !Array.isArray(sub) && !(sub instanceof Date) && !(sub instanceof Set) && !(sub instanceof Map);
  const withSeen = (seen = new WeakMap()) => (obj, sub) => {
    if (!isPlainSubsetTarget(sub)) return undefined;
    return Object.keys(sub).every((k) => {
      if (sub[k] != null && typeof sub[k] === 'object') {
        if (seen.has(sub[k])) return __equals(obj[k], sub[k], inner);
        seen.set(sub[k], true);
      }
      const r = obj != null && inObj(obj, k) && __equals(obj[k], sub[k], [...inner, withSeen(seen)]);
      seen.delete(sub[k]);
      return r;
    });
  };
  return withSeen()(object, subset);
}
// toEqual (strict=false) / toStrictEqual (strict=true) with vitest's testers for each.
// toEqual / toStrictEqual's testers: expect.addEqualityTesters' first (vitest's customTesters)
function deepEqual(a, b, strict = false) {
  return strict
    ? __equals(a, b, [...__customTesters, __iterableEquality, __typeEquality, __sparseArrayEquality, __arrayBufferEquality], true)
    : __equals(a, b, [...__customTesters, __iterableEquality]);
}
// expect.addEqualityTesters (turbo-test#155): every equality matcher and asymmetric matcher tries
// them first, as vitest's getCustomEqualityTesters()
const __customTesters = [];


// ---- snapshots ----
// Per-test state set by runSuite before each test: the full `describe > it` name and a
// per-(test-name) counter so multiple toMatchSnapshot() calls in one test get distinct keys
// (`<full name> 1`, `<full name> 2`, …), matching vitest's keying.
const __snap = {
  testName: '',
  counters: Object.create(null), // testName -> next index
  // assertion enforcement (expect.assertions / hasAssertions); reset per test.
  assertCount: 0,
  expectedAssertions: null, // number | null
  hasAssertions: false,
  // the test running now (its hooks included), null between tests: expect.poll's
  currentTest: null,
};
function __snapNextKey(name) {
  const n = (__snap.counters[name] || 0) + 1;
  __snap.counters[name] = n;
  return `${name} ${n}`;
}
function __snapFile() {
  const f = globalThis.__ttFile;
  if (!f) return null;
  const path = globalThis.__ttSnapshotPath;
  return { testDir: globalThis.__dirnameOf(f), dir: globalThis.__dirnameOf(path), path };
}
// vitest's snapshot serializer (turbo-test#73): pretty-format with vitest's snapshotFormat
// (printBasicPrototype false, escapeString false), printFunctionName false, escapeRegex true and
// the mock-function serializer; CRLF normalized.
// expect.addSnapshotSerializer's serializers come first, the newest first (turbo-test#162).
function __serialize(v) {
  return __pf(v, { indent: 2, basic: false, escape: false, fnName: false, escapeRegex: true, mocks: true, plugins: __snapSerializers }).replace(/\r\n|\r/g, '\n');
}
const __snapSerializers = [];
/* __TT_PLUGIN_SNAPSHOT_SERIALIZERS__ */
// the config's snapshotSerializers (turbo-test#167), as vitest's loadSnapshotSerializers: each
// file's default export, checked, then added in order (a file once per worker)
const __snapSerializerFiles = new Set();
globalThis.__ttLoadSnapshotSerializers = (files) => {
  const wanted = files.filter((file) => !__snapSerializerFiles.has(file));
  globalThis.__ttAddSnapshotSerializers(wanted.map((file) => [file, globalThis.__ttToESM(globalThis.__ttImportActual('/', file))]));
};
globalThis.__ttAddSnapshotSerializers = (modules) => {
  const loaded = modules.map(([file, mo]) => {
    if (!mo || typeof mo.default !== 'object' || mo.default === null) throw new Error(`invalid snapshot serializer file ${file}. Must export a default object`);
    const config = mo.default;
    if (typeof config.test !== 'function' || (typeof config.serialize !== 'function' && typeof config.print !== 'function')) throw new TypeError(`invalid snapshot serializer in ${file}. Must have a 'test' method along with either a 'serialize' or 'print' method.`);
    return [file, config];
  });
  for (const [file, config] of loaded) { __snapSerializerFiles.add(file); __snapSerializers.unshift(config); }
};
// Read a .snap file (vitest's or turbo-test's older one: both are `exports[...] = ...;` JS).
function __parseSnapFile(text) {
  const out = Object.create(null);
  try { new Function('exports', text)(out); } catch (e) {}
  return out;
}
// natural-compare-lite's char-code mapping: lifts digits/letters into one monotonic range so
// mixed alphanumeric strings compare in natural order (kept exactly as the upstream expression).
// Each entry: [upper bound, delta]. c < hi → c + delta. The final branch handles c ≥ 123 as c - 63.
const __NAT_RANGES = [[46, 20], [48, -1], [58, 18], [65, -11], [91, 11], [97, -37], [123, 5]];
function __natCharCode(c) {
  if (c < 45 || c > 127) return c;
  for (const [hi, delta] of __NAT_RANGES) if (c < hi) return c + delta;
  return c - 63;
}
const __isDigitCode = (c) => c < 76 && c > 65;
// natural-compare-lite, the order vitest writes snapshot keys in.
function __naturalCompare(a, b) {
  let i, codeA, codeB = 1, posA = 0, posB = 0;
  const code = (str, pos, num) => {
    if (num) {
      for (i = pos; (num = code(str, i)), __isDigitCode(num);) ++i;
      return +str.slice(pos - 1, i);
    }
    return __natCharCode(str.charCodeAt(pos) || 0);
  };
  const promoteDigits = () => {
    codeA = code(a, posA, posA);
    codeB = code(b, posB, (posA = i));
    posB = i;
  };
  if ((a += '') !== (b += '')) {
    for (; codeB;) {
      codeA = code(a, posA++);
      codeB = code(b, posB++);
      if (__isDigitCode(codeA) && __isDigitCode(codeB)) promoteDigits();
      if (codeA !== codeB) return codeA < codeB ? -1 : 1;
    }
  }
  return 0;
}
function __serializeSnapFile(map) {
  const bt = (str) => `\`${str.replace(/`|\\|\$\{/g, '\\$&')}\``;
  const entries = Object.keys(map).sort(__naturalCompare).map((k) => `exports[${bt(k)}] = ${bt(map[k].replace(/\r\n|\r/g, '\n'))};`);
  return `// Vitest Snapshot v1, https://vitest.dev/guide/snapshot.html\n\n${entries.join('\n\n')}\n`;
}
// a multi-line snapshot is stored with a line break at either end (vitest addExtraLineBreaks)
function __snapBody(serialized) { return serialized.includes('\n') ? `\n${serialized}\n` : serialized; }
// toMatchSnapshot's first-arg overload: a string is a hint, an object is the property matcher.
function __snapPropArgs(propertiesOrHint, hint) {
  if (typeof propertiesOrHint === 'string') return [undefined, propertiesOrHint];
  if (propertiesOrHint !== null && typeof propertiesOrHint === 'object') return [propertiesOrHint, hint];
  return [undefined, hint];
}
// toMatchInlineSnapshot's arg shuffle: (inline?) or (props, inline?, hint?)
function __inlineSnapArgs(a, b, c) {
  if (typeof a === 'string') return { props: undefined, inline: __stripSnapIndent(a), hint: b };
  return { props: a, inline: b ? __stripSnapIndent(b) : undefined, hint: c };
}
// Validate + merge the property matcher object over `received`; identity-pass when there is none.
function __snapApplyProps(received, props) {
  if (!props) return received;
  if (typeof received !== 'object' || !received) throw new Error('Received value must be an object when the matcher has properties');
  if (!__subsetMatches(received, props)) throw new Error('Snapshot properties mismatched');
  return __snapMerge(received, props);
}
const __snapIsObj = (x) => x != null && typeof x === 'object' && !Array.isArray(x) && !__isAsym(x);
function __snapMergeEntry(target, source) {
  if (__snapIsObj(source) && __snapIsObj(target)) return __snapMerge(target, source);
  if (Array.isArray(source)) return __snapMerge(target, source);
  return source;
}
function __snapMergeArrays(target, source) {
  const out = Array.from(target);
  source.forEach((s, i) => { out[i] = __snapMergeEntry(out[i], s); });
  return out;
}
// vitest deepMergeSnapshot: the property matchers replace the received values they name
function __snapMerge(target, source) {
  if (Array.isArray(target) && Array.isArray(source)) return __snapMergeArrays(target, source);
  if (!__snapIsObj(target) || !__snapIsObj(source)) return source === undefined ? target : source;
  const out = { ...target };
  for (const k of Object.keys(source)) out[k] = __snapMergeEntry(target[k], source[k]);
  return out;
}

// The file's snapshot state, as @vitest/snapshot's SnapshotState (turbo-test#73): the update mode
// (`all` under -u, `none` on CI — a missing snapshot fails —, else `new`), the snapshot data read
// once, the keys not yet checked (obsolete at the end of the file), and the counts the JSON
// report's `snapshot` summary adds up. The file is written once, when the file's tests are done.
const __snapState = { loaded: false };
function __snapMode() {
  return globalThis.__TT_UPDATE_SNAPSHOTS ? 'all' : globalThis.__TT_CI ? 'none' : 'new';
}
function __snapLoad() {
  const st = __snapState;
  if (st.loaded) return st;
  const sf = __snapFile();
  st.loaded = true;
  st.sf = sf;
  st.exists = !!sf && globalThis.__fs_existsSync(sf.path);
  st.data = st.exists ? __parseSnapFile(globalThis.__fs_readFile(sf.path, true)) : Object.create(null);
  st.unchecked = new Set(Object.keys(st.data));
  st.dirty = false;
  st.inline = false;
  st.inlineWrites = [];
  st.raw = false;
  st.added = 0; st.matched = 0; st.unmatched = 0; st.updated = 0;
  return st;
}
// @vitest/snapshot `_reconcile`: whether the snapshot passes, counting it and adding / updating
// it (`add`) when the mode allows.
function __snapReconcileWrite(st, pass, hasSnapshot, add, mode) {
  if (mode !== 'all') { add(); st.added++; return; }
  if (pass) { st.matched++; return; }
  if (hasSnapshot) st.updated++; else st.added++;
  add();
}
function __snapReconcile(st, pass, hasSnapshot, add) {
  const mode = __snapMode();
  if ((hasSnapshot && mode === 'all') || (!hasSnapshot && mode !== 'none')) {
    __snapReconcileWrite(st, pass, hasSnapshot, add, mode);
    return true;
  }
  if (!pass) { st.unmatched++; return false; }
  st.matched++;
  return true;
}
// @vitest/snapshot stripSnapshotIndentation — returns the stripped lines or null when the
// snapshot shouldn't be stripped (keeps its original indent instead).
function __stripSnapLines(lines, indent) {
  for (let i = 1; i < lines.length - 1; i++) {
    if (lines[i] === '') continue;
    if (lines[i].indexOf(indent) !== 0) return null;
    lines[i] = lines[i].substring(indent.length);
  }
  return lines;
}
function __stripSnapIndent(snap) {
  const m = snap.match(/^([^\S\n]*)\S/m);
  if (!m || !m[1]) return snap;
  const lines = snap.split(/\n/g);
  if (lines.length <= 2 || lines[0].trim() !== '' || lines[lines.length - 1].trim() !== '') return snap;
  const stripped = __stripSnapLines(lines, m[1]);
  if (stripped === null) return snap;
  stripped[stripped.length - 1] = '';
  return stripped.join('\n');
}
// @vitest/snapshot prepareSnapString: the snapshot as a template literal indented like its line
function __snapLiteral(snap, code, index) {
  const lineStart = code.lastIndexOf('\n', index - 1) + 1;
  const indent = code.slice(lineStart).match(/^\s*/)[0].split('\n')[0];
  const next = indent.includes('\t') ? `${indent}\t` : `${indent}  `;
  const lines = snap.trim().replace(/\\/g, '\\\\').split(/\n/g);
  const esc = (x) => x.replace(/`/g, '\\`').replace(/\$\{/g, '\\${');
  if (lines.length <= 1) return `\`${esc(lines.join('\n'))}\``;
  return `\`\n${esc(lines.map((l) => (l ? next + l : '')).join('\n'))}\n${indent}\``;
}
// End of a `{..}` or `(..)` span, counting nested pairs: returns the index just past the
// matching close, or -1 if it is not in `at`.
function __matchingClose(at, from, openCh, closeCh) {
  let depth = 0;
  for (let j = from; j < at.length; j++) {
    if (at[j] === openCh) depth++;
    else if (at[j] === closeCh && --depth === 0) return closeCh === '}' ? j + 1 : j;
  }
  return -1;
}
// __inlineSplice of a call whose first argument is a property matcher object: the snapshot
// goes after it
function __inlineSpliceProps(code, index, snap, name, at, ws) {
  // toMatchInlineSnapshot({ …properties }) [, `…`]
  const obj = new RegExp(`${name}${ws}\\{`).exec(at);
  if (!obj) return null;
  const end = __matchingClose(at, obj.index + obj[0].length - 1, '{', '}');
  const callEnd = __matchingClose(at, obj.index + name.length, '(', ')');
  if (end < 0 || callEnd < 0) return null;
  const lit = `, ${__snapLiteral(snap, code, index)}`;
  return end === callEnd ? [index + callEnd, index + callEnd, lit] : [index + end, index + callEnd, lit];
}
// @vitest/snapshot replaceInlineSnap / replaceObjectSnap on `code` at `index` (the method name):
// the splice [start, end, text] that writes `snap` as the call's snapshot argument.
function __inlineSplice(code, index, snap, name) {
  const at = code.slice(index);
  const ws = String.raw`\s*\(\s*(?:\/\*[\s\S]*\*\/\s*|\/\/.*(?:[\n\r  ]\s*|[\t\v\f \xA0  -   　﻿]))*`;
  const start = new RegExp(`${name}${ws}[\\w$]*(['"\`)])`).exec(at);
  const first = at.indexOf(name);
  if (!start || start.index !== first) {
    return __inlineSpliceProps(code, index, snap, name, at, ws);
  }
  const quote = start[1];
  const startIndex = index + start.index + start[0].length;
  const lit = __snapLiteral(snap, code, index);
  if (quote === ')') return [startIndex - 1, startIndex - 1, lit];
  const endMatch = new RegExp(`(?:^|[^\\\\])${quote}`).exec(code.slice(startIndex));
  if (!endMatch) return null;
  return [startIndex - 1, startIndex + endMatch.index + endMatch[0].length, lit];
}
// Write the file's new / updated inline snapshots back into its source (vitest saveInlineSnapshots).
function __writeInlineSnapshots(writes) {
  const file = globalThis.__ttFile;
  if (!writes.length || !file) return;
  const code = globalThis.__fs_readFile(file, true);
  const starts = [0];
  for (let i = 0; i < code.length; i++) if (code[i] === '\n') starts.push(i + 1);
  // UTF-16 columns are string indices in JS
  const splices = writes
    .map((w) => __inlineSplice(code, starts[w.line - 1] + w.column - 1, w.snapshot, w.name))
    .filter(Boolean)
    .sort((x, y) => y[0] - x[0]);
  let out = code;
  for (const [a, b, text] of splices) out = out.slice(0, a) + text + out.slice(b);
  if (out !== code) globalThis.__fs_writeFile(file, out, false);
}
function __snapMismatch(key, expected, actual) {
  const err = new Error(`Snapshot \`${key}\` mismatched`);
  err.expected = expected;
  err.actual = actual;
  return err;
}
// the snapshots of skipped tests count as checked
function __snapCheckSkipped(st, skipped) {
  for (const name of skipped) {
    for (const k of st.unchecked) if (k.startsWith(name) && / \d+$| > /.test(k.slice(name.length))) st.unchecked.delete(k);
  }
}
// __snapFinish's save of the snapshot file (or, under -u, delete of an emptied one); returns
// whether the file counts as deleted
function __snapWriteExternal(st) {
  globalThis.__fs_mkdir(st.sf.dir, true);
  globalThis.__fs_writeFile(st.sf.path, __serializeSnapFile(st.data), false);
}
function __snapHasPendingWrite(st, external) {
  return (st.dirty || st.unchecked.size) && (external || st.inline || st.raw);
}
function __snapSave(st, external, mode) {
  if (__snapHasPendingWrite(st, external)) {
    if (external) __snapWriteExternal(st);
    return false;
  }
  if (!external && st.exists) {
    if (mode === 'all') globalThis.__fs_remove(st.sf.path, 'unlink');
    return true;
  }
  return false;
}
// End of the file: mark the snapshots of skipped tests checked, drop the obsolete ones under -u,
// save (or, under -u, delete an emptied file) and report the counts.
function __snapDropObsolete(st, uncheckedKeys) {
  for (const k of uncheckedKeys) delete st.data[k];
  st.dirty = true;
  st.unchecked.clear();
}
function __snapFinish(skipped) {
  const st = __snapState;
  if (!st.loaded) {
    const sf = __snapFile();
    if (!sf || !globalThis.__fs_existsSync(sf.path)) return undefined;
    __snapLoad();
  }
  __snapCheckSkipped(st, skipped);
  const mode = __snapMode();
  const uncheckedKeys = [...st.unchecked];
  if (uncheckedKeys.length && mode === 'all') __snapDropObsolete(st, uncheckedKeys);
  __writeInlineSnapshots(st.inlineWrites);
  const external = Object.keys(st.data).length;
  const deleted = __snapSave(st, external, mode);
  return {
    added: st.added, matched: st.matched, unmatched: st.unmatched, updated: st.updated,
    unchecked: deleted ? 0 : uncheckedKeys.length, unchecked_keys: uncheckedKeys, file_deleted: deleted,
  };
}

// ---- expect ----
// toThrow's call of `actual`: [whether it threw (or is an Error), what]
function __thrownBy(actual) {
  if (typeof actual === 'function') { try { actual(); } catch (e) { return [true, e]; } return [false, undefined]; }
  if (actual instanceof Error) return [true, actual];
  return [false, undefined];
}
function __isDomContain(actual) { return typeof Node !== 'undefined' && actual instanceof Node; }
function __toContainDom(c, actual, x) {
  if (!(x instanceof Node)) throw new TypeError(`toContain() expected a DOM node as the argument, but got ${typeof x}`);
  return c(actual.contains(x), 'expected #{this} to contain element #{exp}', 'expected #{this} not to contain element #{exp}', x);
}
// toThrow() / toThrow(string) / toThrow(RegExp), as chai's `throws` with vitest's messages
function __throwShown(x) {
  if (x instanceof Error) return x.toString();
  if (typeof x === 'string') return x;
  return x && x.constructor && x.constructor.name;
}
function __throwMessage(err) {
  if (err instanceof Error) return err.message;
  if (typeof err === 'string') return err;
  return String(err);
}
function __toThrowChai(negated, expected, threw, err, fnShown) {
  if (expected === undefined) {
    return __chaiAssert(negated, threw, 'expected #{this} to throw an error', 'expected #{this} to not throw an error but #{act} was thrown', fnShown, undefined, __throwShown(err));
  }
  if (!threw) {
    if (negated) return;
    throw new __ChaiAssertionError(__chaiMsg('expected #{this} to throw an error', fnShown));
  }
  const message = __throwMessage(err);
  const re = expected;
  const matches = re instanceof RegExp ? re.test(message) : message.includes(re);
  const verb = re instanceof RegExp ? 'matching' : 'including';
  return __chaiAssert(negated, matches, `expected #{this} to throw error ${verb} #{exp} but got #{act}`, `expected #{this} to throw error not ${verb} #{exp}`, fnShown, re, message);
}
// toThrow(class / Error / asymmetric matcher / value); `c` is the matcher's chai assert
function __toThrowFn(c, expected, threw, err) {
  const name = expected.name || expected.prototype.constructor.name;
  return c(threw && err instanceof expected, `expected error to be instance of ${name}`, `expected error not to be instance of ${name}`, expected, err);
}
// Jest 30's createMessageAndCause: the message, or with a truthy cause the JSON of the error's
// own props but stack / fileName / lineNumber (sorted, causes nested, cycles cut, bigint and
// undefined as strings)
const __JEST_UNSERIALIZED = new Set(['stack', 'fileName', 'lineNumber']);
function __jestSerializeError(e) {
  if (e === null || typeof e !== 'object') return e;
  const out = {};
  for (const name of Object.getOwnPropertyNames(e).sort()) {
    if (!__JEST_UNSERIALIZED.has(name)) out[name] = name === 'cause' ? __jestSerializeError(e.cause) : e[name];
  }
  return out;
}
function __jestMessageAndCause(e) {
  if (!e.cause) return e.message;
  const seen = new WeakSet();
  return JSON.stringify(__jestSerializeError(e), (_, v) => {
    if (v !== null && typeof v === 'object') {
      if (seen.has(v)) return undefined;
      seen.add(v);
    }
    return typeof v === 'bigint' || v === undefined ? String(v) : v;
  });
}
// Jest's getThrown: the thrown value's message (a string `message`, else String(value)) and
// whether it is an Error by shape (string message, name and stack)
function __jestThrown(err) {
  const hasMessage = err !== null && err !== undefined && typeof err.message === 'string';
  const isError = hasMessage && typeof err.name === 'string' && typeof err.stack === 'string';
  return { isError, message: hasMessage ? err.message : String(err) };
}
// toThrow(object) in a jest project (turbo-test#403): Jest 30's toThrowExpectedObject — the same
// message, the same message-and-cause, and for an expected custom error class an instance of it.
// Own props beyond those (a Nest exception's response body) are not compared, unlike vitest.
// whether a thrown error must be an instance of the expected one's class: an Error compared with
// an expected Error of a custom class
function __jestClassMatters(thrown, expected) {
  return thrown.isError && expected instanceof Error && expected.constructor.name !== 'Error';
}
function __jestObjectPass(expected, err, want) {
  const thrown = __jestThrown(err);
  if (thrown.message !== expected.message || __jestMessageAndCause(err) !== want) return false;
  return !__jestClassMatters(thrown, expected) || err instanceof expected.constructor;
}
function __toThrowJestObject(c, expected, threw, err) {
  const want = __jestMessageAndCause(expected);
  const pass = threw && __jestObjectPass(expected, err, want);
  const got = threw ? __jestMessageAndCause(err) : undefined;
  return c(pass, 'expected a thrown error to have message #{exp}', 'expected a thrown error not to have message #{exp}', want, got);
}
// toThrow(value) compared the Jest way: any object but an asymmetric matcher, in a jest project
function __jestObjectExpected(expected) {
  return !!globalThis.__ttJestProject && expected !== null && typeof expected === 'object' && !__isAsym(expected);
}
function __toThrowValue(c, testers, expected, threw, err) {
  if (typeof expected === 'function') return __toThrowFn(c, expected, threw, err);
  if (__jestObjectExpected(expected)) return __toThrowJestObject(c, expected, threw, err);
  return __toThrowVitestValue(c, testers, expected, threw, err);
}
function __toThrowVitestValue(c, testers, expected, threw, err) {
  // an Error or any other value: vitest's `equals(thrown, expected, [iterableEquality])`
  // (Errors by name / message / cause / own props; a plain object never equals an Error)
  if (__isError(expected)) {
    return c(threw && __equals(err, expected, [...testers, __iterableEquality]), 'expected a thrown error to be #{exp}', 'expected a thrown error not to be #{exp}', expected, err);
  }
  if (__isAsym(expected)) {
    return c(threw && expected.asymmetricMatch(err), 'expected error to match asymmetric matcher', 'expected error not to match asymmetric matcher', expected, err);
  }
  c(threw && __equals(err, expected, [...testers, __iterableEquality]), 'expected a thrown value to equal #{exp}', 'expected a thrown value not to equal #{exp}', expected, err);
}
// Only a real throw may create a snapshot. Vitest also accepts a thrown undefined.
function __throwSnapshotValue(actual, promise) {
  if (typeof actual !== 'function') {
    if (promise) return actual;
    throw new Error(`expected must be a function, received ${typeof actual}`);
  }
  try {
    actual();
  } catch (error) {
    if (!globalThis.__ttJestProject || error !== undefined) return error;
  }
  throw new Error(globalThis.__ttJestProject ? 'Received function did not throw' : "snapshot function didn't throw");
}
// The jest-style matchers of one call on a chai Assertion (__attachMatcher): `actual`, `negated`,
// `message` and `promise` are the assertion's object / negate / message / promise flags.
function makeExpect(actual, negated, message, promise, localExpect, owner) {
  const snapshotName=__v5SnapshotName(owner);
  negated = negated === true;
  promise = promise || '';
  // `msg` is a thunk: the failure message (and the formatting of the operands in it) is built
  // only when the assertion fails, as vitest does — formatting can throw (a native class
  // prototype whose members check their receiver) and must not fail a passing assertion.
  const ok = (pass, msg) => {
    if (negated ? pass : !pass) throw new __ChaiAssertionError(msg());
  };
  // chai's assert with vitest's templates (turbo-test#71)
  const c = (pass, msg, notMsg, exp, act = actual) => __chaiAssert(negated, pass, msg, notMsg, actual, exp, act);
  const cn = (pass, msg, notMsg, exp, act = actual) => __chaiAssert(negated, pass, msg, notMsg, actual, exp, act, false);
  const spyOf = () => {
    if (!(typeof actual === 'function' && actual._isMockFunction === true)) throw new TypeError(`${__inspect(actual)} is not a spy or a call to a spy!`);
    return actual;
  };
  const numbers = (x, label) => {
    if (typeof x !== 'number' && typeof x !== 'bigint') throw new TypeError(`${label} value must be number or bigint, received "${typeof x}"`);
  };
  const argsEqual = (a, b) => a.length === b.length && a.every((x, i) => deepEqual(x, b[i]));
  const testers = __customTesters;
  const api = {
    toHaveBeenExhausted() {__v5WhenAssert(actual,c);},
    toBeTypeOf(t) { c(typeof actual === t, 'expected #{this} to be type of #{exp}', 'expected #{this} not to be type of #{exp}', t, typeof actual); },
    toHaveBeenCalledExactlyOnceWith(...a) {
      const spy = spyOf();
      const name = spy.getMockName();
      const pass = spy.mock.calls.length === 1 && spy.mock.calls.some((x) => argsEqual(x, a));
      if (negated ? !pass : pass) return;
      const msg = __chaiMsg(negated ? `expected "${name}" to not be called once with arguments: #{exp}` : `expected "${name}" to be called once with arguments: #{exp}`, actual, a, actual);
      throw new __ChaiAssertionError(__formatCalls(spy, msg, a));
    },
    toBe(e) {
      const pass = Object.is(actual, e);
      let msg = 'expected #{this} to be #{exp} // Object.is equality';
      if (!pass && !negated) {
        const deep = deepEqual(actual, e, true) ? 'toStrictEqual' : deepEqual(actual, e) ? 'toEqual' : '';
        if (deep) msg += `\n\nIf it should pass with deep equality, replace "toBe" with "${deep}"\n\nExpected: #{this}\nReceived: serializes to the same string\n`;
      }
      c(pass, msg, 'expected #{this} not to be #{exp} // Object.is equality', e);
    },
    toEqual(e) { c(deepEqual(actual, e), 'expected #{this} to deeply equal #{exp}', 'expected #{this} to not deeply equal #{exp}', e); },
    toStrictEqual(e) { c(deepEqual(actual, e, true), 'expected #{this} to strictly equal #{exp}', 'expected #{this} to not strictly equal #{exp}', e); },
    toBeTruthy() { c(!!actual, 'expected #{this} to be truthy', 'expected #{this} to not be truthy', true); },
    toBeFalsy() { c(!actual, 'expected #{this} to be falsy', 'expected #{this} to not be falsy', false); },
    toBeNull() { c(actual === null, 'expected #{this} to be null', 'expected #{this} not to be null', null); },
    toBeUndefined() { c(actual === undefined, 'expected #{this} to be undefined', 'expected #{this} not to be undefined', undefined); },
    toBeDefined() { c(actual !== undefined, 'expected #{this} to be defined', 'expected #{this} to be undefined', actual); },
    toBeNaN() { c(Number.isNaN(actual), 'expected #{this} to be NaN', 'expected #{this} not to be NaN', NaN); },
    toBeGreaterThan(n) { numbers(actual, 'actual'); numbers(n, 'expected'); cn(actual > n, `expected ${actual} to be greater than ${n}`, `expected ${actual} to be not greater than ${n}`, n); },
    toBeGreaterThanOrEqual(n) { numbers(actual, 'actual'); numbers(n, 'expected'); cn(actual >= n, `expected ${actual} to be greater than or equal to ${n}`, `expected ${actual} to be not greater than or equal to ${n}`, n); },
    toBeLessThan(n) { numbers(actual, 'actual'); numbers(n, 'expected'); cn(actual < n, `expected ${actual} to be less than ${n}`, `expected ${actual} to be not less than ${n}`, n); },
    toBeLessThanOrEqual(n) { numbers(actual, 'actual'); numbers(n, 'expected'); cn(actual <= n, `expected ${actual} to be less than or equal to ${n}`, `expected ${actual} to be not less than or equal to ${n}`, n); },
    toBeCloseTo(n, d = 2) {
      let pass = false, expectedDiff = 0, receivedDiff = 0;
      if ((n === Infinity && actual === Infinity) || (n === -Infinity && actual === -Infinity)) pass = true;
      else { expectedDiff = 10 ** -d / 2; receivedDiff = Math.abs(actual - n); pass = receivedDiff < expectedDiff; }
      cn(pass, `expected #{this} to be close to #{exp}, received difference is ${receivedDiff}, but expected ${expectedDiff}`, `expected #{this} to not be close to #{exp}, received difference is ${receivedDiff}, but expected ${expectedDiff}`, n);
    },
    toContain(x) {
      if (__isDomContain(actual)) return __toContainDom(c, actual, x);
      if (typeof actual === 'string' && typeof x === 'string') return c(actual.includes(x), 'expected #{this} to contain #{exp}', 'expected #{this} not to contain #{exp}', x);
      // chai's include on the value made indexable (vitest: Array.from)
      const list = actual != null && typeof actual !== 'string' ? Array.from(actual) : actual;
      __chaiAssert(negated, list != null && list.includes(x), 'expected #{this} to include #{exp}', 'expected #{this} to not include #{exp}', list, x, list);
    },
    toContainEqual(x) { c(actual != null && Array.from(actual).some((a) => __equals(a, x, testers)), 'expected #{this} to deep equally contain #{exp}', 'expected #{this} to not deep equally contain #{exp}', x); },
    toBeInstanceOf(ctor) {
      if (typeof ctor !== 'function') {
        const t = ctor === null ? 'null' : Object.prototype.toString.call(ctor).slice(8, -1);
        throw new __ChaiAssertionError(`The instanceof assertion needs a constructor but ${t} was given.`);
      }
      c(actual instanceof ctor, `expected #{this} to be an instance of ${ctor.name}`, `expected #{this} to not be an instance of ${ctor.name}`, ctor);
    },
    toMatchObject(obj) {
      const pass = __subsetMatches(actual, obj);
      if (negated ? !pass : pass) return;
      // the diff's actual is vitest's getObjectSubset: the received value cut down to what the
      // expected object names (turbo-test#152)
      const { subset, stripped: n } = __objectSubset(actual, obj);
      const msg = __chaiMsg(negated ? 'expected #{this} to not match object #{exp}' : 'expected #{this} to match object #{exp}', actual, obj, subset);
      throw new __ChaiAssertionError(n === 0 ? msg : `${msg}\n(${n} matching ${n === 1 ? 'property' : 'properties'} omitted from actual)`, { showDiff: true, expected: obj, actual: subset });
    },
    toThrowError(e) { return api.toThrow(e); },
    // File snapshot: serialize `actual`, key by `<full test name> <counter>` under
    // `__snapshots__/<testfile>.snap`. Missing key or update-mode (-u) → write + pass; else compare.
    // vitest: toMatchSnapshot(propertiesOrHint?, hint?) — key `<test> [> <hint>] <n>`
    toMatchSnapshot(propertiesOrHint, hint) {
      const sf = __snapFile();
      if (!sf) throw new Error('toMatchSnapshot: no test file path available');
      const [props, h] = __snapPropArgs(propertiesOrHint, hint);
      const key = __snapNextKey(h ? `${snapshotName} > ${h}` : snapshotName);
      const received = __snapApplyProps(actual, props);
      const body = __snapBody(__serialize(received));
      const st = __snapLoad();
      st.unchecked.delete(key);
      const expected = st.data[key];
      const pass = expected !== undefined && String(expected).trim() === body.trim();
      // a passing snapshot is re-stored as freshly serialized (vitest: the file round-trip)
      if (pass) st.data[key] = body;
      const ok = __snapReconcile(st, pass, expected !== undefined, () => { st.data[key] = body; st.dirty = true; });
      // vitest: a plain Error naming the snapshot (the diff is its expected / actual)
      if (!ok) throw __snapMismatch(key, expected, body);
    },
    // vitest's toMatchFileSnapshot(path, hint?): the value (a string as is, else serialized)
    // against the whole file at `path` (relative to the test file); async, like vitest's.
    toMatchFileSnapshot(file, hint) {
      return Promise.resolve().then(() => {
        const sf = __snapFile();
        if (!sf) throw new Error('toMatchFileSnapshot: no test file path available');
        const parts = __ttNormSegs(String(file).startsWith('/') ? String(file) : `${sf.testDir}/${file}`);
        const path = `/${parts.join('/')}`;
        const key = __snapNextKey(hint ? `${snapshotName} > ${hint}` : snapshotName);
        const body = typeof actual === 'string' ? actual : __serialize(actual);
        const st = __snapLoad();
        st.raw = true;
        const exists = globalThis.__fs_existsSync(path);
        const expected = exists ? globalThis.__fs_readFile(path, true).replace(/\r\n/g, '\n') : undefined;
        const pass = expected === body;
        const write = () => {
          const slash = path.lastIndexOf('/');
          if (slash > 0) globalThis.__fs_mkdir(path.slice(0, slash), true);
          globalThis.__fs_writeFile(path, body, false);
        };
        if (!__snapReconcile(st, pass, expected !== undefined, write)) throw __snapMismatch(key, expected, body);
      });
    },
    // vitest: toMatchInlineSnapshot(propertiesOrInlineSnapshot?, inlineSnapshotOrHint?, hint?);
    // a new or (-u) changed one is written back into the test file when its tests are done.
    toMatchInlineSnapshot(a, b, c, assertionName = 'toMatchInlineSnapshot') {
      const { props, inline, hint } = __inlineSnapArgs(a, b, c);
      const key = __snapNextKey(hint ? `${snapshotName} > ${hint}` : snapshotName);
      const received = __snapApplyProps(actual, typeof props === 'object' ? props : undefined);
      const body = __snapBody(__serialize(received));
      const st = __snapLoad();
      st.inline = true;
      const pass = inline !== undefined && inline.trim() === body.trim();
      const site = globalThis.__ttCallSite && globalThis.__ttCallSite();
      const write = () => { if (site) st.inlineWrites.push({ line: site[0], column: site[1], snapshot: body, name: assertionName }); st.dirty = true; };
      if (!__snapReconcile(st, pass, inline !== undefined, write)) throw __snapMismatch(key, inline, body);
    },
    // vitest snapshots the thrown value itself (`[TypeError: boom]`)
    toThrowErrorMatchingSnapshot(hint) {
      const thrown = __throwSnapshotValue(actual, promise);
      makeExpect(thrown,undefined,undefined,undefined,localExpect,owner).toMatchSnapshot(hint);
    },
    toThrowErrorMatchingInlineSnapshot(expected) {
      const thrown = __throwSnapshotValue(actual, promise);
      makeExpect(thrown,undefined,undefined,undefined,localExpect,owner).toMatchInlineSnapshot(expected, undefined, undefined, 'toThrowErrorMatchingInlineSnapshot');
    },
    toHaveLength(n) {
      if (actual == null || actual.length === undefined) throw new __ChaiAssertionError(__chaiMsg("expected #{this} to have property 'length'", actual));
      c(actual.length === n, 'expected #{this} to have a length of #{exp} but got #{act}', 'expected #{this} to not have a length of #{exp}', n, actual.length);
    },
    toHaveProperty(path, value) {
      // A literal key (incl. one containing dots, e.g. a CSS selector) takes precedence over
      // dot-path traversal — matches jest/vitest behavior.
      const { cur, present } = __lookupProperty(actual, path);
      const pass = arguments.length < 2 ? present : (present && __equals(value, cur, testers));
      const name = Array.isArray(path) ? path.map((k) => String(k).replace(/([.[\]])/g, '\\$1')).join('.') : path;
      const withValue = arguments.length < 2 ? '' : ` with value ${__objDisplay(value)}`;
      c(pass, `expected #{this} to have property "${name}"${withValue}`, `expected #{this} to not have property "${name}"${withValue}`, value, present ? cur : undefined);
    },
    toMatch(re) {
      if (typeof actual !== 'string') throw new TypeError(`.toMatch() expects to receive a string, but got ${typeof actual}`);
      c(typeof re === 'string' ? actual.includes(re) : re.test(actual), 'expected #{this} to match #{exp}', 'expected #{this} not to match #{exp}', re);
    },
    toThrow(expected) {
      const [threw, err] = __thrownBy(actual);
      const fnShown = typeof actual === 'function' ? actual : () => {};
      // chai's `throws` (no argument, a string, a RegExp): vitest's messages
      if (expected === undefined || typeof expected === 'string' || expected instanceof RegExp) return __toThrowChai(negated, expected, threw, err, fnShown);
      if (!threw && !negated) throw new __ChaiAssertionError("expected function to throw an error, but it didn't", { showDiff: false });
      return __toThrowValue(c, testers, expected, threw, err);
    },
    toHaveBeenCalled() {
      const spy = spyOf();
      const name = spy.getMockName();
      const n = spy.mock.calls.length;
      if (negated ? n === 0 : n > 0) return;
      if (!negated) throw new __ChaiAssertionError(`expected "${name}" to be called at least once`);
      throw new __ChaiAssertionError(__formatCalls(spy, `expected "${name}" to not be called at all, but actually been called ${n} times`));
    },
    toHaveBeenCalledTimes(times) {
      const spy = spyOf();
      const n = spy.mock.calls.length;
      cn(n === times, `expected "${spy.getMockName()}" to be called #{exp} times, but got ${n} times`, `expected "${spy.getMockName()}" to not be called #{exp} times`, times, n);
    },
    toHaveBeenCalledWith(...a) {
      const spy = spyOf();
      const name = spy.getMockName();
      const pass = spy.mock.calls.some((x) => argsEqual(x, a));
      if (negated ? !pass : pass) return;
      const msg = __chaiMsg(negated ? `expected "${name}" to not be called with arguments: #{exp}` : `expected "${name}" to be called with arguments: #{exp}`, actual, a, actual);
      throw new __ChaiAssertionError(__formatCalls(spy, msg, a));
    },
    toHaveBeenCalledOnce() {
      const spy = spyOf();
      const n = spy.mock.calls.length;
      cn(n === 1, `expected "${spy.getMockName()}" to be called once, but got ${n} times`, `expected "${spy.getMockName()}" to not be called once`, 1, n);
    },
    toHaveBeenLastCalledWith(...a) {
      const spy = spyOf();
      const last = spy.mock.calls[spy.mock.calls.length - 1];
      c(!!last && argsEqual(last, a), `expected last "${spy.getMockName()}" call to have been called with #{exp}`, `expected last "${spy.getMockName()}" call to not have been called with #{exp}`, a, last);
    },
    toHaveBeenNthCalledWith(times, ...a) {
      const spy = spyOf();
      const nth = spy.mock.calls[times - 1];
      const n = spy.mock.calls.length;
      c(!!nth && argsEqual(nth, a), `expected ${__ordinal(times)} "${spy.getMockName()}" call to have been called with #{exp}${times <= n ? '' : `, but called only ${n} times`}`, `expected ${__ordinal(times)} "${spy.getMockName()}" call to not have been called with #{exp}`, a, nth);
    },
    // vitest's return / resolve families (turbo-test#155 surface): `results` for return,
    // `settledResults` for resolve
    toHaveReturned() { returnedOnce(spyOf().mock.results, __mockDidReturn, 'called'); },
    toHaveResolved() { returnedOnce(spyOf().mock.settledResults, (r) => r.type === 'fulfilled', 'resolved', true); },
    toHaveReturnedTimes(times) { returnedTimes(spyOf().mock.results.reduce((n, r) => (__mockDidReturn(r) ? n + 1 : n), 0), times, 'called'); },
    toHaveResolvedTimes(times) { returnedTimes(spyOf().mock.settledResults.reduce((n, r) => (r.type === 'fulfilled' ? n + 1 : n), 0), times, 'resolved'); },
    toHaveReturnedWith(v) { returnedWith(spyOf(), v, 'return', 'return'); },
    toHaveResolvedWith(v) { returnedWith(spyOf(), v, 'resolve', 'fulfilled'); },
    toHaveLastReturnedWith(v) { lastReturned(spyOf().mock.results, v, 'return', 'return'); },
    toHaveLastResolvedWith(v) { lastReturned(spyOf().mock.settledResults, v, 'resolve', 'fulfilled'); },
    toHaveNthReturnedWith(nth, v) { nthReturned(spyOf().mock.results, nth, v, 'return', 'return'); },
    toHaveNthResolvedWith(nth, v) { nthReturned(spyOf().mock.settledResults, nth, v, 'resolve', 'fulfilled'); },
    toHaveBeenCalledBefore(other, failIfNoFirstInvocation = true) { calledOrder(other, failIfNoFirstInvocation, 'before'); },
    toHaveBeenCalledAfter(other, failIfNoFirstInvocation = true) { calledOrder(other, failIfNoFirstInvocation, 'after'); },
    toBeNullable() { c(actual == null, 'expected #{this} to be nullish', 'expected #{this} not to be nullish', null); },
  };
  function returnedOnce(results, ok, action, settled) {
    const spy = actual;
    const pass = settled ? results.some(ok) : spy.mock.calls.length > 0 && results.some(ok);
    cn(pass, `expected "${spy.getMockName()}" to be successfully ${action} at least once`, `expected "${spy.getMockName()}" to not be successfully ${action}`, pass, !pass);
  }
  function returnedTimes(n, times, action) {
    const name = actual.getMockName();
    const pass = n === times;
    cn(pass, `expected "${name}" to be successfully ${action} ${times} times`, `expected "${name}" to not be successfully ${action} ${times} times`, `expected resolved times: ${times}`, `received resolved times: ${pass}`);
  }
  function returnedWith(spy, v, action, type) {
    const results = type === 'return' ? spy.mock.results : spy.mock.settledResults;
    const pass = results.some((r) => r.type === type && __equals(v, r.value));
    if (negated ? !pass : pass) return;
    const name = spy.getMockName();
    const msg = __chaiMsg(negated ? `expected "${name}" to not ${action} with: #{exp}` : `expected "${name}" to ${action} with: #{exp} at least once`, actual, v, actual);
    throw new __ChaiAssertionError(__formatReturns(spy, msg, v, results));
  }
  function lastReturned(results, v, action, type) {
    const r = results.at(-1);
    const name = actual.getMockName();
    c(Boolean(r && r.type === type && __equals(r.value, v)), `expected last "${name}" call to ${action} #{exp}`, `expected last "${name}" call to not ${action} #{exp}`, v, r?.value);
  }
  function nthReturned(results, nth, v, action, type) {
    const r = results[nth - 1];
    const name = actual.getMockName();
    const call = `${__ordinal(nth)} call`;
    c(!!(r && r.type === type && __equals(r.value, v)), `expected ${call} "${name}" call to ${action} #{exp}`, `expected ${call} "${name}" call to not ${action} #{exp}`, v, r?.value);
  }
  function calledOrder(other, failIfNoFirstInvocation, which) {
    const spy = spyOf();
    if (!(typeof other === 'function' && other._isMockFunction === true)) throw new TypeError(`${__inspect(other)} is not a spy or a call to a spy`);
    const [before, after] = which === 'before' ? [spy, other] : [other, spy];
    const b = before.mock.invocationCallOrder, a = after.mock.invocationCallOrder;
    const pass = b.length === 0 ? !failIfNoFirstInvocation : a.length === 0 ? false : b[0] < a[0];
    c(pass, `expected "${spy.getMockName()}" to have been called ${which} "${other.getMockName()}"`, `expected "${spy.getMockName()}" to not have been called ${which} "${other.getMockName()}"`, other, spy);
  }
  // vitest's aliases
  api.toBeCalled = api.toHaveBeenCalled;
  api.toBeCalledTimes = api.toHaveBeenCalledTimes;
  api.toBeCalledWith = api.toHaveBeenCalledWith;
  api.toReturn = api.toHaveReturned;
  api.toReturnTimes = api.toHaveReturnedTimes;
  api.toReturnWith = api.toHaveReturnedWith;
  // jest-style matchers — vitest's built-in toSatisfy / toBeOneOf and expect.extend's (e.g.
  // @testing-library/jest-dom) — run with vitest's matcher state as `this` and fail with its
  // JestExtendError (`message: ` already prefixed); an async result is awaited
  // (`message` is the result's own name, so a non-function throws vitest's `message is not a
  // function`)
  const customMessage = message;
  const jestMatcher = (matcher) => (...args) => {
    const result = matcher.call(__matcherState(negated || undefined, promise,localExpect), actual, ...args);
    const check = ({ pass, message, actual: a, expected: e }) => {
      if ((pass && negated) || (!pass && !negated)) throw new __JestExtendError((customMessage ? `${customMessage}: ` : '') + message(), a, e);
    };
    if (result && typeof result === 'object' && typeof result.then === 'function') return result.then(check);
    check(result);
  };
  for (const name of Object.keys(__jestMatchers)) api[name] = jestMatcher(__jestMatchers[name]);
  for (const name of Object.keys(__customMatchers)) api[name] = jestMatcher(__customMatchers[name]);
  // expect(value, message): vitest prefixes `message: ` to a matcher's failure (turbo-test#138)
  if (message) {
    for (const name of Object.keys(api)) {
      const d = Object.getOwnPropertyDescriptor(api, name);
      if (typeof d.value !== 'function') continue;
      const matcher = d.value;
      api[name] = (...args) => {
        let r;
        try { r = matcher(...args); } catch (e) { throw __withExpectMessage(e, message); }
        return r && typeof r.then === 'function' ? r.then(undefined, (e) => { throw __withExpectMessage(e, message); }) : r;
      };
    }
  }
  return api;
}
// vitest's JestExtendError: a jest-style matcher's failure (name 'Error')
class __JestExtendError extends Error {
  constructor(message, actual, expected) { super(message); this.actual = actual; this.expected = expected; }
}
// `message: ` before the message (and the stack's first line) of an assertion failure: chai's
// AssertionError or a jest-style matcher's plain Error, once; any other error (a TypeError from
// a non-spy, ...) passes through
const __prefixedErrors = new WeakSet();
function __withExpectMessage(e, message) {
  if (!(e instanceof __ChaiAssertionError || (e instanceof Error && e.constructor === Error)) || __prefixedErrors.has(e)) return e;
  __prefixedErrors.add(e);
  const before = `${e.name}: ${e.message}`;
  e.message = `${message}: ${e.message}`;
  if (typeof e.stack === 'string' && e.stack.startsWith(before)) e.stack = `${e.name}: ${e.message}` + e.stack.slice(before.length);
  return e;
}
// a custom matcher's `this.utils`: vitest's getMatcherUtils() with diff / stringify /
// iterableEquality / subsetEquality (turbo-test#163), coloured as tinyrainbow colours them
const __bold = __tr('\x1b[1m', '\x1b[22m', '\x1b[22m\x1b[1m');
// @vitest/expect matcherHint
// matcherHint's options, with their defaults
function __hintOptions(options) {
  const d = { comment: '', isDirectExpectCall: false, isNot: false, promise: '', secondArgument: '', expectedColor: __dcol.green, receivedColor: __dcol.red, secondArgumentColor: __dcol.green };
  const o = {};
  for (const k of Object.keys(d)) { const v = options[k]; o[k] = v === undefined ? d[k] : v; }
  return o;
}
// matcherHint up to the matcher name: [hint, the dim text still to come]
function __hintHead(matcherName, received, o, dim) {
  let hint = '';
  let dimString = 'expect';
  if (!o.isDirectExpectCall && received !== '') { hint += dim(`${dimString}(`) + o.receivedColor(received); dimString = ')'; }
  if (o.promise !== '') { hint += dim(`${dimString}.`) + o.promise; dimString = ''; }
  if (o.isNot) { hint += `${dim(`${dimString}.`)}not`; dimString = ''; }
  if (matcherName.includes('.')) dimString += matcherName;
  else { hint += dim(`${dimString}.`) + matcherName; dimString = ''; }
  return [hint, dimString];
}
function __hintExpectedPart(o, dim, expected, dimString) {
  if (expected === '') return { hint: '', dimString: dimString + '()' };
  let hint = dim(`${dimString}(`) + o.expectedColor(expected);
  if (o.secondArgument) hint += dim(', ') + o.secondArgumentColor(o.secondArgument);
  return { hint, dimString: ')' };
}
function __matcherHint(matcherName, received = 'received', expected = 'expected', options = {}) {
  const o = __hintOptions(options);
  const dim = __dcol.dim;
  let [hint, dimString] = __hintHead(matcherName, received, o, dim);
  const part = __hintExpectedPart(o, dim, expected, dimString);
  hint += part.hint;
  dimString = part.dimString;
  if (o.comment !== '') dimString += ` // ${o.comment}`;
  if (dimString !== '') hint += dim(dimString);
  return hint;
}
// trailing spaces of each line as `·` (printReceived / printExpected)
const __trailingDots = (text) => text.replace(/\s+$/gm, (spaces) => '·'.repeat(spaces.length));
const __matcherUtils = {
  EXPECTED_COLOR: (s) => __dcol.green(s),
  RECEIVED_COLOR: (s) => __dcol.red(s),
  INVERTED_COLOR: (s) => __dcol.inverse(s),
  BOLD_WEIGHT: (s) => __bold(s),
  DIM_COLOR: (s) => __dcol.dim(s),
  // @vitest/utils diff(a, b, options): its omitAnnotationLines and a/bAnnotation
  diff: (a, b, options) => {
    const keep = __diffAnno;
    __diffAnno = [options?.aAnnotation ?? 'Expected', options?.bAnnotation ?? 'Received'];
    try { return __vdiff(a, b, !options?.omitAnnotationLines); } finally { __diffAnno = keep; }
  },
  matcherHint: __matcherHint,
  printReceived: (object) => __dcol.red(__trailingDots(__vstringify(object))),
  printExpected: (value) => __dcol.green(__trailingDots(__vstringify(value))),
  printDiffOrStringify: (received, expected) => __printDiffOrStringify(received, expected),
  printWithType: (name, value, print) => {
    const type = Object.prototype.toString.call(value).slice(8, -1);
    const hasType = type !== 'null' && type !== 'undefined' ? `${name} has type:  ${type}\n` : '';
    return `${hasType}${name} has value: ${print(value)}`;
  },
  stringify: (object, maxDepth, options) => __vstringify(object, maxDepth, options),
};
const __customMatchers = {};
// the `this` of a jest-style matcher (vitest's getMatcherState) and of an asymmetric matcher
// (getMatcherContext)
function __matcherUtilsFull() {
  return { ...__matcherUtils, iterableEquality: __iterableEquality, subsetEquality: __subsetEquality };
}
function __matcherState(isNot, promise, localExpect) {
  return {
    ...(localExpect || __ttMatcherExpect()).getState(),
    customTesters: __customTesters,
    isNot,
    utils: __matcherUtilsFull(),
    promise,
    equals: __equals,
    suppressedErrors: [],
    soft: undefined,
    poll: undefined,
  };
}
// ---- chai: vitest's expect(x) is a chai Assertion (turbo-test#160) ----
// The runner puts chai 6.3.0 (this package's dependency) into the snapshot as __ttLoadChai
// (runner.rs chai_script), loaded here. As vitest's JestChaiExpect does, every jest-style matcher is a method of
// chai's Assertion, run on the assertion's flags; chai brings its BDD chain (`to`, `be`, `deep`,
// `equal`, `include`, ...), its proxy (`Invalid Chai property`), `assert` and `should`.
const __chai = globalThis.__ttLoadChai && globalThis.__ttLoadChai(__NodeEventTarget, __NodeEvent);
delete globalThis.__ttLoadChai;
if (!__chai || typeof __chai.Assertion !== 'function') throw new Error('turbo-test: chai is not loaded');
const __cu = __chai.util;
// An expect.soft failure goes to the test at once, as an error of its own, and the test goes on.
// Under .resolves / .rejects it is the promise that fails (__v5AsyncAssertion).
function __v5SoftOwner(assertion) {
  if (!__cu.flag(assertion,'soft') || __cu.flag(assertion,'promise')) return null;
  const owner=__v5AssertionOwner(assertion);
  if (!owner) throw new Error('expect.soft() can only be used inside a test');
  return owner;
}
function __v5SoftError(owner,error) {
  if (!owner) throw error;
  owner.failWith(error);
}
function __v5SoftResult(owner,result) {
  return owner && typeof result?.then==='function' ? result.then(__noop,owner.failWith) : result;
}
// the `vitest` module's assert / chai / should exports (runner.rs vitest_exports)
Object.defineProperty(globalThis, '__ttVitestChai', { value: __chai });
Object.defineProperty(globalThis, '__ttVitestAssert', { value: __chai.assert });
Object.defineProperty(globalThis, '__ttVitestShould', { value: __chai.should });
function __attachMatcher(name) {
  __cu.addMethod(__chai.Assertion.prototype, name, function (...args) {
    const obj = __cu.flag(this, 'object');
    const promise = __cu.flag(this, 'promise') || '';
    // `.rejects.toThrow()` checks the rejection as a thrown error (vitest wraps it in a thrower)
    const actual = promise === 'rejects' && (name === 'toThrow' || name === 'toThrowError') ? () => { throw obj; } : obj;
    const owner = __v5SoftOwner(this);
    // No function of its own around the matcher: each frame takes one of the ten a stack has.
    try { return __v5SoftResult(owner, makeExpect(actual, !!__cu.flag(this, 'negate'), __cu.flag(this, 'message'), promise,__cu.flag(this,'__ttLocalExpect'),__v5AssertionOwner(this))[name](...args)); }
    catch (error) { __v5SoftError(owner, error); }
  });
}
for (const name of Object.keys(makeExpect(undefined))) __attachMatcher(name);
// vitest's chai-style matchSnapshot and its sinon-chai-like members (ChaiStyleAssertions)
__cu.addMethod(__chai.Assertion.prototype, 'matchSnapshot', function (...args) { return __chai.Assertion.prototype.toMatchSnapshot.call(this, ...args); });
for (const [name, to, ...fixed] of [['called', 'toHaveBeenCalled'], ['calledOnce', 'toHaveBeenCalledOnce'], ['calledTwice', 'toHaveBeenCalledTimes', 2], ['calledThrice', 'toHaveBeenCalledTimes', 3]]) {
  __cu.addProperty(__chai.Assertion.prototype, name, function () { return __chai.Assertion.prototype[to].call(this, ...fixed); });
}
for (const [name, to] of [
  ['callCount', 'toHaveBeenCalledTimes'], ['calledWith', 'toHaveBeenCalledWith'], ['calledOnceWith', 'toHaveBeenCalledExactlyOnceWith'],
  ['lastCalledWith', 'toHaveBeenLastCalledWith'], ['nthCalledWith', 'toHaveBeenNthCalledWith'], ['returned', 'toHaveReturned'],
  ['returnedWith', 'toHaveReturnedWith'], ['returnedTimes', 'toHaveReturnedTimes'], ['lastReturnedWith', 'toHaveLastReturnedWith'],
  ['nthReturnedWith', 'toHaveNthReturnedWith'], ['calledBefore', 'toHaveBeenCalledBefore'], ['calledAfter', 'toHaveBeenCalledAfter'],
]) {
  __cu.addMethod(__chai.Assertion.prototype, name, function (...args) { return __chai.Assertion.prototype[to].call(this, ...args); });
}
// vitest's internal withTest / withContext (flags)
__cu.addMethod(__chai.Assertion.prototype, 'withTest', function (test) { __cu.flag(this, 'vitest-test', test); return this; });
__cu.addMethod(__chai.Assertion.prototype, 'withContext', function (context) { for (const key in context) __cu.flag(this, key, context[key]); return this; });
// vitest's chai throw / throws / Throw under .resolves / .rejects
for (const m of ['throw', 'throws', 'Throw']) {
  __cu.overwriteMethod(__chai.Assertion.prototype, m, (_super) => function (...args) {
    const promise = __cu.flag(this, 'promise');
    const object = __cu.flag(this, 'object');
    const isNot = __cu.flag(this, 'negate');
    if (promise === 'rejects') {
      __cu.flag(this, 'object', () => { throw object; });
    } else if (promise === 'resolves' && typeof object !== 'function') {
      if (!isNot) throw new __chai.AssertionError(__cu.flag(this, 'message') || "expected promise to throw an error, but it didn't", { showDiff: false }, __cu.flag(this, 'ssfi'));
      return;
    }
    _super.apply(this, args);
  });
}
// async matchers: `await expect(promise).resolves.toX(...)` / `.rejects.toX(...)`, as vitest's: a
// proxy over the assertion whose methods run on the settled value (`.rejects` calls a function
// first); anything but a thenable is vitest's TypeError, thrown when the property is read. A
// failure's stack is the one taken where `.resolves` / `.rejects` was read.
function __asyncProperty(kind) {
  __cu.addProperty(__chai.Assertion.prototype, kind, function () {
    const error = new Error(kind);
    __cu.flag(this, 'promise', kind);
    __cu.flag(this, 'error', error);
    const obj = __cu.flag(this, 'object');
    const wrapper = kind === 'rejects' && typeof obj === 'function' ? obj() : obj;
    if (typeof wrapper?.then !== 'function') throw new TypeError(`You must provide a Promise to expect() when using .${kind}, not '${typeof wrapper}'.`);
    const proxy = new Proxy(this, { get: (target, key, receiver) => {
      const result = Reflect.get(target, key, receiver);
      if (typeof result !== 'function') return result instanceof __chai.Assertion ? proxy : result;
      return (...args) => {
        __cu.flag(this, '_name', key);
        return __v5AsyncAssertion(Promise.resolve(wrapper).then(
          kind === 'resolves'
            ? (value) => { __cu.flag(this, 'object', value); return result.call(this, ...args); }
            : (value) => { throw new __chai.AssertionError(`promise resolved "${__cu.inspect(value)}" instead of rejecting`, { showDiff: true, expected: new Error('rejected promise'), actual: value }); },
          kind === 'resolves'
            ? (err) => { const e = new __chai.AssertionError(`promise rejected "${__cu.inspect(err)}" instead of resolving`, { showDiff: false }); e.cause = err; throw e; }
            : (err) => { __cu.flag(this, 'object', err); return result.call(this, ...args); },
        ).catch((err) => {
          if (err instanceof Error && error.stack) err.stack = error.stack.replace(error.message, err.message);
          throw err;
        }), error, kind,__v5AssertionOwner(this),__cu.flag(this,'soft'));
      };
    } });
    return proxy;
  });
}
__asyncProperty('resolves');
__asyncProperty('rejects');
globalThis.expect = (actual, message) => { __snap.assertCount++; return __chai.expect(actual, message); };
// chai.expect's own statics (vitest: Object.assign(expect, chai.expect)) — `fail`
Object.assign(globalThis.expect, __chai.expect);
globalThis.expect.assert = __chai.assert;
// expect.extend: the matchers, and their asymmetric expect.<name> / expect.not.<name> (#153)
globalThis.expect.extend = (matchers) => {
  for (const [name, matcher] of Object.entries(matchers || {})) { __customMatchers[name] = matcher; __attachMatcher(name); __addAsymmetric(name, matcher); }
};
// expect.addEqualityTesters (turbo-test#155)
globalThis.expect.addEqualityTesters = (testers) => {
  if (!Array.isArray(testers)) throw new TypeError(`expect.customEqualityTesters: Must be set to an array of Testers. Was given "${__getType(testers)}"`);
  __customTesters.push(...testers);
};
// vitest's expect.unreachable: chai's assert.fail
globalThis.expect.unreachable = (msg) => { __chai.assert.fail(`expected${msg ? ` "${msg}" ` : ' '}not to be reached`); };
// vitest's matcher state (expect.getState / setState): the assertion counters of the running test
// live in __snap; anything else set is kept as is
const __extraState = {};
globalThis.expect.getState = () => ({
  assertionCalls: __snap.assertCount,
  isExpectingAssertions: !!__snap.hasAssertions,
  isExpectingAssertionsError: __snap.hasAssertions || null,
  expectedAssertionsNumber: __snap.expectedAssertions,
  expectedAssertionsNumberErrorGen: __snap.expectedAssertions == null ? null : () => new Error(`expected number of assertions to be ${__snap.expectedAssertions}, but got ${__snap.assertCount}`),
  currentTestName: __snap.testName,
  testPath: globalThis.__ttFile,
  environment: globalThis.__ttEnvName || 'node',
  snapshotState: __snapState,
  ...__extraState,
});
globalThis.expect.setState = (state) => {
  for (const [k, v] of Object.entries(state || {})) {
    if (k === 'assertionCalls') __snap.assertCount = v;
    else if (k === 'expectedAssertionsNumber') __snap.expectedAssertions = v;
    else if (k === 'isExpectingAssertionsError') __snap.hasAssertions = v || false;
    else __extraState[k] = v;
  }
};
// expect.assertions(n) / expect.hasAssertions(): record the expectation; runSuite verifies the
// count at test end (see __snap.assertCount, reset per test). These calls do NOT count themselves.
globalThis.expect.assertions = (n) => { __snap.expectedAssertions = n; };
// hasAssertions keeps vitest's error, made where it is called (its frame is that call site).
globalThis.expect.hasAssertions = function hasAssertions() {
  const error = new Error('expected any number of assertion, but got none');
  if (Error.captureStackTrace) Error.captureStackTrace(error, hasAssertions);
  __snap.hasAssertions = error;
};
// vitest's expect.poll(fn, { interval = 50, timeout = 1000, message }) (turbo-test#161): each
// matcher re-runs fn until it passes or the timeout ran out, then throws the last error (its
// cause `Matcher did not succeed in time.`). Its interval and timeout are internal timers on the
// real (virtual) clock, which the test's fake timers do not see; while the timers are faked,
// each retry then also advances the fake clock by the interval, as vitest's real-time wait
// followed by vi.advanceTimersByTime(interval). A matcher that is not awaited never runs and
// fails the test when it is done. As vitest's, a proxy over one chai Assertion (`expect(null)`)
// whose matchers run on fn's value as the assertion's `object`.
const __pollUnsupported = ['matchSnapshot', 'toMatchSnapshot', 'toMatchInlineSnapshot', 'toThrowErrorMatchingSnapshot', 'toThrowErrorMatchingInlineSnapshot', 'throws', 'Throw', 'throw', 'toThrow', 'toThrowError'];
const __definedOf = (options) => Object.fromEntries(Object.entries(options ?? {}).filter(([, value]) => value !== undefined));
// vitest's raceWith: the outcome of `promise`, or `ok: false` once `other` is done
const __raceWith = (promise, other) => Promise.race([promise.then((value) => ({ ok: true, value })), other.then((value) => ({ ok: false, value }))]);
globalThis.expect.poll = function poll(fn, options = {}) {
  const { interval, timeout, message } = { interval: 50, timeout: 1000, ...__definedOf(__ttConfig.expect?.poll), ...__definedOf(options) };
  const {test,assertion}=__v5PollContext(this,message);
  fn = fn.bind(assertion);
  const __pollRejectKey = (key) => {
    if (key === 'resolves' || key === 'rejects') throw new SyntaxError(`expect.poll() is not supported in combination with .${key}`);
    if (typeof key === 'string' && __pollUnsupported.includes(key)) throw new SyntaxError(`expect.poll() is not supported in combination with .${key}(). Use vi.waitFor() if your assertion condition is unstable.`);
  };
  const proxy = new Proxy(assertion, { get(target, key, receiver) {
    __pollRejectKey(key);
    const matcher = Reflect.get(target, key, receiver);
    if (typeof matcher !== 'function') return matcher instanceof __chai.Assertion ? proxy : matcher;
    if (key === 'assert') return matcher;
    return function __VITEST_POLL_CHAIN__(...args) {
      const STACK_TRACE_ERROR = new Error('STACK_TRACE_ERROR');
      const withStack = (err) => {
        if (err && typeof err === 'object' && STACK_TRACE_ERROR.stack !== undefined) err.stack = STACK_TRACE_ERROR.stack.replace(STACK_TRACE_ERROR.message, () => err.message);
        return err;
      };
      // the steps are vitest's own: a test that moves a clock right after the poll counts on them
      const attempt = async (deadline, signal) => {
        const value = await __raceWith(Promise.resolve().then(() => fn({ signal })), deadline);
        if (!value.ok) return { late: "expect.poll() function didn't resolve in time." };
        __cu.flag(assertion, 'object', value.value);
        const passed = await __raceWith(Promise.resolve().then(() => matcher.apply(assertion, args)), deadline);
        return passed.ok ? passed : { late: "expect.poll() assertion didn't resolve in time." };
      };
      const pause = async (deadline) => {
        const { ok } = await __raceWith(new Promise((resolve) => { __scheduleInternal(resolve, interval); }), deadline);
        if (ok && __loop.fake) __loop.advance(interval);
        return ok;
      };
      const run = async () => {
        await null; // vitest's onStart
        const controller = new AbortController();
        let timer;
        const deadline = new Promise((resolve) => { timer = __scheduleInternal(() => { controller.abort(); resolve(); }, timeout); });
        let lastError;
        try {
          while (true) {
            try {
              const result = await attempt(deadline, controller.signal);
              if (result.ok) return result.value;
              lastError ??= new Error(result.late);
              break;
            } catch (err) {
              lastError = err;
              if (!(await pause(deadline))) break;
            }
          }
        } finally {
          __clearInternal(timer);
        }
        lastError.cause ??= new Error('Matcher did not succeed in time.');
        throw withStack(lastError);
      };
      let awaited = false;
      let result;
      test.onFinished.push(() => {
        if (awaited) return;
        const shown = `expect.poll(assertion).${__cu.flag(assertion, 'negate') ? 'not.' : ''}${String(key)}()`;
        throw withStack(new Error(`${shown} was not awaited. This assertion is asynchronous and must be awaited; otherwise, it is not executed to avoid unhandled rejections:\n\nawait ${shown}\n`));
      });
      return {
        then(onFulfilled, onRejected) { awaited = true; return (result ||= run()).then(onFulfilled, onRejected); },
        catch(onRejected) { awaited = true; return (result ||= run()).catch(onRejected); },
        finally(onFinally) { awaited = true; return (result ||= run()).finally(onFinally); },
        [Symbol.toStringTag]: 'Promise',
      };
    };
  } });
  return proxy;
};
// expect.addSnapshotSerializer: a pretty-format plugin every later snapshot uses (turbo-test#162)
globalThis.expect.addSnapshotSerializer = (plugin) => { __snapSerializers.unshift(plugin); };
// expect.addSnapshotSerializer: a pretty-format plugin every later snapshot uses (turbo-test#162),
// added with chai's addMethod as vitest adds it
__cu.addMethod(globalThis.expect, 'addSnapshotSerializer', (plugin) => { __snapSerializers.unshift(plugin); });
globalThis.expect.soft = (actual, message) => { const assertion = __expect()(actual, message); __cu.flag(assertion, 'soft', true); return assertion; };
// vitest adds these with chai's addMethod (on chai.expect, then copied): called on `expect`, they
// leave chai's `__flags` on it
for (const [name, make] of Object.entries({
  anything: () => new __Anything(),
  any: (expected) => new __Any(expected),
  stringContaining: (expected) => new __StringContaining(expected),
  objectContaining: (expected) => new __ObjectContaining(expected),
  arrayContaining: (expected) => new __ArrayContaining(expected),
  stringMatching: (expected) => new __StringMatching(expected),
  closeTo: (expected, precision) => new __CloseTo(expected, precision),
  schemaMatching: (expected) => new __SchemaMatching(expected),
})) __cu.addMethod(globalThis.expect, name, make);
globalThis.expect.not = {
  stringContaining: (expected) => new __StringContaining(expected, true),
  objectContaining: (expected) => new __ObjectContaining(expected, true),
  arrayContaining: (expected) => new __ArrayContaining(expected, true),
  stringMatching: (expected) => new __StringMatching(expected, true),
  closeTo: (expected, precision) => new __CloseTo(expected, precision, true),
  schemaMatching: (expected) => new __SchemaMatching(expected, true),
};
// every jest-style matcher (built-in and expect.extend) gets expect.<name> / expect.not.<name>
/* __TT_PLUGIN_MATCHER_INSTALL__ */
/* __TT_PLUGIN_MATCHER_EXPECT__ */
function __addAsymmetric(name, matcher) {
  const target = __ttMatcherExpect();
  const CustomMatcher = __customAsymmetric(name, matcher);
  Object.defineProperty(target, name, { configurable: true, enumerable: true, writable: true, value: (...sample) => new CustomMatcher(false, ...sample) });
  Object.defineProperty(target.not, name, { configurable: true, enumerable: true, writable: true, value: (...sample) => new CustomMatcher(true, ...sample) });
}
for (const name of Object.keys(__jestMatchers)) __addAsymmetric(name, __jestMatchers[name]);

// ---- expectTypeOf / assertType (type-level assertions) ----
// Type assertions are checked by tsc and erased at compile time — they have no runtime behavior in
// vitest either. What has to exist at run time is the CHAIN, so `expectTypeOf<T>().toEqualTypeOf<U>()`
// (and `.not.toHaveProperty(...)`, `.items.toBeString()`, …) loads and runs. A proxy answers every
// property with itself, so any current or future member of the chain works — with `then` excluded so
// an accidental `await` can't see the chain as a thenable and hang forever.
const __typeChain = new Proxy(function () {}, {
  get(_t, p) {
    if (p === 'then' || p === 'catch' || p === 'finally') return undefined;
    if (p === Symbol.toPrimitive) return () => 'expectTypeOf';
    if (p === Symbol.toStringTag) return 'ExpectTypeOf';
    if (p === 'toString') return () => 'expectTypeOf';
    return __typeChain;
  },
  apply() { return __typeChain; },
  construct() { return __typeChain; },
});
globalThis.expectTypeOf = () => __typeChain;
globalThis.assertType = () => undefined;

// ---- vi (mocks/spies) ----
// vitest's invocationCallOrder: one counter for every mock in the worker, from 1
let __mockCallOrder = 0;
// A mock function as @vitest/spy 4.1.12 makes one (vi.fn, vi.spyOn, the automocker): its state
// is `fn.mock` ({ calls, contexts, instances, invocationCallOrder, settledResults, results,
// lastCall }), its implementation, once-queue and name live in a closure (no own internals), it is
// named after the original (`Mock` without one) with the implementation's length, and
// mockReturnValue & co. are implementations. `opts`: `original` (spyOn's method, called while no
// implementation is set), `restore` (spyOn's, run by mockRestore / vi.restoreAllMocks),
// `keepName` (spyOn: mockReset keeps the method's name).
const __mockRestores = new Set();
const __mockConfigKey = Symbol('turbo-test mock config');
const __mockStatic = new Set(['length', 'name', 'prototype', Symbol.for('nodejs.util.promisify.custom')]);
function __mockDescriptor(o, k) {
  for (let p = o; p != null; p = Object.getPrototypeOf(p)) {
    const d = Object.getOwnPropertyDescriptor(p, k);
    if (d) return [p, d];
  }
  return undefined;
}
function __mockConstructorError(shorthand) {
  return new TypeError(`Cannot use \`${shorthand}\` when called with \`new\`. Use \`mockImplementation\` with a \`class\` keyword instead. See https://vitest.dev/api/mock#class-support for more information.`);
}
// makeSpy: the original's (or implementation's) own and inherited statics onto the mock
function __copyMockStaticKey(fn, src, k) {
  if (__mockStatic.has(k) || __mockDescriptor(fn, k)) return;
  try { Object.defineProperty(fn, k, Object.getOwnPropertyDescriptor(src, k)); } catch (e) {}
}
function __copyMockStatics(fn, from) {
  for (let src = from; src && src !== Object.prototype && src !== Function.prototype; src = Object.getPrototypeOf(src)) {
    for (const k of [...Object.getOwnPropertyNames(src), ...Object.getOwnPropertySymbols(src)]) __copyMockStaticKey(fn, src, k);
  }
}
const __mockLength = (impl, original) => ((impl || original) ? (impl || original).length : 0);
// makeSpy's error path: record the throw/reject on the pending result and settled slot, and
// warn when the implementation was a plain object so `new spy()` surfaces that as the cause.
function __handleMockError(e, result, settled, fn) {
  result.type = 'throw';
  result.value = e;
  if (settled) { settled.type = 'rejected'; settled.value = e; }
  if (e instanceof TypeError && String(e.message).includes('is not a constructor')) {
    globalThis.console.warn(`[vitest] The ${fn.getMockName()} mock did not use 'function' or 'class' in its implementation, see https://vitest.dev/api/vi#vi-spyon for examples.`);
  }
}
function __mockDidReturn(result) {
  return globalThis.__ttJestProject ? result.type === 'return' : result.type !== 'throw';
}
function __mockMakeState(jestMode) {
  if (jestMode) return { calls: [], contexts: [], instances: [], invocationCallOrder: [], results: [] };
  const state = {
    calls: [], contexts: [], instances: [], invocationCallOrder: [], settledResults: [], results: [],
    get lastCall() { return state.calls[state.calls.length - 1]; },
  };
  return state;
}
function __mockJestState(state) {
  if (!state) state = __mockMakeState(true);
  if (state.calls.length) state.lastCall = state.calls[state.calls.length - 1];
  return state;
}
function __mockSettleResult(settled, ret) {
  if (ret instanceof Promise) {
    ret.then((v) => { settled.type = 'fulfilled'; settled.value = v; }, (e) => { settled.type = 'rejected'; settled.value = e; });
    return;
  }
  settled.type = 'fulfilled';
  settled.value = ret;
}
function __mockRecordCall(state, args, ctx, newTarget, jestMode) {
  state.calls.push(args);
  state.invocationCallOrder.push(++__mockCallOrder);
  const result = { type: 'incomplete', value: undefined };
  const settled = jestMode ? undefined : { type: 'incomplete', value: undefined };
  state.results.push(result);
  if (settled) state.settledResults.push(settled);
  const context = newTarget ? undefined : ctx;
  const at = state.instances.push(context);
  state.contexts.push(context);
  return { result, settled, at };
}
function __mockApplyImpl(config, original, args, newTarget, ctx) {
  const implementation = config.once.shift() || config.impl || original || function () {};
  if (newTarget && !config.jestConstructor) return Reflect.construct(implementation, args, newTarget);
  return implementation.apply(ctx, args);
}
function __mockInvoke(fn, state, config, original, args, newTarget, ctx, jestMode) {
  const { result, settled, at } = __mockRecordCall(state, args, ctx, newTarget && !config.jestConstructor, jestMode);
  let ret;
  try { ret = __mockApplyImpl(config, original, args, newTarget, ctx); }
  catch (e) { __handleMockError(e, result, settled, fn); throw e; }
  result.type = 'return';
  result.value = ret;
  if (newTarget && !config.jestConstructor) { state.contexts[at - 1] = ret; state.instances[at - 1] = ret; }
  if (settled) __mockSettleResult(settled, ret);
  return ret;
}
function __mockMakeConfig(original) {
  const config = { impl: undefined, once: [], name: 'vi.fn()' };
  // spyOn's original: jest.fn()'s whenCalledWith (__jestWhen) falls through to it
  Object.defineProperty(config, 'original', { value: original });
  return config;
}
function __mockSpyName(original, jestMode) { return jestMode ? 'mockConstructor' : (original && original.name) || 'Mock'; }
function __mockInitOpts(opts, config, original, fn) {
  if (opts.jest) config.name = 'jest.fn()';
  if (opts.restore) __mockRestores.add(opts.restore);
  if (opts.keepName) config.name = fn.name;
}
function __mockPrototype(fn, implementation, jestMode) {
  if (jestMode || !fn.prototype) return;
  Object.setPrototypeOf(fn.prototype, implementation?.prototype || Object.prototype);
}
function __mockInitialImplementation(original,implementation) {return original || implementation;}
function __mockRestoreTemporary(fn,config,implementation,once,original,jestMode) {
  config.impl=implementation;config.once=once;
  __mockPrototype(fn,implementation || original,jestMode);
}
function makeSpy(impl, opts) {
  'use strict';
  opts = opts || {};
  const original = opts.original;
  const config = __mockMakeConfig(original);
  let state = __mockMakeState(opts.jest);
  const name = __mockSpyName(original, opts.jest);
  const fn = { [name]: function (...args) { return __mockInvoke(fn, opts.jest ? fn.mock : state, config, original, args, new.target, this, opts.jest); } }[name];
  // the original's (or implementation's) own and inherited statics, as vitest copies them
  if (!opts.jest) __copyMockStatics(fn, original || impl);
  __mockPrototype(fn, __mockInitialImplementation(original,impl), opts.jest);
  Object.defineProperty(fn, 'length', { writable: true, enumerable: false, configurable: true, value: __mockLength(impl, original) });
  __mockInitOpts(opts, config, original, fn);
  fn._isMockFunction = true;
  // the closure's state, for jest.fn()'s whenCalledWith (__jestWhen); a symbol, so no member
  Object.defineProperty(fn, __mockConfigKey, { value: config });
  // the implementation the next call runs (vitest: a queued once first)
  fn.getMockImplementation = () => config.once[0] || config.impl;
  Object.defineProperty(fn, 'mock', opts.jest
    ? { configurable: false, enumerable: true, get: () => (state = __mockJestState(state)), set: value => { state = value; } }
    : { configurable: false, enumerable: true, writable: false, value: state });
  fn.mockImplementation = (f) => { config.impl = f; __mockPrototype(fn, f, opts.jest); return fn; };
  fn.mockImplementationOnce = (f) => { config.once.push(f); return fn; };
  // runs `cb` with `f` as the implementation (no once-queue), then puts both back; a promise
  // `cb` result restores when it settles and resolves to the mock
  fn.withImplementation = (f, cb) => {
    const prevImpl = config.impl;
    const prevOnce = config.once;
    const reset = () => __mockRestoreTemporary(fn,config,prevImpl,prevOnce,original,opts.jest);
    config.impl = f;
    __mockPrototype(fn,f,opts.jest);
    config.once = [];
    const r = cb();
    if (typeof r === 'object' && r !== null && typeof r.then === 'function') return r.then(() => { reset(); return fn; });
    reset();
    return fn;
  };
  fn.mockReturnThis = () => fn.mockImplementation(function () { return this; });
  const value = (shorthand, make) => function () { if (new.target) throw __mockConstructorError(shorthand); return make(); };
  fn.mockReturnValue = (v) => fn.mockImplementation(value('mockReturnValue', () => v));
  fn.mockReturnValueOnce = (v) => fn.mockImplementationOnce(value('mockReturnValueOnce', () => v));
  fn.mockThrow = (v) => fn.mockImplementation(() => { throw v; });
  fn.mockThrowOnce = (v) => fn.mockImplementationOnce(() => { throw v; });
  fn.mockResolvedValue = (v) => fn.mockImplementation(value('mockResolvedValue', () => Promise.resolve(v)));
  fn.mockResolvedValueOnce = (v) => fn.mockImplementationOnce(value('mockResolvedValueOnce', () => Promise.resolve(v)));
  fn.mockRejectedValue = (v) => fn.mockImplementation(value('mockRejectedValue', () => Promise.reject(v)));
  fn.mockRejectedValueOnce = (v) => fn.mockImplementationOnce(value('mockRejectedValueOnce', () => Promise.reject(v)));
  fn.mockClear = () => {
    if (opts.jest) { state = __mockMakeState(true); return fn; }
    state.calls = [];
    state.contexts = [];
    state.instances = [];
    state.invocationCallOrder = [];
    state.results = [];
    state.settledResults = [];
    return fn;
  };
  // back to vi.fn(impl)'s implementation (a spy calls its original again)
  fn.mockReset = () => {
    fn.mockClear();
    config.impl = opts.resetTo;
    __mockPrototype(fn, config.impl || original, opts.jest);
    config.name = opts.jest ? 'jest.fn()' : opts.keepName ? fn.name || 'vi.fn()' : 'vi.fn()';
    config.once = [];
    return fn;
  };
  fn.mockRestore = () => { fn.mockReset(); return opts.restore ? opts.restore() : undefined; };
  fn.mockName = (n) => { if (typeof n === 'string') config.name = n; return fn; };
  fn.getMockName = () => config.name || 'vi.fn()';
  if (Symbol.dispose) fn[Symbol.dispose] = () => fn.mockRestore();
  if (impl) fn.mockImplementation(impl);
  return fn;
}
// vitest automock (factory-less vi.mock, both loader paths): functions become vi.fn() mocks
// returning undefined, classes keep mocked statics and prototype methods (so instances get mock
// methods), objects and class instances are mocked deeply, arrays are emptied, primitives kept.
// A prototype chain is walked up to (not into) the built-in prototypes (Object, Error, ...).
function __isBuiltinProto(p) {
  if (p === Object.prototype || p === Function.prototype) return true;
  try { return typeof p.constructor === 'function' && /\{\s*\[native code\]\s*\}$/.test(Function.prototype.toString.call(p.constructor)); } catch (e) { return true; }
}
function __automockProtoKey(target, p, k, spy) {
  if (k === 'constructor' || Object.prototype.hasOwnProperty.call(target, k)) return;
  const d = Object.getOwnPropertyDescriptor(p, k);
  if (typeof d.value === 'function') target[k] = __trackSpy(makeSpy(undefined, { original: spy ? d.value : undefined }));
}
function __automockProtoMethods(target, proto, spy) {
  for (let p = proto; p && !__isBuiltinProto(p); p = Object.getPrototypeOf(p)) {
    for (const k of Object.getOwnPropertyNames(p)) __automockProtoKey(target, p, k, spy);
  }
}
// A mock's names an ES import may name although the mock lacks them (the ESM graph's synthetic
// module exports them, undefined): an automock's of a package's CommonJS module.
const __ttMockNames = new WeakMap();
globalThis.__ttMockNames = (m) => (m && (typeof m === 'object' || typeof m === 'function') ? __ttMockNames.get(m) : undefined);
// `spy` (vi.mockObject's `{ spy: true }`, vitest's autospy): functions call their originals and
// arrays are kept.
// Own static keys that an automocked function must not copy (function built-ins and shape).
const __AUTOMOCK_FN_SKIP = new Set(['length', 'name', 'prototype', 'caller', 'arguments']);
// __automockFn's static pass: copy each non-skipped key through the recursive automocker. A
// class's inherited statics count too (`static async create` on a base class; turbo-test#406):
// jest's moduleMocker and vitest's automocker both walk the constructor chain up to
// Function.prototype, the nearest definition winning.
function __automockFnStatic(m, mod, k, seen, depth, spy, graph) {
  if (__AUTOMOCK_FN_SKIP.has(k) || seen.has(k)) return;
  seen.add(k);
  try { m[k] = __automock(mod[k], depth + 1, spy, graph); } catch (e) {}
}
function __automockFnStatics(m, mod, depth, spy, graph) {
  const seen = new Set();
  // (an async / generator function's prototype is an object, not a constructor: not walked)
  for (let c = mod; typeof c === 'function' && c !== Function.prototype; c = Object.getPrototypeOf(c)) {
    for (const k of Object.getOwnPropertyNames(c)) __automockFnStatic(m, mod, k, seen, depth, spy, graph);
  }
}
// a jest project's automock is a jest-mock constructor: under `new` its implementation (an arrow
// included) is applied to the allocated receiver, as jest.fn()'s (turbo-test#421). A spy keeps
// its original (a class can't be applied), as vitest's.
const __automockJestConstructor = (spy) => !!globalThis.__ttJestProject && !spy;
const __jestMockReservedNames = new Set('arguments await break case catch class const continue debugger default delete do else enum eval export extends false finally for function if implements import in instanceof interface let new null package private protected public return static super switch this throw true try typeof var void while with yield'.split(' '));
function __jestMockIdentifier(name) {
  if (__jestMockReservedNames.has(name) || /^\d/.test(name)) name = '$' + name;
  return name.replace(/[\s!-/:-@[-`{-~]/g, '$');
}
function __jestAutomockName(name) {
  if (!name) return 'mockConstructor';
  let bound = false;
  while (name.startsWith('bound ')) { bound = true; name = name.slice(6); }
  if (name === 'mockConstructor') return name;
  return (bound ? 'bound ' : '') + __jestMockIdentifier(name);
}
function __automockFunctionName(name, jestMode) { return jestMode ? __jestAutomockName(name) : name; }
function __automockFn(mod, depth, spy, graph) {
  const jestMode = __automockJestConstructor(spy);
  const m = jestMode ? __jestCreateMock() : __trackSpy(makeSpy(undefined, { original: spy ? mod : undefined }));
  graph.set(mod,m);
  // (spied in place, an object of the module holds the spy, which its other names then read)
  if (spy) graph.set(m,m);
  // vitest's automocker keeps the function's own name (`Comp.name`, not the spy's) (turbo-test#136)
  try { Object.defineProperty(m, 'name', { value: __automockFunctionName(mod.name, jestMode), configurable: true }); } catch (e) {}
  m[__mockConfigKey].jestConstructor = jestMode;
  __automockFnStatics(m, mod, depth, spy, graph);
  // Class methods stay mocked at every depth; the graph stops cycles.
  if (mod.prototype && mod.prototype.constructor === mod) __automockProtoMethods(m.prototype, mod.prototype, spy);
  return m;
}
function __automockObj(mod, depth, spy, graph) {
  if (spy) return __autospy(mod,depth,graph);
  const out = {};
  graph.set(mod, out);
  for (const k of Object.keys(mod)) {
    if (__automockAccessor(mod,out,k,spy)) continue;
    let v; try { v = mod[k]; } catch (e) { continue; }
    out[k] = __automock(v, depth + 1, spy, graph);
  }
  // a class instance: its prototype methods become mocks too
  __automockProtoMethods(out, Object.getPrototypeOf(mod), spy);
  // an ES module's automock is still an ES module: its `default` is the mocked default
  if (mod[Symbol.for('turbo-test.esm')]) Object.defineProperty(out, Symbol.for('turbo-test.esm'), { value: true });
  return out;
}
function __automockAccessor(source,target,key,spy) {
  const descriptor=Object.getOwnPropertyDescriptor(source,key);
  if (!descriptor.get || globalThis.__ttJestProject || __isModuleObject(source)) return false;
  Object.defineProperty(target,key,spy?descriptor:{configurable:descriptor.configurable,enumerable:descriptor.enumerable,get:__noop,set:descriptor.set?__noop:undefined});
  return true;
}
function __automockArray(mod,spy,graph,depth) {
  return spy?__autospyArray(mod,depth,graph):[];
}
// vitest mocks functions, plain objects and modules: a URL, a Date or a Map stays what it is
function __automockKeeps(value) {
  return !globalThis.__ttJestProject && !/^\[object (Object|Module)\]$/.test(Object.prototype.toString.call(value));
}
function __automock(mod, depth, spy, graph=new WeakMap()) {
  if (!__autospyWalkable(mod)) return mod;
  if (graph.has(mod)) return graph.get(mod);
  if (typeof mod==='function') return __automockFn(mod,depth,spy,graph);
  if (Array.isArray(mod)) return __automockArray(mod,spy,graph,depth);
  if (__automockKeeps(mod)) return mod;
  return __automockObj(mod,depth,spy,graph);
}
function __autospyWalkable(value) {return typeof value==='function' || (value && typeof value==='object');}
function __autospyArray(values,depth,graph) {
  return values.map(value=>{
    if (typeof value==='function') return __automockFn(value,depth+1,true,new WeakMap());
    if (!value || typeof value!=='object') return value;
    return __autospyProperties(value,{},depth+1,graph);
  });
}
function __autospyProperties(source,target,depth,graph) {
  for(const key of Object.keys(source)) {
    if (__automockAccessor(source,target,key,true)) continue;
    try {target[key]=__autospy(source[key],depth+1,graph);}catch(error){}
  }
  __automockProtoMethods(target,Object.getPrototypeOf(source),true);
  return target;
}
function __autospy(value,depth,graph) {
  if (!__autospyWalkable(value)) return value;
  if (graph.has(value)) return graph.get(value);
  if (typeof value==='function') return __automockFn(value,depth,true,graph);
  if (Array.isArray(value)) return __autospyArray(value,depth,graph);
  return __automockKeeps(value)?value:__autospyObject(value,depth,graph);
}
function __autospyObject(value,depth,graph) {
  const target = graph.copies || __isModuleObject(value) ? {} : value;
  graph.set(value,target);
  return __autospyProperties(value,target,depth,graph);
}
// its exports are getters, and it takes no spies
const __isModuleObject = (value) => value.__esModule || value[Symbol.for('turbo-test.esm')] || Object.prototype.toString.call(value) === '[object Module]';
// The mock of a module without a factory. With `spy` its functions call their originals and what
// its objects hold is spied in place, as in vitest; `copies` leaves the objects of a Node builtin
// alone, which the runtime itself uses.
globalThis.__ttGenerateMock = (module, spy, copies) => {
  if (!spy) return __automock(module);
  const graph = Object.assign(new WeakMap(), { copies }), mock = {};
  graph.set(module, mock);
  __autospyProperties(module, mock, 0, graph);
  if (module[Symbol.for('turbo-test.esm')]) Object.defineProperty(mock, Symbol.for('turbo-test.esm'), { value: true });
  return mock;
};
// Registry behind vi.clearAllMocks/resetAllMocks/restoreAllMocks, held WEAKLY (turbo-test#124,
// from alphajew420's miaskiewicz/turbo-test#107). Each spy keeps every call's arguments, receiver
// and result (`mock.calls` / `instances` / `results`); a strong never-truncated array kept the
// props, React elements and DOM nodes of every call of every finished file reachable for the
// whole life of a reused isolate (#79: the heap grew until V8 aborted). A spy something else still
// references (an installed spyOn, a setup file's vi.fn, a kept module's helper) stays registered
// with its history, as in vitest; one only the registry knew about can no longer be observed.
let __spyRefs = [];
let __spyCompactAt = 4096;
function __trackSpy(s) {
  __spyRefs.push(new WeakRef(s));
  if (__spyRefs.length > __spyCompactAt) {
    __spyRefs = __spyRefs.filter((r) => r.deref() !== undefined);
    __spyCompactAt = Math.max(4096, __spyRefs.length * 2);
  }
  return s;
}
function __eachSpy(f) {
  for (const r of __spyRefs.slice()) { const s = r.deref(); if (s) f(s); }
}
// Record (specifier, evaluated-exports) into a queue the native loader drains after the
// module runs, registering the mock keyed by the resolved absolute path. The factory runs
// here, in the calling module's scope (so closures over setup-file vars work). `vitest` is
// false for jest.mock/doMock (jest semantics where they differ).
const __ttMockErrorSpecs = new Set();
// vitest: reading a name the factory did not return throws (an ES import of it fails on access
// rather than reading undefined). Probes that interop/thenable checks make (`then`, `__esModule`),
// symbols and inherited members never throw. Keys (dir + spec) last mocked with jest.mock/doMock
// read undefined instead (jest semantics); checked on access, because the mock prepass registers
// every factory via vi.mock and an isolate reuse keeps that first exports object.
const __ttLenientMockKeys = new Set();
// The strict mock proxies (to their key and whether vi.mock made them): their `default` is the factory's own (`__ttToESM` adds
// none).
const __ttStrictMocks = new WeakMap();
const __ttJestMockViews = new WeakMap();
function __ttJestMock(mod, key) {
  if (mod === null || !['object', 'function'].includes(typeof mod) || __ttMockErrors.has(mod)) return mod;
  __ttStrictMocks.set(mod, { key, vitest: false, target: mod });
  return mod;
}
function __ttJestMockInterop(mod) {
  const mock = __ttStrictMocks.get(mod);
  return mock && !mock.vitest ? __ttJestMockView(mock.target) : mod;
}
function __ttJestMockView(mod) {
  let view = __ttJestMockViews.get(mod);
  if (view) return view;
  view = new Proxy(mod, {
    get: (target, key) => key === 'default' && !Reflect.has(target, key) ? target : Reflect.get(target, key, target),
  });
  __ttJestMockViews.set(mod, view);
  __ttStrictMocks.set(view, { ...__ttStrictMocks.get(mod), target: mod });
  return view;
}
function __ttStrictMock(mod, key, spec, vitest) {
  if (vitest === false) return __ttJestMock(mod, key);
  if (mod === null || typeof mod !== 'object' || __ttMockErrors.has(mod)) return mod;
  const proxy = new Proxy(mod, {
    get: (t, k, r) => {
      if (typeof k === 'symbol' || k in t || k === 'then' || k === '__esModule') return Reflect.get(t, k, r);
      // jest: a factory without `default` is its own default (babel's interop)
      if (__ttLenientMockKeys.has(key)) return k === 'default' ? r : Reflect.get(t, k, r);
      const e = new Error(`[vitest] No "${k}" export is defined on the "${spec}" mock. Did you forget to return it from "vi.mock"?
If you need to partially mock a module, you can use "importOriginal" helper inside:
`);
      e.codeFrame = `vi.mock(import("${spec}"), async (importOriginal) => {
  const actual = await importOriginal()
  return {
    ...actual,
    // your mocked methods
  }
})`;
      throw e;
    },
  });
  __ttStrictMocks.set(proxy, { key, vitest: vitest !== false, target: mod });
  return proxy;
}
// The ES-graph loader's default export of a mock without its own `default` (synth_eval). A
// synthetic module's export is a value, so it cannot throw when read as vitest's does; this
// stand-in throws vitest's error on its first use instead — a property read, a call, its keys —
// by reading the strict mock's `default` (turbo-test#137). A jest.mock one (lenient) is its own
// default.
function __ttMockDefault(m) {
  const s = __ttStrictMocks.get(m);
  if (s && !s.vitest) return s.target;
  if (!s || !s.vitest || __ttLenientMockKeys.has(s.key)) return m;
  const d = () => m.default;
  // a bound function: callable, constructible, no own non-configurable `prototype`
  const stand = new Proxy(function () {}.bind(null), {
    get: (t, k) => Reflect.get(d(), k),
    has: (t, k) => k in d(),
    ownKeys: () => Reflect.ownKeys(d()),
    getOwnPropertyDescriptor: (t, k) => {
      const desc = Reflect.getOwnPropertyDescriptor(d(), k);
      return desc && { ...desc, configurable: true };
    },
    getPrototypeOf: () => Reflect.getPrototypeOf(d()),
    apply: (t, self, args) => Reflect.apply(d(), self, args),
    construct: (t, args) => Reflect.construct(d(), args),
    set: (t, k, v) => Reflect.set(d(), k, v),
    defineProperty: (t, k, desc) => Reflect.defineProperty(d(), k, desc),
    deleteProperty: (t, k) => Reflect.deleteProperty(d(), k),
  });
  __ttMockStandIns.set(stand, m);
  return stand;
}
globalThis.__ttMockDefault = __ttMockDefault;
// The stand-ins __ttMockDefault made, to their mock.
const __ttMockStandIns = new WeakMap();
// Whether the mock `m` (a registered mock's exports) gets the stand-in default: a vi.mock
// factory's, without its own `default`. The graph loader then guards its importers' reads.
globalThis.__ttMockGuarded = (m) => {
  const s = __ttStrictMocks.get(m);
  return !!s && s.vitest && !__ttLenientMockKeys.has(s.key) && !Object.prototype.hasOwnProperty.call(m, 'default');
};
// Every read of a guarded default import (mock_read.rs, turbo-test#151): a stand-in's is a read
// of its mock's `default` (vitest's error, or for a jest.mock the mock itself); any other value
// is itself.
globalThis.__ttMockRead = (v) => {
  const m = __ttMockStandIns.get(v);
  return m === undefined ? v : m.default;
};
// The ES-module view of a required module: what `import X from` / `import * as ns from` /
// `import()` / `vi.importActual` read once lowered to `__toESM(require(...))` (turbo-test#122,
// #133), vitest's `interopModule`. Mocks are themselves. turbo-test's own ES modules (marked by
// `__toCommonJS`) are their namespace: the exports object without its `__esModule` marker (an ES
// namespace has none). A CommonJS `module.exports` marked `__esModule` (tsc / babel output) has
// its own `default` (none: the whole object). A package's other CommonJS module is Node's
// namespace of it: `default` and `'module.exports'` are the whole `module.exports`, every other
// name reads it. An app CommonJS file (vitest inlines it) keeps its own `default`, else the whole
// object is added as `default` in place.
const __ttEsmMark = Symbol.for('turbo-test.esm');
// packages' CommonJS `module.exports` without `__esModule` (the loader adds them)
const __ttExternalCjs = new WeakSet();
globalThis.__ttExternalCjs = __ttExternalCjs;
// the export names Node's cjs-module-lexer finds in one, where they differ from its own names
const __ttCjsNames = new WeakMap();
globalThis.__ttMarkExternalCjs = (m, names) => {
  __ttExternalCjs.add(m);
  if (names) __ttCjsNames.set(m, names); else __ttCjsNames.delete(m);
};
const __ttCjsViews = new WeakMap();
function __ttCjsView(m) {
  let v = __ttCjsViews.get(m);
  if (!v) {
    v = __standIn(new Proxy(m, {
      get: (t, k, r) => (k === 'default' ? t : Reflect.get(t, k, t)),
      has: (t, k) => k === 'default' || k in t,
      getOwnPropertyDescriptor: (t, k) => {
        const d = Reflect.getOwnPropertyDescriptor(t, k);
        if (k !== 'default' || (d && !d.configurable)) return d;
        return { value: t, writable: true, enumerable: d ? d.enumerable : false, configurable: true };
      },
    }));
    __ttCjsViews.set(m, v);
  }
  return v;
}
// An ES module's namespace: its exports object without `__esModule` (which CommonJS code
// requiring it reads), tagged `Module` (turbo-test#141). Writes (vi.spyOn) go to the exports
// object, seen by every importer.
const __ttEsmViews = new WeakMap();
function __ttEsmNs(m) {
  const d = Object.getOwnPropertyDescriptor(m, '__esModule');
  if (!d || !d.configurable) return m;
  let v = __ttEsmViews.get(m);
  if (!v) {
    v = __standIn(new Proxy(m, {
      get: (t, k) => (k === '__esModule' ? undefined : k === Symbol.toStringTag ? 'Module' : Reflect.get(t, k, t)),
      has: (t, k) => k !== '__esModule' && k in t,
      // a package's (marked "pkg"): Node's namespace, its names sorted (turbo-test#159)
      ownKeys: (t) => {
        const keys = Reflect.ownKeys(t).filter((k) => k !== '__esModule');
        if (t[__ttEsmMark] !== 'pkg') return keys;
        return [...keys.filter((k) => typeof k === 'string').sort(), ...keys.filter((k) => typeof k !== 'string')];
      },
      getOwnPropertyDescriptor: (t, k) => (k === '__esModule' ? undefined : Reflect.getOwnPropertyDescriptor(t, k)),
    }));
    __ttEsmViews.set(m, v);
  }
  return v;
}
// The exports a `require` gets of an ES module that V8 has linked, as those of a lowered one.
const __ttRequiredViews = new WeakMap();
globalThis.__ttRequiredNamespace = (namespace, required) => {
  // (what the module says a require() is to give)
  if (required && 'module.exports' in namespace) return namespace['module.exports'];
  let view = __ttRequiredViews.get(namespace);
  if (view) return view;
  view = Object.defineProperty({}, __ttEsmMark, { value: 'pkg' });
  // as in Node, for the interop of a bundler
  if ('default' in namespace) Object.defineProperty(view, '__esModule', { value: true, configurable: true });
  for (const name of Reflect.ownKeys(namespace)) {
    if (typeof name === 'string') Object.defineProperty(view, name, { enumerable: true, get: () => namespace[name] });
  }
  __ttRequiredViews.set(namespace, view);
  return view;
};
// Node's namespace of a CommonJS module (vitest imports a package through Node): `default` and
// `'module.exports'` are `module.exports`, then its own enumerable names; any other name reads
// `module.exports` too (vitest's interop). Writes go to `module.exports`.
// (each read through a Proxy of the namespace asks for a name, and a package can have thousands:
// they are looked up, never listed)
function __ttNodeNames(m) {
  let list, known;
  return (k) => {
    if (typeof k !== 'string') return false;
    if (k === 'default' || k === 'module.exports') return true;
    const names = __ttCjsNames.get(m);
    if (!names) return Object.prototype.propertyIsEnumerable.call(m, k);
    if (names !== list) { list = names; known = new Set(names); }
    return known.has(k);
  };
}
const __ttNodeViews = new WeakMap();
const __ttNodeNamespaces = new WeakSet();
const __ttNamespaceBase = () => Object.defineProperty(Object.create(null), Symbol.toStringTag, { value: 'Module' });
function __ttNodeNs(m) {
  let v = __ttNodeViews.get(m);
  if (!v) {
    const keys = () => {
      const ks = new Set(['default', 'module.exports']);
      for (const k of __ttCjsNames.get(m) || Object.keys(m)) ks.add(k);
      return [...[...ks].sort(), Symbol.toStringTag];
    };
    const isName = __ttNodeNames(m);
    // (no `then` but one that is an export: the namespace of a promise is no promise)
    const read = (k) => (k === 'default' || k === 'module.exports' ? m : k !== 'then' || isName(k) ? m[k] : undefined);
    v = new Proxy(__ttNamespaceBase(), {
      get: (t, k) => (k === Symbol.toStringTag ? 'Module' : read(k)),
      has: (t, k) => k === 'default' || k === 'module.exports' || k === Symbol.toStringTag || k in m,
      ownKeys: () => keys(),
      getOwnPropertyDescriptor: (t, k) => (isName(k)
        ? { value: read(k), writable: true, enumerable: true, configurable: true }
        : Reflect.getOwnPropertyDescriptor(t, k)),
      defineProperty: (t, k, d) => Reflect.defineProperty(m, k, d),
      set: (t, k, val) => Reflect.set(m, k, val),
      deleteProperty: (t, k) => Reflect.deleteProperty(m, k),
    });
    __ttNodeNamespaces.add(v);
    __ttNodeViews.set(m, __standIn(v));
  }
  return v;
}
const __ttIsNs = (m) => Object.prototype.toString.call(m) === '[object Module]';
// __ttToESM: values returned unchanged (strict mocks, namespaces).
const __ttToESMAsIs = (m) => __ttStrictMocks.has(m) || __ttIsNs(m);
// Node's namespace of a `module.exports` that is no object, the same one for each import. A name it does
// not have is read from the value (vitest's interop).
const __ttPlainViews = new Map();
function __ttPlainNs(m) {
  const key = Object.is(m, -0) ? __ttPlainViews : m; // (a Map takes -0 for 0)
  let view = __ttPlainViews.get(key);
  if (view) return view;
  const names = Object.freeze(Object.assign(__ttNamespaceBase(), { default: m, 'module.exports': m }));
  view = __standIn(new Proxy(names, { get: (t, k) => (k in t || k === 'then' ? t[k] : m?.[k]) }));
  __ttPlainViews.set(key, view);
  return view;
}
// __ttToESM's bundler interop of a CommonJS-marked module (__esModule / '__esModule' in m).
// (jest's compilers add no default to it)
const __ttToESMBundler = (m) => (globalThis.__ttJestProject || 'default' in m || m.default !== undefined ? m : __ttCjsView(m));
// Last-resort: try to add `default` to m in place; fall back to a view when the module is frozen.
function __ttToESMAddDefault(m) {
  try {
    Object.defineProperty(m, 'default', { value: m, configurable: true });
    return m;
  } catch (e) {
    return __ttCjsView(m);
  }
}
// Under jest an export getter gets a setter (esbuild's / esm_cjs's `__copyProps`): assigning a
// namespace export (`mod.fn = jest.fn()`) makes it a writable value every importer reads, as
// babel-jest's / ts-jest's `exports.fn` is. Vitest's namespaces stay read-only.
globalThis.__ttExportSetter = (to, key) => globalThis.__ttJestProject ? {
  set(v) { Object.defineProperty(to, key, { value: v, writable: true, enumerable: true, configurable: true }); },
  configurable: true,
} : undefined;
// What Node gives an import of a CommonJS module whose `module.exports` is an ES module that it
// requires: the names of that one are no exports of this one.
const __ttReexports = new WeakMap();
const __ttIsEsmExports = (m) => m !== null && typeof m === 'object' && Boolean(m[__ttEsmMark]);
function __ttReexported(m) {
  let view = __ttReexports.get(m);
  if (!view) __ttReexports.set(m, view = Object.assign(Object.create(null), { default: m, 'module.exports': m }));
  return view;
}
// Vitest reads a name that the namespace does not have from its default.
const __ttReexportsRead = new WeakMap();
function __ttReexportedThrough(m) {
  let view = __ttReexportsRead.get(m);
  if (!view) {
    __ttReexportsRead.set(m, view = __standIn(new Proxy(__ttReexported(m), {
      get: (names, k) => (k in names ? names[k] : m[k]),
      has: (names, k) => k in names || k in m,
    })));
  }
  return view;
}
// (one with a default export of its own is its own namespace)
const __ttReexportsPlain = (m) => !globalThis.__ttJestProject && __ttIsEsmExports(m) && !('default' in m);
globalThis.__ttToESM = (m, cjs) => (cjs && __ttReexportsPlain(m) ? __ttReexportedThrough(m) : __ttInterop(m));
const __ttInterop = (m) => {
  m = __ttJestMockInterop(m);
  return __ttNotObject(m) ? __ttPlainNs(m) : __ttObjectInterop(m);
};
const __ttObjectInterop = (m) => {
  if (__ttToESMAsIs(m)) return m;
  if (m[__ttEsmMark]) return __ttEsmNs(m);
  if (m.__esModule || '__esModule' in m) return __ttToESMBundler(m);
  if (__ttExternalCjs.has(m)) return __ttNodeNs(m);
  if ('default' in m) return m;
  return __ttToESMAddDefault(m);
};
// `__toESM` in a package's bundle: as Node imports in an ES module that Node runs as one
// (`node`: a `.mjs` file or a `"type": "module"` package's) — CommonJS is Node's namespace of it
// (its default the whole `module.exports`); else a bundler's interop, the exports object itself
// with a `default` (a package's CommonJS with its own `default` and no `__esModule` read through
// a view, its own `default` staying what CommonJS code reads).
const __ttNotObject = (m) => m === null || (typeof m !== 'object' && typeof m !== 'function');
// What the automock of a module is made from: under jest a plain value is mocked as itself.
const __ttAutomocked = (m) => (globalThis.__ttJestProject && __ttNotObject(m) ? m : globalThis.__ttToESM(m));
// __ttToESMDep's values taken as they are: primitives, strict mocks and namespaces
const __ttDepAsIs = (m) => !m || __ttNotObject(m) || __ttStrictMocks.has(m) || __ttIsNs(m) || m[__ttEsmMark];
// Under jest a `"type":"module"` package's `_interopRequireDefault` / `__importDefault`
// returns the bundler shape even for an __esModule-marked CJS dep (ts-jest / babel-jest
// semantics: `default` is the dep's own `.default`, not Node's whole-exports-as-default).
// Vitest keeps Node's native rule (turbo-test#428).
const __ttDepJestEsModule = (m) => globalThis.__ttJestProject && m && (m.__esModule || '__esModule' in m);
// Node's namespace of what a module that Node loaded import()s: the same object as for the static
// imports in its bundle
globalThis.__ttNodeImported = (m, cjs) => (cjs && __ttIsEsmExports(m) ? __ttReexported(m) : globalThis.__ttToESMDep(m, true));
globalThis.__ttToESMDep = (m, node) => {
  m = __ttJestMockInterop(m);
  // Node's namespace of a primitive module.exports: the value as default and 'module.exports'
  // (turbo-test#193)
  if (node && __ttNotObject(m)) return { default: m, 'module.exports': m };
  if (__ttDepAsIs(m)) return m;
  if (node && __ttDepJestEsModule(m)) return __ttBundlerEsMod(m);
  if (node) return __ttNodeNs(m);
  return __ttBundlerNs(m);
};
// __ttToESMDep's bundler interop of a package's CommonJS module
function __ttBundlerEsMod(m) { return ('default' in m || m.default !== undefined) ? m : __ttCjsView(m); }
function __ttBundlerDefault(m) { return m.default === m || !__ttExternalCjs.has(m) ? m : __ttCjsView(m); }
function __ttBundlerNs(m) {
  if (m.__esModule || '__esModule' in m) return __ttBundlerEsMod(m);
  if ('default' in m) return __ttBundlerDefault(m);
  try { Object.defineProperty(m, 'default', { value: m, configurable: true }); return m; }
  catch (e) { return __ttCjsView(m); }
}
// Modules (resolved absolute paths) the entry's mock prepass registered for the current file.
// vitest calls a hoisted factory ONCE; the module's own hoisted vi.mock call for such a module
// keeps the prepass registration instead of running the factory a second time. Consumed by
// that call (a later vi.mock/doMock of the module runs normally) and cleared between files.
const __ttPrepassMocks = new Set();
globalThis.__ttPrepassMocks = __ttPrepassMocks;
function __ttPrepassKey(spec) {
  const dir = globalThis.__ttDir || globalThis.__ttEntryDir;
  return (dir && globalThis.__ttResolveSpec(dir, String(spec))) || '\0' + String(spec);
}
// Pending async vi.doMock / jest.doMock factories, by the module's mock-registry key (its
// resolved path, `?query` kept): each is registered once its factory settles, and an import() of
// the module waits for that first (vitest awaits the factory; turbo-test#42 item 6). A later
// mock / unmock of the module drops its entry, so the stale factory never registers.
const __ttDoMockWaits = new Map();
globalThis.__ttDoMockWaits = __ttDoMockWaits;
function __ttDoMockKey(dir, spec) {
  return (__ttDoMockWaits.size && dir && globalThis.__ttResolveSpec(dir, String(spec))) || undefined;
}
// The pending registration an import() of `spec` from `dir` must wait for, if any (the ESM
// loader's import() asks it) ...
globalThis.__ttImportWait = (dir, spec) => {
  // Native import() must materialize the same lazy Jest mock that require() would serve.
  try { __ttJestLazyRun(dir, spec); }
  catch (error) { return Promise.reject(error); }
  const k = __ttDoMockKey(dir, spec);
  return k && __ttDoMockWaits.get(k);
};
// ... and the promise the module-runner's lowered import() chains its require() on:
// Promise.resolve() when nothing is pending, so the timing is unchanged.
// (a module that waits at its top level is loaded before, as a require cannot wait)
globalThis.__ttImportReady = (dir, spec) => {
  const mock = globalThis.__ttImportWait(dir, spec) || __ttMockReady(dir, spec);
  return mock ? mock.then(() => __ttAsyncReady(dir, spec)) : __ttAsyncReady(dir, spec) || Promise.resolve();
};
function __ttAsyncReady(dir, spec) {
  const file = globalThis.__ttAsyncNeed(dir, String(spec));
  return file && globalThis.__ttLoadAsync(file, '');
}
// Register `exports` as the mock of `spec` from `dir` now; false when it cannot be (no loader
// registry yet).
function __ttRegisterMockNow(dir, spec, exports, key) {
  // An error stand-in replaces (never merges into) a module already registered under this
  // isolate; a later working factory for the same spec replaces the stand-in the same way.
  if (__ttMockErrors.has(exports) || __ttMockErrorSpecs.has(key)) {
    __vi().unmock(spec);
    if (__ttMockErrors.has(exports)) __ttMockErrorSpecs.add(key); else __ttMockErrorSpecs.delete(key);
  }
  try { globalThis.__ttRegisterMock(dir, String(spec), exports); return true; } catch (e) { return false; }
}
// An async doMock factory's result: registered once it settles (a rejection registers the
// factory-error stand-in), unless a later mock / unmock of the module came first.
function __ttAwaitDoMock(dir, spec, exports, key, vitest) {
  const k = dir && globalThis.__ttResolveSpec(dir, String(spec));
  if (!k) return false;
  const done = Promise.resolve(exports).then(
    (v) => __ttStrictMock(v, key, String(spec), vitest),
    (e) => __ttFactoryErrorMock(e, vitest),
  ).then((v) => {
    if (__ttDoMockWaits.get(k) !== done) return;
    __ttDoMockWaits.delete(k);
    if (!__ttRegisterMockNow(dir, spec, v, key)) {
      (globalThis.__pendingMocks || (globalThis.__pendingMocks = [])).push({ spec: String(spec), exports: v, vitest, key });
    }
  });
  __ttDoMockWaits.set(k, done);
  return true;
}
const __ttQueueMock = (spec, exports, vitest, key) => {
  (globalThis.__pendingMocks || (globalThis.__pendingMocks = [])).push({ spec: String(spec), exports, vitest, key, made: exports });
};
// __ttMock outside the prepass: the module's lenient-ness, and whether the prepass already
// registered it (true: nothing more to do); this mock supersedes a pending async doMock
// the prepass already registered this mock; a factory-less jest.mock is still registered
// lazily below, so its automock is generated on the first require and goes through the
// onGenerateMock callbacks registered by then, as in jest (#341)
function __ttPrepassDone(spec, factory, vitest, isDoMock, key, dir) {
  if (globalThis.__ttMockPrepass || !__ttMockPrepassed(spec, vitest, key, dir)) return false;
  return vitest || isDoMock || factory !== undefined;
}
function __ttMockPrepassed(spec, vitest, key, dir) {
  if (vitest) __ttLenientMockKeys.delete(key); else __ttLenientMockKeys.add(key);
  if (__ttPrepassMocks.size && __ttPrepassMocks.delete(__ttPrepassKey(spec))) return true;
  // this mock supersedes a still-pending async doMock of the module
  const pending = __ttDoMockKey(dir, spec);
  if (pending) __ttDoMockWaits.delete(pending);
  return false;
}
// `{ spy: true }` in a factory's place; it passes over a file in __mocks__, as in vitest
const __ttSpyMock = () => {};
const __ttIsGenerated = (factory) => factory === undefined || factory === __ttSpyMock;
// vi.mock's second argument is a factory or options; without a factory the mock is generated
function __viMockFactory(given) {
  if (typeof given === 'function') return given;
  return given?.spy ? __ttSpyMock : undefined;
}
// AUTOMOCK: no factory -> auto-generate a mock from the real module (functions -> vi.fn()).
// A real module that fails to load is left unmocked: importing it reports its own error.
// vitest automocks the module's namespace: a package's CommonJS one is Node's (`default`,
// `module.exports` and the names cjs-module-lexer finds; turbo-test#136, #133).
// [false] when the module is left unmocked
function __ttAutomockOf(dir, spec, spy) {
  let actual;
  try {
    // Jest: when a colocated __mocks__/<basename> exists, load it as the mock (turbo-test#341).
    const mp = spy ? null : __ttManualMockPath(dir, spec);
    if (mp) {
      const manual = globalThis.__ttImportActual(globalThis.__dirnameOf(mp), './' + __basename(mp));
      return [true, manual];
    }
    actual = globalThis.__ttImportActual(dir, String(spec));
  }
  catch (e) {
    // left unmocked: nothing is to wait for it, and no earlier mock stays
    if (dir) {
      globalThis.__ttUnmock(dir, String(spec));
      globalThis.__ttRegisterMock(dir, String(spec), undefined);
    }
    return [false];
  }
  // jest passes every mock it generates through its onGenerateMock callbacks, in order (#341);
  // a callback that throws fails the test, as in jest
  if (__ttAutomockGenerator !== __ttAutomockDefaultGen) {
    return [true, __ttAutomockApply(actual, __ttAutomockResolve(dir, String(spec)))];
  }
  const exports = globalThis.__ttGenerateMock(__ttAutomocked(actual), spy, __isBuiltinModule(String(spec)));
  // its own names stay importable on the ESM graph (reading undefined, as vitest's)
  if (__ttExternalCjs.has(actual)) __ttMockNames.set(exports, Object.keys(actual));
  return [true, exports];
}
// An application's import() made while a mock's factory runs gets the mock, as in vitest. The
// factory's own imports get the original: vitest tracks them by async context, and so does the
// frame V8 carries across awaits, as [mock key, whether a module body has started since] (no
// AsyncLocalStorage: a DOM file does not load the backend that has it).
function __ttFactoriesOf(frame) { return frame?.ttFactories || []; }
// (var: timers of the runtime itself can come before this line runs)
var __ttFactoryEntered = false;
function __ttSetFactories(frame, factories) {
  __ttFactoryEntered = true;
  globalThis.__ttFactoryFrameSet({ ...frame, ttFactories: factories });
}
// A callback the factory leaves to a timer or an I/O call is the factory's own code too.
function __ttCaptureFactories(callback) {
  if (!__ttFactoryEntered) return callback;
  const factories = __ttFactoriesOf(globalThis.__ttFactoryFrameGet());
  if (!factories.length) return callback;
  return function (...args) {
    const previous = globalThis.__ttFactoryFrameGet();
    __ttSetFactories(previous, factories);
    try { return callback.apply(this, args); } finally { globalThis.__ttFactoryFrameSet(previous); }
  };
}
function __ttMakingOf(dir, spec, vitest) {
  return vitest && dir ? globalThis.__ttMockMaking(dir, String(spec)) : undefined;
}
// Mark the code run from here on as `key`'s factory; returns the function that ends that.
function __ttEnterFactory(key) {
  if (!key) return () => {};
  const previous = globalThis.__ttFactoryFrameGet();
  __ttSetFactories(previous, [...__ttFactoriesOf(previous), [key, false]]);
  return () => globalThis.__ttFactoryFrameSet(previous);
}
function __ttRunFactory(factory, importOriginal, key) {
  const leave = __ttEnterFactory(key);
  try { return factory(importOriginal); } finally { leave(); }
}
// A module body starts: what it imports is no longer the factory's own.
globalThis.__ttEnterBody = () => {
  const frame = globalThis.__ttFactoryFrameGet();
  __ttSetFactories(frame, __ttFactoriesOf(frame).map(([key]) => [key, true]));
};
// The mocks that the code of each factory waits for at the moment, by the factory's key.
const __ttFactoryWaits = new Map();
function __ttWaitsForAny(key, keys, seen = new Set()) {
  if (seen.has(key)) return false;
  seen.add(key);
  return (__ttFactoryWaits.get(key) || []).some((next) => keys.includes(next) || __ttWaitsForAny(next, keys, seen));
}
const __ttFactoryKeys = () => __ttFactoriesOf(globalThis.__ttFactoryFrameGet()).map(([key]) => key);
// Record that the running factories wait for `key`; returns the function that ends that.
function __ttFactoriesWait(key) {
  const keys = __ttFactoryKeys();
  for (const one of keys) __ttFactoryWaits.set(one, [...(__ttFactoryWaits.get(one) || []), key]);
  return () => {
    for (const one of keys) {
      const waits = __ttFactoryWaits.get(one) || [];
      __ttFactoryWaits.set(one, waits.toSpliced(waits.indexOf(key), 1));
    }
  };
}
// How the running code relates to `key`'s factory: its 'own' code, a module 'body' it loaded, or
// 'outside'. A factory that already waits for the running one counts its imports as its own: they
// get the original, which is how vitest ends a ring of factories.
globalThis.__ttFactoryUse = (key) => {
  const uses = __ttFactoriesOf(globalThis.__ttFactoryFrameGet()).filter(([made]) => made === key);
  if (uses.some(([, body]) => !body)) return 'own';
  // (the import that started a factory can come from the factory asked for)
  if (__ttWaitsForAny(key, __ttFactoryKeys().filter((running) => running !== key))) return 'own';
  return uses.length ? 'body' : 'outside';
};
// The imports waiting for a mock. Each ends when its key settles, or when the deadline passes: it
// is a timer of the runtime's own, so a loop with nothing else left reaches it at once.
const __ttMockWaiters = new Map();
// The async factories by mock key: the promise of each, and whether it has settled.
const __ttAsyncFactories = new Map();
function __ttWatchFactory(key, made) {
  if (key && made instanceof Promise) {
    const state = { made, finished: false };
    __ttAsyncFactories.set(key, state);
    const finish = async () => {
      if (__ttAsyncFactories.get(key) === state) await __ttRegisterFinished(key, made);
      state.finished = true;
    };
    state.done = made.then(finish, finish);
  }
  return made;
}
// The mocks whose factory waits for the first import, as every factory does in vitest: it reads a
// variable of the file, which is not there before the file runs. By mock key.
const __ttDeferredMocks = new Map();
function __ttDeferMock(mock) {
  __ttDeferredMocks.set(mock.making, mock);
  if (__ttMockWaiters.has(mock.making)) __ttStartDeferred(mock.making);
}
// Run the deferred factory of `key`, and those its factory waits for. Not in the prepass, nor before
// the file runs, unless a static import needs it (`now`): its variables are not there yet, and a
// waiting factory can wait on.
function __ttStartDeferred(key, now, seen = new Set()) {
  if (__ttInPrepass() || seen.has(key)) return;
  seen.add(key);
  __ttRunDeferredOf(key, now);
  for (const next of __ttFactoryWaits.get(key) || []) __ttStartDeferred(next, now, seen);
}
function __ttRunDeferredOf(key, now) {
  const mock = __ttDeferredMocks.get(key);
  if (!mock || !(now || __ttScopeBound(mock.file))) return;
  __ttDeferredMocks.delete(key);
  __ttRunDeferred(mock);
}
// Whether the file waits for one of the factories `keys`, before it runs.
let __ttNeededNow = [];
const __ttIsNeeded = (keys) => __ttNeededNow.some((key) => keys.includes(key) || __ttWaitsForAny(key, keys));
function __ttRunDeferred({ spec, factory, dir, key, making, file }) {
  // (as a doMock's: what it throws now is final)
  const [, made] = __ttFactoryExports(spec, factory, true, true, dir);
  if (typeof made?.then !== 'function') return __ttRegisterMockNow(dir, spec, __ttStrictMock(made, key, spec, true), key);
  __ttQueueMock(spec, made, true, key);
  globalThis.__pendingMocks.at(-1).early = { dir, making, mock: { spec, factory, dir, key, making, file } };
}
// A kept isolate runs its setup files once, where vitest runs them for every file: the factories
// they left for later are left for later again in each file.
let __ttSetupFactories = [];
globalThis.__ttCaptureSetupFactories = () => {
  const running = (globalThis.__pendingMocks || []).filter((m) => m.early).map(({ early }) => early.mock || early);
  __ttSetupFactories = [...running, ...__ttDeferredMocks.values()].map((mock) => ({ ...mock, setup: true }));
};
globalThis.__ttRestoreSetupFactories = () => {
  for (const mock of __ttSetupFactories) {
    __ttDeferredMocks.set(mock.making, mock);
    globalThis.__ttMockMaking(mock.dir, mock.spec);
  }
};
// A later mock or unmock of the module takes the place of a factory that has not finished.
function __ttForgetFactory(dir, spec) {
  if (!__ttDeferredMocks.size && !__ttAsyncFactories.size) return;
  const key = dir && globalThis.__ttResolveSpec(dir, String(spec));
  __ttDeferredMocks.delete(key);
  __ttAsyncFactories.delete(key);
  globalThis.__pendingMocks = (globalThis.__pendingMocks || []).filter((m) => m.early?.making !== key);
}
let __ttBodyTimeout; // of the test that started last; none while the file loads
let __ttBodyStart = 0;
// How long a wait for a mock may take from now: to just before the test's own timeout, so that the
// test sees the outcome. What an import() waits for ends before it does (`steps` before the end).
function __ttMockWaitLimit(steps) {
  const limit = Number(__ttBodyTimeout);
  if (!(limit > 0 && limit < Infinity)) return 30000 - 500 * steps;
  const step = Math.min(50, limit / 20) * steps;
  const left = __ttBodyStart + limit - __loop.now - step;
  return left > 0 ? left : limit - step;
}
// A factory still running keeps its mock in the making after the prepass: an import of the module
// must not get the original.
globalThis.__ttFactoryRunning = (key) => __ttDeferredMocks.has(key) || __ttAsyncFactories.get(key)?.finished === false;
// Register a mock of the prepass, or one an import waits for, as soon as its factory has finished,
// out of the queue.
async function __ttRegisterFinished(key, made) {
  const queue = globalThis.__pendingMocks || [];
  const at = queue.findIndex((m) => m.made === made && (m.early || __ttMockWaiters.has(key)));
  if (at < 0) return;
  const [pending] = queue.splice(at, 1);
  await __ttSettlePendingMock(pending);
  if (__ttDeferredMocks.has(key)) return;
  globalThis.__ttRegisterMock(pending.early?.dir || __ttMockDir(), pending.early ? pending.spec : key, pending.exports);
}
// The original modules being loaded right now, each as the factories whose code loads it.
const __ttLoads = [];
let __ttFlushing = false; // the hoisted factories are being started
// Deadlines that passed while other code had the thread: loading a module runs the loop from
// inside, so a wait can come to its end there before the factory it waits for has had its turn.
let __ttHeldDeadlines = [];
function __ttDeadlineHeld(keys) {
  const load = __ttLoads.at(-1);
  if (load) return !load.some((key) => keys.includes(key));
  return __ttFlushing;
}
function __ttReleaseDeadlines() {
  if (__ttFlushing || __ttLoads.length) return;
  const held = __ttHeldDeadlines;
  __ttHeldDeadlines = [];
  for (const start of held) start();
}
function __ttLoadOriginal(dir, spec) {
  __ttLoads.push(__ttFactoryKeys());
  try { return globalThis.__ttToESM(globalThis.__ttImportActual(dir, String(spec), globalThis.__ttCallerFile() || globalThis.__ttFile)); }
  finally { __ttLoads.pop(); __ttReleaseDeadlines(); }
}
// The original for a factory (or a test). The mocks being made that it imports come first, but for
// those of the factories that wait for this one.
function __ttOriginal(dir, spec) {
  const wait = __ttWaitBelow(dir, String(spec));
  return wait ? wait.then(() => __ttLoadOriginal(dir, spec)) : Promise.resolve(__ttLoadOriginal(dir, spec));
}
function __ttWaitBelow(dir, spec) {
  const below = globalThis.__ttMocksBelow(dir, spec).filter((key) => globalThis.__ttFactoryUse(key) !== 'own');
  return below.length ? Promise.all(below.map((key) => globalThis.__ttMockWait(key))).then(() => false) : null;
}
// import() of a module with a top-level await at or below it (async_modules.rs). A load ends for the
// others when it is over, also when it has failed: they look again.
const __ttAsyncLoads = new Map();
let __ttAsyncLoadId = 0;
// The exports of the module when it is the target and vi.resetModules has dropped it since: the
// import() that waits for it still gets it, and later ones a new one.
async function __ttAsyncBody(load, [file, body, module], target) {
  try { await body; } catch (error) { globalThis.__ttAsyncDone(load, file, error); throw error; }
  const kept = globalThis.__ttAsyncDone(load, file);
  return kept || file !== target ? undefined : globalThis.__ttToESM(module.exports);
}
globalThis.__ttLoadAsync = async (target, referrer) => {
  const load = ++__ttAsyncLoadId;
  let over;
  __ttAsyncLoads.set(load, new Promise((done) => { over = done; }));
  // No body runs inside the import() itself, as in Vitest: one that a mock's factory makes would run
  // the factories of the mocks it asks for before it is known who waits for whom.
  await null;
  try {
    for (;;) {
      const step = globalThis.__ttAsyncStep(load, target, referrer);
      if (step === undefined) return;
      const dropped = await (typeof step === 'number' ? __ttAsyncLoads.get(step) : __ttAsyncBody(load, step, target));
      if (dropped) return dropped;
    }
  } finally { globalThis.__ttAsyncEnd(load); __ttAsyncLoads.delete(load); over(); }
};
// The names of a module's exports before its body runs. The body then defines them anew, or gives
// the module another object, which these read.
globalThis.__ttDeclareExports = (module, names) => {
  const early = module.exports;
  const define = (name, how) => Object.defineProperty(early, name, { configurable: true, ...how });
  define('__esModule', { value: true });
  for (const name of names) {
    define(name, {
      enumerable: true,
      get: () => (module.exports === early ? undefined : module.exports[name]),
      set: (value) => define(name, { value, enumerable: true, writable: true }),
    });
  }
};
globalThis.__ttMocksBelowWait = (file) => __ttWaitBelow(globalThis.__dirnameOf(file), file);
// The waits not over yet. One that a factory's code makes ends before the import() that waits for
// this factory does, so the import() sees what comes of it; first of all one for the factory's own
// mock, which can only end so.
const __ttOpenWaits = new Set();
function __ttWaitTime(keys, key) {
  if (keys.includes(key)) return __ttMockWaitLimit(0) * 0.6;
  return __ttMockWaitLimit(keys.length ? 2 : 1);
}
// The import() of `key` starts to wait: the waits it depends on, from before, get its limit.
function __ttHurryWaits(key) {
  const end = __loop.now + __ttMockWaitLimit(1);
  for (const wait of __ttOpenWaits) {
    if (wait.end > end && wait.keys.some((one) => one === key || __ttWaitsForAny(key, [one]))) wait.start();
  }
}
globalThis.__ttMockWait = (key, now = false) => new Promise((done) => {
  const keys = __ttFactoryKeys();
  const over = __ttFactoriesWait(key);
  let timer;
  const wait = { keys };
  const end = (expired) => { __ttOpenWaits.delete(wait); over(); __realTimers.clearTimeout(timer); done(expired); };
  const expire = () => { if (__ttDeadlineHeld(keys)) __ttHeldDeadlines.push(wait.start); else end(true); };
  wait.start = () => {
    if (!__ttOpenWaits.has(wait)) return;
    __realTimers.clearTimeout(timer);
    const time = __ttWaitTime(keys, key);
    wait.end = __loop.now + time;
    timer = __realTimers.setTimeout(expire, time);
  };
  __ttOpenWaits.add(wait);
  wait.start();
  __ttMockWaiters.set(key, [...(__ttMockWaiters.get(key) || []), () => end(false)]);
  if (!keys.length) __ttHurryWaits(key);
  const state = __ttAsyncFactories.get(key);
  if (state?.finished) __ttRegisterFinished(key, state.made);
  __ttStartDeferred(key, now || __ttIsNeeded(keys));
});
// The wait of a load that is no import(): none while the hoisted factories are being started.
globalThis.__ttMockNow = (key) => (__ttFlushing || __ttInPrepass() ? undefined : globalThis.__ttMockWait(key, true));
// What an import() that became a require waits for, if anything.
function __ttMockReady(dir, spec) {
  if (!__ttDeferredMocks.size && !__ttAsyncFactories.size) return undefined;
  const key = globalThis.__ttResolveSpec(dir, String(spec));
  if (!globalThis.__ttFactoryRunning(key)) return __ttWaitBelow(dir, String(spec));
  const use = globalThis.__ttFactoryUse(key);
  if (use === 'own') return undefined;
  return globalThis.__ttMockWait(key).then((expired) => { if (expired && use === 'outside') throw __ttNeverCame(key, dir); });
}
const __ttNeverCame = (key, from) => new Error(`[turbo-test] import() of ${key} from ${from} waited for its vi.mock factory, which never finished`);
globalThis.__ttMockSettled = (key) => {
  const waiting = __ttMockWaiters.get(key) || [];
  __ttMockWaiters.delete(key);
  for (const wake of waiting) wake();
};
function __ttFactoryThrew(e, { spec, factory, vitest, isDoMock, dir, making, importOriginal }) {
  if (making && __ttTooSoon(e)) return __ttDeferHoisted(spec, factory, dir, making);
  // The entry's mock prepass (__ttMockPrepass) runs factories outside the module's scope; a
  // throw there is not registered — the module's own vi.mock call re-runs it in scope.
  // Until then an import of the module gets the original instead of waiting for it.
  if (globalThis.__ttMockPrepass) {
    if (making) globalThis.__ttRegisterMock(dir, String(spec), undefined);
    return [false];
  }
  // a hoisted call's factory reading a binding not initialised yet runs on first import
  // (turbo-test#205); any other throw registers the error stand-in now
  const lazy = !isDoMock && __ttMayRunLater(e, factory);
  return [true, lazy ? __ttLazyFactoryMock(() => __ttRunFactory(factory, importOriginal, making), vitest) : __ttFactoryErrorMock(e, vitest)];
}
const __ttTooSoon = (e) => __ttInPrepass() && __ttEarlyReads.has(e);
const __ttMayRunLater = (e, factory) => e instanceof ReferenceError && typeof factory === 'function';
// The prepass marks the factories that read a variable of the file at once: they are not even tried
// before the file runs, so each still runs once.
const __ttLateFactories = new WeakSet();
globalThis.__ttLateFactory = (factory) => { __ttLateFactories.add(factory); return factory; };
function __ttDeferHoisted(spec, factory, dir, making) {
  __ttPrepassMocks.add(__ttPrepassKey(spec)); // the file's own call leaves it alone
  __ttDeferMock({ spec: String(spec), factory, dir, making, key: __ttMockKey(spec), file: __ttScopeFile });
  return [false];
}
// In the file's own call an async factory can still come before a `let`: once more after the
// file has run, when all its variables are there.
function __ttOnceMore(made, run) {
  if (!(made instanceof Promise) || __ttInPrepass()) return made;
  return made.catch((e) => { if (!__ttIsTooEarly(e)) throw e; return run(); });
}
// the factory's mock: [false] when nothing is registered
function __ttFactoryExports(spec, factory, vitest, isDoMock, dir) {
  // vitest passes `importOriginal` (a fn returning the real module, as a Promise) as the
  // factory's first arg — `vi.mock('x', async (importOriginal) => ({...await importOriginal(), y}))`.
  const importOriginal = () => __ttOriginal(dir, spec);
  const making = __ttMakingOf(dir, spec, vitest);
  // ours, outside the try: an error here is the runtime's, not the factory's
  const leave = __ttEnterFactory(making);
  try {
    let made = typeof factory === 'function' ? factory(importOriginal) : factory;
    if (!isDoMock) made = __ttOnceMore(made, () => __ttRunFactory(factory, importOriginal, making));
    return [true, __ttWatchFactory(making, made)];
  }
  catch (e) { return __ttFactoryThrew(e, { spec, factory, vitest, isDoMock, dir, making, importOriginal }); }
  finally { leave(); }
}
function __ttMockMake(spec, factory, vitest, isDoMock, dir) {
  __ttForgetFactory(dir, spec);
  const late = __ttLateFactories.has(factory) && __ttInPrepass() && __ttMakingOf(dir, spec, vitest);
  if (late) return __ttDeferHoisted(spec, factory, dir, late);
  return __ttIsGenerated(factory) ? __ttAutomockOf(dir, spec, factory === __ttSpyMock) : __ttFactoryExports(spec, factory, vitest, isDoMock, dir);
}
// The calling module's dir: the module-runner's __ttDir, else (ESM graph, where modules have
// none) the entry file's dir, so a runtime vi.doMock registers immediately and a later import()
// of the module sees it.
function __ttMockDir() { return globalThis.__ttDir || globalThis.__ttEntryDir; }
function __ttMockKey(spec) { return (globalThis.__ttDir || '') + '\0' + String(spec); }
function __ttMock(spec, factory, vitest, isDoMock, options) {
  const key = __ttMockKey(spec);
  const dir = __ttMockDir();
  // jest.mock(spec, factory, { virtual: true }): skip resolution; keyed by the raw spec + dir
  // (turbo-test#308). Jest-only; vi.mock has no such option. Virtual registrations take their
  // own path and don't need the automock mark below.
  if (__ttIsVirtualMock(vitest, options, dir, spec)) return __ttVirtualMockEntry(spec, factory, isDoMock, dir);
  if (__ttPrepassDefer(spec, factory, vitest, isDoMock, key, dir)) return;
  __ttMockApply(spec, factory, vitest, isDoMock, key, dir);
}
// The entry's mock prepass registers every hoisted mock before any factory runs, as jest and
// vitest do (turbo-test#430): a factory's requireActual / importActual / importOriginal then
// loads the real module with the file's other mocks in place, whichever order the calls are
// in. Each call is queued and listed in the lazy map (so a require of its module runs it
// first, from __mkRequire); __ttPrepassFlush runs the rest in order once all are queued.
const __ttPrepassQueue = [];
function __ttInPrepass() { return !!(globalThis.__ttMockPrepass || globalThis.__ttNoLazyJestMock); }
function __ttPrepassDefer(spec, factory, vitest, isDoMock, key, dir) {
  if (isDoMock || !__ttInPrepass()) return false;
  const lazyKey = __ttJestLazyKey(dir, spec);
  const entry = { lazyKey, done: false, run: () => __ttMockApply(spec, factory, vitest, false, key, dir) };
  // a later mock of the same module replaces an earlier one
  const prev = __ttJestLazy.get(lazyKey);
  if (prev && prev.run) prev.done = true;
  __ttJestLazy.set(lazyKey, entry);
  __ttPrepassQueue.push(entry);
  return true;
}
function __ttPrepassRun(entry) {
  if (entry.done) return;
  entry.done = true;
  if (__ttJestLazy.get(entry.lazyKey) === entry) __ttJestLazy.delete(entry.lazyKey);
  // (a call that throws leaves its module to the file's own call, as before)
  try { entry.run(); } catch (e) {}
}
globalThis.__ttPrepassFlush = () => {
  __ttFlushing = true;
  try { for (const e of __ttPrepassQueue.splice(0)) __ttPrepassRun(e); }
  finally { __ttFlushing = false; __ttReleaseDeadlines(); }
};
function __ttMockApply(spec, factory, vitest, isDoMock, key, dir) {
  // jest automock (turbo-test#184): record this spec as explicitly handled so the automock
  // bypass does NOT re-mock it on require. Resolution may fail (non-existent spec from a
  // prepass): we still fall through to normal mock logic.
  __ttAutomockMark(dir, spec);
  __ttMarkMockKind(dir, spec, factory);
  if (__ttPrepassDone(spec, factory, vitest, isDoMock, key, dir)) return;
  // jest 30: `jest.mock(spec, factory)` defers the factory to the module's first require
  // (turbo-test#275). `vi.mock` keeps its eager hoist-time semantics.
  if (__ttJestLazyRegister(spec, factory, vitest, isDoMock, dir, key)) return;
  const [ok, made] = __ttMockMake(spec, factory, vitest, isDoMock, dir);
  if (ok) __ttMockRegister(spec, factory, vitest, isDoMock, dir, key, made);
}
// jest.mock(spec, factory, { virtual: true }): a mock keyed by the raw spec + caller's dir, so
// `require('non-existent')` returns the factory's exports without ever resolving the spec
// (turbo-test#308). Both jest.mock and jest.doMock defer factories to the first module load.
let __ttVirtualFactories, __ttVirtualLoaded, __ttVirtualBaseline, __ttVirtualScopes;
function __ttVirtualRegister(dir, spec, exports) {
  if (globalThis.__ttRegisterVirtualMock && dir) {
    globalThis.__ttRegisterVirtualMock(String(dir), String(spec), exports);
  }
}
// Known Node builtin spellings identify the same CJS mock; unknown node: names stay literal.
function __ttVirtualBuiltinSpec(spec) {
  return spec.startsWith('node:') && spec in globalThis.__nodeBuiltins ? spec.slice(5) : spec;
}
function __ttVirtualPath(dir, spec) {
  spec = __ttVirtualBuiltinSpec(spec);
  if (spec[0] !== '.') return spec;
  const out = [];
  for (const seg of ((dir || '') + '/' + spec).split('/')) {
    if (seg === '..') out.pop();
    else if (seg && seg !== '.') out.push(seg);
  }
  return '/' + out.join('/');
}
function __ttVirtualKey(dir, spec) {
  return '\0virtual:' + __ttVirtualPath(dir, String(spec));
}
function __ttIsVirtualMock(vitest, options, dir, spec) {
  if (vitest) return false;
  return options?.virtual === true || !!__ttVirtualFactories?.has(__ttVirtualKey(dir, spec));
}
function __ttVirtualMockEntry(spec, factory, isDoMock, dir) {
  if (globalThis.__ttMockPrepass) return;
  __ttVirtualMock(spec, factory, isDoMock, dir, __ttVirtualKey(dir, spec));
}
function __ttVirtualFactory(factory, previous) {
  return factory === undefined ? previous?.factory : factory;
}
function __ttVirtualMock(spec, factory, isDoMock, dir, key) {
  __ttLenientMockKeys.add(key);
  __ttVirtualFactories ||= new Map();
  const previous = __ttVirtualFactories.get(key);
  const entry = { spec: String(spec), factory: __ttVirtualFactory(factory, previous), dir, key, virtual: true };
  __ttVirtualFactories.set(key, entry);
  if (previous?.hasDormant) __ttVirtualRestoreDormant(previous, entry);
  // Re-registering a factory changes the next cache miss, not an already loaded instance.
  if (!__ttVirtualLoaded?.has(key)) __ttJestLazy.set(key, entry);
}
function __ttVirtualRestoreDormant(previous, entry) {
  __ttVirtualLoaded ||= new Map();
  __ttVirtualLoaded.set(entry.key, previous.dormant);
  __ttVirtualRegister(entry.dir, entry.spec, previous.dormant);
}
function __ttVirtualFinalize(entry) {
  const [ok, made] = __ttMockMake(entry.spec, entry.factory, false, true, entry.dir);
  if (!ok) return;
  if (__ttMockErrors.has(made)) {
    __ttJestLazy.set(entry.key, entry);
    throw __ttMockErrors.get(made);
  }
  const value = __ttStrictMock(made, entry.key, entry.spec, false);
  __ttVirtualLoaded ||= new Map();
  __ttVirtualLoaded.set(entry.key, value);
  __ttVirtualRegister(entry.dir, entry.spec, value);
}
function __ttVirtualDisable(dir, spec) {
  const key = __ttVirtualKey(dir, spec), entry = __ttVirtualFactories?.get(key);
  if (entry) {
    entry.disabled = true;
    if (__ttVirtualLoaded?.has(key)) {
      entry.hasDormant = true;
      entry.dormant = __ttVirtualLoaded.get(key);
    }
  }
  __ttVirtualLoaded?.delete(key);
  __ttJestLazy.delete(key);
}
function __ttVirtualShouldQueue(key, entry) {
  return !entry.disabled && !__ttVirtualLoaded?.has(key);
}
function __ttVirtualRequeue() {
  for (const [key, entry] of __ttJestLazy) if (entry.virtual) __ttJestLazy.delete(key);
  if (!__ttVirtualFactories) return;
  for (const [key, entry] of __ttVirtualFactories) {
    if (__ttVirtualShouldQueue(key, entry)) __ttJestLazy.set(key, entry);
  }
}
function __ttVirtualDropDormant() {
  if (!__ttVirtualFactories) return;
  for (const entry of __ttVirtualFactories.values()) {
    delete entry.dormant;
    delete entry.hasDormant;
  }
}
function __ttJestResetModules() {
  if (globalThis.__ttResetModules) globalThis.__ttResetModules(true);
  __ttVirtualLoaded = undefined;
  __ttVirtualDropDormant();
  __ttVirtualRequeue();
  globalThis.__ttJestEsmResetModules?.();
  return __jestApi;
}
function __ttVirtualEnterScope() {
  (__ttVirtualScopes ||= []).push(__ttVirtualLoaded);
  __ttVirtualLoaded = __ttVirtualLoaded && new Map(__ttVirtualLoaded);
  globalThis.__ttJestEsmSaveModuleScope?.();
}
function __ttVirtualForgetDisabled() {
  if (!__ttVirtualFactories) return;
  for (const entry of __ttVirtualFactories.values()) {
    if (entry.disabled) globalThis.__ttUnmock?.(entry.dir, entry.spec);
  }
}
function __ttVirtualLeaveScope() {
  __ttVirtualLoaded = __ttVirtualScopes?.pop();
  __ttVirtualRequeue();
  __ttVirtualForgetDisabled();
  globalThis.__ttJestEsmRestoreModuleScope?.();
}
function __ttVirtualCloneRecords(records) {
  return records && new Map([...records].map(([key, entry]) => [key, { ...entry }]));
}
globalThis.__ttCaptureVirtualMockBaseline = () => {
  __ttVirtualBaseline = __ttVirtualFactories && {
    factories: __ttVirtualCloneRecords(__ttVirtualFactories),
    loaded: __ttVirtualLoaded && new Map(__ttVirtualLoaded),
  };
};
function __ttVirtualResetForNextFile() {
  __ttVirtualFactories = __ttVirtualCloneRecords(__ttVirtualBaseline?.factories);
  __ttVirtualLoaded = __ttVirtualBaseline?.loaded && new Map(__ttVirtualBaseline.loaded);
  __ttVirtualScopes = undefined;
  __ttVirtualRequeue();
}
function __ttResetModuleMockStateForNextFile() {
  if (__ttVirtualFactories || __ttVirtualBaseline || __ttVirtualScopes?.length) __ttVirtualResetForNextFile();
  globalThis.__ttJestEsmResetForNextFile?.();
}
// jest 30's lazy `jest.mock(spec, factory)`: the factory runs on the module's first require,
// closing over bindings the test file has by then initialised (turbo-test#275). The prepass
// runs factories outside the module's scope, so the prepass form is a no-op — the module's own
// `jest.mock` call does the registration below. `vi.mock`, `jest.doMock` (runtime), and
// `jest.mock(spec)` without a factory (automock) keep the eager path.
const __ttJestLazy = new Map();
globalThis.__ttJestLazy = __ttJestLazy;
function __ttJestLazyKey(dir, spec) {
  return (dir && globalThis.__ttResolveSpec(dir, String(spec))) || '\0' + String(spec);
}
function __ttJestLazyEligible(factory, vitest, isDoMock) {
  // a factory-less jest.mock is lazy too: its automock is generated on the first require, so
  // onGenerateMock callbacks registered after the (hoisted) call shape it, as in jest (#341)
  if (vitest || isDoMock || (typeof factory !== 'function' && factory !== undefined)) return false;
  // Both prepasses (the esbuild-MR one via __ttMockPrepass, and the untransformed ESM-graph
  // one via __ttNoLazyJestMock) run factories eagerly so the mock is in place before module
  // imports resolve: jest 30 lazy semantics only kick in from the module's own body call,
  // where the module's bindings exist.
  return !(globalThis.__ttMockPrepass || globalThis.__ttNoLazyJestMock);
}
function __ttJestLazyRegister(spec, factory, vitest, isDoMock, dir, key) {
  if (!__ttJestLazyEligible(factory, vitest, isDoMock)) return false;
  __ttLenientMockKeys.add(key);
  __ttJestLazy.set(__ttJestLazyKey(dir, spec), { spec: String(spec), factory, dir, key });
  if (globalThis.__ttRegisterMock && dir) {
    try { globalThis.__ttRegisterMock(dir, String(spec), {}); } catch (e) {}
  }
  return true;
}
function __ttJestLazyFind(dir, spec) {
  const regular = __ttJestLazyKey(dir, spec);
  const entry = __ttJestLazy.get(regular);
  if (entry) return [regular, entry];
  const virtual = __ttVirtualKey(dir, spec);
  return [virtual, __ttJestLazy.get(virtual)];
}
function __ttJestLazyFinalize(entry) {
  if (entry.virtual) return __ttVirtualFinalize(entry);
  const [ok, made] = __ttMockMake(entry.spec, entry.factory, false, false, entry.dir);
  if (ok) __ttMockRegister(entry.spec, entry.factory, false, false, entry.dir, entry.key, made);
}
function __ttJestLazyRun(dir, spec) {
  if (!__ttJestLazy.size) return;
  const [k, entry] = __ttJestLazyFind(dir, spec);
  if (!entry) return;
  // a prepass mock still queued (turbo-test#430)
  if (entry.run) return __ttPrepassRun(entry);
  __ttJestLazy.delete(k);
  __ttJestLazyFinalize(entry);
}
globalThis.__ttJestLazyRun = __ttJestLazyRun;
const __ttAwaitOwnMock = (...mock) => !globalThis.__ttMockPrepass && globalThis.__ttRegisterMock && __ttAwaitDoMock(...mock);
// Async (Promise) factory branch of __ttMockRegister: a doMock (not hoisted: it applies to
// later imports) waits on its own; a hoisted vi.mock is awaited by the loader's resolve + drain.
function __ttRegisterAsyncMock(spec, factory, vitest, isDoMock, dir, key, exports) {
  if (isDoMock && __ttAwaitOwnMock(dir, spec, exports, key, vitest)) return;
  __ttQueueMock(spec, exports, vitest, key);
  const making = __ttInPrepass() && exports instanceof Promise && __ttMakingOf(dir, spec, vitest);
  if (!making) return;
  globalThis.__pendingMocks.at(-1).early = { spec: String(spec), factory, dir, making, key, file: __ttScopeFile };
  __ttPrepassMocks.add(__ttPrepassKey(spec));
}
// __ttMock's registration of the made mock
function __ttTryRegisterNow(dir, spec, exports, key) {
  return globalThis.__ttRegisterMock && dir && __ttRegisterMockNow(dir, spec, exports, key);
}
function __ttMockRegister(spec, factory, vitest, isDoMock, dir, key, exports) {
  // Sync factory: register IMMEDIATELY in the calling module's dir (vi.mock is hoisted above
  // the module's consumer requires, so the mock is in place before they load — and the factory
  // ran in THIS module's scope, so it shares the test's bindings). Async (Promise) factory:
  // queue for __resolvePendingMocks (run_entry_mocks prepass / drain).
  if (globalThis.__ttMockPrepass) __ttPrepassMocks.add(__ttPrepassKey(spec));
  if (exports && typeof exports.then === 'function') return __ttRegisterAsyncMock(spec, factory, vitest, isDoMock, dir, key, exports);
  const final = !__ttIsGenerated(factory) ? __ttStrictMock(exports, key, String(spec), vitest) : exports;
  if (__ttTryRegisterNow(dir, spec, final, key)) return;
  __ttQueueMock(spec, final, vitest, key);
}
// vi.dynamicImportSettled (vitest's waitForImportsToResolve): wait a macrotask on the real
// clock (vitest's safe timers, so fake timers do not hold it), then for every import() still
// pending — the loader's import() hook tracks them — and again until none is left.
const __ttPendingImports = new Set();
// The import() of a module in a package's bundle (esm_cjs.rs), whose id is `importer`. The load
// starts in a later job, as in Node: what calls import() goes on first, and an importer that is
// still running is there when the module asks for it.
globalThis.__ttImportFrom = async (importer, specifier, options) =>
  globalThis.__ttNativeImport(importer, `${specifier}`, { __proto__: null, ...options?.with });
// (kept as they are: a handler of ours would hide a rejected one that the test does not handle)
globalThis.__ttTrackImport = (p) => { __ttPendingImports.add(p); };
async function __ttImportsSettled() {
  await new Promise((resolve) => __scheduleInternal(resolve, 0));
  if (!__ttPendingImports.size) return;
  const pending = [...__ttPendingImports];
  __ttPendingImports.clear();
  await Promise.allSettled(pending);
  return __ttImportsSettled();
}
// vi.waitFor / vi.waitUntil (turbo-test#174): vitest's, polling on the real clock (its safe
// timers); under fake timers each check first advances them by the interval. A timeout's error
// carries the stack of the call (`copyStackTrace` from a STACK_TRACE_ERROR made there).
const __copyStackTrace = (target, source) => {
  if (source.stack !== undefined) target.stack = source.stack.replace(source.message, () => target.message);
  return target;
};
function __waitFor(callback, options = {}) {
  const { setTimeout, setInterval, clearTimeout, clearInterval } = __realTimers;
  const { interval = 50, timeout = 1e3 } = typeof options === 'number' ? { timeout: options } : (options || {});
  const STACK_TRACE_ERROR = new Error('STACK_TRACE_ERROR');
  return new Promise((resolve, reject) => {
    let lastError;
    let promiseStatus = 'idle';
    let timeoutId;
    let intervalId;
    const onResolve = (result) => {
      if (timeoutId) clearTimeout(timeoutId);
      if (intervalId) clearInterval(intervalId);
      resolve(result);
    };
    const handleTimeout = () => {
      if (intervalId) clearInterval(intervalId);
      let error = lastError;
      if (!error) error = __copyStackTrace(new Error('Timed out in waitFor!'), STACK_TRACE_ERROR);
      reject(error);
    };
    const checkCallback = () => {
      if (__loop.fake) __loop.advance(interval);
      if (promiseStatus === 'pending') return;
      try {
        const result = callback();
        if (result !== null && typeof result === 'object' && typeof result.then === 'function') {
          promiseStatus = 'pending';
          result.then((value) => { promiseStatus = 'resolved'; onResolve(value); },
            (error) => { promiseStatus = 'rejected'; lastError = error; });
        } else {
          onResolve(result);
          return true;
        }
      } catch (error) {
        lastError = error;
      }
    };
    if (checkCallback() === true) return;
    timeoutId = setTimeout(handleTimeout, timeout);
    intervalId = setInterval(checkCallback, interval);
  });
}
function __waitUntil(callback, options = {}) {
  const { setTimeout, setInterval, clearTimeout, clearInterval } = __realTimers;
  const { interval = 50, timeout = 1e3 } = typeof options === 'number' ? { timeout: options } : (options || {});
  const STACK_TRACE_ERROR = new Error('STACK_TRACE_ERROR');
  return new Promise((resolve, reject) => {
    let promiseStatus = 'idle';
    let timeoutId;
    let intervalId;
    const onReject = (error) => {
      if (intervalId) clearInterval(intervalId);
      if (!error) error = __copyStackTrace(new Error('Timed out in waitUntil!'), STACK_TRACE_ERROR);
      reject(error);
    };
    const onResolve = (result) => {
      if (!result) return;
      if (timeoutId) clearTimeout(timeoutId);
      if (intervalId) clearInterval(intervalId);
      resolve(result);
      return true;
    };
    const checkCallback = () => {
      if (__loop.fake) __loop.advance(interval);
      if (promiseStatus === 'pending') return;
      try {
        const result = callback();
        if (result !== null && typeof result === 'object' && typeof result.then === 'function') {
          promiseStatus = 'pending';
          result.then((value) => { promiseStatus = 'resolved'; onResolve(value); },
            (error) => { promiseStatus = 'rejected'; onReject(error); });
        } else {
          return onResolve(result);
        }
      } catch (error) {
        onReject(error);
      }
    };
    if (checkCallback() === true) return;
    timeoutId = setTimeout(onReject, timeout);
    intervalId = setInterval(checkCallback, interval);
  });
}
// vitest's argument check of vi.doMock / vi.doUnmock
function __viPath(name, path) {
  if (typeof path !== 'string') throw new TypeError(`vi.${name}() expects a string path, but received a ${typeof path}`);
}
function __spyCheckTarget(obj) {
  if (obj == null) throw new Error('The vi.spyOn() function could not find an object to spy upon. The first argument must be defined.');
  if (typeof obj !== 'object' && typeof obj !== 'function') throw new Error('Vitest cannot spy on a primitive value.');
}
// a registered ESM-graph namespace's own export (not an accessor spy)
function __spyIsNs(nsRaw, key, accessor) {
  try { return !accessor && typeof key === 'string' && __ttNsInfo.has(__ttNsTarget(nsRaw)) && key in nsRaw; } catch (e) { return false; }
}
function __spyCheckHas(obj, key, desc) {
  let has = !!desc;
  if (!has) { try { has = key in obj; } catch (e) { has = true; } }
  if (!has) throw new Error(`The property "${String(key)}" is not defined on the ${typeof obj}.`);
}
// [the access type spied on, whether a getter holding a function is spied through]
function __spyAccess(accessor, desc) {
  const accessType = accessor || 'value';
  if (accessType === 'value' && desc && desc.value == null && desc.get) return ['get', true];
  return [accessType, false];
}
// the spied-on value: the namespace's export, the descriptor's value / accessor, or the property
function __spyOriginal(isNs, nsRaw, obj, key, desc, accessType) {
  if (isNs) return globalThis.__ttR(nsRaw, key);
  if (desc) {
    const original = desc[accessType];
    return original == null && accessType === 'value' ? obj[key] : original;
  }
  if (accessType !== 'value') return () => obj[key];
  return obj[key];
}
// A spyable target: a function, or an accessor whose current value is nullish (so spying
// installs one). Anything else is a TypeError for the caller.
function __viSpyOnCheck(originalImpl, accessType, original) {
  if (typeof originalImpl === 'function') return;
  if (accessType !== 'value' && original == null) return;
  throw new Error(`vi.spyOn() can only spy on a function. Received ${typeof originalImpl}.`);
}
// @vitest/spy's spyOn: `accessor` 'get' / 'set' spies on an accessor; a getter holding a
// function (a live re-export) is spied through it; the original descriptor comes back on
// restore (a method found on a prototype is deleted from the object again)
function __viUnmockClear(spec) {
  if (globalThis.__pendingMocks) globalThis.__pendingMocks = globalThis.__pendingMocks.filter((m) => m.spec !== String(spec));
  const pending = __ttDoMockKey(globalThis.__ttDir || globalThis.__ttEntryDir, spec);
  if (pending) __ttDoMockWaits.delete(pending);
  __ttForgetFactory(globalThis.__ttDir || globalThis.__ttEntryDir, spec);
}
function __viUnmock(spec) {
  __viUnmockClear(spec);
  const dir = globalThis.__ttDir || globalThis.__ttEntryDir || globalThis.__cwd;
  __ttJestLazy.delete(__ttJestLazyKey(dir, spec));
  __ttVirtualDisable(dir, spec);
  if (globalThis.__ttUnmock && dir) { try { globalThis.__ttUnmock(dir, String(spec)); } catch (e) {} }
  // jest automock (turbo-test#184): a `jest.unmock(spec)` opts the module out of automock.
  if (globalThis.__ttAutomockMark) globalThis.__ttAutomockMark(dir, spec);
  __ttMockedKeys.delete(__ttSpecKey(dir, spec));
  __ttGeneratedMockKeys.delete(__ttSpecKey(dir, spec));
}
function __viSpyLookup(obj, key, accessor) {
  __spyCheckTarget(obj);
  const nsRaw = typeof obj === 'object' ? __ttNsRaw.get(obj) || obj : obj;
  const isNs = __spyIsNs(nsRaw, key, accessor);
  const found = isNs ? undefined : __mockDescriptor(obj, key);
  const [descObj, desc] = found || [];
  __spyCheckHas(obj, key, desc);
  const [accessType, ssr] = __spyAccess(accessor, desc);
  const original = __spyOriginal(isNs, nsRaw, obj, key, desc, accessType);
  const originalImpl = ssr && original ? original.call(obj) : original;
  return { nsRaw, isNs, descObj, desc, accessType, ssr, original, originalImpl };
}
function __viSpyReassign(obj, key, isNs, desc, accessType, cb) {
  if (isNs) { globalThis.__ttNsSet(obj, key, cb); return; }
  const d = Object.assign({}, desc || { configurable: true, writable: true });
  delete d.value;
  if (accessType !== 'value') delete d.writable;
  d[accessType] = cb;
  Object.defineProperty(obj, key, d);
}
// @vitest/spy's spyOn: `accessor` 'get' / 'set' spies on an accessor; a getter holding a
// function (a live re-export) is spied through it; the original descriptor comes back on
// restore (a method found on a prototype is deleted from the object again)
function __jestSpyImplementation(original) {
  'use strict';
  return function (...args) { return Reflect.apply(original, this, args); };
}
function __viSpyOn(obj, key, accessor, jestMode = false) {
  const { isNs, descObj, desc, accessType, ssr, original, originalImpl } = __viSpyLookup(obj, key, accessor);
  __viSpyOnCheck(originalImpl, accessType, original);
  if (__vi().isMockFunction(originalImpl)) return originalImpl;
  const reassign = (cb) => __viSpyReassign(obj, key, isNs, desc, accessType, cb);
  const restore = () => {
    if (!isNs && descObj !== obj) Reflect.deleteProperty(obj, key);
    else if (!isNs && desc && !original) Object.defineProperty(obj, key, desc);
    else reassign(original);
  };
  const s = makeSpy(undefined, { original: originalImpl, restore, keepName: !jestMode, jest: jestMode });
  if (jestMode) s.mockImplementation(__jestSpyImplementation(originalImpl));
  reassign(ssr ? () => s : s);
  return __trackSpy(s);
}
globalThis.vi = {
  // a mock given a mock is that mock (vitest)
  fn: (impl) => (impl != null && __vi().isMockFunction(impl) ? impl : __trackSpy(makeSpy(impl, { resetTo: impl }))),
  // @vitest/spy's spyOn: `accessor` 'get' / 'set' spies on an accessor; a getter holding a
  // function (a live re-export) is spied through it; the original descriptor comes back on
  // restore (a method found on a prototype is deleted from the object again)
  spyOn: (obj, key, accessor) => __viSpyOn(obj, key, accessor),
  // Record (specifier, evaluated-exports) into a queue the native loader drains after the
  // module runs, registering the mock keyed by the resolved absolute path. The factory runs
  // here, in the calling module's scope (so closures over setup-file vars work).
  mock: (spec, factory) => __ttMock(spec, __viMockFactory(factory), true),
  unmock: (spec) => __viUnmock(spec),
  // vitest's: a string path or a TypeError; the result disposes the mock (`using`)
  doMock: (spec, factory) => {
    __viPath('doMock', spec);
    __ttMock(spec, __viMockFactory(factory), true, true);
    const r = {}, dir = __ttMockDir();
    if (Symbol.dispose) r[Symbol.dispose] = () => __ttInDir(dir, () => __vi().unmock(spec));
    return r;
  },
  doUnmock: (spec) => { __viPath('doUnmock', spec); __vi().unmock(spec); },
  dynamicImportSettled: () => __ttImportsSettled(),
  clearAllMocks: () => { __eachSpy((s) => s.mockClear()); return __vi(); },
  resetAllMocks: () => { __eachSpy((s) => s.mockReset()); return __vi(); },
  // vitest 4: puts back what vi.spyOn replaced (each once); vi.fn() mocks keep their state
  restoreAllMocks: () => {
    for (const restore of __mockRestores) restore();
    __mockRestores.clear();
    return __vi();
  },
  // the global's own descriptor comes back on unstubAllGlobals (none: it is deleted)
  stubGlobal: (k, v) => {
    const m = globalThis.__stubbedGlobals || (globalThis.__stubbedGlobals = new Map());
    if (!m.has(k)) m.set(k, Object.getOwnPropertyDescriptor(globalThis, k));
    Object.defineProperty(globalThis, k, { value: v, writable: true, configurable: true, enumerable: true });
    return __vi();
  },
  // import.meta.env (process.env): a string, DEV / PROD / SSR as '1' / '', undefined deletes
  stubEnv: (k, v) => {
    const env = globalThis.process.env;
    const m = globalThis.__stubbedEnvs || (globalThis.__stubbedEnvs = new Map());
    if (!m.has(k)) m.set(k, env[k]);
    if (v === undefined) delete env[k];
    else if (__ttMetaBool.includes(k)) env[k] = v ? '1' : '';
    else env[k] = String(v);
    return __vi();
  },
  isMockFunction: (f) => typeof f === 'function' && f._isMockFunction === true,
  // fake timers
  // a fresh fake clock at the current Date or `config.now` (vitest installs a new sinon clock;
  // the previous one's timers are dropped with it), faking `config.toFake` (default: every
  // timer function, Date, performance, process.hrtime). The fake set carries `.clock`, so
  // @testing-library's jestFakeTimersAreEnabled() drives jest.advanceTimersByTime().
  // the config's `fakeTimers` (test.fakeTimers / vi.setConfig) with `cfg` over it (turbo-test#180)
  useFakeTimers: (cfg) => { __installFake(cfg ? Object.assign({}, __ttConfig.fakeTimers, cfg) : __ttConfig.fakeTimers); return __vi(); },
  useRealTimers: () => { __uninstallFake(); return __vi(); },
  isFakeTimers: () => __loop.fake,
  setSystemTime: (t) => {
    const ms = t instanceof __loop.RealDate ? t.getTime()
      : typeof t === 'number' ? t : new __loop.RealDate(t).getTime();
    // the fake clock keeps its time: timers stay due relative to it (sinon's setSystemTime)
    __loop.systemTime = ms - __loop.fnow;
    // vitest fakes Date on setSystemTime even without useFakeTimers — install the fake Date so
    // `new Date()` / Date.now() reflect the set time (timer faking stays separate). Under fake
    // timers whose `toFake` leaves Date out, Date stays real.
    if (!__loop.fake || __loop.faked.has('Date')) __installFakeDate();
    if (!__loop.fake) __loop.dateMocked = true;
    __v5SyncTemporalClock();
    return __vi();
  },
  // the fake clock's time, the time vi.setSystemTime mocked Date to without fake timers, or null
  getMockedSystemTime: () => (__loop.fake || __loop.dateMocked ? new __loop.RealDate(__loop.systemTime + __loop.fnow) : null),
  waitFor: (fn, opts) => __waitFor(fn, opts),
  waitUntil: (fn, opts) => __waitUntil(fn, opts),
  // each throws vitest's error without fake timers (turbo-test#171; the async ones reject)
  advanceTimersByTime: (ms) => { __checkFake(); __loop.advance(ms); return __vi(); },
  advanceTimersByTimeAsync: async (ms) => { __checkFake(); await __loop.advanceAsync(ms); return __vi(); },
  advanceTimersToNextTimer: () => { __checkFake(); __loop.toNext(); return __vi(); },
  advanceTimersToNextFrame: () => { __checkFake(); __loop.toFrame(); return __vi(); },
  runAllTimers: () => { __checkFake(); __loop.runAll(); return __vi(); },
  runAllTimersAsync: async () => { __checkFake(); await __loop.runAllAsync(); return __vi(); },
  runOnlyPendingTimers: () => { __checkFake(); __loop.runOnlyPending(); return __vi(); },
  runOnlyPendingTimersAsync: async () => { __checkFake(); await __loop.runOnlyPendingAsync(); return __vi(); },
  advanceTimersToNextTimerAsync: async () => { __checkFake(); await __loop.toNextAsync(); return __vi(); },
  // process.nextTick / queueMicrotask are not faked (vitest's default): nothing to run
  runAllTicks: () => { __checkFake(); __loop.drainFakeJobs(); return __vi(); },
  getTimerCount: () => { __checkFake(); return __fakeTimerCount(); },
  clearAllTimers: () => { __loop.dropFake(); return __vi(); },
  // the real clock, also under fake timers or a mocked Date (turbo-test#179)
  getRealSystemTime: () => __loop.realNow(),
  // sinon's tick modes (turbo-test#179): 'manual' (the default), 'nextTimerAsync' (each real
  // macrotask fires the next fake timer), 'interval' (a real interval moves the clock by `delta`)
  setTimerTickMode: (mode, delta) => {
    __checkFake();
    if (mode === 'manual') __setTickMode('manual');
    else if (mode === 'nextTimerAsync') __setTickMode('nextAsync');
    else if (mode === 'interval') __setTickMode('interval', delta);
    else throw new Error(`Invalid tick mode: ${mode}`);
    return __vi();
  },
  // a helper whose frames vitest leaves out of an error's location (turbo-test#179): it runs `fn`
  // with the call's `this` and a thenable result is awaited by a new promise
  defineHelper: (fn) => function __VITEST_HELPER__(...args) {
    const result = fn.apply(this, args);
    if (result && typeof result === 'object' && typeof result.then === 'function') return (async function __VITEST_HELPER__() { return await result; })();
    return result;
  },
  // the automocker on a value (turbo-test#179): a deep copy whose functions are mocks returning
  // undefined (arrays emptied) or, with `{ spy: true }`, the value itself with its functions
  // replaced by spies calling the originals
  mockObject: (value, options) => (options && options.spy ? __autospy(value, 0, new WeakMap()) : __automock(value, 0)),
  // a type helper: the value itself
  mocked: (item) => item,
  // vi.hoisted must return the SAME value in the mock-prepass and the entry module (the mock
  // closure and the test share it). Cache by call-index: the prepass fills the cache, then the
  // entry (index reset to 0) hits it — so `const x = vi.hoisted(...)` is one object everywhere.
  hoisted: (f) => {
    if (typeof f !== 'function') throw new TypeError(`"vi.hoisted" factory value must be function, received "${f === null ? 'null' : typeof f}"`);
    const cache = globalThis.__hoistedCache || (globalThis.__hoistedCache = []);
    const i = globalThis.__hoistedIdx || 0;
    globalThis.__hoistedIdx = i + 1;
    if (i < cache.length) return cache[i];
    const v = f();
    cache[i] = v;
    return v;
  },
  // a vite id with a query (?raw, ?url) rejects when it fails, as vitest does
  importActual: (p) => { try { return __ttOriginal(__ttMockDir(), p); } catch (e) { return Promise.reject(e); } },
  importMock: __viImportMock,
  unstubAllEnvs: () => {
    const m = globalThis.__stubbedEnvs;
    if (m) { m.forEach((val, k) => { if (val === undefined) delete globalThis.process.env[k]; else globalThis.process.env[k] = val; }); m.clear(); }
    return __vi();
  },
  unstubAllGlobals: () => {
    const m = globalThis.__stubbedGlobals;
    if (m) { m.forEach((d, k) => { if (d) Object.defineProperty(globalThis, k, d); else Reflect.deleteProperty(globalThis, k); }); m.clear(); }
    return __vi();
  },
  resetModules: () => { if (globalThis.__ttResetModules) globalThis.__ttResetModules(); return __vi(); },
  // vitest's runtime config (turbo-test#179, #180): setConfig assigns over it (the first call
  // keeps a copy), resetConfig puts that copy back. `fakeTimers` is what vi.useFakeTimers reads.
  setConfig: (config) => {
    if (!__ttConfigSaved) __ttConfigSaved = Object.assign({}, __ttConfig);
    Object.assign(__ttConfig, config);
  },
  resetConfig: () => {
    if (__ttConfigSaved) Object.assign(__ttConfig, __ttConfigSaved);
  },
};

// A path given to these belongs to the module that makes the call, which can be a helper of the test
// file: vitest finds it in the stack too. The frames of the runtime itself have no file.
// (a bundle in the cache, TURBO_NO_MR, holds the code of many modules)
const __ttBundleFile = /[\\/]esb-[0-9a-f]{16}\.mjs$/;
globalThis.__ttCallerFile = () => {
  const { prepareStackTrace, stackTraceLimit } = Error;
  let files;
  try {
    Error.stackTraceLimit = 20;
    Error.prepareStackTrace = (error, sites) => sites.map((site) => site.getFileName());
    files = new Error().stack;
  } finally { Object.assign(Error, { prepareStackTrace, stackTraceLimit }); }
  const file = Array.isArray(files) && files.find((name) => name && __nodeBuiltins.path.isAbsolute(name));
  return file && !__ttBundleFile.test(file) ? file : undefined;
};
// `call` with relative paths that belong to the folder `dir`
function __ttInDir(dir, call) {
  const before = globalThis.__ttDir;
  globalThis.__ttDir = dir;
  try { return call(); } finally { globalThis.__ttDir = before; }
}
const __ttFromCaller = (call) => (...args) => {
  const file = globalThis.__ttCallerFile(), dir = file && __nodeBuiltins.path.dirname(file);
  if (!dir || dir === __ttMockDir()) return call(...args);
  return __ttInDir(dir, () => call(...args));
};
for (const name of ['importActual', 'importMock', 'doMock', 'doUnmock']) globalThis.vi[name] = __ttFromCaller(globalThis.vi[name]);

// ---- legacy decorator + emitDecoratorMetadata helpers ----
// The oxc decorator-metadata transform emits `babelHelpers.decorate / decorateParam /
// decorateMetadata(...)` (External helper mode). Provide them with standard tslib semantics so
// NestJS/Mongoose decorators (`@Injectable`, `@Prop`, `@Controller`) run. No Reflect.metadata
// polyfill: such projects depend on the real `reflect-metadata`, which their import graph
// (`@nestjs/common`) loads before any decorator runs. A partial polyfill would trip
// reflect-metadata's "already installed" guard, leaving it missing methods (getOwnMetadataKeys
// etc.). `decorateMetadata` no-ops cleanly when Reflect.metadata is absent (non-Nest projects).
globalThis.babelHelpers = globalThis.babelHelpers || {};
// Non-Reflect fallback for babelHelpers.decorate: apply each decorator in reverse, picking the
// member / class / parameter shape based on `c` (arguments.length).
function __babelDecorateFallback(decorators, target, key, r, c) {
  for (var i = decorators.length - 1; i >= 0; i--) {
    var d = decorators[i];
    if (d) r = (c < 3 ? d(r) : c > 3 ? d(target, key, r) : d(target, key)) || r;
  }
  return r;
}
globalThis.babelHelpers.decorate = function (decorators, target, key, desc) {
  var c = arguments.length,
    r = c < 3 ? target : desc === null ? (desc = Object.getOwnPropertyDescriptor(target, key)) : desc;
  if (typeof Reflect === 'object' && typeof Reflect.decorate === 'function') {
    r = Reflect.decorate(decorators, target, key, desc);
  } else {
    r = __babelDecorateFallback(decorators, target, key, r, c);
  }
  return c > 3 && r && Object.defineProperty(target, key, r), r;
};
globalThis.babelHelpers.decorateParam = function (paramIndex, decorator) {
  return function (target, key) { decorator(target, key, paramIndex); };
};
globalThis.babelHelpers.decorateMetadata = function (metadataKey, metadataValue) {
  if (typeof Reflect === 'object' && typeof Reflect.metadata === 'function') {
    return Reflect.metadata(metadataKey, metadataValue);
  }
};

/* __TT_VITEST_V5__ */
/* __TT_VITEST_BENCH__ */

// ---- jest compatibility shim ----
// jest.useFakeTimers(config) as jest-environment's modern fake timers (turbo-test#181): jest
// fakes every timer API but those in `doNotFake`, stops runAllTimers after `timerLimit` (100000)
// timers, and `advanceTimers` (true, or ms per real ms) moves the clock with real time.
// `legacyFakeTimers` approximates jest's legacy timers: Date, performance and hrtime stay real
// and runAllImmediates works.
let __jestLegacy = false;
const __jestSeed = Math.floor(Math.random() * 0xffffffff) - 0x80000000;
// a jest config's fakeTimers (turbo-test#186): the defaults of every jest.useFakeTimers (its
// argument over them), and with `enableGlobally: true` fake timers before the test file loads
let __jestTimerDefaults = {};
function __jestApplyConfig(ft) {
  __jestTimerDefaults = ft && typeof ft === 'object' ? ft : {};
  if (__jestTimerDefaults.enableGlobally === true) __jestInstallFake();
}
function __jestFakeSkip(legacy, c) {
  if (legacy) return new Set(['Date', 'performance', 'hrtime', 'Intl']);
  return new Set(Array.isArray(c.doNotFake) ? c.doNotFake : []);
}
function __jestInstallFake(cfg) {
  const c = Object.assign({}, __jestTimerDefaults, cfg);
  const legacy = c.legacyFakeTimers === true;
  const skip = __jestFakeSkip(legacy, c);
  const delta = typeof c.advanceTimers === 'number' ? c.advanceTimers : undefined;
  __installFake({
    now: legacy ? undefined : c.now,
    toFake: __TO_FAKE.concat(legacy ? ['nextTick'] : ['nextTick', 'queueMicrotask']).filter((k) => !skip.has(k)),
    loopLimit: c.timerLimit || 100000,
    shouldAdvanceTime: !legacy && (c.advanceTimers === true || delta !== undefined),
    advanceTimeDelta: delta,
  });
  __jestLegacy = legacy;
  __jestFakeJobs(legacy);
}
// jest's legacy runOnlyPendingTimers: the timers set by now, and none that they set
function __jestLegacyPending() {
  for (const t of __loop.fmacro.slice().sort(__byDue)) if (__loop.fmacro.includes(t)) __fireFake(t);
}
// jest's _checkFakeTimers: a warning, not vitest's error
function __jestCheckFake() {
  if (__loop.fake) return true;
  const stack = String(new Error().stack || '').split('\n').slice(2).join('\n');
  globalThis.console.warn(`A function to advance timers was called but the timers APIs are not replaced with fake timers. Call \`jest.useFakeTimers()\` in this test file or enable fake timers for all tests by setting 'fakeTimers': {'enableGlobally': true} in Jest configuration file.\nStack Trace:\n${stack}`);
  return false;
}

// jest-mock's whenCalledWith (turbo-test#185) on a vi mock `fn`: the first call installs a
// dispatcher as the implementation (the one it replaces becomes the fall-through, and so does a
// later mockImplementation); each call whose arguments equal a branch's matchers
// ([iterableEquality], asymmetric matchers too) runs the earliest such branch with a queued once,
// else the last-registered one with an implementation, else the fall-through (a spy's original).
// mockReset drops every branch, resets each sub-mock and (as jest-mock does) the implementation.
function __jestWhenPick(branches, args) {
  const matching = branches.filter((b) => __equals(b.matchers, args, [__iterableEquality]));
  const once = matching.find((b) => b.sub[__mockConfigKey].once.length > 0);
  if (once) return once.sub;
  for (let i = matching.length - 1; i >= 0; i--) if (matching[i].sub[__mockConfigKey].impl !== undefined) return matching[i].sub;
  return undefined;
}
function __jestWhen(fn) {
  'use strict';
  // Jest invokes constructor implementations on the mock receiver, including arrows.
  fn[__mockConfigKey].jestConstructor = true;
  if (fn.whenCalledWith) return fn; // a spyOn of an already-spied method returns the same mock
  const config = fn[__mockConfigKey];
  const branches = [];
  let fallback;
  let reset = false; // jest-mock's reset drops the implementation: a reset spy no longer calls through
  const dispatcher = function (...args) {
    const target = __jestWhenPick(branches, args) || fallback || (reset ? undefined : config.original);
    return target ? target.apply(this, args) : undefined;
  };
  const { mockImplementation, mockReset, withImplementation } = fn;
  fn.mockImplementation = (f) => { if (config.impl === dispatcher) fallback = f; else mockImplementation(f); return fn; };
  fn.getMockImplementation = () => (config.impl === dispatcher ? fallback : config.impl);
  fn.withImplementation = (implementation, callback) => {
    const result = withImplementation(implementation, callback);
    if (result === fn) return undefined;
    return result && typeof result.then === 'function' ? result.then(() => undefined) : result;
  };
  fn.mockReset = () => {
    for (const b of branches.splice(0)) b.sub.mockReset();
    fallback = undefined;
    mockReset();
    // jest 30 (turbo-test#254), unlike vitest's back-to-vi.fn(impl): jest.fn(impl) and a spy
    // return undefined until a new implementation is set
    reset = true;
    config.impl = dispatcher;
    return fn;
  };
  fn.whenCalledWith = (...matchers) => {
    if (config.impl !== dispatcher) { fallback = config.impl; config.impl = dispatcher; }
    const sub = __jestCreateMock();
    branches.push({ matchers, sub });
    return sub;
  };
  return fn;
}

function __jestCreateMock(impl) { return __jestWhen(__trackSpy(makeSpy(impl, { jest: true }))); }

// Jest's `jest` global maps onto the same machinery as `vi` (drop-in for jest projects, e.g.
// NestJS backends using ts-jest). Most methods are identical; the jest-only ones (sync
// requireActual/requireMock, isolateModules, setTimeout) are bridged here. Type-only members
// (jest.Mock, jest.Mocked, jest.SpyInstance, ...) are erased by the transform — no runtime needed.
// Defined unconditionally: it doesn't touch vitest behavior (vitest suites never reference `jest`).
// Native Jest ESM mocks have their own lazy factories and namespace cache. They never
// replace CommonJS exports; only the exports supplied by the factory are ESM bindings.
const __ttJestEsmFactories = new Map();
const __ttJestEsmNamespaces = new Map();
let __ttJestEsmBaseline;
const __ttJestEsmScopes = [];
function __ttJestEsmRegistryKey(dir, spec) {
  return globalThis.__ttJestEsmKey(String(dir), String(spec)) || __ttVirtualKey(dir, spec);
}
function __ttJestEsmRegister(spec, factory, options) {
  if (typeof factory !== 'function') throw new TypeError('`unstable_mockModule` must be passed a mock factory');
  const dir = __ttMockDir();
  const resolved = globalThis.__ttJestEsmKey(String(dir), String(spec));
  if (!resolved && !options?.virtual) throw globalThis.__ttModuleNotFound(String(spec), dir);
  __ttJestEsmFactories.set(resolved || __ttVirtualKey(dir, spec), { factory, enabled: true });
  return __jestApi;
}
function __ttJestEsmUnmock(spec) {
  const key = __ttJestEsmRegistryKey(__ttMockDir(), spec);
  const previous = __ttJestEsmFactories.get(key);
  if (previous) __ttJestEsmFactories.set(key, { ...previous, enabled: false });
  return __jestApi;
}
const __ttJestEsmEdges = new Map();
function __ttJestEsmMaterialize(key) {
  const record = __ttJestEsmFactories.get(key);
  if (__ttJestEsmNamespaces.has(key)) return __ttJestEsmNamespaces.get(key);
  const pending = Promise.resolve().then(() => record.factory()).then(exports => {
    const cacheKey = __ttJestEsmNamespaces.get(key) === pending ? key : undefined;
    return globalThis.__ttJestEsmNamespace(cacheKey, exports, Object.keys(exports));
  });
  __ttJestEsmNamespaces.set(key, pending);
  pending.catch(() => { if (__ttJestEsmNamespaces.get(key) === pending) __ttJestEsmNamespaces.delete(key); });
  return pending;
}
function __ttJestEsmCollect(dir, spec, seen, needed) {
  const key = __ttJestEsmRegistryKey(dir, spec);
  if (seen.has(key)) return;
  seen.add(key);
  if (__ttJestEsmFactories.get(key)?.enabled) { needed.push(key); return; }
  const edges = globalThis.__ttJestEsmDependencies(dir, spec, __ttJestEsmEdges.get(key));
  if (edges === null) return;
  __ttJestEsmEdges.set(key, edges || []);
  for (const [from, child] of __ttJestEsmEdges.get(key)) __ttJestEsmCollect(from, child, seen, needed);
}
globalThis.__ttJestEsmRegisteredKey = (dir, spec) => {
  const key = __ttJestEsmRegistryKey(dir, spec);
  return __ttJestEsmFactories.get(key)?.enabled ? key : undefined;
};
globalThis.__ttJestEsmImport = (dir, spec) => {
  if (!__ttJestEsmFactories.size) return undefined;
  const key = __ttJestEsmRegistryKey(dir, spec);
  if (__ttJestEsmFactories.get(key)?.enabled) return __ttJestEsmMaterialize(key);
  if (![...__ttJestEsmFactories.values()].some(record => record.enabled)) return undefined;
  const needed = [];
  __ttJestEsmCollect(dir, spec, new Set(), needed);
  if (!needed.length) return undefined;
  return Promise.all(needed.map(__ttJestEsmMaterialize)).then(() => globalThis.__ttJestEsmLoad(dir, spec));
};
// A TypeScript import-star view differs from Vitest interop: marked modules retain
// identity, while an unmarked module's default is the entire CommonJS export value.
function __ttJestImportStarBinding(mod, key) {
  const descriptor = Object.getOwnPropertyDescriptor(mod, key);
  const live = { enumerable: true, get: () => mod[key] };
  if (!descriptor) return live;
  if ('get' in descriptor) return mod.__esModule ? descriptor : live;
  return descriptor.writable || descriptor.configurable ? live : descriptor;
}
function __ttJestImportStar(mod) {
  if (mod && mod.__esModule) return mod;
  const namespace = {};
  if (mod != null) {
    for (const key of Object.getOwnPropertyNames(mod)) {
      if (key !== 'default') Object.defineProperty(namespace, key, __ttJestImportStarBinding(mod, key));
    }
  }
  Object.defineProperty(namespace, 'default', { enumerable: true, value: mod });
  return namespace;
}

// TypeScript's explicit esModuleInterop:false CommonJS import resolves to raw require().
globalThis.__ttJestCjsRawImport = (dir, spec) => Promise.resolve()
  .then(() => globalThis.__ttImportReady(dir, spec))
  .then(() => globalThis.__nativeRequire(dir, spec));
globalThis.__ttJestCjsImport = (dir, spec) => Promise.resolve()
  .then(() => globalThis.__ttImportReady(dir, spec))
  .then(() => __ttJestImportStar(globalThis.__nativeRequire(dir, spec)));
globalThis.__ttJestEsmSaveModuleScope = () => {
  __ttJestEsmScopes.push(new Map(__ttJestEsmNamespaces));
  globalThis.__ttJestEsmCache('saveScope');
};
globalThis.__ttJestEsmRestoreModuleScope = () => {
  const saved = __ttJestEsmScopes.pop();
  if (!saved) return;
  __ttJestEsmNamespaces.clear();
  for (const [key, namespace] of saved) __ttJestEsmNamespaces.set(key, namespace);
  globalThis.__ttJestEsmCache('restoreScope');
};
globalThis.__ttJestEsmResetModules = () => {
  __ttJestEsmNamespaces.clear(); __ttJestEsmEdges.clear();
  globalThis.__ttJestEsmCache('reset');
};
globalThis.__ttCaptureJestEsmMockBaseline = () => {
  globalThis.__ttJestEsmCache('capture');
  __ttJestEsmBaseline = { factories: new Map(__ttJestEsmFactories), namespaces: new Map(__ttJestEsmNamespaces) };
};
globalThis.__ttJestEsmResetForNextFile = () => {
  __ttJestEsmScopes.length = 0;
  globalThis.__ttJestEsmCache('restore');
  __ttJestEsmEdges.clear();
  __ttJestEsmFactories.clear(); __ttJestEsmNamespaces.clear();
  if (!__ttJestEsmBaseline) return;
  for (const [key, record] of __ttJestEsmBaseline.factories) __ttJestEsmFactories.set(key, record);
  for (const [key, namespace] of __ttJestEsmBaseline.namespaces) __ttJestEsmNamespaces.set(key, namespace);
};

const __jestApi = globalThis.jest = {
  fn: __jestCreateMock,
  spyOn: (obj, key, accessType) => __jestWhen(__viSpyOn(obj, key, accessType, true)),
  mock: (spec, factory, options) => __ttMock(spec, factory, false, false, options),
  unmock: (spec) => __vi().unmock(spec),
  doMock: (spec, factory, options) => __ttMock(spec, factory, false, true, options),
  dontMock: (spec) => __vi().unmock(spec),
  // jest's other module-registry members, on the same machinery (turbo-test#179): setMock is a
  // doMock of the given exports, unstable_mockModule / unstable_unmockModule the ESM forms,
  // deepUnmock an unmock, createMockFromModule the automock of the real module
  deepUnmock: (spec) => { __vi().unmock(spec); return __jestApi; },
  setMock: (spec, exports) => { __ttMock(spec, () => exports, false, true); return __jestApi; },
  unstable_mockModule: __ttJestEsmRegister,
  unstable_unmockModule: __ttJestEsmUnmock,
  createMockFromModule: (spec) => __automock(__jestApi.requireActual(spec)),
  // jest automock (turbo-test#184): when enabled, `require('./x')` of a local module that
  // has not been explicitly mocked / unmocked returns a generated mock of its real exports.
  // Jest 30 adds the shorter aliases `autoMockOn` / `autoMockOff`. `onGenerateMock(factory)`
  // replaces the default generator (`vi.mockObject(exports)`).
  enableAutomock: () => { __ttAutomockOn = true; return __jestApi; },
  disableAutomock: () => { __ttAutomockOn = false; return __jestApi; },
  autoMockOn: () => { __ttAutomockOn = true; return __jestApi; },
  autoMockOff: () => { __ttAutomockOn = false; return __jestApi; },
  onGenerateMock: (factory) => {
    if (typeof factory === 'function') {
      const prev = __ttAutomockGenerator;
      __ttAutomockGenerator = (path, exports) => factory(path, prev(path, exports));
    }
    return __jestApi;
  },
  // the run's seed (jest: a 32-bit integer, one per run) and whether the file's environment is gone
  getSeed: () => __jestSeed,
  isEnvironmentTornDown: () => false,
  mocked: (item) => __vi().mocked(item),
  clearAllMocks: () => { __vi().clearAllMocks(); return __jestApi; },
  resetAllMocks: () => { __vi().resetAllMocks(); return __jestApi; },
  restoreAllMocks: () => { __vi().restoreAllMocks(); return __jestApi; },
  isMockFunction: (f) => __vi().isMockFunction(f),
  // jest.requireActual / requireMock are SYNCHRONOUS (return the module, not a Promise) —
  // unlike vi.importActual. Bridge to the native sync loader directly.
  requireActual: (p) => globalThis.__ttImportActual(globalThis.__ttDir || globalThis.__ttEntryDir, String(p)),
  requireMock: (p) => __ttRequireMock(p),
  // jest.isolateModules(fn): run `fn` with a fresh module registry. Approximate with a
  // resetModules around the (sync) callback — enough for the common "re-require with new env".
  isolateModules: (fn) => { globalThis.__ttSaveModules(true); __ttVirtualEnterScope(); try { fn(); } finally { globalThis.__ttRestoreModules(); __ttVirtualLeaveScope(); } },
  isolateModulesAsync: async (fn) => { globalThis.__ttSaveModules(true); __ttVirtualEnterScope(); try { await fn(); } finally { globalThis.__ttRestoreModules(); __ttVirtualLeaveScope(); } },
  resetModules: __ttJestResetModules,
  // timers (turbo-test#181): jest's modern fake timers. useFakeTimers reads jest's options
  // (`now`, `doNotFake`, `timerLimit` (100000), `advanceTimers: true | ms`, `legacyFakeTimers`);
  // vitest's toFake / loopLimit mean nothing to it. Without fake timers each advance function
  // warns as jest does and does nothing; they return undefined.
  useFakeTimers: (cfg) => { __jestInstallFake(cfg); return __jestApi; },
  useRealTimers: () => { __uninstallFake(); __jestLegacy = false; return __jestApi; },
  setSystemTime: (t) => { if (__jestCheckFake()) __vi().setSystemTime(t === undefined ? __loop.realNow() : t); },
  getRealSystemTime: () => __loop.realNow(),
  now: () => (__loop.fake ? __loop.systemTime + __loop.fnow : __loop.realNow()),
  advanceTimersByTime: (ms) => { if (__jestCheckFake()) __loop.advance(ms); },
  advanceTimersByTimeAsync: async (ms) => { if (__jestCheckFake()) await __loop.advanceAsync(ms); },
  advanceTimersToNextTimer: (steps) => { if (__jestCheckFake()) for (let i = steps === undefined ? 1 : steps; i > 0 && __fakeTimerCount(); i--) __loop.toNext(); },
  advanceTimersToNextTimerAsync: async (steps) => { if (__jestCheckFake()) for (let i = steps === undefined ? 1 : steps; i > 0 && __fakeTimerCount(); i--) await __loop.toNextAsync(); },
  advanceTimersToNextFrame: () => { if (__jestCheckFake()) __loop.toFrame(); },
  runAllTimers: () => { if (__jestCheckFake()) __loop.runAll(); },
  runAllTimersAsync: async () => { if (__jestCheckFake()) await __loop.runAllAsync(); },
  runOnlyPendingTimers: () => { if (__jestCheckFake()) (__jestLegacy ? __jestLegacyPending : __loop.runOnlyPending)(); },
  runOnlyPendingTimersAsync: async () => { if (__jestCheckFake()) await __loop.runOnlyPendingAsync(); },
  runAllTicks: () => { if (__jestCheckFake()) __loop.drainFakeJobs(); },
  // legacy fake timers only (jest's TypeError under the modern ones)
  runAllImmediates: () => {
    if (!__jestLegacy) throw new TypeError('`jest.runAllImmediates()` is only available when using legacy fake timers.');
    for (const t of __loop.fmacro.filter((x) => x.immediate).sort(__byDue)) if (__loop.fmacro.includes(t)) { __clearTimer(t.id); try { t.cb(); } catch (e) { __reportUncaught(e); } }
  },
  clearAllTimers: () => { __loop.dropFake(!__loop.legacyJobs); },
  getTimerCount: () => (__jestCheckFake() ? __fakeTimerCount() : 0),
  // `{ mode: 'manual' | 'nextAsync' | 'interval', delta }`
  setTimerTickMode: (o) => {
    if (__jestCheckFake()) __setTickMode(o && o.mode, o && o.delta);
    return __jestApi;
  },
  // jest.setTimeout(ms) and jest.retryTimes(n): per-file overrides (turbo-test#273), cleared
  // in __ttResetForNextFile. jest 30 ignores a non-number argument.
  setTimeout: (ms) => { if (typeof ms === 'number' && ms >= 0) globalThis.__TT_JEST_TIMEOUT = ms; return __jestApi; },
  retryTimes: (n) => { if (typeof n === 'number' && n >= 0) globalThis.__TT_JEST_RETRY = n; return __jestApi; },
  // env stubbing parity (rarely used via jest, but harmless)
  replaceProperty: (obj, key, val) => {
    const orig = obj[key];
    obj[key] = val;
    const handle = {
      replaceValue: (v) => { obj[key] = v; return handle; },
      restore: () => { obj[key] = orig; },
    };
    __mockRestores.add(() => { obj[key] = orig; });
    return handle;
  },
};

// ---- test.each / describe.each titles (turbo-test#67) ----
// vitest's `formatTitle` (@vitest/runner): `%#` / `%$` (index / index + 1), printf placeholders
// (`%s %d %i %f %j %o %O %c %%`, each formatting ONE row item as @vitest/utils `format` does) and
// `$key` / `$a.b` / `$0` attributes shown as `objDisplay`. Values are rendered the way vitest's
// loupe `inspect` renders them (`'str'`, `[ 1, 2 ]`, `{ a: 1 }`, `[Function f]`, `+0`).
const __inspectEsc = /['\u0000-\u001f\u007f-\u009f\u00ad\u0600-\u0604\u070f\u17b4\u17b5\u200c-\u200f\u2028-\u202f\u2060-\u206f\ufeff\ufff0-\uffff]/g;
const __inspectEscMap = { '\b': '\\b', '\t': '\\t', '\n': '\\n', '\f': '\\f', '\r': '\\r', "'": "\\'" };
function __inspectTruncEnd(str, len) {
  let end = len - 1;
  if (end > 0 && str[end - 1] >= '\ud800' && str[end - 1] <= '\udbff') end--;
  return end;
}
function __inspectTrunc(str, len) {
  str = String(str);
  if (str.length <= 1) return str;
  if (1 > len) return '…';
  if (str.length <= len) return str;
  return `${str.slice(0, __inspectTruncEnd(str, len))}…`;
}
function __inspectString(str, o) {
  str = String(str).replace(__inspectEsc, (c) => __inspectEscMap[c] || `\\u${`0000${c.charCodeAt(0).toString(16)}`.slice(-4)}`);
  return `'${__inspectTrunc(str, o.truncate - 2)}'`;
}
function __inspectNumber(n, o) {
  if (Number.isNaN(n)) return 'NaN';
  if (n === Infinity) return 'Infinity';
  if (n === -Infinity) return '-Infinity';
  if (n === 0) return 1 / n === Infinity ? (o.noPlusZero ? '0' : '+0') : '-0';
  return __inspectTrunc(String(n), o.truncate);
}
// loupe's `inspectList`: items joined with `sep`, cut with `…(n)` once `o.truncate` runs out.
// inspectList: the entry does not fit (before the next one is looked at)
const __listCutBefore = (last, second, next, cutLen, outCut, orig) => (last && next > orig && outCut <= orig) || (!last && !second && cutLen > orig);
// inspectList: the last-but-one entry and the last do not fit
const __listCutPeek = (last, second, cutLen, withPeek, orig) => !last && second && cutLen > orig && withPeek > orig;
// inspectList: the entries after this one do not fit
const __listCutAfter = (last, second, withPeek, orig) => !last && !second && withPeek >= orig;
// __inspectList's rendered entry and the lookahead for the next one, with the given truncate.
function __inspectListItem(list, i, o, orig, outLen, item, sep, peek) {
  const last = i + 1 === list.length;
  const second = i + 2 === list.length;
  o.truncate = orig - outLen - (last ? 0 : sep.length);
  const str = peek || item(list[i], o) + (last ? '' : sep);
  const nextPeek = last ? '' : item(list[i + 1], o) + (second ? '' : sep);
  return { last, second, str, nextPeek };
}
function __inspectListStep(list, i, o, orig, out, peek, item, sep) {
  const cut = `…(${list.length - i})`;
  const { last, second, str, nextPeek } = __inspectListItem(list, i, o, orig, out.length, item, sep, peek);
  const next = out.length + str.length;
  const cutLen = next + cut.length;
  if (__listCutBefore(last, second, next, cutLen, out.length + cut.length, orig)) return { done: true, cut };
  if (__listCutPeek(last, second, cutLen, next + nextPeek.length, orig)) return { done: true, cut, peek: nextPeek };
  if (__listCutAfter(last, second, next + nextPeek.length, orig)) return { done: true, cut: `…(${list.length - i - 1})`, add: str, peek: nextPeek };
  return { done: false, add: str, peek: nextPeek };
}
function __inspectListApply(r, state) {
  if (r.add) state.out += r.add;
  if (r.peek !== undefined) state.peek = r.peek;
  state.cut = r.cut;
  if (!r.done) state.cut = '';
  return r.done;
}
function __inspectList(list, o, item, sep) {
  if (!list.length) return '';
  const orig = o.truncate;
  const useItem = item === undefined ? __inspect : item;
  const useSep = sep === undefined ? ', ' : sep;
  const state = { out: '', peek: '', cut: '' };
  for (let i = 0; i < list.length; i++) {
    const r = __inspectListStep(list, i, o, orig, state.out, state.peek, useItem, useSep);
    if (__inspectListApply(r, state)) break;
  }
  return `${state.out}${state.cut}`;
}
function __inspectProp([key, value], o) {
  o.truncate -= 2;
  if (typeof key === 'string') {
    key = /^[a-zA-Z_][a-zA-Z_0-9]*$/.test(key) ? key : JSON.stringify(key).replace(/'/g, "\\'").replace(/\\"/g, '"').replace(/(^"|"$)/g, "'");
  } else if (typeof key !== 'number') {
    key = `[${__inspect(key, o)}]`;
  }
  o.truncate -= key.length;
  return `${key}: ${__inspect(value, o)}`;
}
function __inspectObject(obj, o) {
  const props = Object.getOwnPropertyNames(obj);
  const syms = Object.getOwnPropertySymbols(obj);
  if (!props.length && !syms.length) return '{}';
  o.truncate -= 4;
  if (o.seen.includes(obj)) return '[Circular]';
  o.seen.push(obj);
  const p = __inspectList(props.map((k) => [k, obj[k]]), o, __inspectProp);
  const q = __inspectList(syms.map((k) => [k, obj[k]]), o, __inspectProp);
  o.seen.pop();
  return `{ ${p}${p && q ? ', ' : ''}${q} }`;
}
// vitest's loupe `inspect` (the value rendering of titles, `%o`/`%O`/`%s` objects); `o.truncate`
// (default unlimited) bounds the output as loupe does.
function __inspectBigInt(v, o) {
  const n = __inspectTrunc(v.toString(), o.truncate - 1);
  return n === '…' ? n : `${n}n`;
}
function __inspectFunction(v, o) {
  const tag = v[Symbol.toStringTag] || 'Function';
  return v.name ? `[${tag} ${__inspectTrunc(v.name, o.truncate - 11)}]` : `[${tag}]`;
}
const __INSPECT_PRIM = {
  undefined: () => 'undefined',
  boolean: (v) => String(v),
  number: __inspectNumber,
  bigint: __inspectBigInt,
  string: __inspectString,
  symbol: (v) => (v.description ? `Symbol(${v.description})` : 'Symbol()'),
  function: __inspectFunction,
};
// loupe's inspect of a primitive or function (undefined: an object)
function __inspectPrim(v, o) {
  const fn = __INSPECT_PRIM[typeof v];
  return fn ? fn(v, o) : undefined;
}
function __inspectArray(v, o) {
  const extra = Object.keys(v).slice(v.length);
  if (!v.length && !extra.length) return '[]';
  o.truncate -= 4;
  const items = __inspectList(Array.from({ length: v.length }, (_, i) => v[i]), o);
  o.truncate -= items.length;
  const props = extra.length ? __inspectList(extra.map((k) => [k, v[k]]), o, __inspectProp) : '';
  return `[ ${items}${props ? `, ${props}` : ''} ]`;
}
function __inspectDate(v, o) {
  const j = v.toJSON();
  if (j === null) return 'Invalid Date';
  const [d, t] = j.split('T');
  return `${d}T${__inspectTrunc(t, o.truncate - d.length - 1)}`;
}
function __inspectError(v, o) {
  const skip = ['stack', 'line', 'column', 'name', 'message', 'fileName', 'lineNumber', 'columnNumber', 'number', 'description', 'cause'];
  const keys = Object.getOwnPropertyNames(v).filter((k) => !skip.includes(k));
  o.truncate -= v.name.length;
  let msg = '';
  if (typeof v.message === 'string') msg = __inspectTrunc(v.message, o.truncate);
  else keys.unshift('message');
  msg = msg ? `: ${msg}` : '';
  o.truncate -= msg.length + 5;
  if (o.seen.includes(v)) return '[Circular]';
  o.seen.push(v);
  const props = __inspectList(keys.map((k) => [k, v[k]]), o, __inspectProp);
  return `${v.name}${msg}${props ? ` { ${props} }` : ''}`;
}
// loupe's inspect of a collection: `name{ entries }` (empty: `name{}`)
function __inspectCollection(v, o, name, size, entries, item) {
  if (!size) return `${name}{}`;
  o.truncate -= 7;
  return `${name}{ ${__inspectList(entries, o, item)} }`;
}
const __inspectMapEntry = ([k, x], oo) => { oo.truncate -= 4; const ks = __inspect(k, oo); oo.truncate -= ks.length; return `${ks} => ${__inspect(x, oo)}`; };
const __inspectEmpty = () => '';
const __inspectArguments = (v, o) => {
  if (!v.length) return 'Arguments[]';
  o.truncate -= 13;
  return `Arguments[ ${__inspectList([...v], o)} ]`;
};
// loupe's inspect by the object's class
const __inspectTypes = new Map([
  ['Boolean', (v) => String(v)],
  ['Number', (v, o) => __inspectNumber(Number(v), o)],
  ['String', (v, o) => __inspectString(v, o)],
  ['Array', __inspectArray],
  ['Date', __inspectDate],
  ['Map', (v, o) => __inspectCollection(v, o, 'Map', v.size, v.size ? [...v] : [], __inspectMapEntry)],
  ['Set', (v, o) => __inspectCollection(v, o, 'Set', v.size, v.size ? [...v] : [], undefined)],
  ['RegExp', (v, o) => `/${__inspectTrunc(v.source, o.truncate - (2 + v.flags.length))}/${v.flags}`],
  ['Promise', () => 'Promise{…}'],
  ['WeakSet', () => 'WeakSet{…}'],
  ['WeakMap', () => 'WeakMap{…}'],
  ['Arguments', __inspectArguments],
  ['Generator', __inspectEmpty], ['DataView', __inspectEmpty], ['ArrayBuffer', __inspectEmpty],
  ['Error', __inspectError],
]);
function __inspectTypedName(v) {
  if (typeof Buffer === 'function' && v instanceof Buffer) return 'Buffer';
  return v[Symbol.toStringTag] || v.constructor.name;
}
function __inspectTypedItem(v, i, o) {
  const sep = i === v.length - 1 ? '' : ', ';
  const str = `${__inspectTrunc(v[i], o.truncate)}${sep}`;
  o.truncate -= str.length;
  if (v[i] !== v.length && o.truncate <= 3) return { cut: `…(${v.length - v[i] + 1})` };
  return { str };
}
function __inspectTyped(v, o) {
  const name = __inspectTypedName(v);
  if (!v.length) return `${name}[]`;
  o.truncate -= name.length + 4;
  let out = '';
  for (let i = 0; i < v.length; i++) {
    const r = __inspectTypedItem(v, i, o);
    if (r.cut) { out += r.cut; break; }
    out += r.str;
  }
  return `${name}[ ${out} ]`;
}
// an object's own inspect: an asymmetric matcher, chai/inspect, util.inspect.custom or an
// `inspect` method (undefined: none)
function __inspectHooksCustom(v, o) {
  const custom = v[Symbol.for('nodejs.util.inspect.custom')];
  if (typeof custom !== 'function') return undefined;
  // loupe hands the method its normalised options (depth 2, breakLength Infinity, no colours)
  const r = custom.call(v, 2, Object.assign({ depth: 2, breakLength: Infinity, colors: false, showHidden: false }, o), __inspect);
  return typeof r === 'string' ? r : __inspect(r, o);
}
function __inspectHooks(v, o) {
  // vitest's asymmetric matchers inspect as their minimal pretty-format (`Any<Number>`, …)
  if (v instanceof Asymmetric) {
    const r = __pf(v, { min: true });
    return r.length <= o.truncate ? r : `${v.toString()}{…}`;
  }
  const chai = v[Symbol.for('chai/inspect')];
  if (typeof chai === 'function') return String(chai.call(v, o));
  const custom = __inspectHooksCustom(v, o);
  if (custom !== undefined) return custom;
  if (typeof v.inspect === 'function') { const r = v.inspect(2, o); return typeof r === 'string' ? r : __inspect(r, o); }
  return undefined;
}
function __inspectInstance(v, o) {
  const proto = Object.getPrototypeOf(v);
  if (proto === Object.prototype || proto === null) return __inspectObject(v, o);
  let name = v[Symbol.toStringTag] || (v.constructor && v.constructor.name);
  if (!name || name === '_class') name = '<Anonymous Class>';
  o.truncate -= name.length;
  return `${name}${__inspectObject(v, o)}`;
}
function __inspect(v, o = { truncate: Infinity, seen: [] }) {
  if (v === null) return 'null';
  const prim = __inspectPrim(v, o);
  if (prim !== undefined) return prim;
  const byType = __inspectTypes.get(Object.prototype.toString.call(v).slice(8, -1));
  if (byType) return byType(v, o);
  if (ArrayBuffer.isView(v)) return __inspectTyped(v, o);
  const hooked = __inspectHooks(v, o);
  if (hooked !== undefined) return hooked;
  return __inspectInstance(v, o);
}
// @vitest/utils `objDisplay` (truncateThreshold 40): loupe-truncated, and a rendering still that
// long collapses to a summary.
// toHaveProperty's path walk. Returns { cur, present }: a literal-key hit wins over the dot
// path, else the segments are walked; `present=false` if any segment is missing.
function __lookupPropertyLiteral(actual, path) {
  if (Array.isArray(path) || actual == null) return null;
  if (!(path in Object(actual))) return null;
  return { cur: actual[path], present: true };
}
function __lookupProperty(actual, path) {
  const literal = __lookupPropertyLiteral(actual, path);
  if (literal) return literal;
  const keys = Array.isArray(path) ? path : String(path).split('.');
  let cur = actual;
  for (const k of keys) {
    if (cur != null && (k in Object(cur))) cur = cur[k];
    else return { cur: undefined, present: false };
  }
  return { cur, present: true };
}
function __objDisplay(v) {
  const str = __inspect(v, { truncate: 40, seen: [] });
  if (str.length < 40) return str;
  const type = Object.prototype.toString.call(v);
  if (type === '[object Function]') return v.name ? `[Function: ${v.name}]` : '[Function]';
  if (type === '[object Array]') return `[ Array(${v.length}) ]`;
  if (type === '[object Object]') {
    const keys = Object.keys(v);
    return `{ Object (${keys.length > 2 ? `${keys.slice(0, 2).join(', ')}, ...` : keys.join(', ')}) }`;
  }
  return str;
}
// ---- vitest's assertion errors and messages (turbo-test#71) ----
// A failed built-in matcher throws chai's `AssertionError` with vitest's message: chai templates
// whose `#{this}` / `#{exp}` / `#{act}` show values as chai's `objDisplay` (loupe, 40 chars), and for
// the spy matchers vitest's call / return listings with @vitest/utils' `diff` of pretty-format
// output (no colours, as with NO_COLOR).
// (chai's AssertionError itself, turbo-test#160: `instanceof chai.AssertionError` holds, as in vitest)
class __ChaiAssertionError extends __chai.AssertionError {
  constructor(message, props) {
    super(message);
    this.showDiff = !(props && props.showDiff === false);
    if (props && 'actual' in props) this.actual = props.actual;
    if (props && 'expected' in props) this.expected = props.expected;
  }
}
// chai `getMessage`: fill a template's placeholders.
function __chaiMsg(tpl, obj, exp, act) {
  return tpl.replace(/#\{this\}/g, () => __objDisplay(obj)).replace(/#\{act\}/g, () => __objDisplay(act)).replace(/#\{exp\}/g, () => __objDisplay(exp));
}
// chai `assert(pass, msg, negatedMsg, expected, actual)` for an assertion on `obj`.
// `showDiff` false: vitest's comparison and call-count matchers pass it (no diff is printed);
// chai also drops the diff when both values are undefined.
function __chaiAssert(negated, pass, msg, notMsg, obj, exp, act, showDiff = true) {
  if (negated ? !pass : pass) return;
  throw new __ChaiAssertionError(__chaiMsg(negated ? notMsg : msg, obj, exp, act), { actual: act, expected: exp, showDiff: showDiff && !(exp === undefined && act === undefined) });
}
// @vitest/pretty-format: `o` = { indent, min, basic (printBasicPrototype), maxDepth, escape
// (escapeString), toJSON (callToJSON), errors (the Error plugin) }.
function __pfSpacing(o) {
  const indent = o.min ? '' : ' '.repeat(o.indent == null ? 2 : o.indent);
  const outer = o.spacingOuter != null ? o.spacingOuter : (o.min ? '' : '\n');
  const inner = o.spacingInner != null ? o.spacingInner : (o.min ? ' ' : '\n');
  return { indent, outer, inner };
}
function __pfCfg(o) {
  const { indent, outer, inner } = __pfSpacing(o);
  return {
    indent, outer, inner,
    min: !!o.min,
    // pretty-format's `printBasicPrototype` default is `!options.min`, so a `min: true` call
    // drops the `Object `/`Array ` prefix for plain-tag values but keeps a real class name.
    basic: o.basic != null ? o.basic !== false : !o.min,
    maxDepth: o.maxDepth == null ? Infinity : o.maxDepth,
    maxWidth: o.maxWidth == null ? Infinity : o.maxWidth,
    escape: o.escape !== false,
    toJSON: o.toJSON !== false,
    errors: !!o.errors,
    fnName: o.fnName !== false,
    escapeRegex: !!o.escapeRegex,
    mocks: !!o.mocks,
    plugins: o.plugins || [],
    singleQuote: !!o.singleQuote,
    quoteKeys: o.quoteKeys !== false,
    sortKeys: o.sortKeys !== false,
  };
}
function __pf(val, o) {
  return __pfPrint(val, __pfCfg(o), '', 0, [], false);
}
// pretty-format plugins (expect.addSnapshotSerializer, turbo-test#162): a plugin is
// `{ test, serialize }` or the older `{ test, print }`, tried before any built-in printing.
// A plugin sees pretty-format's config; `__pfStubs` stand for vitest's 7 built-in snapshot
// plugins in its `plugins` (printed natively here: the mock function and asymmetric matchers).
const __PrettyFormatPluginError = class PrettyFormatPluginError extends Error {
  constructor(message, stack) { super(message); this.stack = stack; this.name = this.constructor.name; }
};
const __pfStubs = Array.from({ length: 7 }, () => ({ test: () => false, serialize: () => '' }));
const __pfCfgOf = new WeakMap();
function __pfConfig(cfg) {
  if (cfg.pretty) return cfg.pretty;
  const none = () => ({ close: '', open: '' });
  const pretty = {
    callToJSON: cfg.toJSON,
    colors: { comment: none(), content: none(), prop: none(), tag: none(), value: none() },
    compareKeys: undefined,
    escapeRegex: cfg.escapeRegex,
    escapeString: cfg.escape,
    indent: cfg.indent,
    maxDepth: cfg.maxDepth,
    maxWidth: cfg.maxWidth,
    min: cfg.min,
    plugins: cfg.mocks ? [...cfg.plugins, ...__pfStubs] : cfg.plugins.slice(),
    printBasicPrototype: cfg.basic,
    printFunctionName: cfg.fnName,
    printShadowRoot: true,
    spacingInner: cfg.inner,
    spacingOuter: cfg.outer,
    maxOutputLength: 1e6,
    _outputLengthPerDepth: [],
  };
  cfg.pretty = pretty;
  __pfCfgOf.set(pretty, cfg);
  return pretty;
}
// pretty-format's `printer` as a plugin calls it: with the config it was given, or its own copy
function __pfPrinter(val, config, indentation, depth, refs, hasCalledToJSON) {
  let cfg = __pfCfgOf.get(config);
  if (!cfg) {
    const plugins = config.plugins || [];
    cfg = {
      indent: config.indent, outer: config.spacingOuter, inner: config.spacingInner, min: !!config.min,
      basic: config.printBasicPrototype !== false, maxDepth: config.maxDepth, escape: config.escapeString !== false,
      toJSON: config.callToJSON !== false, errors: false, fnName: config.printFunctionName !== false,
      escapeRegex: !!config.escapeRegex, mocks: plugins.some((p) => __pfStubs.includes(p)),
      plugins: plugins.filter((p) => !__pfStubs.includes(p)),
    };
    cfg.pretty = config;
    __pfCfgOf.set(config, cfg);
  }
  return __pfPrint(val, cfg, indentation, depth, refs, !!hasCalledToJSON);
}
function __pfPlugin(plugin, val, cfg, indentation, depth, refs) {
  const config = __pfConfig(cfg);
  let printed;
  try {
    printed = plugin.serialize != null
      ? plugin.serialize(val, config, indentation, depth, refs, __pfPrinter)
      : plugin.print(val, (valChild) => __pfPrinter(valChild, config, indentation, depth, refs), (str) => {
        const indentationNext = indentation + config.indent;
        return indentationNext + str.replaceAll(/\n/g, `\n${indentationNext}`);
      }, { edgeSpacing: config.spacingOuter, min: config.min, spacing: config.spacingInner }, config.colors);
  } catch (error) {
    throw new __PrettyFormatPluginError(error.message, error.stack);
  }
  if (typeof printed !== 'string') throw new TypeError(`pretty-format: Plugin must return type "string" but instead returned "${typeof printed}".`);
  return printed;
}
function __pfCtorName(v) {
  return (typeof v.constructor === 'function' && v.constructor.name) || 'Object';
}
function __pfItems(items, cfg, ind, depth, refs, print) {
  if (!items.length) return '';
  const next = ind + cfg.indent;
  let out = cfg.outer;
  for (let i = 0; i < items.length; i++) {
    out += next;
    if (i === cfg.maxWidth) {
      out += `…(${items.length - i})`;
      break;
    }
    out += print(items[i], next);
    if (i < items.length - 1) out += `,${cfg.inner}`;
    else if (!cfg.min) out += ',';
  }
  return out + cfg.outer + ind;
}
// __pfPrint's "not printed by this step"
const __PF_NONE = Symbol('pf-none');
// __pfAsym matcher-name tables: a toString() membership dispatches to the sample shape.
const __PF_ARR_MATCHERS = new Set(['ArrayContaining', 'ArrayNotContaining']);
const __PF_OBJ_MATCHERS = new Set(['ObjectContaining', 'ObjectNotContaining']);
const __PF_STR_MATCHERS = new Set(['StringMatching', 'StringNotMatching', 'StringContaining', 'StringNotContaining']);
// @vitest/pretty-format's AsymmetricMatcher plugin: anything with vitest's `$$typeof`, printed by
// its toString name (containing / matching samples) or its toAsymmetricMatcher()
function __pfAsym(v, cfg, ind, depth, refs) {
  const name = v.toString();
  const d = depth + 1;
  const pp = (x, i) => __pfPrint(x, cfg, i, d, refs, false);
  if (__PF_ARR_MATCHERS.has(name)) return d > cfg.maxDepth ? `[${name}]` : `${name} [${__pfItems(Array.from(v.sample), cfg, ind, d, refs, pp)}]`;
  if (__PF_OBJ_MATCHERS.has(name)) return d > cfg.maxDepth ? `[${name}]` : `${name} {${__pfProps(v.sample, cfg, ind, d, refs)}}`;
  if (__PF_STR_MATCHERS.has(name)) return `${name} ${__pfPrint(v.sample, cfg, ind, depth, refs, false)}`;
  if (typeof v.toAsymmetricMatcher !== 'function') throw new TypeError(`Asymmetric matcher ${v.constructor.name} does not implement toAsymmetricMatcher()`);
  return v.toAsymmetricMatcher();
}
// vitest's snapshot serializer for mock functions: `[MockFunction name] { calls, results }`
function __pfMockFn(v, cfg, ind, depth, refs) {
  const name = v.getMockName();
  let calls = '';
  if (v.mock.calls.length) {
    const next = ind + cfg.indent;
    calls = ` {${cfg.outer}${next}"calls": ${__pfPrint(v.mock.calls, cfg, next, depth, refs, false)}${cfg.min ? ', ' : ','}${cfg.outer}${next}"results": ${__pfPrint(v.mock.results, cfg, next, depth, refs, false)}${cfg.min ? '' : ','}${cfg.outer}${ind}}`;
  }
  return `[MockFunction${name === 'vi.fn()' ? '' : ` ${name}`}]${calls}`;
}
function __pfErrorEntries(v) {
  const entries = { message: v.message };
  if (v.cause !== undefined) entries.cause = v.cause;
  for (const k of Object.keys(v)) if (k !== 'message' && k !== 'cause') entries[k] = v[k];
  return entries;
}
function __pfError(v, cfg, ind, depth, refs) {
  if (refs.includes(v)) return '[Circular]';
  const r = [...refs, v];
  const d = depth + 1;
  const name = v.name !== 'Error' ? v.name : __pfCtorName(v);
  if (d > cfg.maxDepth) return `[${name}]`;
  return `${name} {${__pfEntries(Object.entries(__pfErrorEntries(v)), cfg, ind, d, r, ': ')}}`;
}
// Walk cfg.plugins, calling each one's test(v) and letting the first match print the value.
function __pfPluginFor(v, cfg, ind, depth, refs) {
  for (const plugin of cfg.plugins) {
    let hit;
    try { hit = plugin.test(v); } catch (error) { throw new __PrettyFormatPluginError(error.message, error.stack); }
    if (hit) return __pfPlugin(plugin, v, cfg, ind, depth, refs);
  }
  return __PF_NONE;
}
// plugins, asymmetric matchers, mock functions and (cfg.errors) errors
function __pfIsAsym(v) { return v && v.$$typeof === Symbol.for('jest.asymmetricMatcher'); }
function __pfIsMock(v, cfg) { return cfg.mocks && typeof v === 'function' && v._isMockFunction; }
function __pfHooks(v, cfg, ind, depth, refs) {
  const p = __pfPluginFor(v, cfg, ind, depth, refs);
  if (p !== __PF_NONE) return p;
  if (__pfIsAsym(v)) return __pfAsym(v, cfg, ind, depth, refs);
  if (__pfIsMock(v, cfg)) return __pfMockFn(v, cfg, ind, depth, refs);
  if (cfg.errors && v instanceof Error) return __pfError(v, cfg, ind, depth, refs);
  return __PF_NONE;
}
// __pfPrimitive's typeof-dispatch over number/bigint/string/function/symbol.
function __pfStr(v, cfg) {
  const quote = cfg.singleQuote ? "'" : '"';
  if (!cfg.escape) return `${quote}${v}${quote}`;
  const esc = cfg.singleQuote ? v.replace(/\\/g, '\\\\').replace(/'/g, "\\'") : v.replace(/"|\\/g, '\\$&');
  return `${quote}${esc}${quote}`;
}
const __PF_TYPEOF = {
  number: (v) => Object.is(v, -0) ? '-0' : String(v),
  bigint: (v) => `${v}n`,
  string: __pfStr,
  function: (v, cfg) => cfg.fnName ? `[Function ${v.name || 'anonymous'}]` : '[Function]',
  symbol: (v) => String(v).replace(/^Symbol\((.*)\)(.*)$/, 'Symbol($1)'),
};
function __pfTypeof(v, cfg) {
  const fn = __PF_TYPEOF[typeof v];
  return fn ? fn(v, cfg) : undefined;
}
// a primitive or function (undefined: an object)
function __pfPrimitive(v, cfg) {
  if (v === true || v === false) return `${v}`;
  if (v === undefined) return 'undefined';
  if (v === null) return 'null';
  return __pfTypeof(v, cfg);
}
// weak collections, dates, errors and regexps (undefined: other objects)
const __PF_SIMPLE_CONST = { '[object WeakMap]': 'WeakMap {}', '[object WeakSet]': 'WeakSet {}' };
function __pfSimpleRegExp(v, cfg) {
  const r = RegExp.prototype.toString.call(v);
  return cfg.escapeRegex ? r.replace(/[$()*+.?[\\\]^{|}]/g, '\\$&') : r;
}
function __pfSimpleTag(v, cfg, tag) {
  if (__PF_SIMPLE_CONST[tag]) return __PF_SIMPLE_CONST[tag];
  if (tag === '[object Date]') return Number.isNaN(+v) ? 'Date { NaN }' : v.toISOString();
  if (tag === '[object Error]' || v instanceof Error) return `[${Error.prototype.toString.call(v)}]`;
  if (tag === '[object RegExp]') return __pfSimpleRegExp(v, cfg);
  return undefined;
}
function __pfArrayLike(v, cfg, ind, d, refs, hit, pp) {
  const name = v.constructor.name;
  if (hit) return `[${name}]`;
  const prefix = !cfg.basic && name === 'Array' ? '' : `${name} `;
  return `${prefix}[${__pfItems(Array.from({ length: v.length }, (_, i) => v[i]), cfg, ind, d, refs, pp)}]`;
}
function __pfObject(v, cfg, ind, d, refs, hit) {
  const name = __pfCtorName(v);
  if (hit) return `[${name}]`;
  const prefix = !cfg.basic && name === 'Object' ? '' : `${name} `;
  return `${prefix}{${__pfProps(v, cfg, ind, d, refs)}}`;
}
// arguments, arrays, typed arrays, maps, sets and other objects, one level down (`hit`: past maxDepth)
function __pfArgumentsBody(v, cfg, ind, d, refs, pp) {
  return `${cfg.min ? '' : 'Arguments '}[${__pfItems(Array.from(v), cfg, ind, d, refs, pp)}]`;
}
const __PF_TAGGED = {
  '[object Arguments]': { hit: '[Arguments]', body: __pfArgumentsBody },
  '[object Map]': { hit: '[Map]', body: (v, cfg, ind, d, refs) => `Map {${__pfEntries([...v.entries()], cfg, ind, d, refs, ' => ')}}` },
  '[object Set]': { hit: '[Set]', body: (v, cfg, ind, d, refs, pp) => `Set {${__pfItems([...v.values()], cfg, ind, d, refs, pp)}}` },
};
function __pfCompositeTagged(v, cfg, ind, d, refs, hit, tag, pp) {
  const entry = __PF_TAGGED[tag];
  if (!entry) return undefined;
  return hit ? entry.hit : entry.body(v, cfg, ind, d, refs, pp);
}
function __pfComposite(v, cfg, ind, d, refs, hit, tag) {
  const pp = (x, i) => __pfPrint(x, cfg, i, d, refs, false);
  const tagged = __pfCompositeTagged(v, cfg, ind, d, refs, hit, tag, pp);
  if (tagged !== undefined) return tagged;
  if (Array.isArray(v) || ArrayBuffer.isView(v)) return __pfArrayLike(v, cfg, ind, d, refs, hit, pp);
  return __pfObject(v, cfg, ind, d, refs, hit);
}
function __pfShouldJSON(cfg, v, hit, calledToJSON) {
  return cfg.toJSON && !hit && typeof v.toJSON === 'function' && !calledToJSON;
}
function __pfPrint(v, cfg, ind, depth, refs, calledToJSON) {
  const hooked = __pfHooks(v, cfg, ind, depth, refs);
  if (hooked !== __PF_NONE) return hooked;
  const prim = __pfPrimitive(v, cfg);
  if (prim !== undefined) return prim;
  const tag = Object.prototype.toString.call(v);
  const simple = __pfSimpleTag(v, cfg, tag);
  if (simple !== undefined) return simple;
  if (refs.includes(v)) return '[Circular]';
  const nextRefs = [...refs, v];
  const d = depth + 1;
  const hit = d > cfg.maxDepth;
  if (__pfShouldJSON(cfg, v, hit, calledToJSON)) return __pfPrint(v.toJSON(), cfg, ind, d, nextRefs, true);
  return __pfComposite(v, cfg, ind, d, nextRefs, hit, tag);
}
function __pfEntries(entries, cfg, ind, depth, refs, sep, printKey) {
  if (!entries.length) return '';
  const next = ind + cfg.indent;
  const kp = printKey || ((k) => __pfPrint(k, cfg, next, depth, refs, false));
  let out = cfg.outer;
  for (let i = 0; i < entries.length; i++) {
    out += next;
    if (i === cfg.maxWidth) {
      out += `…(${entries.length - i})`;
      break;
    }
    const [k, x] = entries[i];
    out += kp(k) + sep + __pfPrint(x, cfg, next, depth, refs, false);
    if (i < entries.length - 1) out += `,${cfg.inner}`;
    else if (!cfg.min) out += ',';
  }
  return out + cfg.outer + ind;
}
function __pfProps(v, cfg, ind, depth, refs) {
  const next = ind + cfg.indent;
  const keys = cfg.sortKeys ? Object.keys(v).sort() : Object.keys(v);
  for (const s of Object.getOwnPropertySymbols(v)) if (Object.getOwnPropertyDescriptor(v, s).enumerable) keys.push(s);
  const kp = (k) => (typeof k === 'string' && !cfg.quoteKeys) ? k : __pfPrint(k, cfg, next, depth, refs, false);
  return __pfEntries(keys.map((k) => [k, v[k]]), cfg, ind, depth, refs, ': ', kp);
}
// @vitest/utils `stringify` (the call listings without a diff).
function __stringify(v) {
  return __pf(v, { maxDepth: 10, escape: false });
}
// @vitest/utils `stringify(object, maxDepth = 10, { maxLength, ...prettyFormatOptions })`: an
// output of maxLength (10000) or more is printed again at half the depth
function __vstringify(object, maxDepth = 10, { maxLength, ...options } = {}) {
  const max = maxLength ?? 1e4;
  const o = { maxDepth, escapeString: false, ...options };
  const pf = (callToJSON) => __pf(object, {
    indent: o.indent, min: o.min, basic: o.printBasicPrototype, maxDepth: o.maxDepth, escape: o.escapeString,
    toJSON: callToJSON ?? o.callToJSON, fnName: o.printFunctionName, escapeRegex: o.escapeRegex,
  });
  let result;
  try { result = pf(); } catch { result = pf(false); }
  return result.length >= max && maxDepth > 1 ? __vstringify(object, Math.floor(Math.min(maxDepth, Number.MAX_SAFE_INTEGER) / 2), { maxLength, ...options }) : result;
}
// tinyrainbow's colours for the diffs vitest's worker prints with its colours on (turbo-test#94:
// `__TT_COLORS`, the coloured human reporters); identity otherwise.
function __tr(open, close, replace = open) {
  return (input) => {
    const s = `${input}`;
    if (!globalThis.__TT_COLORS) return s;
    let i = s.indexOf(close, open.length);
    if (i === -1) return open + s + close;
    let out = '';
    let last = 0;
    do { out += s.substring(last, i) + replace; last = i + close.length; i = s.indexOf(close, last); } while (i !== -1);
    return open + out + s.substring(last) + close;
  };
}
const __dcol = {
  green: __tr('\x1b[32m', '\x1b[39m'),
  red: __tr('\x1b[31m', '\x1b[39m'),
  yellow: __tr('\x1b[33m', '\x1b[39m'),
  dim: __tr('\x1b[2m', '\x1b[22m', '\x1b[22m\x1b[2m'),
  inverse: __tr('\x1b[7m', '\x1b[27m'),
};
// diff-sequences (jest): the common subsequences of a[0, aLength) and b[0, bLength) by Myers'
// linear-space bidirectional search, reported in order as foundSubsequence(nCommon, aCommon,
// bCommon) — the edit script jest-diff and vitest's diff build on.
function __diffSequences(aLength, bLength, isCommon, foundSubsequence) {
  const countF = (aIndex, aEnd, bIndex, bEnd, common) => {
    let n = 0;
    while (aIndex < aEnd && bIndex < bEnd && common(aIndex, bIndex)) { aIndex++; bIndex++; n++; }
    return n;
  };
  const countR = (aStart, aIndex, bStart, bIndex, common) => {
    let n = 0;
    while (aStart <= aIndex && bStart <= bIndex && common(aIndex, bIndex)) { aIndex--; bIndex--; n++; }
    return n;
  };
  const extendF = (d, aEnd, bEnd, bF, common, aIndexesF, iMaxF) => {
    let iF = 0;
    let kF = -d;
    let aFirst = aIndexesF[iF];
    let aIndexPrev1 = aFirst;
    aIndexesF[iF] += countF(aFirst + 1, aEnd, bF + aFirst - kF + 1, bEnd, common);
    const nF = d < iMaxF ? d : iMaxF;
    for (iF += 1, kF += 2; iF <= nF; iF += 1, kF += 2) {
      if (iF !== d && aIndexPrev1 < aIndexesF[iF]) aFirst = aIndexesF[iF];
      else {
        aFirst = aIndexPrev1 + 1;
        if (aEnd <= aFirst) return iF - 1;
      }
      aIndexPrev1 = aIndexesF[iF];
      aIndexesF[iF] = aFirst + countF(aFirst + 1, aEnd, bF + aFirst - kF + 1, bEnd, common);
    }
    return iMaxF;
  };
  const extendR = (d, aStart, bStart, bR, common, aIndexesR, iMaxR) => {
    let iR = 0;
    let kR = d;
    let aFirst = aIndexesR[iR];
    let aIndexPrev1 = aFirst;
    aIndexesR[iR] -= countR(aStart, aFirst - 1, bStart, bR + aFirst - kR - 1, common);
    const nR = d < iMaxR ? d : iMaxR;
    for (iR += 1, kR -= 2; iR <= nR; iR += 1, kR -= 2) {
      if (iR !== d && aIndexesR[iR] < aIndexPrev1) aFirst = aIndexesR[iR];
      else {
        aFirst = aIndexPrev1 - 1;
        if (aFirst < aStart) return iR - 1;
      }
      aIndexPrev1 = aIndexesR[iR];
      aIndexesR[iR] = aFirst - countR(aStart, aFirst - 1, bStart, bR + aFirst - kR - 1, common);
    }
    return iMaxR;
  };
  // overlapF's division of the sequences at the middle snake
  const divisionF = (d, aStart, aEnd, bStart, bEnd, common, division, bF, aLastPrev, insert, kF, aFirst, bFirst, nCommonF, aLast) => {
    const bLastPrev = bF + aLastPrev - (insert ? kF + 1 : kF - 1);
    const nCommonR = countR(aStart, aLastPrev, bStart, bLastPrev, common);
    const aEndPreceding = aLastPrev - nCommonR + 1;
    const bEndPreceding = bLastPrev - nCommonR + 1;
    division.nChangePreceding = d - 1;
    if (d - 1 === aEndPreceding + bEndPreceding - aStart - bStart) { division.aEndPreceding = aStart; division.bEndPreceding = bStart; }
    else { division.aEndPreceding = aEndPreceding; division.bEndPreceding = bEndPreceding; }
    division.nCommonPreceding = nCommonR;
    if (nCommonR !== 0) { division.aCommonPreceding = aEndPreceding; division.bCommonPreceding = bEndPreceding; }
    division.nCommonFollowing = nCommonF;
    if (nCommonF !== 0) { division.aCommonFollowing = aFirst + 1; division.bCommonFollowing = bFirst + 1; }
    const aStartFollowing = aLast + 1;
    const bStartFollowing = bFirst + nCommonF + 1;
    division.nChangeFollowing = d - 1;
    if (d - 1 === aEnd + bEnd - aStartFollowing - bStartFollowing) { division.aStartFollowing = aEnd; division.bStartFollowing = bEnd; }
    else { division.aStartFollowing = aStartFollowing; division.bStartFollowing = bStartFollowing; }
  };
  // overlapR's division of the sequences at the middle snake
  const divisionR = (d, aStart, aEnd, bStart, bEnd, common, division, bR, aLastPrev, insert, kR, bFirst, nCommonR, aLast) => {
    const bLast = bFirst - nCommonR;
    division.nChangePreceding = d;
    if (d === aLast + bLast - aStart - bStart) { division.aEndPreceding = aStart; division.bEndPreceding = bStart; }
    else { division.aEndPreceding = aLast; division.bEndPreceding = bLast; }
    division.nCommonPreceding = nCommonR;
    if (nCommonR !== 0) { division.aCommonPreceding = aLast; division.bCommonPreceding = bLast; }
    division.nChangeFollowing = d - 1;
    if (d === 1) {
      division.nCommonFollowing = 0;
      division.aStartFollowing = aEnd;
      division.bStartFollowing = bEnd;
    } else {
      const bLastPrev = bR + aLastPrev - (insert ? kR - 1 : kR + 1);
      const nCommonF = countF(aLastPrev, aEnd, bLastPrev, bEnd, common);
      division.nCommonFollowing = nCommonF;
      if (nCommonF !== 0) { division.aCommonFollowing = aLastPrev; division.bCommonFollowing = bLastPrev; }
      const aStartFollowing = aLastPrev + nCommonF;
      const bStartFollowing = bLastPrev + nCommonF;
      if (d - 1 === aEnd + bEnd - aStartFollowing - bStartFollowing) { division.aStartFollowing = aEnd; division.bStartFollowing = bEnd; }
      else { division.aStartFollowing = aStartFollowing; division.bStartFollowing = bStartFollowing; }
    }
  };
  // Did the forward wavefront at (kF, aLast) reach a reverse-wavefront point already recorded?
  const overlapFReached = (kF, kMin, kMax, iMaxR, d, baDeltaLength, aIndexesR, aLast) => {
    if (kMin > kF || kF > kMax) return false;
    const iR = (d - 1 - (kF + baDeltaLength)) / 2;
    return iR <= iMaxR && aIndexesR[iR] - 1 <= aLast;
  };
  const overlapFStep = (iF, d, aIndexPrev1, aIndexesF, aEnd, bEnd, bF, kF, common) => {
    const insert = iF === 0 || (iF !== d && aIndexPrev1 < aIndexesF[iF]);
    const aLastPrev = insert ? aIndexesF[iF] : aIndexPrev1;
    const aFirst = insert ? aLastPrev : aLastPrev + 1;
    const bFirst = bF + aFirst - kF;
    const nCommonF = countF(aFirst + 1, aEnd, bFirst + 1, bEnd, common);
    return { insert, aLastPrev, aFirst, bFirst, nCommonF, aLast: aFirst + nCommonF };
  };
  const overlapF = (d, aStart, aEnd, bStart, bEnd, common, aIndexesF, iMaxF, aIndexesR, iMaxR, division) => {
    const bF = bStart - aStart;
    const baDeltaLength = (bEnd - bStart) - (aEnd - aStart);
    const kMin = -baDeltaLength - (d - 1);
    const kMax = -baDeltaLength + (d - 1);
    let aIndexPrev1 = 0;
    const nF = d < iMaxF ? d : iMaxF;
    for (let iF = 0, kF = -d; iF <= nF; iF += 1, kF += 2) {
      const s = overlapFStep(iF, d, aIndexPrev1, aIndexesF, aEnd, bEnd, bF, kF, common);
      aIndexPrev1 = aIndexesF[iF];
      aIndexesF[iF] = s.aLast;
      if (overlapFReached(kF, kMin, kMax, iMaxR, d, baDeltaLength, aIndexesR, s.aLast)) {
        divisionF(d, aStart, aEnd, bStart, bEnd, common, division, bF, s.aLastPrev, s.insert, kF, s.aFirst, s.bFirst, s.nCommonF, s.aLast);
        return true;
      }
    }
    return false;
  };
  // Did the reverse wavefront at (kR, aLast) reach a forward-wavefront point already recorded?
  const overlapRReached = (kR, kMin, kMax, iMaxF, d, baDeltaLength, aIndexesF, aLast) => {
    if (kMin > kR || kR > kMax) return false;
    const iF = (d + (kR - baDeltaLength)) / 2;
    return iF <= iMaxF && aLast - 1 <= aIndexesF[iF];
  };
  const overlapRStep = (iR, d, aIndexPrev1, aIndexesR, aStart, bStart, bR, kR, common) => {
    const insert = iR === 0 || (iR !== d && aIndexesR[iR] < aIndexPrev1);
    const aLastPrev = insert ? aIndexesR[iR] : aIndexPrev1;
    const aFirst = insert ? aLastPrev : aLastPrev - 1;
    const bFirst = bR + aFirst - kR;
    const nCommonR = countR(aStart, aFirst - 1, bStart, bFirst - 1, common);
    return { insert, aLastPrev, aFirst, bFirst, nCommonR, aLast: aFirst - nCommonR };
  };
  const overlapR = (d, aStart, aEnd, bStart, bEnd, common, aIndexesF, iMaxF, aIndexesR, iMaxR, division) => {
    const bR = bEnd - aEnd;
    const baDeltaLength = (bEnd - bStart) - (aEnd - aStart);
    const kMin = baDeltaLength - d;
    const kMax = baDeltaLength + d;
    let aIndexPrev1 = 0;
    const nR = d < iMaxR ? d : iMaxR;
    for (let iR = 0, kR = d; iR <= nR; iR += 1, kR -= 2) {
      const s = overlapRStep(iR, d, aIndexPrev1, aIndexesR, aStart, bStart, bR, kR, common);
      aIndexPrev1 = aIndexesR[iR];
      aIndexesR[iR] = s.aLast;
      if (overlapRReached(kR, kMin, kMax, iMaxF, d, baDeltaLength, aIndexesF, s.aLast)) {
        divisionR(d, aStart, aEnd, bStart, bEnd, common, division, bR, s.aLastPrev, s.insert, kR, s.bFirst, s.nCommonR, s.aLast);
        return true;
      }
    }
    return false;
  };
  const divideEven = (ctx, division) => {
    const { nChange, aStart, aEnd, bStart, bEnd, aLength, bLength, bR, bF, common, aIndexesF, aIndexesR, baDeltaLength } = ctx;
    const dMin = (nChange || baDeltaLength) / 2;
    const dMax = (aLength + bLength) / 2;
    let iMaxF = aLength, iMaxR = aLength;
    for (let d = 1; d <= dMax; d += 1) {
      iMaxF = extendF(d, aEnd, bEnd, bF, common, aIndexesF, iMaxF);
      if (d < dMin) iMaxR = extendR(d, aStart, bStart, bR, common, aIndexesR, iMaxR);
      else if (overlapR(d, aStart, aEnd, bStart, bEnd, common, aIndexesF, iMaxF, aIndexesR, iMaxR, division)) return true;
    }
    return false;
  };
  const divideOdd = (ctx, division) => {
    const { nChange, aStart, aEnd, bStart, bEnd, aLength, bLength, bR, bF, common, aIndexesF, aIndexesR, baDeltaLength } = ctx;
    const dMin = ((nChange || baDeltaLength) + 1) / 2;
    const dMax = (aLength + bLength + 1) / 2;
    let iMaxF = aLength, iMaxR = aLength;
    let d = 1;
    iMaxF = extendF(d, aEnd, bEnd, bF, common, aIndexesF, iMaxF);
    for (d += 1; d <= dMax; d += 1) {
      iMaxR = extendR(d - 1, aStart, bStart, bR, common, aIndexesR, iMaxR);
      if (d < dMin) iMaxF = extendF(d, aEnd, bEnd, bF, common, aIndexesF, iMaxF);
      else if (overlapF(d, aStart, aEnd, bStart, bEnd, common, aIndexesF, iMaxF, aIndexesR, iMaxR, division)) return true;
    }
    return false;
  };
  const divide = (nChange, aStart, aEnd, bStart, bEnd, common, aIndexesF, aIndexesR, division) => {
    const bF = bStart - aStart;
    const bR = bEnd - aEnd;
    const aLength = aEnd - aStart;
    const bLength = bEnd - bStart;
    const baDeltaLength = bLength - aLength;
    aIndexesF[0] = aStart - 1;
    aIndexesR[0] = aEnd;
    const ctx = { nChange, aStart, aEnd, bStart, bEnd, aLength, bLength, bR, bF, common, aIndexesF, aIndexesR, baDeltaLength };
    if (baDeltaLength % 2 === 0 ? divideEven(ctx, division) : divideOdd(ctx, division)) return;
    throw new Error(`diff-sequences: no overlap aStart=${aStart} aEnd=${aEnd} bStart=${bStart} bEnd=${bEnd}`);
  };
  // Transpose the halves so that `a` is the shorter sequence, lazily installing the mirrored
  // callback pair the first time this happens. Returns the new [aStart, aEnd, bStart, bEnd, transposed].
  const transposeHalves = (aStart, aEnd, bStart, bEnd, transposed, callbacks) => {
    const t = !transposed;
    if (t && callbacks.length === 1) {
      const { found, common } = callbacks[0];
      callbacks[1] = { found: (n, bc, ac) => found(n, ac, bc), common: (bi, ai) => common(ai, bi) };
    }
    return [bStart, bEnd, aStart, aEnd, t];
  };
  const findEmit = (division, found) => {
    const { nCommonPreceding, aCommonPreceding, bCommonPreceding, nCommonFollowing, aCommonFollowing, bCommonFollowing } = division;
    if (nCommonPreceding !== 0) found(nCommonPreceding, aCommonPreceding, bCommonPreceding);
    if (nCommonFollowing !== 0) found(nCommonFollowing, aCommonFollowing, bCommonFollowing);
  };
  const find = (nChange, aStart, aEnd, bStart, bEnd, transposed, callbacks, aIndexesF, aIndexesR, division) => {
    if (bEnd - bStart < aEnd - aStart) {
      [aStart, aEnd, bStart, bEnd, transposed] = transposeHalves(aStart, aEnd, bStart, bEnd, transposed, callbacks);
    }
    const { found, common } = callbacks[transposed ? 1 : 0];
    divide(nChange, aStart, aEnd, bStart, bEnd, common, aIndexesF, aIndexesR, division);
    // `division` is shared scratch that the recursion below overwrites: read this level's
    // middle snake before it (as jest's findSubsequences destructures it), or the common runs
    // emitted after it are the preceding half's, repeated or out of order (turbo-test#403)
    const own = { ...division };
    const { nChangePreceding, aEndPreceding, bEndPreceding, nChangeFollowing, aStartFollowing, bStartFollowing } = own;
    if (aStart < aEndPreceding && bStart < bEndPreceding) find(nChangePreceding, aStart, aEndPreceding, bStart, bEndPreceding, transposed, callbacks, aIndexesF, aIndexesR, division);
    findEmit(own, found);
    if (aStartFollowing < aEnd && bStartFollowing < bEnd) find(nChangeFollowing, aStartFollowing, aEnd, bStartFollowing, bEnd, transposed, callbacks, aIndexesF, aIndexesR, division);
  };
  const nCommonF = countF(0, aLength, 0, bLength, isCommon);
  if (nCommonF !== 0) foundSubsequence(nCommonF, 0, 0);
  if (aLength !== nCommonF || bLength !== nCommonF) {
    const aStart = nCommonF;
    const bStart = nCommonF;
    const nCommonR = countR(aStart, aLength - 1, bStart, bLength - 1, isCommon);
    const aEnd = aLength - nCommonR;
    const bEnd = bLength - nCommonR;
    const nCommonFR = nCommonF + nCommonR;
    if (aLength !== nCommonFR && bLength !== nCommonFR) {
      const division = { aCommonFollowing: 0, aCommonPreceding: 0, aEndPreceding: 0, aStartFollowing: 0, bCommonFollowing: 0, bCommonPreceding: 0, bEndPreceding: 0, bStartFollowing: 0, nChangeFollowing: 0, nChangePreceding: 0, nCommonFollowing: 0, nCommonPreceding: 0 };
      find(0, aStart, aEnd, bStart, bEnd, false, [{ found: foundSubsequence, common: isCommon }], [0], [0], division);
    }
    if (nCommonR !== 0) foundSubsequence(nCommonR, aEnd, bEnd);
  }
}
// jest-diff `diffLinesRaw`: [op, line] with op -1 delete, 1 insert, 0 common (the b line).
function __lineDiff(a, b) {
  const out = [];
  let ai = 0;
  let bi = 0;
  __diffSequences(a.length, b.length, (i, j) => a[i] === b[j], (n, ac, bc) => {
    for (; ai !== ac; ai++) out.push([-1, ai]);
    for (; bi !== bc; bi++) out.push([1, bi]);
    for (; n !== 0; n--, ai++, bi++) out.push([0, ai, bi]);
  });
  for (; ai !== a.length; ai++) out.push([-1, ai]);
  for (; bi !== b.length; bi++) out.push([1, bi]);
  return out;
}
// jest-diff `printAnnotation` (vitest's diff options: `- Expected` green, `+ Received` red).
// the annotation names: utils.diff's aAnnotation / bAnnotation while it runs
let __diffAnno = ['Expected', 'Received'];
const __annotation = () => `${__dcol.green(`- ${__diffAnno[0]}`)}\n${__dcol.red(`+ ${__diffAnno[1]}`)}\n\n`;
// jest-diff `joinAlignedDiffsNoExpand` (5 context lines, `@@` patch marks), each line as
// printDiffLine colours it: deleted green, inserted red, common dim, the marks yellow.
// joinAlignedDiffsNoExpand: whether common runs longer than the context are cut (`@@` marks)
function __diffsPatchHit(start, i, len, ctx, ctx2) {
  if (start === i) return false;
  const k = i - start;
  return k > (start === 0 || i === len ? ctx : ctx2);
}
function __diffsNeedPatch(diffs, ctx, ctx2) {
  const len = diffs.length;
  let i = 0;
  while (i !== len) {
    const start = i;
    while (i !== len && diffs[i][0] === 0) i++;
    if (__diffsPatchHit(start, i, len, ctx, ctx2)) return true;
    while (i !== len && diffs[i][0] !== 0) i++;
  }
  return false;
}
// __joinDiffs's main pass over the (op, line) sequence: a run of common lines first (deferred to
// commonRun), then every immediately-adjacent `-` and `+` as consecutive del/ins blocks.
function __joinDiffsOpRun(diffs, i, len, op, emit) {
  while (i !== len && diffs[i][0] === op) { emit(diffs[i][1]); i++; }
  return i;
}
function __joinDiffsLoop(diffs, len, commonRun, del, ins) {
  let i = 0;
  while (i !== len) {
    const start = i;
    while (i !== len && diffs[i][0] === 0) i++;
    if (start !== i) commonRun(start, i);
    i = __joinDiffsOpRun(diffs, i, len, -1, del);
    i = __joinDiffsOpRun(diffs, i, len, 1, ins);
  }
}
function __joinDiffs(diffs) {
  const ctx = 5;
  const ctx2 = ctx + ctx;
  const color = { '-': __dcol.green, '+': __dcol.red, ' ': __dcol.dim };
  const line = (ind, l) => (l.length ? color[ind](`${ind} ${l}`) : ind !== ' ' ? color[ind](ind) : '');
  const len = diffs.length;
  const patch = __diffsNeedPatch(diffs, ctx, ctx2);
  const lines = [];
  let mark = 0;
  if (patch) lines.push('');
  let aStart = 0, bStart = 0, aEnd = 0, bEnd = 0;
  const common = (l) => { lines.push(line(' ', l)); aEnd++; bEnd++; };
  const del = (l) => { lines.push(line('-', l)); aEnd++; };
  const ins = (l) => { lines.push(line('+', l)); bEnd++; };
  const patchMark = () => __dcol.yellow(`@@ -${aStart + 1},${aEnd - aStart} +${bStart + 1},${bEnd - bStart} @@`);
  // An inner common run (both ends are change lines): emit `ctx` lines on each side with a patch
  // mark between them when the gap is wider than `ctx2`; otherwise emit the whole run as-is.
  const innerCommonRun = (start, i) => {
    const k = i - start;
    if (k > ctx2) {
      for (let c = start; c !== start + ctx; c++) common(diffs[c][1]);
      lines[mark] = patchMark();
      mark = lines.length;
      lines.push('');
      const omit = k - ctx2;
      aStart = aEnd + omit; bStart = bEnd + omit; aEnd = aStart; bEnd = bStart;
      for (let c = i - ctx; c !== i; c++) common(diffs[c][1]);
    } else {
      for (let c = start; c !== i; c++) common(diffs[c][1]);
    }
  };
  // the common run diffs[start..i): leading / trailing ones keep `ctx` lines, inner ones `ctx`
  // on each side of a patch mark
  const commonRun = (start, i) => {
    if (start === 0) {
      if (i > ctx) { start = i - ctx; aStart = start; bStart = start; aEnd = aStart; bEnd = bStart; }
      for (let c = start; c !== i; c++) common(diffs[c][1]);
    } else if (i === len) {
      const end = i - start > ctx ? start + ctx : i;
      for (let c = start; c !== end; c++) common(diffs[c][1]);
    } else {
      innerCommonRun(start, i);
    }
  };
  __joinDiffsLoop(diffs, len, commonRun, del, ins);
  if (patch) lines[mark] = patchMark();
  return lines.join('\n');
}
// A single line of "" and no compare lines becomes an empty array, matching jest-diff's own
// collapse. Returns the normalized [aDisp, bDisp, aCmp, bCmp] for __diffLines to consume.
function __diffLinesPrep(aDisp, bDisp, aCmp, bCmp) {
  const empty = (l) => l.length === 1 && l[0].length === 0;
  if (empty(aDisp) && empty(aCmp)) { aDisp = []; aCmp = []; }
  if (empty(bDisp) && empty(bCmp)) { bDisp = []; bCmp = []; }
  if (aDisp.length !== aCmp.length || bDisp.length !== bCmp.length) { aCmp = aDisp; bCmp = bDisp; }
  return [aDisp, bDisp, aCmp, bCmp];
}
// jest-diff `diffLinesUnified2`: align by the compare lines, show the display lines; with
// `annotate` the `- Expected` / `+ Received` lines first (printDiffLines).
function __diffLines(aDisp, bDisp, aCmp = aDisp, bCmp = bDisp, annotate = false) {
  [aDisp, bDisp, aCmp, bCmp] = __diffLinesPrep(aDisp, bDisp, aCmp, bCmp);
  const diffs = __lineDiff(aCmp, bCmp).map((d) => (d[0] === -1 ? [-1, aDisp[d[1]]] : d[0] === 1 ? [1, bDisp[d[1]]] : [0, bDisp[d[2]]]));
  return (annotate ? __annotation() : '') + __joinDiffs(diffs);
}
// diff-match-patch's cleanup, as @vitest/utils' `diffStringsRaw(a, b, true)` runs it.
function __commonPrefix(t1, t2) {
  if (!t1 || !t2 || t1.charAt(0) !== t2.charAt(0)) return 0;
  let min = 0;
  let max = Math.min(t1.length, t2.length);
  let mid = max;
  let start = 0;
  while (min < mid) {
    if (t1.substring(start, mid) === t2.substring(start, mid)) { min = mid; start = min; } else max = mid;
    mid = Math.floor((max - min) / 2 + min);
  }
  return mid;
}
function __commonSuffix(t1, t2) {
  if (!t1 || !t2 || t1.charAt(t1.length - 1) !== t2.charAt(t2.length - 1)) return 0;
  let min = 0;
  let max = Math.min(t1.length, t2.length);
  let mid = max;
  let end = 0;
  while (min < mid) {
    if (t1.substring(t1.length - mid, t1.length - end) === t2.substring(t2.length - mid, t2.length - end)) { min = mid; end = min; } else max = mid;
    mid = Math.floor((max - min) / 2 + min);
  }
  return mid;
}
function __commonOverlapTrim(t1, t2, l1, l2) {
  if (l1 > l2) return [t1.substring(l1 - l2), t2];
  if (l1 < l2) return [t1, t2.substring(0, l1)];
  return [t1, t2];
}
function __commonOverlapLoop(t1, t2, len) {
  let best = 0;
  let length = 1;
  for (;;) {
    const found = t2.indexOf(t1.substring(len - length));
    if (found === -1) return best;
    length += found;
    if (found === 0 || t1.substring(len - length) === t2.substring(0, length)) { best = length; length++; }
  }
}
function __commonOverlap(t1, t2) {
  const l1 = t1.length;
  const l2 = t2.length;
  if (l1 === 0 || l2 === 0) return 0;
  [t1, t2] = __commonOverlapTrim(t1, t2, l1, l2);
  const len = Math.min(l1, l2);
  if (t1 === t2) return len;
  return __commonOverlapLoop(t1, t2, len);
}
// semanticScore's classes of the character at a boundary: non-alphanumeric, whitespace, line
// break, blank line (`blank`: the text's blank-line test at that end)
function __scoreSide(c, text, blank) {
  const nonAlnum = /[^a-z0-9]/i.test(c);
  const ws = nonAlnum && /\s/.test(c);
  const lb = ws && /[\r\n]/.test(c);
  return { nonAlnum, ws, lb, blank: lb && blank.test(text) };
}
// True when either edge has the flag — the symmetric half of __semanticRank's table.
function __semanticEither(x, y, key) { return x[key] || y[key]; }
// __semanticScore's rank table over the two edges' character classes.
const __semanticSplit = (x, y) => x.nonAlnum && !x.ws && y.ws;
function __semanticRank(x, y) {
  if (__semanticEither(x, y, 'blank')) return 5;
  if (__semanticEither(x, y, 'lb')) return 4;
  if (__semanticSplit(x, y)) return 3;
  if (__semanticEither(x, y, 'ws')) return 2;
  return __semanticEither(x, y, 'nonAlnum') ? 1 : 0;
}
function __semanticScore(one, two) {
  if (!one || !two) return 6;
  const x = __scoreSide(one.charAt(one.length - 1), one, /\n\r?\n$/);
  const y = __scoreSide(two.charAt(0), two, /^\r?\n\r?\n/);
  return __semanticRank(x, y);
}
function __losslessShiftSuffix(eq1, edit, eq2) {
  const off = __commonSuffix(eq1, edit);
  if (!off) return { eq1, edit, eq2 };
  const common = edit.substring(edit.length - off);
  return { eq1: eq1.substring(0, eq1.length - off), edit: common + edit.substring(0, edit.length - off), eq2: common + eq2 };
}
function __losslessBestShift(eq1, edit, eq2) {
  let bestEq1 = eq1, bestEdit = edit, bestEq2 = eq2;
  let bestScore = __semanticScore(eq1, edit) + __semanticScore(edit, eq2);
  while (edit.charAt(0) === eq2.charAt(0)) {
    eq1 += edit.charAt(0);
    edit = edit.substring(1) + eq2.charAt(0);
    eq2 = eq2.substring(1);
    const score = __semanticScore(eq1, edit) + __semanticScore(edit, eq2);
    if (score >= bestScore) { bestScore = score; bestEq1 = eq1; bestEdit = edit; bestEq2 = eq2; }
  }
  return { bestEq1, bestEdit, bestEq2 };
}
function __losslessApply(diffs, pointer, best) {
  if (diffs[pointer - 1][1] === best.bestEq1) return pointer;
  if (best.bestEq1) diffs[pointer - 1][1] = best.bestEq1;
  else { diffs.splice(pointer - 1, 1); pointer--; }
  diffs[pointer][1] = best.bestEdit;
  if (best.bestEq2) diffs[pointer + 1][1] = best.bestEq2;
  else { diffs.splice(pointer + 1, 1); pointer--; }
  return pointer;
}
function __cleanupSemanticLossless(diffs) {
  let pointer = 1;
  while (pointer < diffs.length - 1) {
    if (diffs[pointer - 1][0] === 0 && diffs[pointer + 1][0] === 0) {
      const shifted = __losslessShiftSuffix(diffs[pointer - 1][1], diffs[pointer][1], diffs[pointer + 1][1]);
      const best = __losslessBestShift(shifted.eq1, shifted.edit, shifted.eq2);
      pointer = __losslessApply(diffs, pointer, best);
    }
    pointer++;
  }
}
// cleanupMerge: factor a common prefix / suffix of the run's insertions and deletions out into
// the equalities around it; returns [pointer, tIns, tDel]
function __mergeFactor(diffs, pointer, nDel, nIns, tIns, tDel) {
  let n = __commonPrefix(tIns, tDel);
  if (n !== 0) {
    if (pointer - nDel - nIns > 0 && diffs[pointer - nDel - nIns - 1][0] === 0) diffs[pointer - nDel - nIns - 1][1] += tIns.substring(0, n);
    else { diffs.splice(0, 0, [0, tIns.substring(0, n)]); pointer++; }
    tIns = tIns.substring(n);
    tDel = tDel.substring(n);
  }
  n = __commonSuffix(tIns, tDel);
  if (n !== 0) {
    diffs[pointer][1] = tIns.substring(tIns.length - n) + diffs[pointer][1];
    tIns = tIns.substring(0, tIns.length - n);
    tDel = tDel.substring(0, tDel.length - n);
  }
  return [pointer, tIns, tDel];
}
// cleanupMerge at an equality ending a run of edits: the run as one deletion and one insertion
// (or the equality merged into the previous one); returns the new pointer
function __mergeRunMulti(diffs, pointer, nDel, nIns, tDel, tIns) {
  if (nDel !== 0 && nIns !== 0) [pointer, tIns, tDel] = __mergeFactor(diffs, pointer, nDel, nIns, tIns, tDel);
  pointer -= nDel + nIns;
  diffs.splice(pointer, nDel + nIns);
  if (tDel.length) { diffs.splice(pointer, 0, [-1, tDel]); pointer++; }
  if (tIns.length) { diffs.splice(pointer, 0, [1, tIns]); pointer++; }
  return pointer + 1;
}
function __mergeRun(diffs, pointer, nDel, nIns, tDel, tIns) {
  if (nDel + nIns > 1) return __mergeRunMulti(diffs, pointer, nDel, nIns, tDel, tIns);
  if (pointer !== 0 && diffs[pointer - 1][0] === 0) {
    diffs[pointer - 1][1] += diffs[pointer][1];
    diffs.splice(pointer, 1);
    return pointer;
  }
  return pointer + 1;
}
// cleanupMerge's second pass: single edits surrounded by equalities shift to eliminate one;
// returns whether any did
function __mergeShifts(diffs) {
  let changes = false;
  let pointer = 1;
  while (pointer < diffs.length - 1) {
    if (diffs[pointer - 1][0] === 0 && diffs[pointer + 1][0] === 0) {
      const prev = diffs[pointer - 1][1];
      const cur = diffs[pointer][1];
      const next = diffs[pointer + 1][1];
      if (cur.substring(cur.length - prev.length) === prev) {
        diffs[pointer][1] = prev + cur.substring(0, cur.length - prev.length);
        diffs[pointer + 1][1] = prev + next;
        diffs.splice(pointer - 1, 1);
        changes = true;
      } else if (cur.substring(0, next.length) === next) {
        diffs[pointer - 1][1] += next;
        diffs[pointer][1] = cur.substring(next.length) + next;
        diffs.splice(pointer + 1, 1);
        changes = true;
      }
    }
    pointer++;
  }
  return changes;
}
function __cleanupMergeStep(state, diffs) {
  const op = diffs[state.pointer][0];
  if (op === 1) { state.nIns++; state.tIns += diffs[state.pointer][1]; state.pointer++; return; }
  if (op === -1) { state.nDel++; state.tDel += diffs[state.pointer][1]; state.pointer++; return; }
  state.pointer = __mergeRun(diffs, state.pointer, state.nDel, state.nIns, state.tDel, state.tIns);
  state.nIns = 0; state.nDel = 0; state.tDel = ''; state.tIns = '';
}
function __cleanupMerge(diffs) {
  diffs.push([0, '']);
  const state = { pointer: 0, nDel: 0, nIns: 0, tDel: '', tIns: '' };
  while (state.pointer < diffs.length) __cleanupMergeStep(state, diffs);
  if (diffs.at(-1)?.[1] === '') diffs.pop();
  if (__mergeShifts(diffs)) __cleanupMerge(diffs);
}
// cleanupSemantic's last step: a deletion and insertion overlapping by at least half of either
// become deletion, equality, insertion
function __overlapsForward(diffs, pointer, deletion, insertion, o1) {
  diffs.splice(pointer, 0, [0, insertion.substring(0, o1)]);
  diffs[pointer - 1][1] = deletion.substring(0, deletion.length - o1);
  diffs[pointer + 1][1] = insertion.substring(o1);
}
function __overlapsReverse(diffs, pointer, deletion, insertion, o2) {
  diffs.splice(pointer, 0, [0, deletion.substring(0, o2)]);
  diffs[pointer - 1][0] = 1;
  diffs[pointer - 1][1] = insertion.substring(0, insertion.length - o2);
  diffs[pointer + 1][0] = -1;
  diffs[pointer + 1][1] = deletion.substring(o2);
}
function __overlapsAt(diffs, pointer) {
  const deletion = diffs[pointer - 1][1];
  const insertion = diffs[pointer][1];
  const o1 = __commonOverlap(deletion, insertion);
  const o2 = __commonOverlap(insertion, deletion);
  if (o1 >= o2) {
    if (o1 >= deletion.length / 2 || o1 >= insertion.length / 2) { __overlapsForward(diffs, pointer, deletion, insertion, o1); return true; }
    return false;
  }
  if (o2 >= deletion.length / 2 || o2 >= insertion.length / 2) { __overlapsReverse(diffs, pointer, deletion, insertion, o2); return true; }
  return false;
}
function __cleanupOverlaps(diffs) {
  let pointer = 1;
  while (pointer < diffs.length) {
    if (diffs[pointer - 1][0] === -1 && diffs[pointer][0] === 1) {
      if (__overlapsAt(diffs, pointer)) pointer++;
      pointer++;
    }
    pointer++;
  }
}
function __cleanupSemEqualityHit(lastEquality, ins1, del1, ins2, del2) {
  return lastEquality && lastEquality.length <= Math.max(ins1, del1) && lastEquality.length <= Math.max(ins2, del2);
}
function __cleanupSemStep(state, diffs) {
  const d = diffs[state.pointer];
  if (d[0] === 0) {
    state.equalities[state.nEq++] = state.pointer;
    state.ins1 = state.ins2; state.del1 = state.del2; state.ins2 = 0; state.del2 = 0;
    state.lastEquality = d[1];
    return;
  }
  if (d[0] === 1) state.ins2 += d[1].length;
  else state.del2 += d[1].length;
  if (!__cleanupSemEqualityHit(state.lastEquality, state.ins1, state.del1, state.ins2, state.del2)) return;
  diffs.splice(state.equalities[state.nEq - 1], 0, [-1, state.lastEquality]);
  diffs[state.equalities[state.nEq - 1] + 1][0] = 1;
  state.nEq -= 2;
  state.pointer = state.nEq > 0 ? state.equalities[state.nEq - 1] : -1;
  state.ins1 = 0; state.del1 = 0; state.ins2 = 0; state.del2 = 0;
  state.lastEquality = null;
  state.changes = true;
}
function __cleanupSemantic(diffs) {
  const state = { changes: false, equalities: [], nEq: 0, lastEquality: null, pointer: 0, ins1: 0, del1: 0, ins2: 0, del2: 0 };
  while (state.pointer < diffs.length) { __cleanupSemStep(state, diffs); state.pointer++; }
  if (state.changes) __cleanupMerge(diffs);
  __cleanupSemanticLossless(diffs);
  __cleanupOverlaps(diffs);
}
// @vitest/utils `diffStringsRaw(a, b, true)`: the character diff, cleaned up semantically.
function __diffStringsRaw(a, b) {
  const diffs = [];
  let ai = 0;
  let bi = 0;
  __diffSequences(a.length, b.length, (i, j) => a[i] === b[j], (n, ac, bc) => {
    if (ai !== ac) diffs.push([-1, a.slice(ai, ac)]);
    if (bi !== bc) diffs.push([1, b.slice(bi, bc)]);
    ai = ac + n;
    bi = bc + n;
    diffs.push([0, b.slice(bc, bi)]);
  });
  if (ai !== a.length) diffs.push([-1, a.slice(ai)]);
  if (bi !== b.length) diffs.push([1, b.slice(bi)]);
  __cleanupSemantic(diffs);
  return diffs;
}
// jest-diff `getAlignedDiffs`: the character diffs of two multi-line strings (a newline
// appended to each) as lines, the changed substrings of a line holding common ones inverse.
function __alignedDiffs(diffs) {
  const relevant = (op, line) => line.reduce((r, d) => r + (d[0] === 0 ? d[1] : d[0] === op && d[1].length !== 0 ? __dcol.inverse(d[1]) : ''), '');
  const changeBuffer = (op) => {
    const b = { line: [], lines: [] };
    b.pushLine = () => {
      b.lines.push(b.line.length !== 1 ? [op, relevant(op, b.line)] : b.line[0][0] === op ? b.line[0] : [op, b.line[0][1]]);
      b.line.length = 0;
    };
    b.isLineEmpty = () => b.line.length === 0;
    b.align = (d) => {
      if (d[1].includes('\n')) {
        const subs = d[1].split('\n');
        subs.forEach((sub, i) => {
          if (i < subs.length - 1) { b.line.push([op, sub]); b.pushLine(); }
          else if (sub.length !== 0) b.line.push([op, sub]);
        });
      } else b.line.push(d);
    };
    b.moveLinesTo = (lines) => { if (!b.isLineEmpty()) b.pushLine(); lines.push(...b.lines); b.lines.length = 0; };
    return b;
  };
  const del = changeBuffer(-1);
  const ins = changeBuffer(1);
  const lines = [];
  const pushChange = (d) => {
    const empty = d[1].length === 0;
    if (!empty || del.isLineEmpty()) del.line.push(d);
    if (!empty || ins.isLineEmpty()) ins.line.push(d);
  };
  const flush = () => { del.moveLinesTo(lines); ins.moveLinesTo(lines); };
  for (const d of diffs) {
    if (d[0] === -1) del.align(d);
    else if (d[0] === 1) ins.align(d);
    else if (d[1].includes('\n')) {
      const subs = d[1].split('\n');
      subs.forEach((sub, i) => {
        if (i === 0) {
          if (del.isLineEmpty() && ins.isLineEmpty()) { flush(); lines.push([0, sub]); }
          else { pushChange([0, sub]); flush(); }
        } else if (i < subs.length - 1) lines.push([0, sub]);
        else if (sub.length !== 0) pushChange([0, sub]);
      });
    } else pushChange(d);
  }
  flush();
  return lines;
}
// @vitest/utils `diffStringsUnified` for two different non-empty multi-line strings: aligned
// character diffs when they share a substring (but the appended newline), else a line diff.
function __diffStringsUnified(a, b) {
  const diffs = __diffStringsRaw(`${a}\n`, `${b}\n`);
  const last = diffs.length - 1;
  if (diffs.some((d, i) => d[0] === 0 && (i !== last || d[1] !== '\n'))) return __annotation() + __joinDiffs(__alignedDiffs(diffs));
  return __diffLines(a.split('\n'), b.split('\n'), undefined, undefined, true);
}
const __DIFF_CTOR_TYPE = new Map([[RegExp, 'regexp'], [Map, 'map'], [Set, 'set'], [Date, 'date']]);
function __diffType(v) {
  if (v === undefined) return 'undefined';
  if (v === null) return 'null';
  if (Array.isArray(v)) return 'array';
  if (typeof v !== 'object') return typeof v;
  return __DIFF_CTOR_TYPE.get(v.constructor) || 'object';
}
const __NO_DIFF = 'Compared values have no visual difference.';
// @vitest/utils `diff(expected, received)`; `annotate` false is its `omitAnnotationLines: true`.
// __vdiff's diff type of `a`: [type, omit the difference]; null when there is no diff (a
// user-defined asymmetric matcher, or one without getExpectedType like expect.anything)
function __vdiffType(a) {
  const type = __diffType(a);
  // an asymmetric matcher diffs as its expected type (vitest)
  if (type === 'object' && typeof a.asymmetricMatch === 'function') {
    if (a.$$typeof !== Symbol.for('jest.asymmetricMatcher')) return null;
    if (typeof a.getExpectedType !== 'function') return null;
    const expected = a.getExpectedType();
    return [expected, expected === 'string'];
  }
  return [type, false];
}
// __vdiff of objects (maps and sets sorted): by their pretty-format, falling back to the
// structure without toJSON when they serialize the same
function __vdiffSort(type, a, b) {
  if (type === 'map') return [new Map([...a.entries()].sort()), new Map([...b.entries()].sort())];
  if (type === 'set') return [new Set([...a.values()].sort()), new Set([...b.values()].sort())];
  return [a, b];
}
function __vdiffObjects(a, b, type, fmt, fallback, annotate) {
  const noDiff = __dcol.dim(__NO_DIFF);
  const objects = (opts) => {
    const ac = __pf(a, { ...opts, indent: 0 });
    const bc = __pf(b, { ...opts, indent: 0 });
    if (ac === bc) return noDiff;
    return __diffLines(__pf(a, opts).split('\n'), __pf(b, opts).split('\n'), ac.split('\n'), bc.split('\n'), annotate);
  };
  [a, b] = __vdiffSort(type, a, b);
  let d;
  let threw = false;
  try { d = objects(fmt); } catch (e) { threw = true; }
  if (d === undefined || d === noDiff) {
    d = objects(fallback);
    if (d !== noDiff && !threw) d = `${__dcol.dim('Compared values serialize to the same structure.\nPrinting internal object structure without calling `toJSON` instead.')}\n\n${d}`;
  }
  return d;
}
function __vdiffMismatch(a, b, fallback) {
  return `${__dcol.green(`- ${__diffAnno[0]}:`)}\n${__pf(a, fallback)}\n\n${__dcol.red(`+ ${__diffAnno[1]}:`)}\n${__pf(b, fallback)}`;
}
function __vdiffScalar(a, b, type, fmt, annotate) {
  if (type === 'string') return __diffLines(a.split('\n'), b.split('\n'), undefined, undefined, annotate);
  if (type === 'boolean' || type === 'number') {
    const af = __pf(a, fmt), bf = __pf(b, fmt);
    return af === bf ? '' : __diffLines(af.split('\n'), bf.split('\n'), undefined, undefined, annotate);
  }
  return undefined;
}
function __vdiff(a, b, annotate = false) {
  if (Object.is(a, b)) return '';
  const typed = __vdiffType(a);
  if (typed === null) return undefined;
  const [type, omitDifference] = typed;
  const fmt = { indent: 2, basic: false, maxDepth: 20, errors: true };
  const fallback = { ...fmt, maxDepth: 8, toJSON: false };
  if (type !== __diffType(b)) return __vdiffMismatch(a, b, fallback);
  if (omitDifference) return undefined;
  const scalar = __vdiffScalar(a, b, type, fmt, annotate);
  if (scalar !== undefined) return scalar;
  return __vdiffObjects(a, b, type, fmt, fallback, annotate);
}
function __ordinal(n) {
  const j = n % 10;
  const k = n % 100;
  if (j === 1 && k !== 11) return `${n}st`;
  if (j === 2 && k !== 12) return `${n}nd`;
  if (j === 3 && k !== 13) return `${n}rd`;
  return `${n}th`;
}
// vitest's `formatCalls` / `formatReturns`: each call (or return) diffed against `shown`, or listed.
function __formatCalls(spy, msg, shown) {
  const calls = spy.mock.calls;
  if (calls.length) {
    msg += `\n\nReceived:\n\n${calls.map((args, i) => {
      let s = `  ${__ordinal(i + 1)} ${spy.getMockName()} call:\n\n`;
      s += shown ? __vdiff(shown, args) : __stringify(args).split('\n').map((l) => `    ${l}`).join('\n');
      return `${s}\n`;
    }).join('\n')}`;
  }
  return `${msg}\n\nNumber of calls: ${calls.length}\n`;
}
function __formatReturns(spy, msg, shown, results = spy.mock.results) {
  if (results.length) {
    msg += `\n\nReceived:\n\n${results.map((r, i) => {
      let s = `  ${__ordinal(i + 1)} ${spy.getMockName()} call return:\n\n`;
      s += shown ? __vdiff(shown, r.value) : __stringify(r).split('\n').map((l) => `    ${l}`).join('\n');
      return `${s}\n`;
    }).join('\n')}`;
  }
  return `${msg}\n\nNumber of calls: ${spy.mock.calls.length}\n`;
}
// @vitest/expect getObjectSubset: `object` cut down to the keys `subset` names (the expected
// subset itself where they match), keeping the constructor; `stripped` counts what was cut.
function __objectSubset(object, subset) {
  let stripped = 0;
  const isObj = (x) => x != null && typeof x === 'object' && !Array.isArray(x);
  const keys = (x) => [...Object.keys(x), ...Object.getOwnPropertySymbols(x).filter((k) => Object.getOwnPropertyDescriptor(x, k)?.enumerable)];
  const inObj = (o, k) => !(!o || typeof o !== 'object' || o === Object.prototype) && (Object.hasOwn(o, k) || inObj(Object.getPrototypeOf(o), k));
  const withContext = (seen = new WeakMap()) => (object, subset) => {
    if (Array.isArray(object)) {
      if (Array.isArray(subset) && subset.length === object.length) return subset.map((sub, i) => withContext(seen)(object[i], sub));
    } else if (object instanceof Date) {
      return object;
    } else if (isObj(object) && isObj(subset)) {
      return trimObject(seen, object, subset);
    }
    return object;
  };
  const setTrimmedCtor = (trimmed, object) => {
    if (typeof object.constructor === 'function' && typeof object.constructor.name === 'string') {
      Object.defineProperty(trimmed, 'constructor', { enumerable: false, value: object.constructor });
    }
  };
  const trimKey = (seen, trimmed, object, subset, key) => {
    if (inObj(subset, key)) {
      trimmed[key] = seen.has(object[key]) ? seen.get(object[key]) : withContext(seen)(object[key], subset[key]);
      return;
    }
    if (seen.has(object[key])) return;
    stripped += 1;
    if (isObj(object[key])) stripped += keys(object[key]).length;
    withContext(seen)(object[key], subset[key]);
  };
  // an object cut down to the subset's keys (the subset itself when it matches)
  const trimObject = (seen, object, subset) => {
    if (__subsetMatches(object, subset)) return subset;
    const trimmed = {};
    seen.set(object, trimmed);
    setTrimmedCtor(trimmed, object);
    for (const key of keys(object)) trimKey(seen, trimmed, object, subset, key);
    return keys(trimmed).length > 0 ? trimmed : object;
  };
  return { subset: withContext()(object, subset), stripped };
}
// vitest's toMatchObject comparison: equals with [iterableEquality, subsetEquality].
function __subsetMatches(a, e) {
  return __equals(a, e, [...__customTesters, __iterableEquality, __subsetEquality]);
}

// @vitest/utils format's extra argument
const __formatExtra = (v) => (v === null || typeof v !== 'object' ? (typeof v === 'symbol' ? v.toString() : v) : __inspect(v));
// vitest 5's title inspect: pretty-format with singleQuote/unquoted keys, insertion-order,
// min layout with ' ' spacing, basic prototypes hidden, and adaptive maxDepth so a rendering
// of `truncate` characters or more re-runs at half the depth (collapsing nested values to
// `[Array]` / `[Object]`). taskTitleValueFormatTruncate defaults to 40 (turbo-test#439).
const __V_TITLE_OPTS = { singleQuote: true, quoteKeys: false, sortKeys: false, min: true, spacingInner: ' ', spacingOuter: ' ', basic: false, escape: false };
function __vTitlePF(v, maxDepth, maxWidth) {
  const opts = maxWidth == null ? { ...__V_TITLE_OPTS, maxDepth } : { ...__V_TITLE_OPTS, maxDepth, maxWidth };
  try { return __pf(v, { ...opts, toJSON: true }); }
  catch { return __pf(v, { ...opts, toJSON: false }); }
}
function __vTitleStringify(v, maxDepth, maxLength) {
  const out = __vTitlePF(v, maxDepth);
  return out.length >= maxLength && maxDepth > 1 ? __vTitleStringify(v, Math.floor(maxDepth / 2), maxLength) : out;
}
function __vTitleShortString(out, truncate) {
  let end = truncate - 1;
  if (end > 0 && out.charCodeAt(end - 1) >= 0xd800 && out.charCodeAt(end - 1) <= 0xdbff) end -= 1;
  return `'${out.slice(1, end)}…'`;
}
function __vTitleShortCollection(v, truncate) {
  let lo = 0, hi = truncate;
  while (lo + 1 < hi) {
    const mid = Math.floor((lo + hi) / 2);
    if (__vTitlePF(v, 1, mid).length <= truncate) lo = mid;
    else hi = mid;
  }
  return __vTitlePF(v, 1, lo);
}
function __vTitleIsCollection(type) {
  return type === '[object Array]' || type === '[object Object]' || type === '[object Set]' || type === '[object Map]';
}
function __vTitleInspect(v, truncate) {
  const maxLen = truncate || 1e4;
  const out = __vTitleStringify(v, 10, maxLen);
  if (!truncate || out.length <= truncate) return out;
  const type = Object.prototype.toString.call(v);
  if (typeof v === 'string') return __vTitleShortString(out, truncate);
  if (__vTitleIsCollection(type)) {
    return __vTitleShortCollection(v, truncate);
  }
  return __vTitlePF(v, 0);
}
// @vitest/utils format's %s object branch: a custom toString wins, else vitest's pretty-format
// title inspect (truncated to taskTitleValueFormatTruncate).
function __formatOneSObject(v) {
  return (typeof v.toString === 'function' && v.toString !== Object.prototype.toString) ? v.toString() : __vTitleInspect(v, 40);
}
function __formatOneS(v) {
  if (typeof v === 'bigint') return `${v}n`;
  if (typeof v === 'number' && v === 0 && 1 / v < 0) return '-0';
  if (typeof v === 'object' && v !== null) return __formatOneSObject(v);
  return String(v);
}
// @vitest/utils format's %j: a circular value is `[Circular]`
function __formatOneJ(v) {
  try { return JSON.stringify(v); } catch (e) {
    const m = String(e && e.message);
    if (/circular structure|cyclic structures|cyclic object/.test(m)) return '[Circular]';
    throw e;
  }
}
// @vitest/utils format %d: BigInt -> "123n", Symbol -> "NaN", else Number(v).
function __formatOneD(v) {
  if (typeof v === 'bigint') return `${v}n`;
  if (typeof v === 'symbol') return 'NaN';
  return Number(v).toString();
}
// @vitest/utils format %i: BigInt -> "123n", else parseInt(String(v)).
function __formatOneI(v) { return typeof v === 'bigint' ? `${v}n` : Number.parseInt(String(v)).toString(); }
// @vitest/utils `format(spec, item)` for one placeholder.
const __FORMAT_ONE = {
  '%%': (v) => `% ${__formatExtra(v)}`,
  '%s': __formatOneS,
  '%d': __formatOneD,
  '%i': __formatOneI,
  '%f': (v) => Number.parseFloat(String(v)).toString(),
  '%o': (v) => __inspect(v, { truncate: 40, seen: [], noPlusZero: true }),
  '%O': (v) => __inspect(v, { truncate: 40, seen: [], noPlusZero: true }),
  '%c': () => '',
  '%j': __formatOneJ,
};
function __formatOne(spec, item) {
  const fn = __FORMAT_ONE[spec];
  return fn ? fn(item) : undefined;
}
function __objectAttr(source, path, dflt) {
  let r = source;
  for (const k of path.replace(/\[(\d+)\]/g, '.$1').split('.')) {
    r = new Object(r)[k];
    if (r === undefined) return dflt;
  }
  return r;
}
function __negZeroOrNaN(v) {
  if (Object.is(v, -0)) return true;
  if (!Number.isNaN(v) || typeof v !== 'number') return false;
  const f = new Float64Array([v]);
  return new Uint32Array(f.buffer)[1] >>> 31 === 1;
}
// vitest's %# / %$ substitutions: round-trip %% through a sentinel so a literal %% is preserved.
function __formatTitleIndices(template, idx) {
  return template.replace(/%%/g, '__tt_escaped_%__').replace(/%#/g, `${idx}`).replace(/%\$/g, `${idx + 1}`).replace(/__tt_escaped_%__/g, '%%');
}
// For each %f whose corresponding item is -0 or NaN, swap in `-%f` so util.format keeps the sign.
function __formatTitleHandleF(template, items) {
  (template.match(/%f/g) || []).forEach((_, i) => {
    if (__negZeroOrNaN(items[i])) {
      let n = 0;
      template = template.replace(/%f/g, (m) => (++n === i + 1 ? '-%f' : m));
    }
  });
  return template;
}
// Weave __formatOne specifiers (`%s`, `%d`, …) with `attrs` substitutions around them.
function __formatTitleJoin(template, items, attrs, count) {
  let out = '';
  let last = 0;
  let i = 0;
  for (const m of template.matchAll(/%[sdjifoOc%]/g)) {
    if (last < m.index) out += attrs(template.slice(last, m.index));
    out += i < count ? __formatOne(m[0], items[i++]) : m[0];
    last = m.index + m[0].length;
  }
  if (last < template.length) out += attrs(template.slice(last));
  return out;
}
// Vitest 5 `$key.path`: a string value prints unquoted (truncated to 40), other values go
// through vitest's title inspect (turbo-test#439).
function __vTitleTruncStr(s, max) {
  if (s.length <= max) return s;
  let end = max - 1;
  if (end > 0 && s[end - 1] >= '\ud800' && s[end - 1] <= '\udbff') end--;
  return `${s.slice(0, end)}…`;
}
function __vTitleAttrValue(v) {
  if (typeof v === 'string') return __vTitleTruncStr(v, 40);
  return __vTitleInspect(v, 40);
}
function __formatTitleAttrs(items, isObjectItem) {
  return (str) => str.replace(/\$([$\w.]+)/g, (_, key) => {
    const isArrayKey = /^\d+$/.test(key);
    if (!isObjectItem && !isArrayKey) return `$${key}`;
    const el = isArrayKey ? __objectAttr(items, key) : undefined;
    return __vTitleAttrValue(isObjectItem ? __objectAttr(items[0], key, el) : el);
  });
}
function __formatTitle(template, items, idx) {
  if (template.includes('%#') || template.includes('%$')) template = __formatTitleIndices(template, idx);
  const count = template.split('%').length - 1;
  if (template.includes('%f')) template = __formatTitleHandleF(template, items);
  const isObjectItem = items[0] != null && typeof items[0] === 'object' && !Array.isArray(items[0]);
  return __formatTitleJoin(template, items, __formatTitleAttrs(items, isObjectItem), count);
}
function __formatName(name) {
  return typeof name === 'string' ? name : typeof name === 'function' ? name.name || '<anonymous>' : String(name);
}
// A tagged-template table (`` test.each`a | b ${1} | ${2}` ``) as one object per row.
function __eachCases(cases, targs) {
  if (!Array.isArray(cases) || !targs.length) return cases;
  const header = cases.join('').trim().replace(/ /g, '').split('\n').map((l) => l.split('|'))[0];
  const rows = [];
  for (let r = 0; r < Math.floor(targs.length / header.length); r++) {
    const row = {};
    header.forEach((h, c) => { row[h] = targs[r * header.length + c]; });
    rows.push(row);
  }
  return rows;
}
// one row's task; without a handler it has no function (vitest: a todo)
function __registerRow(register, title, opts, handler, fn) {
  if (typeof handler === 'function') register(title, fn, opts);
  else register(title, opts);
}
// `.each`: one task per row, the row spread into the handler when every row is an array. A file
// with Jest's behaviour (a Jest project, or `--compat jest`) gets jest-each's instead.
function __each(register, cases, targs) {
  if (globalThis.__ttJestProject) return __jestEach(register, cases, targs);
  cases = __eachCases(cases, targs);
  return (name, a, b) => {
    const title = __formatName(name);
    const fnFirst = typeof a === 'function';
    const handler = fnFirst ? a : b;
    const opts = fnFirst ? b : a;
    const spread = cases.every(Array.isArray);
    // its tests are `each` tasks (vitest's `task.each`)
    const outer = __inEach;
    __inEach = true;
    cases.forEach((row, idx) => {
      const items = Array.isArray(row) ? row : [row];
      const args = spread ? items : [row];
      // the handler gets the row only, never the test context (vitest)
      __registerRow(register, __formatTitle(title, items, idx), opts, handler, () => handler(...args));
    });
    __inEach = outer;
  };
}

// `.for` (turbo-test#68): like `.each`, but the row is passed as ONE argument (never spread),
// followed by the test context for a test (with its fixtures under it.extend, turbo-test#96). A
// `describe.for` body gets the row only.
function __for(register, cases, targs, isSuite) {
  cases = __eachCases(cases, targs);
  return (name, a, b) => {
    const title = __formatName(name);
    const fnFirst = typeof a === 'function';
    const handler = fnFirst ? a : b;
    const opts = fnFirst ? b : a;
    cases.forEach((item, idx) => {
      const fn = isSuite ? () => handler(item) : (ctx) => handler(item, ctx);
      __registerRow(register, __formatTitle(title, item == null ? [] : Array.isArray(item) ? item : [item], idx), opts, handler, fn);
    });
  };
}

// ---- jest-each (Jest 30's `.each`, for files with Jest's behaviour) ----
// An array table: a title with no placeholder over object rows interpolates `$key.path` (each
// row one argument); otherwise every row is spread when all are arrays, else passed as ONE
// argument, and the placeholders take the row's values in turn (%p pretty-format, %j JSON, the
// rest node's util.format; %# / %$ the index / 1-based index, %% a literal %). A tagged template
// is one object per line, interpolated as `$key.path`. A malformed table registers one test
// under the bare title that throws jest-each's error.
const __JE_ESC = '@@__JEST_EACH_PLACEHOLDER_ESCAPE__@@';
const __JE_PLACEHOLDER = /%[#Odfijops]/;
const __JE_HEADINGS = /^\n\s*[^\s]+\s*(\|\s*[^\s]+\s*)*\n/g;
const __jePretty = (v) => __pf(v, { maxDepth: 1, min: true });
const __jeEscape = (title) => title.replaceAll('%%', __JE_ESC);
// jest-util convertDescriptorToString
function __jeDescriptor(d) {
  if (typeof d === 'string') return d;
  if (typeof d === 'number' || d === undefined) return `${d}`;
  if (typeof d === 'function' && d.name) return d.name;
  throw new Error(`Invalid first argument, ${d}. It must be a named class, named function, number, or string.`);
}
// %j: `[Circular]` for a cyclic value, a bigint as its literal
function __jeIsCyclic(v, ancestors) {
  if (v === null || typeof v !== 'object') return false;
  if (ancestors.includes(v)) return true;
  const nested = [...ancestors, v];
  return Object.values(v).some((e) => __jeIsCyclic(e, nested));
}
const __jeJson = (v) => (__jeIsCyclic(v, []) ? '[Circular]' : `${JSON.stringify(v, (_, e) => (typeof e === 'bigint' ? `${e}n` : e))}`);
// one row value into the title's first placeholder (a `%` in a string value is kept literal)
function __jeFormatOne(title, value) {
  const m = title.match(__JE_PLACEHOLDER);
  if (!m) return title;
  const v = typeof value === 'string' ? value.replaceAll('%', __JE_ESC) : value;
  if (m[0] === '%p') return title.replace('%p', () => __jePretty(v));
  if (m[0] === '%j') return title.replace('%j', () => __jeJson(v));
  return __nodeFormat(title, v);
}
function __jeFormatTitle(title, row, idx) {
  const start = __jeEscape(title).replace('%#', String(idx)).replace('%$', String(idx + 1));
  return row.reduce((t, v) => __jeFormatOne(t, v), start).replaceAll(__JE_ESC, '%');
}
// `$key.path`: the value at the path (stopping where it ends), a primitive as a string, else
// pretty-formatted; `$#` the row index
function __jeGetPath(t, [head, ...tail]) {
  if (t === null) return 'null';
  if (t === undefined) return 'undefined';
  if (!head || !Object.prototype.hasOwnProperty.call(t, head)) return t;
  return __jeGetPath(t[head], tail);
}
const __jeVarValue = (v) => (Object(v) !== v ? String(v) : __jePretty(v));
const __jeRegexEscape = (s) => s.replaceAll(/[$()*+.?[\\\]^{|}]/g, '\\$&');
function __jeInterpolate(title, template, idx) {
  const keys = Object.keys(template).filter((k) => k.length > 0).sort((a, b) => b.length - a.length);
  if (keys.length === 0) return title.replace('$#', `${idx}`);
  const re = new RegExp(`\\$(${keys.map(__jeRegexEscape).join('|')})[.\\w]*`, 'g');
  return title.replaceAll(re, (m) => __jeVarValue(__jeGetPath(template, m.slice(1).split('.')))).replace('$#', `${idx}`);
}
const __jeTaggedNoData = (t) => (typeof t[0] === 'string' && t[0].trim() === ''
  ? 'Error: `.each` called with an empty Tagged Template Literal of table data.\n'
  : 'Error: `.each` called with a Tagged Template Literal with no data, remember to interpolate with ${expression} syntax.\n');
function __jeValidateArray(table) {
  if (!Array.isArray(table)) throw new TypeError(`\`.each\` must be called with an Array or Tagged Template Literal.\n\nInstead was called with: ${__jePretty(table)}\n`);
  if (table.raw !== undefined) throw new Error(__jeTaggedNoData(table));
  if (table.length === 0) throw new Error('Error: `.each` called with an empty Array of table data.\n');
}
const __jeIsTemplates = (title, table) => !__JE_PLACEHOLDER.test(__jeEscape(title))
  && !table.every(Array.isArray) && table.every((c) => c != null && typeof c === 'object');
function __jeArrayRows(title, table) {
  __jeValidateArray(table);
  if (__jeIsTemplates(title, table)) {
    return table.map((t, i) => ({ args: [t], title: __jeInterpolate(title, t, i).replaceAll('%%', '%') }));
  }
  const rows = table.every(Array.isArray) ? table : table.map((c) => [c]);
  return rows.map((row, i) => ({ args: row, title: __jeFormatTitle(title, row, i) }));
}
function __jeHeadings(first) {
  const m = String(first).match(__JE_HEADINGS);
  if (m === null) throw new Error(`Table headings do not conform to expected format:\n\nheading1 | headingN\n\nReceived:\n\n${__pf(first, {})}`);
  return m[0].replaceAll(/\s/g, '').split('|');
}
function __jeMissing(headings, data) {
  const n = headings.length - (data.length % headings.length);
  return `Not enough arguments supplied for given headings:\n${headings.join(' | ')}\n\nReceived:\n${__pf(data, {})}\n\nMissing ${n} argument${n === 1 ? '' : 's'}`;
}
function __jeTemplateRows(title, strings, data) {
  const headings = __jeHeadings(strings[0]);
  if (data.length % headings.length > 0) throw new Error(__jeMissing(headings, data));
  const rows = [];
  for (let i = 0; i < data.length / headings.length; i++) {
    const t = Object.fromEntries(headings.map((h, c) => [h, data[i * headings.length + c]]));
    rows.push({ args: [t], title: __jeInterpolate(title, t, i) });
  }
  return rows;
}
// its tests are `each` tasks (vitest's `task.each`); the body gets the row's arguments only
function __jeRegister(register, rows, test, timeout) {
  const outer = __inEach;
  __inEach = true;
  try {
    for (const r of rows) register(r.title, () => test(...r.args), timeout);
  } finally { __inEach = outer; }
}
// jest-each `bind`: `.each(table)(title, fn, timeout)` / `.each\`…\`(title, fn, timeout)`
function __jestEach(register, table, data) {
  return (name, test, timeout) => {
    const title = __jeDescriptor(name);
    let rows;
    try {
      rows = data.length === 0 ? __jeArrayRows(title, table) : __jeTemplateRows(title, table, data);
    } catch (e) {
      const err = new Error(e.message);
      return register(title, () => { throw err; });
    }
    __jeRegister(register, rows, test, timeout);
  };
}

// ---- the test file's scope for its hoisted vi.mock factories (turbo-test#72, mock_scope.rs) ----
// The prepass runs the factories inside `with (__ttScopeOf(file))`: the file's top-level names the
// factories mention (__ttScopeNames) resolve through getters / setters the file itself registers
// when it runs (__ttScopeBind); read before that, a name is in its temporal dead zone.
// One scope per file (the test file, each setup file: turbo-test#205), keyed by its path.
const __tdz = (k) => {
  const error = new ReferenceError(`Cannot access '${k}' before initialization`);
  __ttEarlyReads.add(error);
  return error;
};
const __scopes = new Map();
const __mkScope = () => {
  // `early`: the values of the `var`s among them before the file runs (they are never in a dead zone)
  const sc = { names: new Set(), get: new Map(), set: new Map(), early: new Map() };
  sc.proxy = new Proxy(Object.create(null), {
    has: (_, k) => sc.names.has(k),
    get: (_, k) => {
      if (typeof k !== 'string') return undefined; // `with` asks for Symbol.unscopables
      const g = sc.get.get(k);
      if (g) return g();
      if (sc.early.has(k)) return sc.early.get(k);
      throw __tdz(k);
    },
    set: (_, k, v) => {
      const set = sc.set.get(k);
      if (set) { set(v); return true; }
      if (sc.early.has(k)) { sc.early.set(k, v); return true; }
      throw sc.get.has(k) ? new TypeError('Assignment to constant variable.') : __tdz(k);
    },
  });
  return sc;
};
const __scopeFor = (file) => {
  let sc = __scopes.get(file);
  if (!sc) { sc = __mkScope(); __scopes.set(file, sc); }
  return sc;
};
let __ttScopeFile; // whose factories the prepass runs
const __ttScopeBound = (file) => !file || !__scopes.has(file) || __scopes.get(file).get.size > 0;
globalThis.__ttScopeNames = (file, names, vars) => {
  const sc = __scopeFor(file);
  __ttScopeFile = file;
  sc.names = new Set(names); sc.get.clear(); sc.set.clear();
  sc.early = new Map(vars.map((name) => [name, undefined]));
};
globalThis.__ttScopeOf = (file) => __scopeFor(file).proxy;
globalThis.__ttScopeBind = (file, get, set) => {
  const sc = __scopeFor(file);
  for (const k of Object.keys(get)) sc.get.set(k, get[k]);
  for (const k of Object.keys(set)) sc.set.set(k, set[k]);
  // what a factory assigned to a `var` before the file ran
  for (const [k, v] of sc.early) if (v !== undefined && sc.set.has(k) && sc.get.get(k)() === undefined) sc.set.get(k)(v);
  sc.early.clear();
};

// ---- collector: describe / it / hooks ----
// A suite's `tasks` hold its tests and child suites (`suite: true`) in declaration order: vitest
// runs and reports them in that order (turbo-test#64).
const root = { name: '', tasks: [], suite: true, hooks: { be: [], ae: [], ba: [], aa: [] }, parent: null };
let current = root;

// ---- test tags (vitest's `tags` option, `tagsFilter` and `strictTags`) ----
// Config → host → globals: `__TT_TAGS` (the config's tag definitions), `__TT_TAGS_FILTER` (the
// filter expressions, every one must match), `__TT_TAGS_FAULT` (why the config may
// define more tags), `__TT_STRICT_TAGS` (false: undefined tags allowed), `__ttFileTags` (the file's `@module-tag` docblock tags). A task's tags are its file's, its
// describes' and its own, without repeats (vitest's createSuiteCollector).
const __tagList = (v) => (v == null ? [] : Array.isArray(v) ? v : [v]);
const __tagDefs = () => globalThis.__TT_TAGS || [];
function __noTagsError(tag, prefix) {
  if (globalThis.__TT_TAGS_FAULT) return new Error(`Cannot read the ${prefix} "${tag}" from the config: ${globalThis.__TT_TAGS_FAULT}`);
  const defs = __tagDefs();
  if (!defs.length) return new Error(`The Vitest config doesn't define any "tags", cannot apply "${tag}" ${prefix} for this test. See: https://vitest.dev/guide/test-tags`);
  return new Error(`The ${prefix} "${tag}" is not defined in the configuration. Available tags are:\n${defs.map((d) => `- ${d.name}${d.description ? `: ${d.description}` : ''}`).join('\n')}`);
}
function __validateTags(tags) {
  // a definition that could not be read may skip the test: an error also without strictTags
  if (!tags.length || (globalThis.__TT_STRICT_TAGS === false && !globalThis.__TT_TAGS_FAULT)) return;
  const known = new Set(__tagDefs().map((d) => d.name));
  for (const tag of tags) if (!known.has(tag)) throw __noTagsError(tag, 'tag');
}
const __fileTags = () => globalThis.__ttFileTags || [];
// The runner sets a file's tags before any of its code runs: an undefined one throws here, and the
// file is not imported (vitest's collectTests).
globalThis.__ttSetFileTags = (tags) => {
  globalThis.__ttFileTags = tags;
  __validateTags(tags);
};
// a task object's own copy of the tags of its collected test / describe `x`
const __taskTags = (x) => (x.tags || []).slice();
// the tags the next task inherits: the enclosing describe's, at the top level the file's
const __parentTags = () => (current === root ? __fileTags() : current.tags);
// a describe's or test's tags: the inherited ones plus its own `tags` option (validated);
// compiling the filter here reports a bad expression as the file's load error
function __ownTags(own) {
  const tags = __tagList(own && own.tags);
  __validateTags(tags);
  __tt.tagsFilter;
  return [...new Set([...__parentTags(), ...tags])];
}
// A tag's test options (vitest's TestTagDefinition: timeout, retry, repeats, concurrent, skip,
// only, todo, fails, meta) apply to its tests: the lowest `priority` number last, so it wins; a
// test's own options beat them all, and they beat its describes'.
const __TAG_NUMBER_KEYS = ['timeout', 'retry', 'repeats'];
const __TAG_FLAG_KEYS = ['concurrent', 'skip', 'only', 'todo', 'fails'];
const __tagPriority = (def) => (def.priority === undefined ? Infinity : Number(def.priority));
function __tagOptions(tags) {
  const defs = tags.map((name) => __tagDefs().find((d) => d.name === name)).filter(Boolean);
  const options = {};
  for (const def of defs.sort((a, b) => __tagPriority(b) - __tagPriority(a))) __assignTagDef(options, def);
  return options;
}
// one tag definition's options over `options` (a defined value replaces, `meta` merges)
function __assignTagDef(options, def) {
  for (const key of __TAG_NUMBER_KEYS) if (def[key] !== undefined) options[key] = Number(def[key]);
  for (const key of __TAG_FLAG_KEYS) if (def[key] !== undefined) options[key] = !!def[key];
  if (def.meta) options.meta = { ...options.meta, ...def.meta };
}
const __defined = (o) => Object.fromEntries(Object.entries(o).filter(([, value]) => value !== undefined));
// A test's options (vitest's `task`): its describes', then its tags', then its own, which the call's
// chain (`chain`: `{ skip: true }` for it.skip) comes before. `meta` merges: tags, describes, own.
function __testOptions(o, chain) {
  const tags = __ownTags(o);
  const parent = __parentOpts(current);
  const tagged = __tagOptions(tags);
  return { ...parent, ...tagged, ...chain, ...__defined(o), tags, meta: { ...tagged.meta, ...parent.meta, ...o.meta } };
}
// the one mode of a test: `only`, then `skip`, then `todo` (also a test without a function; Jest's
// runs)
function __testMode(options, fn) {
  if (options.only) return 'only';
  if (options.skip) return 'skip';
  return options.todo || !(fn || globalThis.__ttJestProject) ? 'todo' : 'run';
}
// The filter expression language: `&&` / `and`, `||` / `or`, `!` / `not`, parentheses and `*`
// wildcards in a tag. A lone `&` or `|` is an error here (vitest's tokenizer never returns).
const __TAG_OPERATORS = [
  [/^\(/, 'LPAREN'], [/^\)/, 'RPAREN'], [/^!/, 'NOT'], [/^&&/, 'AND'], [/^\|\|/, 'OR'],
  [/^and(?=\s|\)|$)/i, 'AND'], [/^or(?=\s|\)|$)/i, 'OR'], [/^not(?=\s)/i, 'NOT'],
];
const __TAG_TOKEN_NAMES = { AND: 'and', OR: 'or', NOT: 'not', LPAREN: '(', RPAREN: ')', EOF: 'end of expression' };
const __tagShow = (token) => (token.type === 'TAG' ? token.value : __TAG_TOKEN_NAMES[token.type]);
function __tagTokenAt(rest) {
  for (const [re, type] of __TAG_OPERATORS) {
    const m = re.exec(rest);
    if (m) return { type, len: m[0].length };
  }
  const word = /^[^ \t()!&|]+/.exec(rest);
  return word && { type: 'TAG', value: word[0], len: word[0].length };
}
function __tagTokens(expr) {
  const tokens = [];
  let i = 0;
  while (i < expr.length) {
    if (expr[i] === ' ' || expr[i] === '\t') { i++; continue; }
    const token = __tagTokenAt(expr.slice(i));
    if (!token) throw new Error(`Invalid tags expression: unexpected "${expr[i]}" in "${expr}"`);
    tokens.push(token);
    i += token.len;
  }
  tokens.push({ type: 'EOF' });
  return tokens;
}
const __tagInvalid = (s, message) => new Error(`Invalid tags expression: ${message} in "${s.expr}"`);
function __tagUnexpected(s) {
  const token = s.tokens[s.pos];
  return __tagInvalid(s, token.type === 'EOF' ? 'unexpected end of expression' : `unexpected "${__tagShow(token)}"`);
}
function __tagMatcher(pattern) {
  const defs = __tagDefs();
  if (!pattern.includes('*')) {
    if (!defs.some((d) => d.name === pattern)) throw __noTagsError(pattern, 'tag pattern');
    return (tags) => tags.includes(pattern);
  }
  const re = new RegExp(`^${pattern.replace(/[.+?^${}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*')}$`);
  if (!defs.some((d) => re.test(d.name))) throw __noTagsError(pattern, 'tag pattern');
  return (tags) => tags.some((tag) => re.test(tag));
}
function __tagExpectClose(s) {
  const token = s.tokens[s.pos++];
  if (token.type === 'RPAREN') return;
  throw __tagInvalid(s, token.type === 'EOF' ? 'missing closing ")"' : `expected ")" but got "${__tagShow(token)}"`);
}
function __tagPrimary(s) {
  const token = s.tokens[s.pos];
  if (token.type === 'TAG') { s.pos++; return __tagMatcher(token.value); }
  if (token.type !== 'LPAREN') throw __tagUnexpected(s);
  s.pos++;
  const inner = __tagOr(s);
  __tagExpectClose(s);
  return inner;
}
function __tagUnary(s) {
  if (s.tokens[s.pos].type !== 'NOT') return __tagPrimary(s);
  s.pos++;
  const operand = __tagUnary(s);
  return (tags) => !operand(tags);
}
function __tagBinary(s, type, operand, combine) {
  let left = operand(s);
  while (s.tokens[s.pos].type === type) {
    s.pos++;
    left = combine(left, operand(s));
  }
  return left;
}
const __tagAnd = (s) => __tagBinary(s, 'AND', __tagUnary, (l, r) => (tags) => l(tags) && r(tags));
const __tagOr = (s) => __tagBinary(s, 'OR', __tagAnd, (l, r) => (tags) => l(tags) || r(tags));
function __tagExpression(expr) {
  const s = { tokens: __tagTokens(expr), pos: 0, expr };
  const matcher = __tagOr(s);
  if (s.tokens[s.pos].type !== 'EOF') throw __tagUnexpected(s);
  return matcher;
}
function __compileTagsFilter() {
  const expressions = globalThis.__TT_TAGS_FILTER;
  if (!expressions || !expressions.length) return null;
  const matchers = expressions.map(__tagExpression);
  return (tags) => matchers.every((matches) => matches(tags));
}
// whether the tags filter leaves out test `t` (the name pattern's twin; a left-out test is skipped)
// (once for each test, in their order, as vitest: a sticky pattern goes on from its last match)
const __nameMatches = (t, fullName) => (t.nameMatches ??= !__tt.namePattern || fullName.match(__tt.namePattern) !== null);
const __testFiltered = (t, fullName) => !__nameMatches(t, fullName) || __tagsFilteredOut(t);
const __tagsFilteredOut = (t) => { const filter = __tt.tagsFilter; return !!filter && !filter(t.tags); };

// A describe's options object (`describe(name, { repeats }, fn)`) is merged over its enclosing
// suite's, and its tests inherit them (vitest's createSuite / createTest).
// (Jest's describe has no timeout)
const __suiteOptions = (a, b) => (a && typeof a === 'object' ? a : __normTestOptsForFn(globalThis.__ttJestProject ? undefined : b));
// `.concurrent` / `.sequential` (turbo-test#256): the modifier of the call being made (vitest's
// chainable context), read by describe / the test collector (not inside a describe's body)
let __chain = '';
// it.concurrent / describe.sequential …: `target` called with the modifier set; its members
// (`.each`, `.skip`, `.fails` …) and the functions they return carry it too
function __withChain(target, mode) {
  return new Proxy(target, {
    apply(f, self, args) {
      const prev = __chain;
      __chain = mode;
      try {
        const r = Reflect.apply(f, self, args);
        return typeof r === 'function' ? __withChain(r, mode) : r;
      } finally { __chain = prev; }
    },
    get(f, k) {
      const v = Reflect.get(f, k);
      return typeof v === 'function' && k !== 'concurrent' && k !== 'sequential' ? __withChain(v, mode) : v;
    },
  });
}
// the options a suite's tests and nested suites inherit: the enclosing suite's (the root's:
// `sequence.concurrent`, host → __TT_SEQUENCE_CONCURRENT or its project's config), then its own, with vitest's
// createSuite precedence of concurrent / sequential
const __runsConcurrently = () => !!(globalThis.__TT_SEQUENCE_CONCURRENT || __ttConfig.sequenceConcurrent);
const __parentOpts = (s) => s.opts || (__runsConcurrently() ? { concurrent: true } : {});
// Suite is concurrent per own/chain/sequential=false; dual for __suiteSelfSeq.
function __suiteSelfCon(own, chain) { return !!own.concurrent || chain === 'concurrent' || own.sequential === false; }
function __suiteSelfSeq(own, chain) { return !!own.sequential || chain === 'sequential' || own.concurrent === false; }
const __inheritOptions = (parent, own) => ({ ...parent, ...__defined(own), meta: { ...parent.meta, ...own.meta } });
function __suiteOpts(parent, own, chain) {
  const cs = __suiteSelfCon(own, chain);
  const ss = __suiteSelfSeq(own, chain);
  const o = __inheritOptions(__parentOpts(parent), own);
  const isC = !!(cs || (o.concurrent && !ss));
  const isS = !!(ss || (o.sequential && !cs));
  o.concurrent = isC && !isS;
  o.sequential = isS && !isC;
  return o;
}
// a describe's one mode, from the call's chain (`chained`) or its options: `only`, `skip`, `todo`
function __setSuiteMode(suite, chained) {
  const mode = ['only', 'skip', 'todo'].find((m) => m === chained || suite.opts[m]);
  if (mode === 'only') suite.only = __tt.hasOnly = true;
  else if (mode) suite.mode = mode;
}
// (under names of their own: `globals: false` and Jest's `injectGlobals: false` take the globals away)
const __describeApi = function describe(name, a, b) { return __describe(name, a, b); };
function __describe(name, a, b, chained) {
  const chain = __chain;
  const fn = typeof a === 'function' ? a : (typeof b === 'function' ? b : () => {});
  const own = __suiteOptions(a, b);
  const opts = __suiteOpts(current, own, chain);
  const suite = { name, tasks: [], suite: true, hooks: { be: [], ae: [], ba: [], aa: [] }, parent: current, opts, concurrent: opts.concurrent, tags: __ownTags(own) };
  __setSuiteMode(suite, chained);
  current.tasks.push(suite);
  const prev = current;
  current = suite;
  __chain = '';
  try { fn(); } finally { current = prev; __chain = chain; }
  return suite;
}
// A skipped/todo suite registers no tests, but it IS a collected task for vitest's "No test suite
// found in file" check (see __tt.run) — count it so such a file is not reported as empty.
// describe.skip / describe.todo collect their block (vitest runs the callback at collection) in
// `skip` / `todo` mode: its tests are reported skipped / todo and nothing in it runs (#63).
__describeApi.skip = (name, a, b) => { __describe(name, a, b, 'skip'); };
__describeApi.only = (name, a, b) => { __describe(name, a, b, 'only'); };
__describeApi.todo = (name, a, b) => { __describe(name, a, b, 'todo'); };
__describeApi.skipIf = (cond) => (cond ? __describeApi.skip : __describeApi);
__describeApi.runIf = (cond) => (cond ? __describeApi : __describeApi.skip);
__describeApi.each = (cases, ...targs) => __each(__describeApi, cases, targs);
__describeApi.only.each = (cases, ...targs) => __each(__describeApi.only, cases, targs);
__describeApi.skip.each = (cases, ...targs) => __each(__describeApi.skip, cases, targs);
__describeApi.for = (cases, ...targs) => __for(__describeApi, cases, targs, true);
__describeApi.skip.for = (cases, ...targs) => __for(__describeApi.skip, cases, targs, true);
// Supports both vitest signatures: it(name, fn, opts) and it(name, opts, fn).
function __normTestOptsForFn(b) {
  if (typeof b === 'object' && b) return b;
  if (typeof b === 'number') return { timeout: b };
  return {};
}
function __normTestArgs(a, b) {
  if (typeof a === 'function') return { fn: a, o: __normTestOptsForFn(b) };
  return { fn: typeof b === 'function' ? b : undefined, o: typeof a === 'object' && a ? a : {} };
}
// Default per-test timeout (ms): `--testTimeout` (host → globalThis.__TT_DEFAULT_TIMEOUT) else
// vitest's 5000ms default. A test's own `{ timeout }` overrides this in runSuite.
function __defaultTimeout() {
  // jest.setTimeout(ms) sets a per-file override (cleared in __ttResetForNextFile).
  if (typeof globalThis.__TT_JEST_TIMEOUT === 'number') return globalThis.__TT_JEST_TIMEOUT;
  // vitest's withTimeout treats `<= 0 || Infinity` as "no timeout" (turbo-test#273); honour an
  // explicit 0 or Infinity from __TT_DEFAULT_TIMEOUT and fall back to 5 s otherwise.
  return __limitOf(globalThis.__TT_DEFAULT_TIMEOUT, 'testTimeout', 5000);
}
// the flag's limit, else that of the file's project; `fallback` when neither is a number
function __limitOf(flag, name, fallback) {
  const raw = flag ?? globalThis.__ttLimits?.[name];
  const n = raw === undefined || raw === null || raw === '' ? NaN : Number(raw);
  return Number.isNaN(n) ? fallback : n;
}
// Collect a test into the current suite. Under `includeTaskLocation` it records where it was
// registered from (`[line, column]` in the test file, native `__ttCallSite`, #63).
let __inEach = false;
// whether a test runs concurrently (vitest's createTest): `.concurrent` / `.sequential`, else
// its own / its suite's `concurrent`, else not `sequential` under `sequence.concurrent`
function __testConcurrent(o, chain) {
  if (chain) return chain === 'concurrent';
  return o.concurrent != null ? !!o.concurrent : !o.sequential && __runsConcurrently();
}
// a test that has to run (`only`) without a function fails, as vitest's; Jest's passes
const __noTestFn = () => {
  if (!globalThis.__ttJestProject) throw new Error('Test function is not found. Did you add it using `setFn`?');
};
// (`wrap`: test.extend's, with the fixtures)
const __testFn = (fn, wrap) => (fn && wrap ? wrap(fn, current) : fn || __noTestFn);
// A setting of the config: a parsed one (host → __TT_SETTINGS), else its project's.
const __configSetting = (key) => globalThis.__TT_SETTINGS?.[key] ?? __ttConfig[key];
let __testSeq = 0;
function __addTest(name, a, b, chain, { wrap, failing } = {}) {
  const { fn, o } = __normTestArgs(a, b);
  const options = __testOptions(o, chain);
  const mode = __testMode(options, fn);
  const { retry, repeats = __configSetting('repeats'), timeout, tags, meta } = options;
  const t = {
    name, fn: __testFn(fn, wrap), retry, repeats, timeout, tags, meta, failing,
    skip: mode === 'skip' || mode === 'todo', todo: mode === 'todo', only: mode === 'only', fails: !!options.fails,
    concurrent: __testConcurrent(options, __chain), seq: __testSeq++,
    // where it was registered: a timeout's stack (vitest's `STACK_TRACE_ERROR`, turbo-test#102)
    stackTrace: new Error('STACK_TRACE_ERROR'),
  };
  __noteTest(t);
  current.tasks.push(t);
}
function __noteTest(t) {
  if (globalThis.__TT_TASK_LOCATION) t.location = globalThis.__ttCallSite();
  if (__inEach) t.each = true;
  if (t.only) __tt.hasOnly = true;
}
const __itApi = function it(name, a, b) { __addTest(name, a, b); };
__itApi.skip = (name, a, b) => __addTest(name, a, b, { skip: true });
__itApi.todo = (name, a, b) => __addTest(name, a, b, { todo: true });
__itApi.only = (name, a, b) => __addTest(name, a, b, { only: true });
__itApi.each = (cases, ...targs) => __each(__itApi, cases, targs);
__itApi.only.each = (cases, ...targs) => __each(__itApi.only, cases, targs);
__itApi.skip.each = (cases, ...targs) => __each(__itApi.skip, cases, targs);
__itApi.for = (cases, ...targs) => __for(__itApi, cases, targs);
// skipIf / runIf take the same arguments as `it` (options with tags, timeout, retry included)
// (a chain's `skip: false` is a defined option: it beats a tag's)
const __conditionalTest = (skip) => (name, a, b) => __addTest(name, a, b, { skip });
// the chain goes on as `it` does: `.each` / `.for` tables of the skipIf / runIf test
function __conditionalChain(skip) {
  const register = __conditionalTest(skip);
  register.each = (cases, ...targs) => __each(register, cases, targs);
  register.for = (cases, ...targs) => __for(register, cases, targs);
  return register;
}
__itApi.skipIf = (cond) => __conditionalChain(!!cond);
__itApi.runIf = (cond) => __conditionalChain(!cond);
// it.fails: the test PASSES iff its body throws (runSuite inverts the outcome via `fails`).
__itApi.fails = (name, a, b) => __addTest(name, a, b, { fails: true });
// Jest's test.failing / test.only.failing / test.skip.failing and their `.each` (jest-circus
// bindFailing, turbo-test#402): unlike it.fails, only the BODY is inverted (`failing`, see
// __runFailingBody) — a throwing beforeEach / afterEach still fails the test, as in Jest.
function __failing(mode) {
  const failing = (name, a, b) => __addTest(name, a, b, mode && { [mode]: true }, { failing: true });
  failing.each = (cases, ...targs) => __each(failing, cases, targs);
  return failing;
}
__itApi.failing = __failing('');
__itApi.only.failing = __failing('only');
__itApi.skip.failing = __failing('skip');
// it.extend({...}) — test-context fixtures (best-effort). vitest passes a merged context object as
// the test fn's first arg; fixtures defined as plain values or `async ({}, use) => use(value)`
// functions are resolved here and provided. Returns a new test fn with these fixtures baked in.
// Per-suite fixture overrides from test.scoped / test.override (turbo-test#276), keyed by the
// extended `test` function. Walking up a test's suite chain picks the closest ancestor's map.
const __fixtureOverrides = new WeakMap();
let __v5FixtureEpoch=0;
const __v5ResourceCache=new WeakMap();
function __closestFixtureOverride(suite, key) {
  let s = suite;
  while (s) {
    const m = __fixtureOverrides.get(s);
    if (m && m.has(key)) return m.get(key);
    s = s.parent;
  }
  return null;
}
/* __TT_VITEST_FIXTURES__ */
function __v5Extend(fixtures,parent) {
  const base = __v5MergeFixtures(parent,fixtures);
  __v5ValidateFixtures(base);
  // the fixtures are set on the test's context (turbo-test#96), which the fixture functions get.
  // suite is the describe block the test was registered in (null for root); scoped overrides
  // registered on that suite or any ancestor take precedence (turbo-test#276).
  const wrap = (userFn, suite) => __v5FixtureWrapper(userFn,suite,base,ext);
  const add = (chain) => (name, a, b) => __addTest(name, a, b, chain, { wrap });
  const ext = add();
  for (const mode of ['skip', 'only', 'todo', 'fails']) ext[mode] = add({ [mode]: true });
  ext.each = (cases, ...targs) => __each(ext, cases, targs);
  ext.for = (cases, ...targs) => __for(ext, cases, targs);
  ext.extend = (more) => __v5Extend(more,base);
  // test.scoped({...}) / test.override({...}) — override fixture values for the enclosing suite
  // (turbo-test#276). Merged onto the closest ancestor override (or the base) and stored on the
  // current suite; nested describes without their own scoped call inherit it via resolveCtx's walk.
  // `scoped` is vitest's deprecated name for `override` — both set the same overrides.
  const applyScoped = (overrides) => {
    // Multiple scoped calls in the same describe layer onto each other, not onto the parent:
    // the baseline is the current suite's own override if one is already set here, else the
    // closest ancestor's override, else the base extend.
    let m = __fixtureOverrides.get(current);
    const own = m && m.get(ext);
    const parentFx = own || __closestFixtureOverride(current.parent, ext) || base;
    const merged = __v5MergeFixtures(parentFx,overrides);
    __v5ValidateFixtures(merged);
    if (!m) { m = new Map(); __fixtureOverrides.set(current, m); }
    m.set(ext, merged);
    __v5FixtureEpoch++;
    return ext;
  };
  ext.scoped = applyScoped;
  ext.override = applyScoped;
  return ext;
}
__itApi.extend=fixtures=>__v5Extend(fixtures,{});
const __v5BaseFixtureAPI=__itApi.extend({});
__itApi.scoped=overrides=>__v5BaseFixtureAPI.scoped(overrides);
__itApi.override=overrides=>__v5BaseFixtureAPI.override(overrides);
function __v5ResetBaseFixtures() {
  __v5FixtureEpoch++;
  __fixtureOverrides.get(root)?.delete(__v5BaseFixtureAPI);
}
for (const api of [__describeApi, __itApi]) {
  api.concurrent = __withChain(api, 'concurrent');

}
globalThis.describe = __describeApi;
globalThis.it = __itApi;
globalThis.test = __itApi;
// beforeEach / afterEach hooks get the test's context (turbo-test#96)
// Under isolate reuse a hook the test file itself (or a project module it imports) registers on
// the root suite belongs to that file, as vitest scopes it to the file's suite: it is recorded
// here and dropped before the next file (turbo-test#214). Hooks from the setup files (registered
// before the baseline is captured) and from node_modules (bundled, so their frames carry no file
// name) stay on the root, as before.
let __ttFileRootHooks = [];
const __ttIsProjectCaller = () => {
  const frames = String(new Error().stack).split('\n').slice(1);
  const named = frames.find((l) => l.includes('/') && !l.includes('<anonymous>'));
  return !!named && !named.includes('/node_modules/');
};
// A hook, an onTestFinished / onTestFailed handler: its function, its own timeout (vitest's
// last argument: turbo-test#255) and where it was registered (its timeout error's stack)
const __ttHook = (fn, timeout) => ({ fn, timeout, site: new Error('STACK_TRACE_ERROR') });
const __ttAddHook = (kind, fn, timeout) => {
  const h = __ttHook(fn, timeout);
  current.hooks[kind].push(h);
  if (current === root && globalThis.__ttHookBaseline && __ttIsProjectCaller()) {
    __ttFileRootHooks.push([kind, h]);
  }
};
globalThis.beforeEach = (fn, timeout) => __ttAddHook('be', fn, timeout);
globalThis.afterEach = (fn, timeout) => __ttAddHook('ae', fn, timeout);
globalThis.beforeAll = (fn, timeout) => __ttAddHook('ba', fn, timeout);
globalThis.afterAll = (fn, timeout) => __ttAddHook('aa', fn, timeout);
// onTestFinished / onTestFailed imported from 'vitest' (turbo-test#258): vitest's
// createTestHook — the callback is type-checked, then registered on the test running now (its
// body, a beforeEach or an afterEach), the same list as the context's own
const __ttTestHook = (name, key) => (fn, timeout) => {
  if (typeof fn !== 'function') throw new TypeError(`"${name}" callback value must be function, received "${typeof fn}"`);
  const t = __snap.currentTest;
  if (!t) throw new Error(`Hook ${name}() can only be called inside a test`);
  t[key].push(__ttHook(fn, timeout));
};
globalThis.onTestFinished = __ttTestHook('onTestFinished', 'onFinished');
globalThis.onTestFailed = __ttTestHook('onTestFailed', 'onFailed');

// ---- runner ----
// One per-test record for the reporters (`summary.tests`): the `describe > test` label, the
// title and its enclosing describe names (vitest's `title` / `ancestorTitles`), the status
// (`passed` / `failed` / `skipped` / `todo`), and for a test that ran its real start time and
// duration (ms) and its failure messages (each error's `stack`, else its `message`, as vitest's
// JSON reporter) (#63).
// A failure as vitest's reporters print it (@vitest/utils processError + printErrorInner):
// name, message, the diff of expected / actual, the stack and the cause (turbo-test#81), and for
// what is not an Error with a message (turbo-test#97): a thrown primitive is `{ message }`
// (printed `Unknown Error: <value>`), a value with no message prints as its serialized form
// (`inspected`), and the serialized error's own properties are vitest's `Serialized Error`
// (`properties`). `no_name` / `no_message`: the serialized error has no `name` / `message`
// (junit leaves the `type` / `message` attribute out).
// an error whose actual / expected are diffed (chai's showDiff, else both present)
const __errorDiffable = (e) => e.showDiff || (e.showDiff === undefined && e.expected !== undefined && e.actual !== undefined);
function __errorDiff(e) {
  try { return __printDiffOrStringify(e.actual, e.expected); } catch (err) { return ''; }
}
const __errorHasCause = (e) => e.cause && typeof e.cause === 'object' && 'name' in e.cause;
// vite's details of a module's parse / transform error (printErrorInner's
// `__vitest_rollup_error__` lines, turbo-test#113)
function __errorRollup(re) {
  if (!re || typeof re !== 'object') return null;
  return { plugin: re.plugin ? String(re.plugin) : '', id: re.id ? String(re.id) : '', loc: re.loc ? `${re.loc.line}:${re.loc.column}` : '', frame: re.frame ? String(re.frame) : '' };
}
// the serialized error's name and message (and whether it has none)
function __errorNames(ser) {
  return {
    name: ser.name ? String(ser.name) : 'Unknown Error',
    message: ser.message === undefined ? '' : String(ser.message),
    no_name: ser.name === undefined,
    no_message: ser.message === undefined,
  };
}
// __errorInfo's diff block (diff string + actual / expected / show_diff flags for vitest's TAP).
function __errorInfoDiff(e, obj, diffable) {
  return {
    diff: (diffable ? __errorDiff(e) : '') || '',
    show_diff: !!(obj && e.showDiff),
    actual: diffable ? __prettifyValue(e.actual) : null,
    expected: diffable ? __prettifyValue(e.expected) : null,
  };
}
// __errorInfo's inspected-form, when the error has no message and is not an Error instance.
function __errorInfoInspected(e, ser) {
  if (ser.message) return null;
  if (e instanceof Error) return null;
  return __nodeInspect(__plainOf({ ...ser, stacks: [] }));
}
function __errorInfoCause(e, obj) {
  return obj && __errorHasCause(e) ? __errorInfo(e.cause) : null;
}
function __errorInfoStackField(ser) {
  return typeof ser.stack === 'string' ? ser.stack : '';
}
// An error can hold all of a program (one of sass has its syntax tree and the caches), and what is
// shared in it is printed at every place that leads to it. As in Vitest it is shown less deep then.
const __INSPECT_ROOM = 1e6;
function __notShown(v) {
  if (typeof v === 'string') return v.length > 1000 ? `${v.slice(0, 1000)}…` : v;
  if (v === null || typeof v !== 'object') return v;
  const text = Array.isArray(v) ? '[Array]' : '[Object]';
  return { inspect: () => text };
}
// a copy of `v` that is `depth` deep; undefined when its text takes more than `room.left` characters
function __cutBelow(v, depth, room, above) {
  room.left -= typeof v === 'string' ? v.length + 2 : 8;
  if (v === null || typeof v !== 'object' || room.left < 0) return v;
  if (above.has(v)) return above.get(v);
  if (depth === 0) return __notShown(v);
  return __cutProperties(v, depth, room, above);
}
function __cutProperties(v, depth, room, above) {
  const copy = Array.isArray(v) ? new Array(v.length) : {};
  above.set(v, copy);
  for (const key of Object.keys(v)) {
    if (room.left < 0) break;
    room.left -= key.length;
    copy[key] = __cutBelow(v[key], depth - 1, room, above);
  }
  above.delete(v);
  return copy;
}
function __inspectBounded(props) {
  for (const depth of [Infinity, 10, 5, 2, 1]) {
    const room = { left: __INSPECT_ROOM };
    try {
      const cut = __cutBelow(props, depth, room, new Map());
      if (room.left >= 0) return __inspect(cut);
    } catch (error) {
      if (!(error instanceof RangeError)) throw error; // (deeper than the stack)
    }
  }
  return __inspect(Object.fromEntries(Object.keys(props).slice(0, 1000).map((key) => [key, __notShown(props[key])])));
}
function __errorInfo(e) {
  const ser = __serializeError(e);
  const obj = e !== null && typeof e === 'object';
  const diffable = obj && __errorDiffable(e);
  const props = __errorProperties(ser);
  return {
    ...__errorNames(ser),
    ...__errorInfoDiff(e, obj, diffable),
    stack: __errorInfoStackField(ser),
    cause: __errorInfoCause(e, obj),
    inspected: __errorInfoInspected(e, ser),
    properties: props === null ? null : __inspectBounded(props),
    rollup: __errorRollup(obj ? e.__vitest_rollup_error__ : undefined),
  };
}
// @vitest/utils prettifyValue: a string as it is, anything else pretty-formatted as the diff's
// values (FORMAT_OPTIONS)
function __prettifyValue(v) {
  if (typeof v === 'string') return v;
  try { return __pf(v, { indent: 2, basic: false, maxDepth: 20, errors: true }); } catch (err) { return String(v); }
}
// @vitest/utils processError's serialization: a primitive (or any falsy value) is `{ message }`,
// anything else serializeValue's clone.
function __serializeError(e) {
  if (!e || typeof e !== 'object') return { message: String(e) };
  try { return __serializeValue(e); } catch (err) { return __serializeValue(new Error(`Failed to fully serialize error: ${err && err.message}\nInner error message: ${e && e.message}`)); }
}
// vitest's JSON `failureMessages` entry: the serialized error's stack, else its message, else null
function __failureMessage(e) {
  const s = __serializeError(e);
  const m = s.stack || s.message;
  return m === undefined || m === null ? null : String(m);
}
const __unserializable = (err) => (err instanceof Error ? `<unserializable>: ${err.message}` : typeof err === 'string' ? `<unserializable>: ${err}` : '<unserializable>');
// @vitest/utils serializeValue: functions as `Function<name>`, objects as null-prototype clones
// of their own and inherited (up to Object.prototype) properties.
// an Error's toJSON(), completed with its message / stack / name / cause
function __serializeErrorJSON(val, seen) {
  const j = val.toJSON();
  if (j && j !== val && typeof j === 'object') __serializeErrorFill(j, val, seen);
  return __serializeValue(j, seen);
}
// Keys __serializeErrorFill tries to copy from `val` into the toJSON() result. Each entry
// reads through a getter that may throw; the picked value is copied only when it is a string
// (or, for `cause`, any non-nullish), and never overwrites one already in the toJSON output.
const __ERROR_FILL_STR = ['message', 'stack', 'name'];
function __fillStringKey(j, val, k) {
  try { if (typeof val[k] === 'string') j[k] ??= val[k]; } catch {}
}
function __fillCauseKey(j, val, seen) {
  try { if (val.cause != null) j.cause ??= __serializeValue(val.cause, seen); } catch {}
}
function __serializeErrorFill(j, val, seen) {
  for (const k of __ERROR_FILL_STR) __fillStringKey(j, val, k);
  __fillCauseKey(j, val, seen);
}
// __serializeValue's "not a leaf"
const __SER_NONE = Symbol('ser-none');
// Binary-like leaves: Node's Buffer and plain Uint8Array (contents elided).
function __serializeLeafBuf(val) {
  if (typeof Buffer !== 'undefined' && val instanceof Buffer) return `<Buffer(${val.length}) ...>`;
  if (val instanceof Uint8Array) return `<Uint8Array(${val.length}) ...>`;
  return __SER_NONE;
}
// the values serialized as themselves or a short text (functions, symbols, primitives, buffers,
// promises, elements)
function __serializeLeafObject(val) {
  const buf = __serializeLeafBuf(val);
  if (buf !== __SER_NONE) return buf;
  if (val instanceof Promise) return 'Promise';
  if (typeof Element !== 'undefined' && val instanceof Element) return val.tagName;
  return __SER_NONE;
}
function __serializeLeaf(val) {
  if (typeof val === 'function') return `Function<${val.name || 'anonymous'}>`;
  if (typeof val === 'symbol') return val.toString();
  if (typeof val !== 'object') return val;
  return __serializeLeafObject(val);
}
function __serializeArray(val, seen) {
  const clone = new Array(val.length);
  seen.set(val, clone);
  val.forEach((x, i) => { try { clone[i] = __serializeValue(x, seen); } catch (err) { clone[i] = __unserializable(err); } });
  return clone;
}
// an object's own and inherited properties (short of Object.prototype)
function __serializeObjectKey(clone, val, key, seen) {
  if (key in clone) return;
  try { clone[key] = __serializeValue(val[key], seen); } catch (err) { delete clone[key]; clone[key] = __unserializable(err); }
}
function __serializeObject(val, seen) {
  const clone = Object.create(null);
  seen.set(val, clone);
  for (let obj = val; obj && obj !== Object.prototype; obj = Object.getPrototypeOf(obj)) {
    for (const key of Object.getOwnPropertyNames(obj)) __serializeObjectKey(clone, val, key, seen);
  }
  if (val instanceof Error) { try { clone.message = val.message; } catch {} }
  return clone;
}
// An Error with a toJSON() method is serialized through it (so Node's full error payload stays).
function __serializeErrorIfJSON(val, seen) {
  if (val instanceof Error && 'toJSON' in val && typeof val.toJSON === 'function') return __serializeErrorJSON(val, seen);
  return __SER_NONE;
}
function __serializeShortcut(val, seen) {
  if (typeof val.toJSON === 'function') return __serializeValue(val.toJSON(), seen);
  if (seen.has(val)) return seen.get(val);
  return __SER_NONE;
}
function __serializeFast(val, seen) {
  const json = __serializeErrorIfJSON(val, seen);
  if (json !== __SER_NONE) return json;
  const leaf = __serializeLeaf(val);
  if (leaf !== __SER_NONE) return leaf;
  return __serializeShortcut(val, seen);
}
function __serializeValue(val, seen = new WeakMap()) {
  if (!val || typeof val === 'string') return val;
  const fast = __serializeFast(val, seen);
  if (fast !== __SER_NONE) return fast;
  if (Array.isArray(val)) return __serializeArray(val, seen);
  return __serializeObject(val, seen);
}
// The serialized error as the reporters see it (structured-cloned to the main process): plain
// objects and arrays.
function __plainOf(v, seen = new Map()) {
  if (v === null || typeof v !== 'object') return v;
  if (seen.has(v)) return seen.get(v);
  const out = Array.isArray(v) ? [] : {};
  seen.set(v, out);
  for (const k of Object.keys(v)) out[k] = __plainOf(v[k], seen);
  return out;
}
// vitest's getErrorProperties: the serialized error's own properties but its stack, the runner's
// keys and Error.prototype / Object.prototype names; none for an AssertionError. null for none.
const __skipErrorProperties = new Set(['cause', 'stacks', 'type', 'showDiff', 'ok', 'operator', 'diff', 'codeFrame', 'actual', 'expected', 'diffOptions', 'runnerError', 'sourceURL', 'column', 'line', 'fileName', 'lineNumber', 'columnNumber', 'VITEST_TEST_NAME', 'VITEST_TEST_PATH', '__vitest_rollup_error__', '__vitest_error_context__', ...Object.getOwnPropertyNames(Error.prototype), ...Object.getOwnPropertyNames(Object.prototype)]);
function __errorProperties(ser) {
  if (ser.name === 'AssertionError') return null;
  const out = {};
  let any = false;
  for (const key of Object.getOwnPropertyNames(ser)) {
    if (key === 'stack' ? ser[key] != null && typeof ser[key] !== 'string' : !__skipErrorProperties.has(key)) {
      out[key] = __plainOf(ser[key]);
      any = true;
    }
  }
  return any ? out : null;
}
globalThis.__ttErrorInfo = (e) => __errorInfo(e);
// __printDiffOrStringify's fast-path guard: both sides are non-empty strings short enough to
// char-diff. vitest's diffStringsRaw is quadratic, so the 20 000-char cap matches jest-diff's.
function __bothShortStrings(a, b) {
  return typeof a === 'string' && typeof b === 'string' && a.length > 0 && b.length > 0
    && a.length <= 20000 && b.length <= 20000;
}
// @vitest/utils printDiffOrStringify(received, expected)
function __printDiffOrStringify(received, expected) {
  if (__bothShortStrings(expected, received) && expected !== received) {
    if (expected.includes('\n') || received.includes('\n')) return __diffStringsUnified(expected, received);
    // the changed substrings inverse when the strings share any; trailing spaces as `·`
    const diffs = __diffStringsRaw(expected, received);
    const common = diffs.some((d) => d[0] === 0);
    const side = (op) => diffs.reduce((r, d) => r + (d[0] === 0 ? d[1] : d[0] === op ? (common ? __dcol.inverse(d[1]) : d[1]) : ''), '');
    const shown = (v) => `"${v}"`.replace(/\s+$/gm, (sp) => '·'.repeat(sp.length));
    return `Expected: ${__dcol.green(shown(side(-1)))}\nReceived: ${__dcol.red(shown(side(1)))}`;
  }
  return __vdiff(expected, received, true) || '';
}
// a test's `meta` as JSON, with what the test itself put on its task; '' for none
function __metaJson(t) {
  const meta = t.task ? t.task.meta : t.meta;
  try { return Object.keys(meta).length ? JSON.stringify(meta) : ''; } catch { return ''; }
}
function __testRecord(t, chain, status, extra) {
  return {
    name: chain.map((s) => s.name).filter(Boolean).concat(t.name).join(' > '),
    title: t.name,
    ancestors: chain.slice(1).map((s) => s.name),
    seq: t.seq,
    status,
    duration_ms: 0,
    location: t.location,
    tags: t.tags,
    meta: __metaJson(t),
    // its ctx.annotate() calls: [type, message, line, column] (turbo-test#96)
    annotations: t.task ? t.task.annotations.map((a) => [String(a.type), String(a.message), String(a.location ? a.location.line : 0), String(a.location ? a.location.column : 0)]) : [],
    ...extra,
  };
}

// A test has its record: the live reporters print it now. `name` is its path, unless a describe has
// no name. Nothing is allocated for a test that only passed: files have thousands.
const __onlyPassed = (r) => r.status === 'passed' && !r.retry_count && !r.repeat_count && !r.annotations.length && !r.ancestors.includes('');
function __addRecord(summary, record) {
  summary.tests.push(record);
  if (!__onlyPassed(record)) globalThis.__ttLiveTest?.(record, __loop.ticks);
  else globalThis.__ttLivePassed?.(record.name, record.duration_ms, __loop.ticks);
}

// ---- the test context (turbo-test#96): what vitest 4.1.12 passes every test function, and its
// beforeEach / afterEach hooks (@vitest/runner `createTestContext` + the runner's `expect`).
// What `ctx.skip()` throws: the test is reported skipped (with the note) at run time.
class __PendingError extends Error {
  constructor(note) {
    super('test is skipped; abort execution');
    this.code = 'VITEST_PENDING';
    this.note = note;
  }
}
// @vitest/runner `generateHash`: the file task's id (child ids append `_<index>`)
function __taskHash(s) {
  let h = 0;
  for (let i = 0; i < s.length; i++) { h = (h << 5) - h + s.charCodeAt(i); h &= h; }
  return `${h}`;
}
// The file's task (`ctx.task.file`): named relative to the run's root (native `__ttFileName`).
let __fileTask = null;
function __fileTaskOf() {
  if (__fileTask && __fileTask.filepath === globalThis.__ttFile) return __fileTask;
  const name = globalThis.__ttFileName || '';
  const identity = globalThis.__ttJestProject ? name : [name, __ttConfig.name || '', '', ''].join('\0');
  const file = { type: 'suite', name, fullName: name, filepath: globalThis.__ttFile, id: __taskHash(identity), mode: 'run', meta: Object.create(null), projectName: __ttConfig.name || '', tags: __fileTags().slice(), result: undefined };
  file.file = file;
  Object.defineProperty(file, 'tasks', { enumerable: true, get: () => root.tasks.map((c) => (c.suite ? __suiteTaskOf(c, [root]) : __testTaskOf(c, [root]))) });
  __fileTask = file;
  return file;
}
// A describe block's task (`ctx.task.suite`); `chain` is the suites enclosing it, root first.
function __suiteTaskOf(s, chain) {
  if (s.task) return s.task;
  const file = __fileTaskOf();
  const parent = chain[chain.length - 1];
  const names = chain.slice(1).map((x) => x.name).concat(s.name);
  const up = chain.length > 1 ? __suiteTaskOf(parent, chain.slice(0, -1)) : undefined;
  const task = { type: 'suite', name: s.name, id: `${(up || file).id}_${parent.tasks.indexOf(s)}`, mode: s.mode || 'run', file, suite: up, fullName: [file.name, ...names].join(' > '), fullTestName: names.join(' > '), meta: __taskMeta(s.opts), each: undefined, concurrent: undefined, shuffle: undefined, tags: __taskTags(s), result: undefined };
  Object.defineProperty(task, 'tasks', { enumerable: true, get: () => s.tasks.map((c) => (c.suite ? __suiteTaskOf(c, [...chain, s]) : __testTaskOf(c, [...chain, s]))) });
  s.task = task;
  return task;
}
// the `meta` that the options of a test or describe give its task
const __taskMeta = (o) => Object.assign(Object.create(null), o.meta);
// A test's task (`ctx.task`), created once (it outlives retries).
function __taskTimeout(t) {
  return typeof t.timeout === 'number' ? t.timeout : __defaultTimeout();
}
// (vitest sets `concurrent` on a concurrent test only)
const __taskOptions = (t) => ({
  each: t.each || undefined, fails: t.fails || undefined, retry: t.retry || undefined, repeats: t.repeats,
  ...(t.concurrent && { concurrent: true }),
});
function __testTaskOf(t, chain) {
  if (t.task) return t.task;
  const file = __fileTaskOf();
  const parent = chain[chain.length - 1];
  const up = chain.length > 1 ? __suiteTaskOf(parent, chain.slice(0, -1)) : undefined;
  const names = chain.slice(1).map((x) => x.name).concat(t.name);
  t.task = {
    type: 'test', name: t.name, id: `${(up || file).id}_${parent.tasks.indexOf(t)}`, mode: 'run', file, suite: up,
    fullName: [file.name, ...names].join(' > '), fullTestName: names.join(' > '), meta: __taskMeta(t),
    ...__taskOptions(t),
    timeout: __taskTimeout(t), shuffle: undefined,
    tags: __taskTags(t), annotations: [], artifacts: [], benchmarks: [], result: undefined,
  };
  return t.task;
}
// The context itself: a function (calling it is the deprecated `done` callback), created with
// the task; `expect` is a lazily made expect of its own (non-enumerable, as vitest's).
function __contextOf(t, chain) {
  if (t.context) return t.context;
  const task = __testTaskOf(t, chain);
  __v5TaskOwners.set(task,t);
  const context = function () { throw new Error('done() callback is deprecated, use promise instead'); };
  const abort = new AbortController();
  context.signal = abort.signal;
  context.task = task;
  context.skip = (condition, note) => {
    if (condition === false) return undefined;
    task.result.pending = true;
    throw new __PendingError(typeof condition === 'string' ? condition : note);
  };
  const __makeAnnotation = (message, type, attachment) => {
    const annotation = { message, type: typeof type === 'object' || type === undefined ? 'notice' : type };
    const att = typeof type === 'object' ? type : attachment;
    if (att) annotation.attachment = att;
    const site = globalThis.__ttCallSite();
    if (site) annotation.location = { file: globalThis.__ttFile, line: site[0], column: site[1] };
    return annotation;
  };
  context.annotate = (message, type, attachment) => {
    if (task.result && task.result.state !== 'run') {
      throw new Error(`Cannot annotate tests outside of the test run. The test "${task.name}" finished running with the "${task.result.state}" state already.`);
    }
    const annotation = __makeAnnotation(message, type, attachment);
    task.annotations.push(annotation);
    return Promise.resolve(annotation);
  };
  context.onTestFailed = (fn, timeout) => { t.onFailed.push(__ttHook(fn, timeout)); };
  context.onTestFinished = (fn, timeout) => { t.onFinished.push(__ttHook(fn, timeout)); };
  let ownBench;
  Object.defineProperty(context, 'bench', {get:()=>ownBench ||= __v5BenchFor(context)});
  let ownExpect;
  Object.defineProperty(context, 'expect', { get: () => {
    if (!ownExpect) ownExpect=globalThis.__ttJestProject?new Proxy(globalThis.expect,{}):(t.localExpect=__ttCreateExpect(task));
    return ownExpect;
  } });
  Object.defineProperty(context,'_local',{get:()=>!!ownExpect});
  Object.defineProperty(task, 'context', { value: context, configurable: true });
  t.abort = abort;
  t.context = context;
  __ctxAborts.set(context, abort);
  return context;
}
// `sequence.hooks`: 'stack' (the last registered first, vitest's default), 'list' or 'parallel'
const __hookOrder = () => __configSetting('sequenceHooks') ?? 'stack';
const __stackOrder = (hooks, sequence) => (sequence === 'stack' ? hooks.slice().reverse() : hooks);
// onTestFinished / onTestFailed handlers in the order `sequence`: each gets the context and a
// throw fails the test; registering another inside one throws, as vitest's `callTestHooks`.
async function __callTestHooks(t, hooks, fail, sequence) {
  const ctx = t.context;
  const keep = [ctx.onTestFailed, ctx.onTestFinished];
  ctx.onTestFailed = () => { throw new Error('Cannot call "onTestFailed" inside a test hook.'); };
  ctx.onTestFinished = () => { throw new Error('Cannot call "onTestFinished" inside a test hook.'); };
  const call = (h) => {
    // an internal handler (expect.poll's) is a bare function, without a timeout
    const fn = typeof h === 'function' ? h : h.fn;
    const arm = typeof h === 'function' ? undefined : __hookArm(h, ctx);
    return __vtLimit(() => { __loop.ticks++; return __vtSettle(() => fn(ctx), arm); });
  };
  if (sequence === 'parallel') {
    try { await Promise.all(hooks.map(call)); } catch (e) { fail(e); }
  } else for (const h of __stackOrder(hooks, sequence)) {
    try { await call(h); } catch (e) { fail(e); }
  }
  [ctx.onTestFailed, ctx.onTestFinished] = keep;
}

// vitest 4.1.12's runner, call for call (turbo-test#251): where it awaits, and through which
// wrappers it calls each hook, test and handler, sets the microtask turns between them — a
// promise chain queued in one phase settles at the same point of the next ones as under vitest.
// Each `await null` stands for a runner step that settles at once (onBeforeRunTask,
// onBeforeTryTask, onAfterTryTask, onTaskFinished, onAfterRetryTask, onAfterRunTask,
// onBeforeRunSuite, onAfterRunSuite, the fixture cleanups).
const __vtNoop = () => {};
// onAfterRunTask: vitest's worker wraps the runner's (sync) one in an async function
async function __vtAfterRunTask() {
  await null;
}
// @vitest/runner's limitConcurrency (turbo-test#256): at most `concurrency` calls run at once,
// the others wait in order; a promise result settles through `.finally(release)`
function __limitConcurrency(concurrency) {
  let count = 0;
  let head;
  let tail;
  const finish = () => {
    count--;
    if (head) {
      head[0]();
      head = head[1];
      tail = head && tail;
    }
  };
  const acquire = () => {
    let released = false;
    const release = () => { if (!released) { released = true; finish(); } };
    if (count++ < concurrency) return release;
    return new Promise((resolve) => {
      const node = [() => resolve(release)];
      if (tail) tail = tail[1] = node;
      else head = tail = node;
    });
  };
  return (func) => {
    const run = (release) => {
      try {
        const r = func();
        if (r instanceof Promise) return r.finally(release);
        release();
        return Promise.resolve(r);
      } catch (e) {
        release();
        return Promise.reject(e);
      }
    };
    const release = acquire();
    return release instanceof Promise ? release.then(run) : run(release);
  };
}
// `maxConcurrency` (host → __TT_MAX_CONCURRENCY; vitest's default 5)
function __maxConcurrency() {
  const n = Number(globalThis.__TT_MAX_CONCURRENCY ?? globalThis.__ttLimits?.maxConcurrency);
  return Number.isFinite(n) && n > 0 ? n : 5;
}
// vitest's limitMaxConcurrency (each hook, test function and handler) and limitTestConcurrency
// (each test of a suite), made on first use
let __maxLimiter;
let __testLimiter;
const __vtLimit = (func) => (__maxLimiter ||= __limitConcurrency(__maxConcurrency()))(func);
const __vtTestLimit = (func) => (__testLimiter ||= __limitConcurrency(__maxConcurrency()))(func);
// withTimeout / withCancel: a new promise, settled through a thenable result's `then`; `arm`
// (the timeout timer) gets its reject and returns what disarms it
function __vtSettle(fn, arm) {
  return new Promise((resolve, reject) => {
    const disarm = arm ? arm(reject) : __vtNoop;
    const ok = (v) => { disarm(); resolve(v); };
    const ko = (e) => { disarm(); reject(e); };
    try {
      const r = fn();
      if (typeof r === 'object' && r != null && typeof r.then === 'function') r.then(ok, ko);
      else ok(r);
    } catch (e) { ko(e); }
  });
}
// vitest's hookTimeout (turbo-test#255): the hook's own timeout, else `test.hookTimeout` /
// --hookTimeout (host → __TT_HOOK_TIMEOUT), else vitest's 10 s
function __hookTimeout(own) {
  if (typeof own === 'number') return own;
  // vitest's withTimeout treats `<= 0 || Infinity` as "no timeout" (turbo-test#268), so
  // honour an explicit 0 or Infinity from __TT_HOOK_TIMEOUT; only fall back to the 10 s
  // default when nothing was set (or the value does not parse as a number).
  return __limitOf(globalThis.__TT_HOOK_TIMEOUT, 'hookTimeout', 10000);
}
// the contexts' AbortControllers: a beforeEach / afterEach / handler timing out aborts its test's
// signal with the error (vitest's abortIfTimeout)
const __ctxAborts = new WeakMap();
// withTimeout's timer for hook `h` (none for a timeout of 0 or Infinity, as vitest's): an
// internal timer, so a hook that never settles fails on the virtual clock with vitest's
// makeTimeoutError — its stack where the hook was registered
function __hookArm(h, ctx) {
  const ms = __hookTimeout(h.timeout);
  if (!(ms > 0) || ms === Infinity) return undefined;
  return (reject) => {
    __startClockHere();
    const timer = __scheduleInternal(() => {
      const err = new Error(`Hook timed out in ${ms}ms.\nIf this is a long-running hook, pass a timeout value as the last argument or configure it globally with "hookTimeout".`);
      err.stack = String(h.site.stack).replace('STACK_TRACE_ERROR', () => err.message);
      const abort = ctx && __ctxAborts.get(ctx);
      if (abort) abort.abort(err);
      reject(err);
    }, ms);
    return () => __clearInternal(timer);
  };
}
// callAroundEachHooks / callAroundAllHooks with no aroundEach / aroundAll hook
async function __vtAround(inner) {
  await (async () => { await inner(); })();
}
// a hook (`be` / `ae` / `ba` / `aa`): withTimeout over withFixtures' async wrapper, through
// limitConcurrency; what it returns (a function: its cleanup) or undefined
async function __vtRunHook(h, args, name) {
  return __vtLimit(async () => {
    if (name === 'be' || name === 'ae') __loop.ticks++;
    // called as a plain function, as vitest calls it (its frame has no method name)
    const fn = h.fn;
    if (args[0]?.__ttFixtures) await __v5PrepareFixtures(args[0],fn);
    const r = await __vtSettle(async () => fn(...args), __hookArm(h, args[0]));
    return __hookCleanup(r, h, args[0]);
  });
}
// A function a beforeEach / beforeAll hook returned is its cleanup (vitest's
// getBeforeHookCleanupCallback), run under the hook's timeout. Jest ignores a hook's return value
// (it only awaits a promise): in a jest project `beforeEach(() => mock.mockClear())` returns the
// mock, which must not be called afterwards (turbo-test#417).
function __hookCleanup(r, h, ctx) {
  if (typeof r !== 'function' || globalThis.__ttJestProject) return undefined;
  return { fn: r, hook: h, ctx };
}
// callSuiteHook: a suite's hooks in the order of `sequence.hooks`; beforeEach runs
// the enclosing suites' first, afterEach after. `chain[i]` is the suite. A throw stops them.
function __vtOrderedHooks(hooks, name) {
  return name === 'ae' || name === 'aa' ? __stackOrder(hooks, __hookOrder()) : hooks;
}
// `sequence.hooks: 'parallel'`: all start at once, and every failure is reported
const __HOOK_NAMES = { be: 'beforeEach', ae: 'afterEach', ba: 'beforeAll', aa: 'afterAll' };
async function __vtHooksTogether(hooks, name, args) {
  const results = await Promise.allSettled(hooks.map((h) => __vtRunHook(h, args, name)));
  const errors = [...new Set(results.filter((r) => r.status === 'rejected').map((r) => r.reason))];
  if (errors.length === 1) throw errors[0];
  if (errors.length) throw new AggregateError(errors, `Multiple "${__HOOK_NAMES[name]}" hooks failed.`);
  return results.map((r) => r.value);
}
// Jest runs teardown hooks in registration order and continues after each failure, including
// enclosing suites. Keep this separate so Vitest's stack order and microtasks stay unchanged.
async function __jestAfterHooks(chain, i, name, args, onError) {
  for (let n = i; n >= 0; n--) {
    for (const h of chain[n].hooks[name]) {
      try { await __vtRunHook(h, args, name); } catch (e) { onError(e); }
    }
    if (name !== 'ae') break;
  }
  return [];
}
function __jestRunsAfterHooks(name) {
  return globalThis.__ttJestProject && (name === 'ae' || name === 'aa');
}
async function __vtSuiteHook(chain, i, name, args, onError) {
  if (__jestRunsAfterHooks(name)) return __jestAfterHooks(chain, i, name, args, onError);
  const callbacks = [];
  const hooks = chain[i].hooks[name];
  const outer = i > 0 && name;
  if (outer === 'be') callbacks.push(...(await __vtSuiteHook(chain, i - 1, name, args)));
  if (__hookOrder() === 'parallel') callbacks.push(...(await __vtHooksTogether(hooks, name, args)));
  else for (const h of __vtOrderedHooks(hooks, name)) callbacks.push(await __vtRunHook(h, args, name));
  if (outer === 'ae') callbacks.push(...(await __vtSuiteHook(chain, i - 1, name, args)));
  return callbacks;
}
// callCleanupHooks: the functions beforeEach / beforeAll hooks returned
async function __vtCleanups(cleanups, bump) {
  const sequence = __hookOrder();
  const all = __stackOrder(cleanups, sequence).filter(Boolean);
  const call = (c) => __vtLimit(() => { if (bump) __loop.ticks++; return __vtSettle(c.fn, __hookArm(c.hook, c.ctx)); });
  if (sequence === 'parallel') await Promise.all(all.map(call));
  else for (const c of all) await call(c);
}

// Whether a test of `suite` (or of a nested suite) will run: not skip / todo / filtered by -t /
// left out by `.only`. vitest marks a suite none of whose tasks run `skip`: its hooks do not run.
function __testFilterName(parts) { return parts.join(globalThis.__ttJestProject ? ' ' : ' > '); }
function __runnable(suite, chain) {
  if (suite.mode) return false;
  const inner = [...chain, suite];
  return suite.tasks.some((t) => (t.suite ? __runnable(t, inner) : __testRunnable(t, inner)));
}
// whether test `t` of the suite chain `inner` is neither skipped, todo, left out by `.only`, nor
// filtered by -t or the tags filter
function __testRunnable(t, inner) {
  if (t.skip || t.todo || t.notOnly || __tagsFilteredOut(t)) return false;
  return __nameMatches(t, __testFilterName(inner.slice(1).map((s) => s.name).concat(t.name)));
}

// runSuite: a describe without tasks (failing, or a describe.todo / .skip one) is a TAP task of
// its own (turbo-test#170): where it sits among the tests, its mode and its describe path; one
// that is not skipped fails with "No test found in suite <name>" (returns true)
function __emptySuite(suite, ancestors, summary, skipAll, record) {
  if (!ancestors.length || suite.tasks.length) return false;
  summary.empty_suites.push([String(summary.tests.length), skipAll || 'run', ...ancestors.slice(1).map((x) => x.name), suite.name].join('\u001f'));
  if (skipAll) return false;
  summary.failures.push(`No test found in suite ${suite.name}`);
  record('fail');
  return true;
}
// a suite's hook error: its failure line and its error
function __suiteHookError(suite, summary, suiteErrors, hook, e) {
  summary.failures.push(`${suite.name || '<root>'} ${hook}: ${(e && e.message) || String(e)}`);
  suiteErrors.push(...__failErrors(e).map(__errorInfo));
}
// A test that does not run is reported `skipped` (`todo` for it.todo / inside describe.todo),
// as vitest's JSON reporter does — -t-filtered ones included (#63).
// Precedence as vitest's `interpretTaskModes` + runner: a failed beforeAll skips everything;
// a describe.todo block makes its tests todo and a describe.skip block skips them (an
// it.todo stays todo); otherwise -t, then the test's own todo / skip / `.only`.
// Returns whether the test is not run.
// True when `t` is not run at all for one of the vitest reasons (todo / skip / filtered / etc.).
function __skipTestWhy(t, todo, skipAll, hookFailed, filtered) {
  return todo || hookFailed || skipAll || filtered || t.skip || t.notOnly;
}
// (a skipped test of a describe.todo stays skipped)
function __computeTodo(t, hookFailed, skipAll, filtered) {
  if (hookFailed) return false;
  return t.todo ? !filtered : skipAll === 'todo' && !t.skip;
}
function __skipTest(t, chain, summary, label, skipAll, hookFailed, filtered) {
  const todo = __computeTodo(t, hookFailed, skipAll, filtered);
  if (!__skipTestWhy(t, todo, skipAll, hookFailed, filtered)) return false;
  summary.skipped++;
  // a forbidden `.only` test that does not run keeps its error (vitest)
  const extra = t.forbiddenOnly ? { failure_messages: [__onlyForbiddenError()] } : undefined;
  __addRecord(summary, __testRecord(t, chain, todo ? 'todo' : 'skipped', extra));
  // vitest marks a skipped test's snapshots checked (not obsolete)
  if (!todo) summary.skippedNames.push(label);
  return true;
}
// In a jest project a failing beforeAll fails every test under it (jest-circus), where vitest
// skips them. __ttActiveHookError is the error of the nearest enclosing failed beforeAll
// (turbo-test#440); __runSuiteBody sets it around that suite's idle walk.
let __ttActiveHookError = null;
// Jest's jest-message-util format (TITLE_INDENT=2 spaces, TITLE_BULLET='● ',
// ANCESTRY_SEPARATOR=' › ', MESSAGE_INDENT=4 spaces): `  ● <path>\n\n<indented content>`
// per failed test, joined by \n. No ANSI colours — the JSON reporter is plain text.
const __JEST_MESSAGE_INDENT = '    ';
function __jestTitleLine(t) {
  const sep = ' › ';
  const path = (t.ancestors || []).concat(t.title).filter(Boolean).join(sep);
  return `  ● ${path}`;
}
function __jestIndentMessage(s) {
  return String(s == null ? '' : s)
    .split('\n')
    .map((l) => (l.length ? __JEST_MESSAGE_INDENT + l : l))
    .join('\n');
}
function __jestFailureBlocks(t) {
  const fms = t.failure_messages || [];
  if (!fms.length) return [`${__jestTitleLine(t)}\n\n${__JEST_MESSAGE_INDENT}${t.message || ''}`];
  return fms.map((fm) => `${__jestTitleLine(t)}\n\n${__jestIndentMessage(fm)}`);
}
function __jestFileMessage(summary) {
  const parts = [];
  for (const t of summary.tests) {
    if (t.status === 'failed') parts.push(...__jestFailureBlocks(t));
  }
  for (const error of summary.jest_after_all_errors || []) {
    parts.push(`  ● Test suite failed to run\n\n${__jestIndentMessage(__failureMessage(error))}`);
  }
  if (parts.length) summary.file_errors = [parts.join('\n')];
}
function __failAsJestHook(t, chain, summary, label, hookFailed) {
  if (!hookFailed || !globalThis.__ttJestProject || __ttActiveHookError == null) return false;
  // Jest respects .skip and .todo even when an enclosing beforeAll failed — jest-circus
  // reports them as pending, not failed. Leave them to __skipTest so the test is recorded
  // as skipped/todo instead of being counted as a hook-failure casualty (turbo-test#440).
  if (t.skip || t.todo) return false;
  const e = __ttActiveHookError;
  const msg = __failMessage(e);
  summary.failed++;
  summary.failures.push(`${label}: ${msg}`);
  __addRecord(summary, __testRecord(t, chain, 'failed', { message: msg, failure_messages: [__failureMessage(e)], errors: [__errorInfo(e)] }));
  return true;
}
// retry: per-test `{ retry }` (0 too) wins; else the global default (--retry → __TT_DEFAULT_RETRY), else
// the `retry` of the project's config.
function __testRetry(t) {
  if (typeof t.retry === 'number') return Math.max(t.retry, 0);
  // jest.retryTimes(n) sets a per-file override; cleared in __ttResetForNextFile.
  if (typeof globalThis.__TT_JEST_RETRY === 'number' && globalThis.__TT_JEST_RETRY > 0) return globalThis.__TT_JEST_RETRY;
  return Math.max(Number(globalThis.__TT_DEFAULT_RETRY ?? __ttConfig.retry) || 0, 0);
}
// Reset per-test snapshot + assertion-count state (snapshot counter is keyed by test name,
// so distinct multi-snapshot tests don't collide; assertion enforcement resets each attempt).
// The label is also stashed on `t` so the body wrapper can re-install it when the microtask
// that runs `fn(ctx)` actually runs — otherwise a concurrent sibling's `__beginAttempt` (the
// `await null` inside __runAttemptInner yields between them) would leave the global holding
// its name when this test's body throws (turbo-test#277).
function __resetTestSnap(t, label) {
  t.snapLabel = label;
  __snap.testName = label;
  __snap.currentTest = t;
  for (const k of Object.keys(__snap.counters)) if (k === label || k.startsWith(`${label} > `)) __snap.counters[k] = 0;
  __snap.assertCount = 0;
  __snap.expectedAssertions = null;
  __snap.hasAssertions = !globalThis.__ttJestProject && __ttConfig.expect?.requireAssertions ? new Error('expected any number of assertion, but got none') : false;
  __v5ResetLocalExpect(t);
}
// The test function, as vitest wraps it (withTimeout(withCancel(withAwaitAsyncAssertions(
// withFixtures(fn))))) and calls it through limitConcurrency. The timeout is an INTERNAL one-shot
// timer (separate from the user/fake-timer queue), so the Rust drive loop advances the virtual
// clock to it and rejects even a test that never resolves (e.g. `await new Promise(() => {})`) —
// otherwise that hangs the whole worker — while staying invisible to vi.runAllTimers etc.
function __runTestBody(t, ctx, timeoutMs) {
  __ttBodyTimeout = timeoutMs; __ttBodyStart = __loop.now;
  // Reset real wall-clock anchor before arming this test's timeout so module import / setup time
  // cannot retroactively consume this test's timeout budget in __loop.stepMacro.
  __startClockHere();
  // vitest's withTimeout: no timeout when timeoutMs <= 0 or Infinity (turbo-test#273).
  const arm = (!(timeoutMs > 0) || timeoutMs === Infinity) ? undefined : (reject) => {
    const timer = __scheduleInternal(() => {
      // vitest's message; its stack is the test's registration (`it(`), as vitest's
      const err = new Error(`Test timed out in ${timeoutMs}ms.\nIf this is a long-running test, pass a timeout value as the last argument or configure it globally with "testTimeout".`);
      // up to its frame in the test file (vitest collects a describe's tests after the
      // describe( call returned: no enclosing describe( frames)
      const frames = String(t.stackTrace.stack).split('\n');
      const own = frames.findIndex((l, i) => i > 0 && !!globalThis.__ttFile && l.includes(globalThis.__ttFile));
      // headed by the timeout's message, as a jest project (turbo-test#426) and vitest 5 do:
      // vitest 4 left the internal STACK_TRACE_ERROR there, which reporters showed as the error
      const stack = (own < 0 ? frames : frames.slice(0, own + 1)).join('\n');
      err.stack = stack.replace('STACK_TRACE_ERROR', () => err.message);
      // the context's signal aborts with the timeout error (vitest's `withTimeout`)
      t.abort.abort(err);
      reject(err);
    }, timeoutMs);
    return () => __clearInternal(timer);
  };
  // called as a plain function, as vitest calls it (its stack frame has no method name)
  const fn = t.fn;
  const body = async () => {
    __loop.ticks++;
    // Concurrent siblings share the global `__snap` and __beginAttempt's write races with
    // __runAttemptInner's awaits; re-install this test's own snap state synchronously so
    // `expect(...).toMatchInlineSnapshot(...)` inside fn(ctx) reads its own name
    // (turbo-test#277). An async body that awaits inside still races and should use the
    // context's `expect` for snapshots.
    __snap.testName = t.snapLabel;
    __snap.currentTest = t;
    return fn(ctx);
  };
  const finished = async () => {
    const result = await body();
    // (only a test that had an assertion of a promise takes these jobs)
    if (t.promises) __v5AssertionErrors(await Promise.allSettled(t.promises));
    return result;
  };
  return __vtLimit(() => __vtSettle(() => __vtSettle(finished), arm));
}
// expect.assertions(n) / hasAssertions() enforcement (vitest: checked after the test body).
function __checkAssertions(test) {
  const state=__v5AssertionState(test);
  const {assertionCalls:count,expectedAssertionsNumber:expected,isExpectingAssertions:required}=state;
  if (expected != null && count !== expected) {
    throw new Error(`expected number of assertions to be ${expected}, but got ${count}`);
  }
  if (required && count === 0) throw state.isExpectingAssertionsError;
}
// a thrown attempt error: ctx.skip() marks the test pending, with its note (a caught one skips
// it, without a note)
function __attemptError(task, run, e) {
  if (e instanceof __PendingError) {
    task.result.pending = true;
    task.result.note = e.note;
    task.result.state = 'skip';
  } else run.failWith(e);
}
function __attemptState(task, run) {
  // a failed attempt fails the test even after a passed repeat; a passed one keeps a failed
  // repeat's state (vitest's failTask / `state !== 'fail'`)
  if (task.result.state === 'run') task.result.state = 'pass';
}
// Jest's test.failing body (jest-circus _callCircusTest, turbo-test#402): a body that throws,
// rejects or times out is the success; one that completes fails with Jest's message. Its hooks
// and the expect.assertions check after it are not inverted (Jest checks those apart too).
async function __runFailingBody(t, ctx, timeoutMs) {
  try {
    await __runTestBody(t, ctx, timeoutMs);
  } catch (e) {
    if (e instanceof __PendingError) throw e;
    return;
  }
  throw new Error('Failing test passed even though it was supposed to fail. Remove `.failing` to remove error.');
}
const __runBody = (t, ctx, timeoutMs) => (t.failing ? __runFailingBody(t, ctx, timeoutMs) : __runTestBody(t, ctx, timeoutMs));
// One attempt of a test: its beforeEach hooks (the enclosing suites' first) and body, then its
// afterEach hooks (even when it failed, so a failed test's mounted DOM does not leak into the
// next one: innermost suite first, each suite's last registered first), the functions its
// beforeEach hooks returned (last first; a throwing beforeEach drops them all: turbo-test#101),
// its onTestFinished handlers, and onTestFailed ones when it failed (vitest's order). A throwing
// afterEach fails the test next to its own error and stops the hooks after it.
function __attemptFailedHooks(t, task) {
  return task.result.state === 'fail' && t.onFailed.length;
}
function __attemptHasUnhandled(run) {
  return globalThis.__ttJestProject && __ttHasUnhandled(run.unhandledOwner);
}
function __checkBodyAssertions(test) {
  if (!globalThis.__ttJestProject) __checkAssertions(test);
}
function __checkJestAssertionsAfterHooks(run) {
  if (!globalThis.__ttJestProject) return;
  try { __checkAssertions(); } catch (error) { run.failWith(error); }
}
function __runAttemptInner(t, chain, ctx, timeoutMs, run) {
  const hooks=chain.flatMap(suite=>suite.aroundEach || []);
  if (!hooks.length) return __runAttemptLifecycle(t,chain,ctx,timeoutMs,run);
  return __v5RunAttemptAround(hooks,t,chain,ctx,timeoutMs,run);
}
async function __v5RunAttemptAround(hooks,t,chain,ctx,timeoutMs,run) {
  try { await __v5RunAround(hooks,()=>__runAttemptLifecycle(t,chain,ctx,timeoutMs,run),ctx); }
  catch(error) {run.failWith(error);}
}
async function __runAttemptLifecycle(t, chain, ctx, timeoutMs, run) {
  const task = t.task;
  let beCleanups = [];
  __v5StartFixtures(ctx,t.fn.__ttFixtureDefinition,chain.at(-1));
  try {
    __clearModuleMocks();
    await null;
    beCleanups = await __vtSuiteHook(chain, chain.length - 1, 'be', [ctx]);
    if (ctx.__ttFixtures) await __v5PrepareFixtures(ctx,t.fn);
    await __runBody(t, ctx, timeoutMs);
    __checkBodyAssertions(t);
    await null;
  } catch (e) { __attemptError(task, run, e); }
  __attemptState(task, run);
  await null;
  try {
    await __vtSuiteHook(chain, chain.length - 1, 'ae', [ctx], run.failWith);
    if (beCleanups.length) await __vtCleanups(beCleanups, true);
    await null;
  } catch (e) { run.failWith(e); }
  if (ctx.__ttFixtures) await __v5FinishTestFixtures(ctx,run);
  __checkJestAssertionsAfterHooks(run);
  await __v5AfterAttempt(t,task,run);
  if (!globalThis.__ttJestProject) await null;
}
function __v5AfterAttempt(t,task,run) {
  if (!t.onFinished.length && !__attemptFailedHooks(t,task) && !__attemptHasUnhandled(run)) return null;
  return __v5CallAfterAttempt(t,task,run);
}
async function __v5CallAfterAttempt(t,task,run) {
  if (t.onFinished.length) await __callTestHooks(t, t.onFinished, run.failWith, 'stack');
  if (__attemptFailedHooks(t, task)) await __callTestHooks(t, t.onFailed, run.failWith, __hookOrder());
  if (__attemptHasUnhandled(run)) await __ttFinishUnhandledAttempt(run);
}
// it.fails: invert the outcome once its hooks ran (vitest flips the final state) — an
// error (past this attempt's `mark`) is the success condition, a clean pass fails.
function __invertFails(run, mark) {
  if (run.attemptErrors.length > mark) { run.ok = true; run.lastErr = undefined; run.attemptErrors.length = mark; }
  else { run.ok = false; run.lastErr = new Error('expected test to fail, but it passed'); run.attemptErrors.push(run.lastErr); }
}
// an attempt's start: its state, handlers and snapshot counters; returns where its errors start
function __beginAttempt(t, label, run, repeat) {
  const task = t.task;
  task.result.retryCount = run.retries;
  task.result.repeatCount = repeat;
  run.ok = true;
  t.onFinished = [];
  t.onFailed = [];
  t.promises = null;
  run.lastErr = undefined;
  __resetTestSnap(t, label);
  return run.attemptErrors.length;
}
// __failMessage: when an error's own `.message` is empty or a bare class name, fall back to
// the first three stack frames joined with ` | `.
function __failMessageFallback(msg, lastErr) {
  const bare = !msg || msg === 'AggregateError' || msg === 'Error';
  if (bare && lastErr.stack) return String(lastErr.stack).split('\n').slice(0, 3).join(' | ');
  return msg;
}
// __failMessage's optional stack appendix under __TT_STACK: the first inner error's first five
// frames, each prefixed with the summary marker.
function __failMessageStack(lastErr) {
  const e0 = lastErr.errors && lastErr.errors[0] ? lastErr.errors[0] : lastErr;
  if (e0 && e0.stack) return '\n          @ ' + String(e0.stack).split('\n').slice(0, 5).join('\n          @ ');
  return '';
}
// a failed test's summary message: the error's (with an AggregateError's errors), its stack's
// first lines when it says nothing more, and under __TT_STACK its stack
function __failMessage(lastErr) {
  if (!lastErr) return String(lastErr);
  let msg = lastErr.message || String(lastErr);
  if (lastErr.errors && lastErr.errors.length) {
    msg += ' [' + lastErr.errors.map((x) => (x && x.message) || String(x)).join('; ') + ']';
  }
  msg = __failMessageFallback(msg, lastErr);
  if (globalThis.__TT_STACK) msg += __failMessageStack(lastErr);
  return msg;
}
// The errors of a test's attempts, for its record.
function __recordErrors(run) {
  return { failure_messages: run.attemptErrors.map(__failureMessage), errors: run.attemptErrors.map(__errorInfo) };
}
// vitest keeps the errors of the attempts before the one that passed; jest does not
function __passErrors(run) {
  return run.attemptErrors.length && !globalThis.__ttJestProject ? __recordErrors(run) : null;
}
// a run test's record; returns whether it failed
function __recordTest(t, chain, summary, label, run, timing, dur) {
  const task = t.task;
  // skipped at run time (ctx.skip): its duration and note (turbo-test#96); its snapshots
  // count as checked, as a skipped test's
  if (task.result.pending) {
    task.mode = 'skip';
    task.result = { state: 'skip', note: task.result.note, pending: true, duration: dur };
    summary.skipped++;
    summary.skippedNames.push(label);
    __addRecord(summary, __testRecord(t, chain, 'skipped', { ...timing, note: task.result.note === undefined ? '' : String(task.result.note) }));
    return false;
  }
  task.result.duration = dur;
  // a passing it.fails is vitest's `expected fail` in the summary footer (#78)
  if (run.ok) {
    summary.passed++;
    __addRecord(summary, __testRecord(t, chain, 'passed', { ...timing, ...(t.fails && { expected_fail: true }), ...__passErrors(run) }));
    return false;
  }
  summary.failed++;
  const msg = __failMessage(run.lastErr);
  summary.failures.push(`${label}: ${msg}`);
  __addRecord(summary, __testRecord(t, chain, 'failed', { ...timing, message: msg, ...__recordErrors(run) }));
  return true;
}
// An attempt's end: it.fails inverted; whether the repeat stands failed — a repeat after a
// failed one starts failed and only a retry clears that (vitest keeps `state: 'fail'` until it
// sets `run` for the retry). A retry (`retry`) clears it and counts.
function __endAttempt(t, run, mark, failed) {
  if (t.fails && !t.task.result.pending) __invertFails(run, mark);
  return !t.task.result.pending && (failed || !run.ok);
}
function __retryAttempt(task, run) {
  task.result.state = 'run';
  run.retries++;
  return false;
}
// What one failure reports: vitest's failTask takes the errors of an array and of an AggregateError
// one by one (an empty one leaves nothing to report but itself).
function __failErrors(e) {
  if (globalThis.__ttJestProject) return [e];
  const errors = (Array.isArray(e) ? e : [e]).flatMap((one) => (one instanceof AggregateError ? one.errors : [one]));
  return errors.length ? errors : [e];
}
// Pre-await bookkeeping for __runTest: sets up `task.result`, the retry state and the global
// log context. Kept sync so __runTest's first suspension is the same `await null` as before.
function __runTestSetup(t, chain) {
  // timeout (ms): per-test `{ timeout }` wins; else the --testTimeout/5000 default.
  const timeoutMs = typeof t.timeout === 'number' ? t.timeout : __defaultTimeout();
  // vitest keeps every failed attempt's error and counts the retries (`(retry x1)`)
  const run = { ok: false, lastErr: undefined, attemptErrors: [], retries: 0, failWith: null };
  // Real wall time for the per-test start, and for the duration the reporters show plus the
  // drive loop's clock jumps (turbo-test#95). NOT performance.now() (fake timers replace it) nor Date.now() (fake timers /
  // vi.setSystemTime replace it).
  const t0 = __loop.elapsed();
  const start = __loop.realNow();
  // the array that will capture this test's console output (concurrent tests: what is logged
  // while it is the last started). NOT installed as __ttTestLogs here — __runTest does that
  // immediately before its try block so the finally's __exitTestLogs is paired with it.
  const logs = [];
  const logTask = chain.slice(1).map((s) => s.name).concat(t.name).join(' > ');
  // its context (turbo-test#96): `task.result` while it runs, as vitest's
  const ctx = __contextOf(t, chain);
  const task = t.task;
  task.result = { state: 'run', startTime: start, retryCount: 0, repeatCount: 0 };
  // a failing onTestFinished / onTestFailed handler fails the test (not a skipped one)
  run.failWith = (e) => {
    if (task.result.pending) return;
    run.ok = false;
    const errors = __failErrors(e);
    run.lastErr = errors.at(-1);
    run.attemptErrors.push(...errors);
    task.result.state = 'fail';
    task.result.errors = run.attemptErrors;
  };
  t.failWith = run.failWith;
  // `{ repeats: n }` (turbo-test#257): 1 + n repeats, each retried up to `retry` times
  const repeats = t.repeats > 0 ? t.repeats : 0;
  __ttEnterUnhandledTest(run, t, chain);
  return { timeoutMs, run, t0, start, logs, logTask, ctx, task, repeats };
}
// post-loop bookkeeping on run (sync; keeps __runTest's microtask shape identical to vitest's)
function __finalizeAttempts(run, failed) {
  run.ok = !failed;
  if (failed && !run.lastErr) run.lastErr = run.attemptErrors[run.attemptErrors.length - 1];
}
// clears the per-test log capture (sync; same reason)
function __exitTestLogs(logs, suiteTask) {
  if (__ttTestLogs === logs) __ttTestLogs = null;
  __ttLogTask = suiteTask;
}
// a test that runs: its repeats and attempts (retries), then its record; returns whether it failed.
// The repeat/attempt loop is inlined (not extracted into an async helper): wrapping it in an async
// function and `await`-ing it adds a microtask tick per test, which breaks vitest's microtask order
// (turbo-test#251 probes).
async function __runTest(t, chain, summary, label, suiteTask) {
  const attempts = __testRetry(t) + 1;
  const { timeoutMs, run, t0, start, logs, logTask, ctx, task, repeats } = __runTestSetup(t, chain);
  __ttTestLogs = logs;
  __ttLogTask = logTask;
  await null;
  let failed = false;
  for (let r = 0; r <= repeats && !task.result.pending; r++) {
    for (let a = 0; a < attempts; a++) {
      const mark = __beginAttempt(t, label, run, r);
      await __vtAround(() => __runAttemptInner(t, chain, ctx, timeoutMs, run)).catch(__vtNoop);
      await null;
      __snap.currentTest = null;
      failed = __endAttempt(t, run, mark, failed);
      if (!failed) break;
      if (a + 1 < attempts) failed = __retryAttempt(task, run);
    }
  }
  __finalizeAttempts(run, failed);
  // `__vtAfterRunTask()` is `async () => { await null }` — a single microtask tick that
  // cannot reject. The review-round-1 try/finally around __runTest's body was guarding a
  // rejection path that doesn't exist in this code, and a try/finally in an async function
  // body makes V8 compile the whole function with a bigger state machine (extra resume
  // state on every await), which multiplied across tens of thousands of tests measured
  // 1.5-1.7x wall-time on payroll-app's 25481-test full suite. Keep the plain await here
  // and call __exitTestLogs inline below; the microtask-order probe still matches vitest.
  if (!task.result.pending) await __vtAfterRunTask();
  const dur = __loop.elapsed() - t0;
  const timing = { duration_ms: dur, start_ms: start, retry_count: run.retries, repeat_count: task.result.repeatCount, logs: logs.map((l) => [l[0], l[1]]) };
  __exitTestLogs(logs, suiteTask);
  __ttExitUnhandledTest(run);
  return __recordTest(t, chain, summary, label, run, timing, dur);
}
// one test of a suite (not a nested suite): whether it failed, or the promise of that when it runs
function __runSuiteOnlyUnderSkip(t, chain, summary, skipAll, label) {
  if (!(t.only && (skipAll === 'skip' || skipAll === 'todo'))) return false;
  __addRecord(summary, __testRecord(t, chain, 'pending'));
  summary.skippedNames.push(label);
  return true;
}
function __runSuiteForbiddenOnly(t, chain, summary, label) {
  if (!t.forbiddenOnly) return false;
  summary.failed++;
  summary.failures.push(`${label}: ${__ONLY_FORBIDDEN}`);
  __addRecord(summary, __testRecord(t, chain, 'failed', { message: __ONLY_FORBIDDEN, failure_messages: [__onlyForbiddenError()], not_run: true }));
  return true;
}
function __runSuiteTest(t, chain, summary, skipAll, hookFailed, suiteTask) {
  const label = chain.map((s) => s.name).filter(Boolean).concat(t.name).join(' > ');
  const fullName = __testFilterName(chain.slice(1).map((s) => s.name).concat(t.name));
  const filtered = !skipAll && __testFiltered(t, fullName);
  if (__runSuiteOnlyUnderSkip(t, chain, summary, skipAll, label)) return false;
  // jest project (turbo-test#440): a beforeAll failure in an enclosing describe fails this test
  if (__failAsJestHook(t, chain, summary, label, hookFailed)) return true;
  if (__skipTest(t, chain, summary, label, skipAll, hookFailed, filtered)) return false;
  if (__runSuiteForbiddenOnly(t, chain, summary, label)) return true;
  return __runTest(t, chain, summary, label, suiteTask);
}
// runSuiteChild: a test through limitTestConcurrency, a suite as it is
async function __vtChild(t, run) {
  return t.suite ? run() : __vtTestLimit(run);
}
// a test that does not run settles after its onBeforeRunTask step
async function __vtNotRun(failed) {
  await null;
  return failed;
}
const __vtTest = (r) => (r instanceof Promise ? r : __vtNotRun(r));
// Returns whether the suite failed (a failed test, or a hook / empty-suite error, in it or a
// nested suite). `mode` is the enclosing mode: '' (run), 'skip', 'todo' or 'hook' (an enclosing
// beforeAll failed).
async function runSuite(suite, ancestors, summary, mode = '') {
  await null;
  const st = __suiteOpen(suite, ancestors, summary, mode);
  if (st.empty) return true;
  if (!st.hooks) __idleTasks(st);
  else {
    await __v5RunSuite(st);
    await null;
  }
  return __suiteClose(st);
}
function __v5HasFileFixtures(st) {return !st.ancestors.length && __v5FileFixtures.size;}
function __v5ReleaseWorkerAtFileEnd(st) {return !st.ancestors.length && !globalThis.__ttReuseWorker;}
function __v5ScanSuiteResources(suite,inherited) {
  const own=inherited || !!__fixtureOverrides.get(suite)?.has(__v5BaseFixtureAPI);
  let value=own;
  for(const task of suite.tasks) {
    const child=task.suite?__v5ScanSuiteResources(task,own):!!task.fn?.__ttFixtureDefinition;
    value=child || value;
  }
  __v5ResourceCache.set(suite,{epoch:__v5FixtureEpoch,value});
  return value;
}
function __v5SuiteResources(suite) {
  const cached=__v5ResourceCache.get(suite);
  if(cached?.epoch===__v5FixtureEpoch) return cached.value;
  return __v5ScanSuiteResources(suite,!!__closestFixtureOverride(suite,__v5BaseFixtureAPI));
}
function __v5RunSuite(st) {
  if (!st.suite.aroundAll?.length && !__v5SuiteResources(st.suite)) return __vtAround(()=>__runSuiteBody(st));
  return __v5RunSuiteWithExtras(st);
}
async function __v5RunSuiteWithExtras(st) {
    let entered=false;
    try {
      if (st.suite.aroundAll?.length) await __v5RunAround(st.suite.aroundAll,()=>{entered=true;return __vtAround(()=>__runSuiteBody(st));},{});
      else {entered=true;await __vtAround(() => __runSuiteBody(st));}
    } catch(error) {
      __aaError(st,st.suite,st.summary,st.suiteErrors,error);
      if (!entered) {st.hookFailed=true;__idleTasks(st);}
    }
    if (__v5ReleaseWorkerAtFileEnd(st)) {
      try {await __v5ReleaseFixtures(__v5WorkerFixtures);}catch(error){__aaError(st,st.suite,st.summary,st.suiteErrors,error);}
    }
}
// A suite none of whose tasks runs (skipped, todo, left out, or under a failed beforeAll):
// vitest does not visit it, so it records its tasks without a microtask turn.
function __idleSuite(suite, ancestors, summary, mode) {
  const st = __suiteOpen(suite, ancestors, summary, mode);
  if (st.empty) return true;
  __idleTasks(st);
  return __suiteClose(st);
}
function __idleTasks(st) {
  const mode = st.hookFailed ? 'hook' : st.skipAll;
  for (const t of st.suite.tasks) {
    if (t.suite ? __idleSuite(t, st.chain, st.summary, mode) : __runSuiteTest(t, st.chain, st.summary, st.skipAll, st.hookFailed, st.suiteTask)) st.failed = true;
  }
}
// vitest (turbo-test#69): a describe with no task fails with "No test found in suite <name>";
// a throwing beforeAll fails the suite (a file-level failure, not a failed test) and skips its
// tests and nested suites, whose hooks do not run, while its afterAll hooks still run. A
// throwing afterAll fails the suite too. Neither rejects the run: the file still reports.
// A describe.skip / describe.todo block (or one inside it) runs nothing (#63).
function __suiteOpen(suite, ancestors, summary, mode) {
  const skipAll = mode || suite.mode || '';
  const record = (state) => { if (ancestors.length) summary.suites.push(skipAll === 'todo' ? 'todo' : state); };
  if (__emptySuite(suite, ancestors, summary, skipAll, record)) return { empty: true };
  const { idle, forbidden, hooks } = __suitePlan(suite, ancestors, summary, skipAll);
  const st = {
    suite, ancestors, chain: [...ancestors, suite], summary, skipAll, idle, hooks, record,
    failed: forbidden, hookFailed: mode === 'hook' || forbidden,
    // console output from here on belongs to this suite (the file for the root suite)
    outerTask: __ttLogTask, suiteTask: __suiteTaskName(suite, ancestors),
    // a suite's hook errors (vitest's failed suite, a junit testcase of its own: turbo-test#81)
    suiteStart: __loop.elapsed(), suiteErrors: [],
    // in vitest's getSuites order (a suite before the suites inside it)
    suiteSlot: summary.suite_errors.push(null) - 1,
  };
  __ttLogTask = st.suiteTask;
  return st;
}
function __suiteClose(st) {
  __recordHookErrors(st);
  globalThis.__ttLiveSuite?.(st.suiteTask, st.failed);
  __ttLogTask = st.outerTask;
  st.record(__suiteState(st.failed, st.skipAll, st.idle));
  return st.failed;
}
// a running suite: its beforeAll hooks, its tasks (each as vitest's runSuiteChild runs it), its
// The conditional awaits after __runSuiteBody's afterAll hook: the beforeAll cleanups (when
// any ran) and a root-suite microtask tick. A plain lambda list keeps microtask ordering
// identical to the inline `if await` pair while taking those two branches out of __runSuiteBody.
function __suiteAfterAllSteps(baCleanups, st) {
  const steps = [];
  if (baCleanups.length) steps.push(() => __vtCleanups(baCleanups, false));
  if (!st.ancestors.length) steps.push(() => null);
  return steps;
}
// vitest's `shuffle`: the same order for the same seed
function __shuffle(list, seed) {
  for (let left = list.length; left; seed++) {
    const x = Math.sin(seed) * 1e4;
    const at = Math.floor((x - Math.floor(x)) * left--);
    [list[left], list[at]] = [list[at], list[left]];
  }
  return list;
}
// `sequence.shuffle` of the config or `shuffle` of a describe: the tests of a suite and its
// describes, each group in a random order
function __randomOrder(group, suite) {
  if (!(suite.opts?.shuffle ?? __configSetting('sequenceShuffle'))) return group;
  __tt.outOfOrder = true;
  const seed = __configSetting('sequenceSeed') ?? __loop.realNow();
  const groups = [group.filter((t) => t.suite), group.filter((t) => !t.suite)];
  return __shuffle(groups, seed).flatMap((tasks) => __shuffle(tasks, seed));
}
// Per-child thunk for each task inside a suite body. A sync generator (not an async helper) is
// what keeps __runSuiteBody's microtask ticks identical to vitest's: each `await run()` awaits the
// direct promise of __runConcurrent/__vtChild without an extra async wrapper to resolve first.
function* __suiteItems(tasks, st) {
  if (st.hookFailed) {
    __idleTasksUnderHook(st);
    return;
  }
  for (const group of __partition(tasks)) {
    if (group[0].concurrent === true) yield () => __runConcurrent(group, st);
    else for (const t of __randomOrder(group, st.suite)) yield () => __vtChild(t, () => __suiteChild(t, st));
  }
}
// sync bookkeeping helpers for the beforeAll/afterAll error paths (sync keeps microtask count)
function __mark(st, failed) { if (failed) st.failed = true; }
function __baError(st, suite, summary, suiteErrors, e) {
  __suiteHookError(suite, summary, suiteErrors, 'beforeAll', e);
  st.hookFailed = st.failed = true;
  st.hookError = e;
}
function __aaError(st, suite, summary, suiteErrors, e) {
  if (globalThis.__ttJestProject) (summary.jest_after_all_errors ||= []).push(e);
  __suiteHookError(suite, summary, suiteErrors, 'afterAll', e);
  st.failed = true;
}
// __runSuiteBody's idle walk after a failed beforeAll: in a jest project, descendants read
// __ttActiveHookError to fail their tests with that error (turbo-test#440).
function __idleTasksUnderHook(st) {
  const prev = __ttActiveHookError;
  if (st.hookError) __ttActiveHookError = st.hookError;
  try { __idleTasks(st); } finally { __ttActiveHookError = prev; }
}
// afterAll hooks, then the functions its beforeAll hooks returned (a throwing beforeAll drops them all, turbo-test#101). A throwing
// hook stops the hooks after it. Inlined on purpose: wrapping either half in an async helper and
// `await`-ing it adds a microtask tick per suite body (turbo-test#251 probes).
async function __runSuiteBody(st) {
  const { suite, summary, suiteErrors } = st;
  let baCleanups = [];
  try {
    baCleanups = await __vtSuiteHook([suite], 0, 'ba', []);
  } catch (e) {
    __baError(st, suite, summary, suiteErrors, e);
  }
  for (const run of __suiteItems(suite.tasks, st)) {
    __mark(st, await run());
    // Vitest's worker reports each finished task over its RPC channel, so the event loop turns
    // (pending immediates run) before the next task starts. Resolved (Vitest-parity) runs do too.
    if (globalThis.__ttTurnBetweenTasks) await new Promise((resolve) => __realTimers.setImmediate(resolve));
  }
  const afterSteps = __suiteAfterAllSteps(baCleanups, st);
  try {
    await __vtSuiteHook([suite], 0, 'aa', [], (e) => __aaError(st, suite, summary, suiteErrors, e));
    for (const step of afterSteps) await step();
    if (__v5HasFileFixtures(st)) await __v5ReleaseFixtures(__v5FileFixtures);
  } catch (e) {
    __aaError(st, suite, summary, suiteErrors, e);
  }
}
// a suite's child as vitest's runSuiteChild runs it
const __suiteChild = (t, st) => (t.suite ? runSuite(t, st.chain, st.summary) : __vtTest(__runSuiteTest(t, st.chain, st.summary, '', false, st.suiteTask)));
// consecutive children with the same `concurrent`
function __partition(tasks) {
  const groups = [];
  for (const t of tasks) {
    const last = groups[groups.length - 1];
    if (last && last[0].concurrent === t.concurrent) last.push(t);
    else groups.push([t]);
  }
  return groups;
}
// a group of concurrent children: started together through a group limiter of maxConcurrency
// (turbo-test#256); whether one failed. Their records are put back in declaration order at the
// end of the file.
async function __runConcurrent(group, st) {
  const limit = __limitConcurrency(__maxConcurrency());
  __tt.outOfOrder = true;
  const failed = await Promise.all(group.map((t) => limit(() => __vtChild(t, () => __suiteChild(t, st)))));
  return failed.some(Boolean);
}
// runSuite's plan: `idle` (nothing in it runs: no hooks either), `forbidden` (a forbidden
// `describe.only`, turbo-test#76: it fails the suite like a throwing beforeAll, but none of its
// hooks run) and whether its hooks run
function __suitePlan(suite, ancestors, summary, skipAll) {
  const idle = !skipAll && !__runnable(suite, ancestors);
  const forbidden = !skipAll && !!suite.forbiddenOnly;
  if (forbidden) summary.failures.push(`${suite.name}: ${__ONLY_FORBIDDEN}`);
  return { idle, forbidden, hooks: !skipAll && !idle && !forbidden };
}
const __suiteTaskName = (suite, ancestors) => (ancestors.length ? [...ancestors.slice(1), suite].map((x) => x.name).join(' > ') : '');
// A suite's hook errors: a describe's are its suite's (turbo-test#81); the root suite's are the
// file task's errors, whose first message is vitest's JSON `message` for the file (turbo-test#426).
function __recordHookErrors(st) {
  if (!st.suiteErrors.length) return;
  if (st.ancestors.length) __recordSuiteErrors(st.suite, st.summary, st.suiteSlot, st.suiteStart, st.suiteErrors);
  else st.summary.file_errors = st.suiteErrors.map((e) => e.message);
}
function __recordSuiteErrors(suite, summary, suiteSlot, suiteStart, suiteErrors) {
  summary.suite_errors[suiteSlot] = { name: suite.name, duration_ms: __loop.elapsed() - suiteStart, errors: suiteErrors };
}
const __suiteState = (failed, skipAll, idle) => (failed ? 'fail' : skipAll || idle ? 'skip' : 'pass');

// `.only` (vitest `interpretTaskModes`): with a `.only` in the file, a task runs when it or an
// enclosing suite is `.only` — except that inside a suite holding `.only` tasks only those run.
// Every other test is marked `notOnly` (skipped) (turbo-test#65). With allowOnly off
// (`forbid`), vitest's `checkAllowOnly` marks each `.only` task it reaches — not those inside a
// describe.skip / describe.todo — failed with its message, and the task does not run (#76).
function __someOnly(suite) {
  return suite.tasks.some((t) => t.only || (t.suite && __someOnly(t)));
}
const __ONLY_FORBIDDEN = '[Vitest] Unexpected .only modifier. Remove it or pass --allowOnly argument to bypass this error';
function __onlyForbiddenError() {
  const e = new Error(__ONLY_FORBIDDEN);
  return String(e.stack || `Error: ${__ONLY_FORBIDDEN}`);
}
// __interpretOnly's inclusion rule for `t` inside its suite: inside a suite that holds any
// `.only` task, only those run; otherwise an enclosing `.only` (via suiteIsOnly) runs every child.
function __interpretInclude(t, hasSomeOnly, suiteIsOnly) {
  if (hasSomeOnly) return !!t.only || (!!t.suite && __someOnly(t));
  return suiteIsOnly || !!t.only;
}
function __interpretOnlyTask(t, hasSomeOnly, suiteIsOnly, forbid) {
  const include = __interpretInclude(t, hasSomeOnly, suiteIsOnly);
  if (forbid && t.only) t.forbiddenOnly = true;
  if (t.suite) __interpretOnly(t, include, forbid && !t.mode);
  else if (!include) t.notOnly = true;
}
function __interpretOnly(suite, parentIsOnly, forbid) {
  const suiteIsOnly = parentIsOnly || !!suite.only;
  const hasSomeOnly = __someOnly(suite);
  for (const t of suite.tasks) __interpretOnlyTask(t, hasSomeOnly, suiteIsOnly, forbid);
}

function __ttInstallComputedStyle() {
  if (globalThis.__ttInstallJsdomComputedStyle) globalThis.__ttInstallJsdomComputedStyle();
}

// The flag, else the `allowOnly` of the file's project, else vitest's default.
const __onlyForbidden = () => {
  const { allowOnly } = __ttConfig;
  if (globalThis.__TT_ONLY_GIVEN || allowOnly === undefined) return !!globalThis.__TT_FORBID_ONLY;
  return !allowOnly;
};
globalThis.__tt = {
  hasOnly: false,
  // Skipped/todo describe blocks seen in this file (they register nothing in `root`).
  // Compiled lazily from globalThis.__TT_NAME_PATTERN (set by the host from -t/--testNamePattern).
  // the compiled `--tagsFilter` / `test.tagsFilter` predicate (null: no filter); throws on a bad one
  get tagsFilter() {
    if (this._tf === undefined) this._tf = __compileTagsFilter();
    return this._tf;
  },
  get namePattern() {
    if (this._np !== undefined) return this._np;
    const src = globalThis.__TT_NAME_PATTERN;
    return this._np = src ? new RegExp(src, globalThis.__TT_NAME_PATTERN_FLAGS) : __ttConfig.testNamePattern ?? null;
  },
  async run() {
    const compatTask = __ttSnapshotCompatTask();
    if (compatTask) await compatTask;
    // the DOM's getComputedStyle exists by now (turbo-test#210)
    __ttInstallComputedStyle();
    // `suites`: one state per describe block ('pass' / 'fail' / 'skip' / 'todo'), for the JSON
    // reporter's suite counts.
    const summary = { passed: 0, failed: 0, skipped: 0, failures: [], tests: [], suites: [], skippedNames: [], suite_errors: [], empty_suites: [], file_errors: [] };
    // vitest (runner `runFiles`): a file that collected NO task at all — no test or suite, skipped
    // and todo ones included — fails with "No test suite found in file <path>" unless
    // passWithNoTests. Reported as the file's only failure entry with no failed test; the CLI
    // turns that into a file-level error (cli.rs `file_result`).
    if (!root.tasks.length && !globalThis.__TT_PASS_WITH_NO_TESTS) {
      summary.failures.push(`No test suite found in file ${globalThis.__ttFile}`);
      return summary;
    }
    // allowOnly off (host → __TT_FORBID_ONLY: --no-allowOnly, or vitest's default on CI): each
    // `.only` task fails in place, as vitest's `checkAllowOnly` (turbo-test#76).
    if (this.hasOnly) __interpretOnly(root, false, __onlyForbidden());
    const waited = __loop.waited;
    this.outOfOrder = false;
    await runSuite(root, [], summary);
    await __settleLeftFiles();
    // the reports list the tests as declared (vitest's tree)
    if (this.outOfOrder) summary.tests.sort((a, b) => a.seq - b.seq);
    summary.waited_ms = __loop.waited - waited;
    summary.snapshot = __snapFinish(summary.skippedNames);
    summary.logs = __ttFileLogs.map((l) => [l[0], l[3], l[1]]);
    // jest project (turbo-test#441): the JSON reporter's file-level `message` carries every
    // failure in Jest's "  ● <ancestors › title>\n\n<content>" shape.
    if (globalThis.__ttJestProject) __jestFileMessage(summary);
    return summary;
  },
};

// Isolate-reuse (TURBO_REUSE_ISOLATE): when a worker reuses one isolate+context across files,
// the runner calls this between files to wipe per-file framework state — collected tests, spies,
// timers, fake clock, pending mocks, vi.hoisted cache, and env/global stubs — so file N+1 starts
// as clean as a fresh isolate would. Module caches (node_modules) are kept on the Rust side.
// Snapshot the hooks registered by setup files (run once per worker). The per-file reset
// restores root.hooks to this baseline so the setup file's afterEach(cleanup) etc. survive
// across files, while each test file's own top-level hooks are dropped.
globalThis.__ttCaptureHookBaseline = () => {
  globalThis.__ttHookBaseline = {
    be: root.hooks.be.slice(),
    ae: root.hooks.ae.slice(),
    ba: root.hooks.ba.slice(),
    aa: root.hooks.aa.slice(),
  };
};

// the next file starts from the worker's config after its setup files (vitest re-runs them per
// file), saved copy included (vitest's resetConfig copy outlives a file), or the defaults; the
// runner applies this file's config next (__ttApplyConfig, turbo-test#180)
function __ttApplyConfigBaseline() {
  const b = __ttConfigBaseline;
  __ttConfig = b ? __ttCloneConfig(b.config) : __ttConfigDefaults();
  __ttConfigSaved = b && b.saved ? __ttCloneConfig(b.saved) : null;
  __ttZeroDelay = b ? b.zero : true;
}
function __removeFileHooks() {
  // the prior file's own root hooks (turbo-test#214); setup and node_modules hooks stay
  for (const [kind, fn] of __ttFileRootHooks) {
    const at = root.hooks[kind].lastIndexOf(fn);
    if (at >= 0) root.hooks[kind].splice(at, 1);
  }
  __ttFileRootHooks = [];
}
// Per-file reset, modeled on vitest's isolate:false loop (vitest/dist .../base*.js): with
// isolation OFF, vitest does NOT reset modules, the DOM, spies, timers or globals between files
// — it only calls `vi.resetConfig()` + `vi.restoreAllMocks()`, and its runner scopes test
// collection per file. We mirror that minimally. Over-resetting (clearing DOM, truncating the
// spy registry, unstubbing globals, poking React internals) was what broke interaction tests
// ~100 files into a shared isolate — vitest proves none of that is needed.
globalThis.__ttResetForNextFile = () => {
  __ttResetUnhandled();
  __poolReset(); // their turns went with the timers of the file before
  __fsWatchReset();
  __perfReset();
  // a file stopped mid-run holds no limiter slot into the next one (turbo-test#256)
  __maxLimiter = __testLimiter = undefined;
  __ttFileLogs = [];
  __ttLogTask = '';
  // turbo-test collects tests into a single global `root` (vitest scopes per file via
  // startTests([file])) — so we must drop the prior file's collected tests/suites. Setup files
  // run once per worker, so root.hooks only holds setup hooks; leave them in place.
  root.tasks = [];
  __removeFileHooks();
  __v5ResetBaseFixtures();
  // Reset snapshot counters between files (keyed by test name; cleared to avoid cross-file drift).
  __snap.counters = Object.create(null);
  __snapState.loaded = false;
  // NOTE: beyond the prior file's own hooks (above), root.hooks is LEFT in place. Restoring it to a post-global-setup baseline
  // drops @testing-library's auto-cleanup afterEach for most files (it registers during a test
  // file's first render, not during global setup) → DOM accumulates → mass failure. The downside
  // (a test-file-imported setup module's root afterEach leaking, e.g. marketing analytics-test-
  // setup) is the lesser evil and handled elsewhere.
  current = root;
  globalThis.__tt.hasOnly = false;
  // mock-prepass scratch (turbo-test specific) — must be empty before the next file hoists.
  globalThis.__pendingMocks = [];
  __ttPrepassMocks.clear();
  __ttPendingImports.clear();
  __ttDeferredMocks.clear(); __ttNeededMocks.length = 0; __ttNeededNow = []; __ttScopeFile = undefined;
  __ttDoMockWaits.clear();
  __ttMockWaiters.clear(); __ttOpenWaits.clear();
  __ttFactoryWaits.clear();
  __ttLoads.length = 0; __ttHeldDeadlines = []; __ttFlushing = false;
  __ttAsyncFactories.clear();
  __ttFactoryEntered = false; __ttBodyTimeout = undefined;
  __ttResetModuleMockStateForNextFile();
  globalThis.__hoistedCache = [];
  globalThis.__hoistedIdx = 0;
  // Bump the timer generation: the prior file's leaked timers (now gen < __loop.gen) get dropped,
  // unrun, the moment the loop next reaches them (see __dropStaleTimers) — without touching this
  // file's own pending one-shots. Do NOT clear macro/nextTicks or reset the clock here (that
  // broke ~40 async tests).
  __loop.gen++;
  __loop.outside = false;
  __loop.compiling = 0;
  __loop.waited = 0;
  __loop.toSend.clear();
  __resetProcessWarnings();
  __runtimeResetBackend();
  __portReset();
  // jest.setTimeout / jest.retryTimes are per-file overrides (turbo-test#273)
  globalThis.__TT_JEST_TIMEOUT = undefined;
  globalThis.__TT_JEST_RETRY = undefined;
  // jest automock state is per-file (turbo-test#184): clear it so the next file starts fresh.
  __ttAutomockResetForNextFile();
  // each file starts on real timers (vitest's fresh environment per file): fake timers or mocked
  // Date a file left on would otherwise hold timers or pin Date for the next one (turbo-test#168)
  __loop.duringTick = false; // an async advance that the file left running
  if (__loop.fake) __uninstallFake();
  else if (__loop.dateMocked) { __loop.dateMocked = false; __restoreDate(); }
  __jestLegacy = false;
  try { __vi() && __vi().resetConfig && __vi().resetConfig(); } catch (e) {}
  __ttApplyConfigBaseline();
  // NOTE: we do NOT call restoreAllMocks() here. A spyOn spy's mockRestore() redefines a
  // (possibly shared, cached) module export back to the `orig` captured at spy time. This
  // suite's own setup.ts afterEach already restores per test; calling it again between files
  // re-applies a now-stale orig onto the shared analytics module — corrupting trackEvent for
  // every later file (asserts then see the wrong/old spy). Per-file restore is the test's job.
};

// What a DOM listener throws reaches the window as an `error` event (turbo-dom reports it, as a
// browser does), and Vitest fails the run with it unless the test itself listens for `error` on
// the window, as React does around what it runs. Jest only logs it.
const __isUnhandledWindowError = (event, listeners) => !globalThis.__ttJestProject && event.error != null && listeners === 0;
function __catchWindowErrors(w) {
  if (typeof w.addEventListener !== 'function') return;
  const add = w.addEventListener, remove = w.removeEventListener;
  let listeners = 0;
  add.call(w, 'error', (event) => {
    if (!__isUnhandledWindowError(event, listeners)) return;
    event.preventDefault();
    __reportUncaught(event.error);
  });
  const counted = {
    addEventListener(type, ...rest) { if (type === 'error') listeners++; return add.call(this ?? w, type, ...rest); },
    removeEventListener(type, ...rest) { if (type === 'error' && listeners) listeners--; return remove.call(this ?? w, type, ...rest); },
  };
  for (const name of Object.keys(counted)) Object.defineProperty(w, name, { value: counted[name], writable: true, configurable: true, enumerable: false });
}
// turbo-dom drops what a MutationObserver callback throws: report it, as a browser does
function __reportObserverErrors(w) {
  const Native = w.MutationObserver;
  if (typeof Native !== 'function' || typeof w.reportError !== 'function') return;
  const guard = (callback) => (typeof callback !== 'function' ? callback : function (...args) {
    try { return callback.apply(this, args); } catch (error) { w.reportError(error); }
  });
  const Reporting = new Proxy(Native, { construct: (target, [callback], newTarget) => Reflect.construct(target, [guard(callback)], newTarget) });
  Object.defineProperty(Native.prototype, 'constructor', { value: Reporting, writable: true, configurable: true });
  Object.defineProperty(w, 'MutationObserver', { value: Reporting, writable: true, configurable: true, enumerable: false });
}

// The page's address in the places turbo-dom leaves out: `window.origin` and `document.location`.
function __installPageAddress(w) {
  const { URL: PageURL } = globalThis; // a test may put its own there
  if (!('origin' in w)) {
    Object.defineProperty(w, 'origin', {
      get() { return __ttFirstOrigin ?? new PageURL(w.document.URL).origin; },
      // [Replaceable]: assigning it makes a plain property
      set(value) { Object.defineProperty(w, 'origin', { value, writable: true, enumerable: true, configurable: true }); },
      enumerable: true,
      configurable: true,
    });
  }
  const proto = w.Document?.prototype;
  if (!proto || 'location' in proto) return;
  Object.defineProperty(proto, 'location', {
    get() { return this === w.document ? w.location : null; },
    set(href) { if (this === w.document) w.location.href = href; },
    enumerable: true,
    configurable: true,
  });
}

// The embedder's window members (turbo-test#208): turbo-dom leaves dialogs, window management,
// printing and `open` to its embedder: Chrome's results without a user (jsdom has them too, as
// no-ops returning undefined); postMessage queues a `message` event. Own, non-enumerable
// members of the window, as Chrome's [Global] Window operations are; a member the DOM already
// has is kept.
// The window's URL keeps no Blob. As in Vitest, whose window has Node's URL, node:buffer finds the ones it names.
function __keepBlobUrls(URL) {
  if (typeof URL?.createObjectURL !== 'function') return;
  const { createObjectURL, revokeObjectURL } = __nodeURL;
  Object.assign(URL, { createObjectURL, revokeObjectURL });
}
// As in Vitest, whose jsdom window has a subclass of Node's URL (that of happy-dom has not): what Node gives, such as pathToFileURL's, is
// a URL to the test and to the packages that it loads.
function __takeNodeUrls(URL) {
  if (typeof URL !== 'function' || URL === __nodeURL || Object.hasOwn(URL, Symbol.hasInstance)) return;
  const isOwn = Function.prototype[Symbol.hasInstance];
  Object.defineProperty(URL, Symbol.hasInstance, {
    // (a subclass inherits this, and takes only its own)
    value(object) { return isOwn.call(this, object) || (this === URL && globalThis.__ttEnvName !== 'happy-dom' && object instanceof __nodeURL); },
    writable: true,
    configurable: true,
  });
}
globalThis.__ttInstallWindowMembers = () => {
  const w = globalThis.window;
  if (!w || typeof w !== 'object' && typeof w !== 'function') return;
  __catchWindowErrors(w);
  __reportObserverErrors(w);
  __installPageAddress(w);
  globalThis.__ttKeepHistory(w);
  __keepBlobUrls(w.URL);
  __takeNodeUrls(w.URL);
  const def = (name, fn) => {
    if (typeof w[name] === 'function') return;
    Object.defineProperty(fn, 'name', { value: name });
    try { Object.defineProperty(w, name, { value: fn, writable: true, configurable: true, enumerable: false }); } catch (e) {}
  };
  for (const name of ['alert', 'blur', 'close', 'focus', 'moveBy', 'moveTo', 'print', 'resizeBy', 'resizeTo', 'stop', 'captureEvents', 'releaseEvents']) {
    def(name, function () { return undefined; });
  }
  // Chrome with no user to answer: a dialog is dismissed (confirm false, prompt null) and a
  // popup is blocked (open null); jsdom returns undefined for all three
  def('confirm', function () { return false; });
  def('prompt', function () { return null; });
  def('open', function () { return null; });
  def('scroll', function (...a) { return typeof w.scrollTo === 'function' ? w.scrollTo(...a) : undefined; });
  def('scrollBy', function () { return undefined; });
  def('postMessage', function (message) {
    const data = typeof structuredClone === 'function' ? structuredClone(message) : message;
    setTimeout(() => {
      const Ev = w.MessageEvent;
      const ev = typeof Ev === 'function' ? new Ev('message', { data, origin: '' }) : Object.assign(new w.Event('message'), { data });
      w.dispatchEvent(ev);
    }, 0);
  });
  // The viewport (turbo-test#230): 1024 x 768 at device pixel ratio 1, the size vitest's jsdom and
  // happy-dom report (Chrome opened at that window size gives the same inner size). Each is
  // Chrome's [Replaceable] accessor: assigning one (a test simulating a resize) replaces it with
  // a data property holding the new value.
  const metric = (name, value) => {
    if (Object.getOwnPropertyDescriptor(w, name)) return;
    const replace = (v) => Object.defineProperty(w, name, { value: v, writable: true, enumerable: true, configurable: true });
    const get = { [`get ${name}`]() { return value; } }[`get ${name}`];
    const set = { [`set ${name}`](v) { replace(v); } }[`set ${name}`];
    try { Object.defineProperty(w, name, { get, set, enumerable: true, configurable: true }); } catch (e) {}
  };
  for (const [name, value] of [['innerWidth', 1024], ['innerHeight', 768], ['outerWidth', 1024], ['outerHeight', 768], ['devicePixelRatio', 1]]) {
    metric(name, value);
  }
};

// OPT-IN jsdom quirks (TURBO_JSDOM_QUIRKS=1, turbo-test#210), off by default: under environment
// 'jsdom' / 'happy-dom', jsdom's getComputedStyle reports a
// property's cascaded declared value (the last matching rule in document order, then the inline
// style) and the shorthands built from those, where turbo-dom resolves it as Chrome does
// (`1.25rem` vs `20px`, `bold` vs `700`). A property nothing declares reads turbo-dom's computed
// value. `turbo-dom` keeps Chrome's.
const __jsdomCsEligible = (w) => w && typeof w.getComputedStyle === 'function' && !w.getComputedStyle.__ttJsdom;
globalThis.__ttInstallJsdomComputedStyle = () => {
  if (globalThis.__ttJsdomQuirks !== true) return;
  const w = globalThis.window;
  if (!__jsdomCsEligible(w)) return;
  const real = w.getComputedStyle;
  // opt-in only (TURBO_JSDOM_QUIRKS=1): by default getComputedStyle stays Chrome's
  const jsdomEnv = () => globalThis.__ttJsdomQuirks === true && (globalThis.__ttEnvName === 'jsdom' || globalThis.__ttEnvName === 'happy-dom');
  const kebab = (p) => p.startsWith('--') ? p : p.replace(/[A-Z]/g, (c) => '-' + c.toLowerCase()).replace(/^(webkit|moz|ms)-/, '-$1-');
  // the style rules that can apply, in cascade order (jsdom's @media / @supports handling);
  // re-flattened only when the sheets change
  const head = (rule) => String(rule.cssText || '').slice(0, String(rule.cssText || '').indexOf('{')).trim();
  // jsdom applies an @media block only for a media-type list naming screen / all, no
  // feature queries (its window has no layout to query)
  const mediaApplies = (rule) => {
    const m = String((rule.media && rule.media.mediaText) || rule.conditionText || head(rule).replace(/^@media/i, '')).trim().toLowerCase();
    return !m || (!m.includes('(') && m.split(',').some((t) => /^(only\s+)?(screen|all)$/.test(t.trim())));
  };
  const supportsApplies = (rule) => {
    const c = String(rule.conditionText || head(rule).replace(/^@supports/i, '')).trim();
    return typeof CSS !== 'undefined' && CSS.supports && CSS.supports(c);
  };
  const flattenGroup = (rule, out) => {
    if (rule.type === 4) { if (mediaApplies(rule)) flatten(rule.cssRules, out); return; }
    if (rule.type === 12) { if (supportsApplies(rule)) flatten(rule.cssRules, out); return; }
    flatten(rule.cssRules, out);
  };
  const flattenRule = (rule, out) => {
    if (rule.type === 1 && rule.style) { out.push(rule); return; }
    if (rule.cssRules) flattenGroup(rule, out);
  };
  const flatten = (rules, out) => {
    for (const rule of rules) {
      try { flattenRule(rule, out); } catch (e) {}
    }
    return out;
  };
  // jsdom keeps a document's sheets in the order they were created or last re-parsed (a
  // `<style>` whose text changes moves to the end), not in tree order: an observer of the
  // document's style elements, read synchronously on each call, keeps that order.
  let order = [];
  let version = 0;
  let observer;
  let observed;
  const isSheetOwner = (n) => n && n.nodeType === 1 && (n.localName === 'style' || (n.localName === 'link' && /stylesheet/i.test(n.rel || '')));
  const touch = (n) => { const i = order.lastIndexOf(n); if (i >= 0) order.splice(i, 1); order.push(n); version++; };
  // (re)start observing `doc`
  const observe = (doc) => {
    if (observer && observed !== doc) { observer.disconnect(); observer = undefined; order = []; }
    if (!observer && typeof w.MutationObserver === 'function') {
      observed = doc;
      for (const n of doc.querySelectorAll('style, link[rel~="stylesheet" i]')) order.push(n);
      observer = new w.MutationObserver(() => {});
      observer.observe(doc, { childList: true, subtree: true, characterData: true });
      version++;
    }
  };
  const childListNode = (n) => {
    if (isSheetOwner(n)) { touch(n); return; }
    if (n.nodeType !== 1 || !n.querySelectorAll) return;
    for (const m of n.querySelectorAll('style, link')) if (isSheetOwner(m)) touch(m);
  };
  const childList = (rec) => {
    if (isSheetOwner(rec.target)) touch(rec.target);
    for (const n of rec.addedNodes) childListNode(n);
    if (rec.removedNodes.length) version++;
  };
  const track = (doc) => {
    observe(doc);
    if (!observer) return;
    for (const rec of observer.takeRecords()) {
      if (rec.type === 'childList') {
        childList(rec);
      } else if (rec.type === 'characterData' && isSheetOwner(rec.target.parentNode)) {
        touch(rec.target.parentNode);
      }
    }
  };
  let cache = { key: '', rules: [] };
  const countRules = (tree, adopted) => {
    let count = 0;
    for (const sh of tree) { try { count += sh.cssRules.length; } catch (e) {} }
    for (const sh of adopted) { try { count += sh.cssRules.length; } catch (e) {} }
    return count;
  };
  // the document's sheets in jsdom's order: the observed ones last, by when they were created or
  // re-parsed
  const ranked = (tree) => {
    const inTree = new Set(tree);
    const out = [];
    const seen = new Set();
    for (const n of order) {
      const sh = n.isConnected && n.sheet;
      if (sh && inTree.has(sh) && !seen.has(sh)) { seen.add(sh); out.push(sh); }
    }
    return [...tree.filter((sh) => !seen.has(sh)), ...out];
  };
  const flattenSheets = (sheets, adopted) => {
    const rules = [];
    for (const sh of [...sheets, ...adopted]) {
      try { if (!sh.disabled) flatten(sh.cssRules, rules); } catch (e) {}
    }
    return rules;
  };
  const rulesOf = (doc) => {
    track(doc);
    const tree = Array.from(doc.styleSheets || []);
    const adopted = Array.from(doc.adoptedStyleSheets || []);
    const key = version + ':' + tree.length + ':' + adopted.length + ':' + countRules(tree, adopted);
    if (cache.key === key && cache.doc === doc) return cache.rules;
    const rules = flattenSheets(observer ? ranked(tree) : tree, adopted);
    cache = { key, rules, doc };
    return rules;
  };
  const declaredBlock = (decl, block) => {
    for (let i = 0; i < block.length; i++) {
      const name = block[i];
      // jsdom sets each declaration in turn, whatever its priority: the last one wins
      const value = block.getPropertyValue(name);
      if (value === 'unset') decl.delete(name);
      else decl.set(name, { value });
    }
  };
  const declared = (el) => {
    const blocks = [];
    const doc = el.ownerDocument || w.document;
    for (const rule of rulesOf(doc)) {
      try { if (el.matches(rule.selectorText)) blocks.push(rule.style); } catch (e) {}
    }
    if (el.style) blocks.push(el.style);
    const decl = new Map();
    for (const block of blocks) declaredBlock(decl, block);
    return decl;
  };
  let colorDoc;
  const valueColorProbe = (name, dValue) => {
    try {
      if (!colorDoc) colorDoc = w.document.implementation.createHTMLDocument('');
      const probe = colorDoc.createElement('span');
      probe.style.setProperty(name, dValue);
      colorDoc.body.appendChild(probe);
      const c = Reflect.apply(real, w, [probe]).getPropertyValue(name);
      probe.remove();
      return c || undefined;
    } catch (e) { return undefined; }
  };
  const valueWantsColor = (d, name) => d && /color$/.test(name) && !/var\(|currentcolor|inherit|initial|unset|revert/i.test(d.value);
  const value = (decl, name, scratch, cs) => {
    const d = decl.get(name);
    if (valueWantsColor(d, name)) {
      const c = valueColorProbe(name, d.value);
      if (c) return c;
    }
    if (d) return d.value;
    return scratch().getPropertyValue(name) || undefined;
  };
  const getComputedStyleSkip = (el, pseudo) => !jsdomEnv() || (pseudo !== undefined && pseudo !== null && pseudo !== '') || !el || el.nodeType !== 1;
  const getComputedStyle = function getComputedStyle(el, pseudo) {
    const cs = Reflect.apply(real, w, arguments);
    if (getComputedStyleSkip(el, pseudo)) return cs;
    const decl = declared(el);
    if (!decl.size) return cs;
    let block;
    const scratch = () => {
      if (!block) {
        block = w.document.createElement('div').style;
        for (const [name, d] of decl) block.setProperty(name, d.value);
      }
      return block;
    };
    // Does `key` look like a camelCase CSS property we should intercept? Skip numeric indices,
    // the `length` / `cssText` accessor members, and anything that isn't a plain identifier.
    const cssKey = (key) => (typeof key === 'string' && key !== 'length' && key !== 'cssText' && !/^\d+$/.test(key) && /^-?-?[a-zA-Z][\w-]*$/.test(key));
    // Read `key` as a CSS property (falling back to the proxy target for non-string values and
    // function members, which are bound to the target so getPropertyValue etc. keep working).
    const cssGet = (target, key) => {
      const orig = Reflect.get(target, key, target);
      if (typeof orig === 'string' || orig === undefined) {
        const v = value(decl, kebab(key), scratch, target);
        if (v !== undefined) return v;
      }
      return typeof orig === 'function' ? orig.bind(target) : orig;
    };
    return new Proxy(cs, {
      get(target, key) {
        if (key === 'getPropertyValue') {
          return (name) => {
            const v = typeof name === 'string' ? value(decl, kebab(String(name).trim()).toLowerCase(), scratch, target) : undefined;
            return v !== undefined ? v : target.getPropertyValue(name);
          };
        }
        if (cssKey(key)) return cssGet(target, key);
        const orig = Reflect.get(target, key, target);
        return typeof orig === 'function' ? orig.bind(target) : orig;
      },
    });
  };
  // watch the document's style elements from the start of the file
  try { if (jsdomEnv() && w.document) track(w.document); } catch (e) {}
  try {
    Object.defineProperty(getComputedStyle, '__ttJsdom', { value: true });
    Object.defineProperty(w, 'getComputedStyle', { value: getComputedStyle, writable: true, configurable: true, enumerable: true });
  } catch (e) {}
};
/* __TT_VITE_RUNNER__ */
/* __TT_ENV_PROFILES__ */

/* __TT_PLUGIN_FRAMEWORK_CAPTURE__ */
