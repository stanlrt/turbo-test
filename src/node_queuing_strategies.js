// CountQueuingStrategy and ByteLengthQueuingStrategy (Streams standard; globals since Node 18), with
// Node's checks and inspect output. A host that already provides one keeps its own.
function __qsInit(init) {
  if (init === null || typeof init !== 'object' || Array.isArray(init)) throw __sError(TypeError, 'ERR_INVALID_ARG_TYPE', `The "init" argument must be of type object. Received ${__bufferReceived(init)}`);
  if (init.highWaterMark === undefined) throw __sError(TypeError, 'ERR_MISSING_OPTION', 'init.highWaterMark is required');
  return +init.highWaterMark;
}
// `size` is one function for all strategies of a class, and no constructor.
function __qsClass(name, { size }) {
  if (typeof globalThis[name] !== 'undefined') return;
  const Strategy = { [name]: class {
    #highWaterMark;
    constructor(init) { this.#highWaterMark = __qsInit(init); }
    get highWaterMark() { return this.#highWaterMark; }
    get size() { void this.#highWaterMark; return size; }
    [Symbol.for('nodejs.util.inspect.custom')](depth, options, inspect) {
      return depth < 0 ? `[${name}]` : `${name} ${inspect({ highWaterMark: this.#highWaterMark }, options)}`;
    }
  } }[name];
  for (const key of ['highWaterMark', 'size']) Object.defineProperty(Strategy.prototype, key, { enumerable: true });
  Object.defineProperty(Strategy.prototype, Symbol.toStringTag, { value: name, configurable: true });
  Object.defineProperty(globalThis, name, { value: Strategy, writable: true, configurable: true });
}
__qsClass('CountQueuingStrategy', { size() { return 1; } });
__qsClass('ByteLengthQueuingStrategy', { size(chunk) { return chunk.byteLength; } });
