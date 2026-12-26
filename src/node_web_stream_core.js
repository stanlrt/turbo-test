// WHATWG Streams, written from the standard (https://streams.spec.whatwg.org/): this file holds
// what the readable, writable and transform sides share. Each public object keeps its internal
// slots in one private field; the abstract operations of the standard work on those slot objects
// and never on the public ones, so a test that patches a prototype or an instance cannot change
// how a pipe or a tee behaves. Error codes and messages are Node's.
const __WebPromise = Promise;
const __webApply = Reflect.apply;
const __webPromiseThen = Promise.prototype.then;
const __webPromiseResolve = Promise.resolve;
const __webPromiseReject = Promise.reject;
const __webInternal = Symbol('internal stream constructor');
const __webNoop = () => {};
// The standard's "react to a promise", "a promise resolved with" and "a promise rejected with",
// out of reach of a patched Promise.prototype.then.
const __webReact = (promise, fulfilled, rejected) => __webApply(__webPromiseThen, promise, [fulfilled, rejected]);
const __webResolved = (value) => __webApply(__webPromiseResolve, __WebPromise, [value]);
const __webRejected = (error) => __webApply(__webPromiseReject, __WebPromise, [error]);
const __webHandled = (promise) => { __webReact(promise, undefined, __webNoop); return promise; };
const __webMicrotask = (step) => { __webReact(__webResolved(undefined), step); };
function __webDeferred() {
  const deferred = { pending: true };
  deferred.promise = new __WebPromise((resolve, reject) => {
    deferred.resolve = (value) => { deferred.pending = false; resolve(value); };
    deferred.reject = (error) => { deferred.pending = false; reject(error); };
  });
  return deferred;
}
// What a callback of the user returned goes through a promise of its own, as WebIDL converts it: a
// promise it returned counts two microtasks after it settles. start(), cancel() and close() that
// overlap end in the standard's order only with this.
const __webConverted = (result) => new __WebPromise((resolve) => resolve(result));
function __webResolvedDeferred() {
  const deferred = __webDeferred();
  deferred.resolve(undefined);
  return deferred;
}
// A rejection that only `closed` or `ready` reports is no unhandled rejection.
function __webRejectedDeferred(error) {
  const deferred = __webDeferred();
  __webRejectDeferred(deferred, error);
  return deferred;
}
function __webRejectDeferred(deferred, error) {
  __webHandled(deferred.promise);
  deferred.reject(error);
}
// A settled `closed` or `ready` cannot be rejected any more: the owner gets a new promise.
function __webRejectOrReplace(owner, key, error) {
  if (owner[key].pending) __webRejectDeferred(owner[key], error);
  else owner[key] = __webRejectedDeferred(error);
}
// What stream.finished() waits for: the end of a stream, made when somebody asks.
function __webFinished(stream) {
  if (stream.finished !== undefined) return stream.finished;
  stream.finished = __webDeferred();
  if (stream.state === 'closed' || stream.state === 'errored') __webSettleFinished(stream);
  return stream.finished;
}
function __webSettleFinished(stream) {
  if (stream.finished === undefined) return;
  if (stream.state === 'closed') stream.finished.resolve(undefined);
  else __webRejectDeferred(stream.finished, stream.storedError);
}
// ---- errors and argument checks ----
const __webStateError = (message, Type = TypeError) => __codecError(Type, 'ERR_INVALID_STATE', `Invalid state: ${message}`);
const __webThisError = (name) => __codecError(TypeError, 'ERR_INVALID_THIS', `Value of "this" must be of type ${name}`);
const __webTypeError = (name, expected, value) => __codecError(TypeError, 'ERR_INVALID_ARG_TYPE', `The "${name}" ${name.includes('.') ? 'property' : 'argument'} must be ${expected}. Received ${__bufferReceived(value)}`);
function __webValueError(name, value, reason = 'is invalid', Type = TypeError) {
  const shown = __webShown(value);
  const cut = shown.length > 128 ? `${shown.slice(0, 128)}...` : shown;
  return __codecError(Type, 'ERR_INVALID_ARG_VALUE', `The ${name.includes('.') ? 'property' : 'argument'} '${name}' ${reason}. Received ${cut}`);
}
function __webShown(value) {
  try { return __util.inspect(value); } catch (_) { return typeof value; }
}
const __webIsObject = (value) => value !== null && (typeof value === 'object' || typeof value === 'function');
// A WebIDL dictionary argument: undefined and null are the empty dictionary.
function __webDictionary(value, name) {
  if (value === undefined || value === null) return {};
  if (!__webIsObject(value)) throw __webTypeError(name, 'of type object', value);
  return value;
}
// An underlying source, sink or transformer: `null` is not the default.
function __webUnderlying(value, name) {
  if (value === undefined) return {};
  if (!__webIsObject(value)) throw __webTypeError(name, 'of type object', value);
  return value;
}
function __webCallback(owner, key, name) {
  const callback = owner[key];
  if (callback !== undefined && typeof callback !== 'function') throw __webTypeError(`${name}.${key}`, 'of type function', callback);
  return callback;
}
// The callback as an algorithm that returns a promise and never throws.
function __webAlgorithm(callback, owner) {
  if (callback === undefined) return () => __webResolved(undefined);
  return (...args) => {
    try { return __webConverted(__webApply(callback, owner, args)); } catch (error) { return __webRejected(error); }
  };
}
function __webAttempt(step) {
  try { return __webResolved(step()); } catch (error) { return __webRejected(error); }
}
// size and highWaterMark of a queuing strategy, read before anything of the source.
function __webStrategy(strategy) {
  const { highWaterMark, size } = __webDictionary(strategy, 'strategy');
  if (size !== undefined && typeof size !== 'function') throw __webTypeError('strategy.size', 'of type function', size);
  return { highWaterMark: highWaterMark === undefined ? undefined : __webHighWaterMark(highWaterMark), size };
}
function __webHighWaterMark(value) {
  const number = +value;
  if (Number.isNaN(number) || number < 0) throw __webValueError('strategy.highWaterMark', value, 'is invalid', RangeError);
  return number;
}
const __webSizeOf = (controller, chunk) => (controller.size === undefined ? 1 : +__webApply(controller.size, undefined, [chunk]));
// A stream has no copy, only a transfer, which this runtime does not have.
const __webMarkUncloneable = (object) => globalThis.__ttMarkUncloneable(object, 'Object that needs transfer was found in message but not listed in transferList');
// The classes of fetch have no copy either, and Node says so in other words.
const __fetchMarkUncloneable = (object) => globalThis.__ttMarkUncloneable?.(object);
// ---- queue-with-sizes ----
// Reading moves an index instead of shifting the array, so a long queue drains in linear time.
class __WebQueue {
  constructor() { this.reset(); }
  reset() { this.items = []; this.head = 0; this.total = 0; }
  get length() { return this.items.length - this.head; }
  peek() { return this.items[this.head]; }
  add(value, size) {
    if (!Number.isFinite(size) || size < 0) throw __webValueError('size', size, 'is invalid', RangeError);
    this.items.push({ value, size });
    this.total += size;
  }
  take() {
    const entry = this.items[this.head];
    this.items[this.head++] = undefined;
    // the sum of fractions can end below zero
    this.total = Math.max(0, this.total - entry.size);
    if (this.head * 2 > this.items.length) { this.items = this.items.slice(this.head); this.head = 0; }
    return entry.value;
  }
}
// ---- classes ----
// WebIDL members are enumerable and the class names itself; Node's inspect form shows the slots.
function __webFinish(cls, members, shown) {
  const { name, prototype } = cls;
  Object.defineProperty(prototype, Symbol.toStringTag, { value: name, configurable: true });
  Object.defineProperty(prototype, Symbol.for('nodejs.util.inspect.custom'), {
    configurable: true, writable: true,
    value(depth, options, inspect) { return depth < 0 ? this : `${name} ${inspect(shown(this), __webInspectOptions(options))}`; },
  });
  for (const key of members) {
    Object.defineProperty(prototype, key, { ...Object.getOwnPropertyDescriptor(prototype, key), enumerable: true });
  }
}
const __webInspectOptions = (options) => ({ ...options, depth: options.depth == null ? null : options.depth - 1 });
function __webIllegalConstructor(token) {
  if (token !== __webInternal) throw __codecError(TypeError, 'ERR_ILLEGAL_CONSTRUCTOR', 'Illegal constructor');
}
// The slots of `value` for a method of class `name`.
function __webSlots(slotsOf, value, name) {
  const slots = slotsOf(value);
  if (slots === undefined) throw __webThisError(name);
  return slots;
}
const __webPublic = (slots) => (slots === undefined ? undefined : slots.object);
const __webDefineGlobal = (cls) => Object.defineProperty(globalThis, cls.name, { value: cls, writable: true, configurable: true, enumerable: false });
