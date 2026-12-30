// The performance timeline (mark / measure since Node 16.0.0, getEntries* since 16.7.0) and
// perf_hooks.monitorEventLoopDelay (Node 11.10.0); all in 22, 24 and 26, so baseline 22 and no
// flag. performance.mark / measure record entries that
// getEntries / getEntriesByName / getEntriesByType / clearMarks / clearMeasures read, and
// perf_hooks.monitorEventLoopDelay's IntervalHistogram. Entries are sorted by start time as
// Node's are, a mark's `detail` is a structured clone, and a missing argument or a bad
// timestamp throws Node's error.
const __perfEntries = { mark: [], measure: [], resource: [] };
const __perfMarkTimes = new Map();
const __perfFail = (Type, code, message) => __codecError(Type, code, message);
const __perfMissing = (name) => __perfFail(TypeError, 'ERR_MISSING_ARGS', `The "${name}" argument must be specified`);
const __perfBadTimestamp = (value) => __perfFail(TypeError, 'ERR_PERFORMANCE_INVALID_TIMESTAMP', `${value} is not a valid timestamp`);
const __perfBadType = (name, type, value) => __perfFail(TypeError, 'ERR_INVALID_ARG_TYPE', `The "${name}" argument must be of type ${type}. Received ${__bufferReceived(value)}`);
const __inspectCustom = Symbol.for('nodejs.util.inspect.custom');
// the entries, histogram and their kin are class expressions so no global binding is declared
const __resourceTimingKeys = ['initiatorType', 'nextHopProtocol', 'workerStart', 'redirectStart', 'redirectEnd', 'fetchStart', 'domainLookupStart', 'domainLookupEnd',
  'connectStart', 'connectEnd', 'secureConnectionStart', 'requestStart', 'finalResponseHeadersStart', 'firstInterimResponseStart', 'responseStart', 'responseEnd',
  'transferSize', 'encodedBodySize', 'decodedBodySize', 'deliveryType', 'responseStatus', 'renderBlockingStatus', 'contentType', 'contentEncoding'];
