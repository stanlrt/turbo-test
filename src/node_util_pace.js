// util.debounce and util.throttle, after lib/internal/util/debounce.js and throttle.js: a part (see
// runtime_parts.rs).
(() => {
  const LONGEST = 2 ** 31 - 1;
  const reject = (calls, error) => { for (const call of calls) call.reject(error); };
  const abortError = (reason, message = undefined) => new __AbortError(message, reason === undefined ? undefined : { cause: reason });
  function booleanOption(options, name) {
    const value = options[name] ?? false;
    if (typeof options[name] !== 'boolean' && options[name] !== undefined) throw __usageTypeError(`options.${name}`, 'property', 'boolean', options[name]);
    return value;
  }
  function countOption(options, name, least) {
    const value = options[name] ?? Infinity;
    return value === Infinity ? value : wholeFrom(`options.${name}`, value, least);
  }
  const wholeFrom = (name, value, least) => __integerWithin(name, value, least, Number.MAX_SAFE_INTEGER);
  const objectOption = (options) => {
    if (options === null || typeof options !== 'object' || Array.isArray(options)) throw __usageTypeError('options', 'argument', 'object', options);
    return options;
  };

  // What both have: the calls that wait, an abort that ends all later ones, and a timer that can let
  // the process end.
  class Pace {
    calls = [];
    timer = undefined;
    refed = true;
    failure = undefined;
    constructor(fn, signal) {
      __validateAbortSignal(signal, 'options.signal');
      if (signal?.aborted) throw abortError(signal.reason);
      this.fn = fn;
      this.signal = signal;
      signal?.addEventListener('abort', () => this.abort(), __abortListenOptions);
    }
    // true when no call may start
    aborted() {
      if (this.signal?.aborted) this.abort();
      return this.failure !== undefined;
    }
    abort() {
      this.failure ??= abortError(this.signal.reason);
      this.cancelWith(this.failure);
    }
    cancelWith(error) {
      this.stop();
      reject(this.calls.splice(0), error);
    }
    stop() {
      if (this.timer !== undefined) __globalTimers.clearTimeout(this.timer);
      this.timer = undefined;
    }
    start(run, delay) {
      this.timer = __globalTimers.setTimeout(() => { this.timer = undefined; run(); }, delay);
      if (!this.refed) this.timer.unref();
    }
    // the function that is given out, with the methods it has
    finish(paced, methods, counts) {
      const ref = (refed) => () => {
        this.refed = refed;
        this.timer?.[refed ? 'ref' : 'unref']();
        return paced;
      };
      const shown = { ...methods, ref: ref(true), unref: ref(false) };
      for (const [name, value] of Object.entries(shown)) {
        Object.defineProperty(value, 'name', { value: name });
        Object.defineProperty(paced, name, { value, configurable: true, enumerable: true, writable: true });
      }
      for (const [name, get] of Object.entries({ pending: () => this.calls.at(-1)?.promise ?? null, pendingCount: () => this.calls.length, ...counts })) Object.defineProperty(paced, name, { get });
      return Object.defineProperties(paced, { length: { configurable: true, value: this.fn.length }, name: { configurable: true, value: this.fn.name } });
    }
  }

  function debounce(fn, wait, options = {}) {
    __operatorFunction('fn', fn);
    __integerWithin('wait', wait, 0, LONGEST);
    const { signal } = objectOption(options);
    const leading = booleanOption(options, 'leading'), rejectOnCancel = booleanOption(options, 'rejectOnCancel');
    const pace = new Pace(fn, signal);
    let args;
    const invoke = (given, calls) => {
      if (pace.aborted()) { reject(calls, pace.failure); return; }
      let result;
      try { result = Reflect.apply(fn, debounced, given); } catch (error) { reject(calls, error); return; }
      for (const call of calls) call.resolve(result);
    };
    const flush = () => {
      if (pace.calls.length === 0) return;
      pace.stop();
      const given = args;
      args = undefined;
      invoke(given, pace.calls.splice(0));
    };
    const supersede = () => {
      const last = pace.calls.at(-1);
      if (last === undefined) return;
      __part('util').markPromiseAsHandled(last.promise);
      if (rejectOnCancel) reject(pace.calls.splice(0), abortError(undefined, 'The debounced call was superseded'));
    };
    function debounced(...given) {
      if (pace.aborted()) return Promise.reject(pace.failure);
      const call = Promise.withResolvers();
      const first = pace.timer === undefined;
      if (first) pace.start(flush, wait);
      else { supersede(); pace.timer.refresh(); }
      if (leading && first) invoke(given, [call]);
      else { pace.calls.push(call); args = given; }
      return call.promise;
    }
    const cancel = (reason) => { if (pace.timer !== undefined) pace.cancelWith(abortError(reason)); };
    return pace.finish(debounced, { cancel, flush }, {});
  }

  // How many calls may start in an interval: counted from the first one of the interval, or (strict)
  // in every interval, wherever it begins.
  class Window {
    #limit;
    #interval;
    #strict;
    #starts = [];
    #since = undefined;
    constructor(limit, interval, strict) { this.#limit = limit; this.#interval = interval; this.#strict = strict; }
    #live(now) {
      if (this.#strict) return this.#starts.filter((start) => now - start < this.#interval);
      return this.#since === undefined || now - this.#since >= this.#interval ? [] : this.#starts;
    }
    hasRoom(now) { return this.#live(now).length < this.#limit; }
    // hasRoom, and what is over is forgotten: a new interval begins now
    open(now) {
      const live = this.#live(now);
      if (live !== this.#starts && !this.#strict) this.#since = now;
      this.#starts = live;
      return live.length < this.#limit;
    }
    take(now) { this.#starts.push(now); }
    next(now) { return (this.#strict ? this.#starts[0] : this.#since) + this.#interval - now; }
    clear() { this.#starts = []; this.#since = undefined; }
  }
  function overflowOption({ overflow = 'queue' }) {
    if (overflow === 'queue' || overflow === 'drop') return overflow;
    throw __codecError(TypeError, 'ERR_INVALID_ARG_VALUE', `The property 'options.overflow' must be one of: 'queue', 'drop'. Received ${__util.inspect(overflow)}`);
  }
  function throttle(fn, limit, interval, options = {}) {
    __operatorFunction('fn', fn);
    wholeFrom('limit', limit, 1);
    __integerWithin('interval', interval, 0, LONGEST);
    const { signal } = objectOption(options);
    const concurrency = countOption(options, 'concurrency', 1), maxPending = countOption(options, 'maxPending', 0);
    const overflow = overflowOption(options);
    __validateAbortSignal(signal, 'options.signal');
    const span = new Window(limit, interval, booleanOption(options, 'strict'));
    const pace = new Pace(fn, signal);
    const now = () => Math.floor(__loop.elapsed());
    let active = 0;
    const settled = () => { active--; drain(); };
    const invoke = (call) => {
      active++;
      let result;
      try { result = Promise.resolve(Reflect.apply(fn, throttled, call.args)); } catch (error) { result = Promise.reject(error); }
      call.resolve(result);
      result.then(settled, settled);
    };
    const waiting = () => pace.calls.length !== 0 && active < concurrency;
    function drain() {
      if (pace.aborted()) return;
      for (let time = now(); waiting() && span.open(time); time = now()) { span.take(time); invoke(pace.calls.shift()); }
      if (waiting() && pace.timer === undefined) pace.start(drain, span.next(now()));
    }
    const dropped = () => {
      const promise = Promise.reject(__codecError(Error, 'ERR_THROTTLED', 'The call was dropped by the throttled function'));
      __part('util').markPromiseAsHandled(promise);
      return promise;
    };
    const free = () => pace.calls.length === 0 && active < concurrency;
    function throttled(...args) {
      if (pace.aborted()) return Promise.reject(pace.failure);
      const time = now(), starts = free() && span.open(time);
      if (!starts && (overflow === 'drop' || pace.calls.length >= maxPending)) return dropped();
      const call = Object.assign(Promise.withResolvers(), { args });
      if (starts) { span.take(time); invoke(call); }
      else { pace.calls.push(call); drain(); }
      return call.promise;
    }
    const abort = pace.cancelWith;
    pace.cancelWith = (error) => { span.clear(); abort.call(pace, error); };
    return pace.finish(throttled, {
      cancel: (reason) => pace.cancelWith(abortError(reason)),
      hasImmediateCapacity: () => !signal?.aborted && free() && span.hasRoom(now()),
    }, { activeCount: () => active });
  }
  return { debounce, throttle };
})()