// only a PerformanceMark is made with `new` by the caller
const __perfToken = Symbol('performance entry');
const __PerformanceEntry = class PerformanceEntry {
  #fields;
  constructor(token, name, entryType, startTime, duration) {
    if (token !== __perfToken) throw __perfFail(TypeError, 'ERR_ILLEGAL_CONSTRUCTOR', 'Illegal constructor');
    this.#fields = { name, entryType, startTime, duration };
  }
  get name() { return this.#fields.name; }
  get entryType() { return this.#fields.entryType; }
  get startTime() { return this.#fields.startTime; }
  get duration() { return this.#fields.duration; }
  toJSON() { return { ...this.#fields }; }
  [__inspectCustom](depth, options) { return `${this.constructor.name} ${__util.inspect(this.toJSON(), options)}`; }
};
const __PerformanceMark = class PerformanceMark extends __PerformanceEntry {
  #detail;
  constructor(name, options) {
    if (!arguments.length) throw __perfMissing('name');
    super(__perfToken, `${name}`, 'mark', __perfMarkStart(options, () => globalThis.performance.now()), 0);
    this.#detail = __perfDetail(options);
  }
  get detail() { return this.#detail; }
  toJSON() { return { ...super.toJSON(), detail: this.#detail }; }
};
const __PerformanceMeasure = class PerformanceMeasure extends __PerformanceEntry {
  #detail;
  constructor(token, name, startTime, duration, detail) { super(token, name, 'measure', startTime, duration); this.#detail = detail; }
  get detail() { return this.#detail; }
  toJSON() { return { ...super.toJSON(), detail: this.#detail }; }
};
// what a fetch learned about its timing (the Fetch specification's timing info), under the names
// of the Resource Timing specification
const __PerformanceResourceTiming = class PerformanceResourceTiming extends __PerformanceEntry {
  #timing;
  constructor(token, name, startTime, duration, timing) { super(token, name, 'resource', startTime, duration); this.#timing = timing; }
  get name() { return super.name; }
  get startTime() { return super.startTime; }
  get duration() { return super.duration; }
  toJSON() { return { ...super.toJSON(), ...this.#timing }; }
  static { for (const key of __resourceTimingKeys) Object.defineProperty(this.prototype, key, { get() { return this.#timing[key]; }, enumerable: true, configurable: true }); }
};
const __resourceKind = (info, bodyInfo) => ({
  renderBlockingStatus: info.renderBlocking === true ? 'blocking' : 'non-blocking', contentType: bodyInfo?.contentType ?? '', contentEncoding: bodyInfo?.contentEncoding ?? '',
});
function __resourceTiming(info, initiatorType, cacheMode, bodyInfo, responseStatus, deliveryType) {
  const connection = info.finalConnectionTimingInfo || {};
  return {
    initiatorType, nextHopProtocol: connection.ALPNNegotiatedProtocol, workerStart: info.finalServiceWorkerStartTime,
    redirectStart: info.redirectStartTime, redirectEnd: info.redirectEndTime, fetchStart: info.postRedirectStartTime,
    domainLookupStart: connection.domainLookupStartTime, domainLookupEnd: connection.domainLookupEndTime,
    connectStart: connection.connectionStartTime, connectEnd: connection.connectionEndTime, secureConnectionStart: connection.secureConnectionStartTime,
    requestStart: info.finalNetworkRequestStartTime, finalResponseHeadersStart: info.finalNetworkResponseStartTime,
    firstInterimResponseStart: info.firstInterimNetworkResponseStartTime ?? 0, responseStart: info.firstInterimNetworkResponseStartTime || info.finalNetworkResponseStartTime, responseEnd: info.endTime,
    ...__resourceKind(info, bodyInfo),
    // the headers count as 300 bytes; a response of the cache sent nothing
    transferSize: cacheMode === 'local' ? 0 : info.encodedBodySize + 300,
    encodedBodySize: info.encodedBodySize, decodedBodySize: info.decodedBodySize, deliveryType, responseStatus,
  };
}
function __perfMarkResource(info, url, initiatorType, global, cacheMode, bodyInfo, responseStatus, deliveryType = '') {
  if (cacheMode !== '' && cacheMode !== 'local') throw __perfFail(TypeError, 'ERR_INTERNAL_ASSERTION', 'cache must be an empty string or \'local\'');
  return __perfRecord(new __PerformanceResourceTiming(__perfToken, url, info.startTime, info.endTime - info.startTime, __resourceTiming(info, initiatorType, cacheMode, bodyInfo, responseStatus, deliveryType)));
}
// ---- PerformanceObserver: each observer gets the entries of its types, batched per turn ----
const __perfObservers = new Set();
// a 'function' entry (timerify) goes to the observers only, not on the timeline
const __perfObservable = ['function', 'mark', 'measure', 'resource'];
// The timeline holds so many resources; the ones after them wait for a listener of
// 'resourcetimingbufferfull' to make room, and are lost otherwise.
const __resourceBuffer = { limit: 250, waiting: null };
function __perfKeep(entry) {
  const kept = __perfEntries[entry.entryType];
  const full = entry.entryType === 'resource' && (__resourceBuffer.waiting !== null || kept.length >= __resourceBuffer.limit);
  if (!full) { kept.push(entry); return; }
  if (__resourceBuffer.waiting === null) { __resourceBuffer.waiting = []; __realTimers.setImmediate(__perfBufferFull); }
  __resourceBuffer.waiting.push(entry);
}
function __perfBufferFull() {
  const { waiting } = __resourceBuffer;
  while (waiting.length > 0) {
    globalThis.performance.dispatchEvent(new Event('resourcetimingbufferfull'));
    const room = __resourceBuffer.limit - __perfEntries.resource.length;
    if (room <= 0) break;
    __perfEntries.resource.push(...waiting.splice(0, room));
  }
  __resourceBuffer.waiting = null;
}
function __perfRecord(entry) {
  __perfKeep(entry);
  for (const observer of __perfObservers) observer.take(entry);
  return entry;
}
const __PerformanceObserverEntryList = class PerformanceObserverEntryList {
  #entries;
  constructor(entries) { this.#entries = entries.sort((a, b) => a.startTime - b.startTime); }
  getEntries() { return [...this.#entries]; }
  getEntriesByType(type) { return this.#entries.filter((entry) => entry.entryType === type); }
  getEntriesByName(name, type) { return this.#entries.filter((entry) => entry.name === name && (type === undefined || entry.entryType === type)); }
  [__inspectCustom](depth, options) {
    if (depth < 0) return this;
    return `PerformanceObserverEntryList ${__util.inspect(this.#entries, { ...options, depth: options.depth == null ? null : options.depth - 1 })}`;
  }
};
function __perfValidateTypes(entryTypes, type) {
  if (entryTypes === undefined && type === undefined) throw __perfFail(TypeError, 'ERR_MISSING_ARGS', 'The "options.entryTypes" or "options.type" argument must be specified');
  if (entryTypes !== undefined && type !== undefined) throw __perfFail(TypeError, 'ERR_INVALID_ARG_VALUE', "The property 'options.entryTypes' options.entryTypes can not set with options.type together");
  if (entryTypes !== undefined && !Array.isArray(entryTypes)) throw __perfFail(TypeError, 'ERR_INVALID_ARG_TYPE', `The "options.entryTypes" property must be string[]. Received ${__bufferReceived(entryTypes)}`);
}
function __perfObservedTypes({ entryTypes, type } = {}) {
  __perfValidateTypes(entryTypes, type);
  return (entryTypes || [type]).filter((name) => __perfObservable.includes(name));
}
const __PerformanceObserver = class PerformanceObserver {
  #callback; #buffer = []; #types = new Set(); #due = false; #mode;
  #state = { take: (entry) => { if (this.#types.has(entry.entryType)) this.#push(entry); } };
  constructor(callback) {
    if (typeof callback !== 'function') throw __perfBadType('callback', 'function', callback);
    this.#callback = callback;
  }
  static get supportedEntryTypes() { return [...__perfObservable]; }
  #push(entry) {
    this.#buffer.push(entry);
    if (this.#due) return;
    this.#due = true;
    __realTimers.setImmediate(() => { this.#due = false; this.#deliver(); });
  }
  #deliver() {
    const entries = this.takeRecords();
    if (entries.length) this.#callback.call(this, new __PerformanceObserverEntryList(entries), this);
  }
  #setMode(options) {
    const mode = options.entryTypes ? 'multiple' : 'single';
    if ((this.#mode ??= mode) !== mode) throw new globalThis.DOMException(`PerformanceObserver can not change to ${mode} observation${mode === 'single' ? '' : 's'}`, 'InvalidModificationError');
  }
  observe(options) {
    const types = __perfObservedTypes(options);
    this.#setMode(options);
    if (options.entryTypes) this.#types.clear();
    for (const type of types) this.#types.add(type);
    if (this.#types.size) __perfObservers.add(this.#state);
    if (options.buffered && options.type) this.#replay(options.type);
  }
  #replay(type) { for (const entry of __perfEntries[type] || []) this.#push(entry); }
  disconnect() { __perfObservers.delete(this.#state); this.#types.clear(); this.#buffer = []; this.#mode = undefined; }
  takeRecords() { return this.#buffer.splice(0); }
  [__inspectCustom](depth, options) {
    const { depth: given } = options, connected = __perfObservers.has(this.#state);
    if (depth < 0) return this;
    return `PerformanceObserver ${__util.inspect({ connected, pending: this.#due, entryTypes: [...this.#types], buffer: this.#buffer }, { ...options, depth: given == null ? null : given - 1 })}`;
  }
};
const __perfDetail = (options) => (options != null && options.detail != null ? globalThis.structuredClone(options.detail) : null);
// a mark's start time from the options: `startTime` or the clock
function __perfMarkStart(options, now) {
  if (options != null && typeof options !== 'object') throw __perfBadType('options', 'object', options);
  const startTime = options == null || options.startTime == null ? now() : options.startTime;
  if (typeof startTime !== 'number') throw __perfBadType('startTime', 'number', startTime);
  if (startTime < 0) throw __perfBadTimestamp(startTime);
  return startTime;
}
// Node's getMark: a number is a time, a string names a mark
function __perfMarkTime(name) {
  if (name === undefined) return undefined;
  if (typeof name === 'number') {
    if (name < 0) throw __perfBadTimestamp(name);
    return name;
  }
  const time = __perfMarkTimes.get(`${name}`);
  if (time === undefined) throw new globalThis.DOMException(`The "${name}" performance mark has not been set`, 'SyntaxError');
  return time;
}
const __perfOptionsError = (message) => __perfFail(TypeError, 'ERR_PERFORMANCE_MEASURE_INVALID_OPTIONS', message);
function __perfCheckMeasureOptions({ start, end, duration }, endMark) {
  if (endMark !== undefined) throw __perfOptionsError('endMark must not be specified');
  if (start === undefined && end === undefined) throw __perfOptionsError('One of options.start or options.end is required');
  if (start !== undefined && end !== undefined && duration !== undefined) throw __perfOptionsError('Must not have options.start, options.end, and options.duration specified');
}
// Node's calculateStartDuration
function __perfMeasureEnd(options, valid, endMark, now) {
  if (endMark !== undefined) return __perfMarkTime(endMark);
  if (valid && options.end !== undefined) return __perfMarkTime(options.end);
  if (valid && options.start !== undefined && options.duration !== undefined) return __perfMarkTime(options.start) + __perfMarkTime(options.duration);
  return now();
}
function __perfMeasureStart(given, options, valid, end) {
  if (typeof given === 'string') return __perfMarkTime(given);
  if (valid && options.start !== undefined) return __perfMarkTime(options.start);
  if (valid && options.duration !== undefined) return end - __perfMarkTime(options.duration);
  return 0;
}
// Node's calculateStartDuration
function __perfMeasureSpan(startOrOptions, endMark, now) {
  const given = startOrOptions === undefined || startOrOptions === null ? 0 : startOrOptions;
  const options = typeof given === 'object' ? given : {};
  const valid = options.start !== undefined || options.end !== undefined;
  if (valid) __perfCheckMeasureOptions(options, endMark);
  const end = __perfMeasureEnd(options, valid, endMark, now);
  const start = __perfMeasureStart(given, options, valid, end);
  return { start, duration: end - start };
}
function __perfMark(now, name, options) {
  name = `${name}`;
  const startTime = __perfMarkStart(options, now);
  __perfMarkTimes.set(name, startTime);
  const entry = new __PerformanceMark(name, { startTime, detail: options?.detail });
  return __perfRecord(entry);
}
function __perfMeasure(now, name, startOrOptions, endMark) {
  if (typeof name !== 'string') throw __perfBadType('name', 'string', name);
  const { start, duration } = __perfMeasureSpan(startOrOptions, endMark, now);
  const entry = new __PerformanceMeasure(__perfToken, name, start, duration, __perfDetail(startOrOptions));
  return __perfRecord(entry);
}
// Node's filterBufferMapByNameAndType: a type picks one buffer (an unknown type none), a name
// filters, and the result is in start-time order
function __perfSelect(name, type) {
  let list = Object.values(__perfEntries).flat();
  if (type !== undefined) list = Object.hasOwn(__perfEntries, type) ? [...__perfEntries[type]] : [];
  if (name !== undefined) list = list.filter((entry) => entry.name === name);
  return list.sort((a, b) => a.startTime - b.startTime);
}
function __perfClear(type, name) {
  if (name === undefined) __perfEntries[type] = [];
  else __perfEntries[type] = __perfEntries[type].filter((entry) => entry.name !== name);
}
function __perfClearMarks(name) {
  if (name !== undefined) name = `${name}`;
  if (name === undefined) __perfMarkTimes.clear();
  else __perfMarkTimes.delete(name);
  __perfClear('mark', name);
}
// a new run starts with an empty timeline
function __perfReset() {
  __perfEntries.mark = [];
  __perfEntries.measure = [];
  __perfEntries.resource = [];
  __perfObservers.clear();
  __perfMarkTimes.clear();
  __resourceBuffer.limit = 250;
}
function __perfMethods(now) {
  return {
    // ms on the real clock since timeOrigin (turbo-test#178)
    now() { return __preciseNow(); },
    mark(...args) { if (!args.length) throw __perfMissing('name'); return __perfMark(now, args[0], args[1]); },
    measure(...args) { if (!args.length) throw __perfMissing('name'); return __perfMeasure(now, ...args); },
    getEntries() { return __perfSelect(); },
    getEntriesByName(...args) {
      if (!args.length) throw __perfMissing('name');
      return __perfSelect(`${args[0]}`, args[1] === undefined ? undefined : `${args[1]}`);
    },
    getEntriesByType(...args) { if (!args.length) throw __perfMissing('type'); return __perfSelect(undefined, `${args[0]}`); },
    clearMarks(name) { __perfClearMarks(name); },
    clearResourceTimings(name) { __perfClear('resource', name === undefined ? undefined : `${name}`); },
    setResourceTimingBufferSize(...args) { if (!args.length) throw __perfMissing('maxSize'); __resourceBuffer.limit = Math.max(0, Math.trunc(args[0]) || 0); },
    clearMeasures(name) { __perfClear('measure', name === undefined ? undefined : `${name}`); },
  };
}
// ---- perf_hooks.monitorEventLoopDelay ----
// The delays are the gaps between consecutive ticks of a timer on the loop's clock, in
// nanoseconds: the resolution plus whatever held the loop up. The timer is an internal one, as
// Node's is unref'd: it is no pending Timeout and never keeps a run waiting.
const __histogramInt64Max = 9223372036854775807n;
const __histogramToken = Symbol('histogram');
const __histogramRecord = Symbol('record');
const __histogramClear = Symbol('clear');
const __histogramAdd = Symbol('add');
// What an HDR histogram counts together: the values that share their first `figures` digits. The
// ranges are as wide as a power of two, `unit` at the least.
class __HistogramCounts {
  counts = new Map(); // first value of a range -> count
  total = 0;
  exceeds = 0;
  least = Infinity;
  most = 0;
  constructor({ lowest = 1, highest = Number.MAX_SAFE_INTEGER, figures = 3 } = {}) {
    this.digits = 2 ** Math.ceil(Math.log2(2 * 10 ** figures));
    this.unit = 2 ** Math.floor(Math.log2(lowest));
    let top = this.digits * this.unit;
    while (top <= highest) top *= 2;
    this.top = top;
  }
  // the first and the last value of the range that `value` is in
  range(value) {
    let width = this.unit;
    while (value >= this.digits * width) width *= 2;
    const first = Math.floor(value / width) * width;
    return { first, middle: first + Math.floor(width / 2), last: first + width - 1 };
  }
  record(value, count = 1) {
    value = Math.trunc(value);
    if (value >= this.top) { this.exceeds += count; return; }
    const { first } = this.range(value);
    this.counts.set(first, (this.counts.get(first) ?? 0) + count);
    this.total += count;
    if (value !== 0) this.least = Math.min(this.least, value);
    this.most = Math.max(this.most, value);
  }
  add(other) {
    this.exceeds += other.exceeds;
    for (const [value, count] of other.counts) this.record(value, count);
    this.most = Math.max(this.most, other.most);
  }
  get groups() { return [...this.counts].sort((a, b) => a[0] - b[0]); }
  get min() {
    if (this.total === 0) return Number(__histogramInt64Max);
    return this.counts.has(0) ? 0 : this.range(this.least).first;
  }
  get max() { return this.most === 0 ? 0 : this.range(this.most).last; }
  // of the middles of the ranges
  get mean() {
    let sum = 0;
    for (const [value, count] of this.groups) sum += this.range(value).middle * count;
    return sum / this.total;
  }
  get stddev() {
    const mean = this.mean;
    let sum = 0;
    for (const [value, count] of this.groups) sum += (this.range(value).middle - mean) ** 2 * count;
    return Math.sqrt(sum / this.total);
  }
  // the end of the first range that reaches Math.max(1, round(p% of the count))
  valueAt(percentile) {
    const wanted = Math.max(1, Math.trunc((percentile / 100) * this.total + 0.5));
    let seen = 0;
    for (const [value, count] of this.groups) {
      seen += count;
      if (seen >= wanted) return this.range(value).last;
    }
    return 0;
  }
  // HDR's percentile iteration: a (percentile, value) pair per step, then 100 and the maximum
  get ticks() {
    const { groups, total } = this, ticks = [];
    let seen = 0, target = 0;
    for (const [value, count] of groups) {
      seen += count;
      const done = (seen / total) * 100;
      if (seen === total && target <= done) { ticks.push([target, value]); break; }
      for (; target <= done; target = __histogramNextTarget(target)) ticks.push([target, value]);
    }
    ticks.push([100, groups.at(-1)?.[0] ?? 0]);
    return ticks;
  }
}
// HDR's next percentile to report after `target`
const __histogramNextTarget = (target) => target + 100 / 2 ** (Math.trunc(Math.log2(100 / (100 - target))) + 1);
function __histogramCheckPercentile(percentile) {
  if (typeof percentile !== 'number') throw __perfBadType('percentile', 'number', percentile);
  if (Number.isNaN(percentile) || percentile <= 0 || percentile > 100) {
    throw __perfFail(RangeError, 'ERR_OUT_OF_RANGE', `The value of "percentile" is out of range. It must be > 0 && <= 100. Received ${percentile}`);
  }
}
const __Histogram = class Histogram {
  #options;
  #counts;
  constructor(token, options) {
    if (token !== __histogramToken) throw __perfFail(TypeError, 'ERR_ILLEGAL_CONSTRUCTOR', 'Illegal constructor');
    this.#options = options;
    this.#counts = new __HistogramCounts(options);
  }
  [__histogramRecord](value) { this.#counts.record(value); }
  // the counts of another one, on these
  [__histogramAdd](other) { this.#counts.add(other.#counts); }
  [__histogramClear]() { this.#counts = new __HistogramCounts(this.#options); }
  get count() { return this.#counts.total; }
  get countBigInt() { return BigInt(this.count); }
  get min() { return this.#counts.min; }
  get minBigInt() { return this.count ? BigInt(this.min) : __histogramInt64Max; }
  get max() { return this.#counts.max; }
  get maxBigInt() { return BigInt(this.max); }
  get mean() { return this.#counts.mean; }
  get stddev() { return this.#counts.stddev; }
  get exceeds() { return this.#counts.exceeds; }
  get exceedsBigInt() { return BigInt(this.exceeds); }
  percentile(percentile) {
    __histogramCheckPercentile(percentile);
    return this.#counts.valueAt(percentile);
  }
  percentileBigInt(percentile) { return BigInt(this.percentile(percentile)); }
  get percentiles() { return new Map(this.#counts.ticks); }
  get percentilesBigInt() { return new Map(this.#counts.ticks.map(([key, value]) => [key, BigInt(value)])); }
  reset() { this[__histogramClear](); }
  toJSON() {
    const { count, min, max, mean, exceeds, stddev } = this;
    return { count, min, max, mean, exceeds, stddev, percentiles: Object.fromEntries(this.percentiles) };
  }
  [__inspectCustom](depth, options) {
    if (depth < 0) return this;
    const { min, max, mean, exceeds, stddev, count, percentiles } = this;
    return `Histogram ${__util.inspect({ min, max, mean, exceeds, stddev, count, percentiles }, { ...options, depth: options.depth == null ? null : options.depth - 1 })}`;
  }
};
const __ELDHistogram = class ELDHistogram extends __Histogram {
  #timer = null;
  #last = 0;
  #resolution;
  constructor(token, resolution) { super(token, { highest: 3.6e12 }); this.#resolution = resolution; }
  #tick() {
    const now = __loop.elapsed();
    if (this.#last > 0) this[__histogramRecord]((now - this.#last) * 1e6);
    this.#last = now;
    this.#timer = __scheduleInternal(() => this.#tick(), this.#resolution, true);
  }
  enable() {
    if (this.#timer !== null) return false;
    this.#timer = __scheduleInternal(() => this.#tick(), this.#resolution, true);
    return true;
  }
  disable() {
    if (this.#timer === null) return false;
    __clearInternal(this.#timer);
    this.#timer = null;
    this.#last = 0;
    return true;
  }
  reset() { super.reset(); this.#last = 0; }
};
function __eldResolution(options) {
  const resolution = options.resolution === undefined ? 10 : options.resolution;
  if (typeof resolution !== 'number') {
    throw __perfFail(TypeError, 'ERR_INVALID_ARG_TYPE', `The "options.resolution" property must be of type number. Received ${__bufferReceived(resolution)}`);
  }
  if (!Number.isInteger(resolution) || resolution < 1 || resolution > Number.MAX_SAFE_INTEGER) {
    throw __perfFail(RangeError, 'ERR_OUT_OF_RANGE', `The value of "options.resolution" is out of range. It must be >= 1 && <= ${Number.MAX_SAFE_INTEGER}. Received ${resolution}`);
  }
  return resolution;
}
function __monitorEventLoopDelay(options = {}) {
  if (options === null || Array.isArray(options) || typeof options !== 'object') throw __perfBadType('options', 'object', options);
  return new __ELDHistogram(__histogramToken, __eldResolution(options));
}
// its class and methods are in node_perf_more.js
globalThis.performance = {};
for (const type of [__PerformanceEntry, __PerformanceMark, __PerformanceMeasure, __PerformanceResourceTiming, __PerformanceObserver, __PerformanceObserverEntryList]) {
  if (!(type.name in globalThis)) Object.defineProperty(globalThis, type.name, { value: type, writable: true, configurable: true });
}
