// CompressionStream / DecompressionStream (Compression spec; Node 18, stable 21) on the streaming
// zlib classes of node_zlib.js: formats 'gzip', 'deflate', 'deflate-raw' and 'brotli' (Node 22.20).
// Backend-only, as zlib is: node_web_streams.js defines the shared globals, which delegate to these
// classes. Node 22 and Node 24 differ in the chunks they take and in what they report.
const __csFormats = {
  compress: { gzip: 'Gzip', deflate: 'Deflate', 'deflate-raw': 'DeflateRaw', brotli: 'BrotliCompress' },
  decompress: { gzip: 'Gunzip', deflate: 'Inflate', 'deflate-raw': 'InflateRaw', brotli: 'BrotliDecompress' },
};
const __csTypeError = (className, detail, code) => Object.assign(new TypeError(`Failed to construct '${className}': 1st argument ${detail}`), { code });
const __csNewer = () => globalThis.__ttNodeFeatures >= 24;
// Node's webidl enum conversion of the format argument.
function __csFormat(className, direction, format) {
  if (__csNewer() && typeof format === 'symbol') throw __csTypeError(className, 'is a Symbol and cannot be converted to a string.', 'ERR_INVALID_ARG_TYPE');
  const name = String(format);
  if (!Object.hasOwn(__csFormats[direction], name)) {
    throw __csTypeError(className, `${__csNewer() ? '' : 'value '}'${name}' is not a valid enum value of type CompressionFormat.`, 'ERR_INVALID_ARG_VALUE');
  }
  return __csFormats[direction][name];
}
const __csIsShared = (value) => typeof SharedArrayBuffer === 'function' && value instanceof SharedArrayBuffer;
// What the stream below would take and Node does not; the rest is up to that stream.
function __csCheckChunk(chunk) {
  if (__csIsShared(ArrayBuffer.isView(chunk) ? chunk.buffer : chunk)) throw __webTypeError('chunk', 'an instance of ArrayBuffer, Buffer, TypedArray, or DataView', chunk);
}
function __csCheckChunk22(chunk) {
  if (chunk instanceof ArrayBuffer || __csIsShared(chunk)) throw __webTypeError('chunk', 'of type string or an instance of Buffer, TypedArray, or DataView', chunk);
}
// In Node 24 a wrong chunk fails the readable side too; in Node 22 that side waits on.
const __csHooks = () => (__csNewer() ? { validate: __csCheckChunk, failsStream: true } : { validate: __csCheckChunk22 });
// Bytes after the end of the data are an error, which Node 22 has for two formats only.
const __csRejects = (direction, format) => direction === 'decompress' && (__csNewer() || format === 'Gunzip' || format === 'Inflate');
function __csClass(name, direction) {
  const stream = { [name]: class {
    #transform;
    constructor(format) {
      const codec = __csFormat(name, direction, format);
      this.#transform = __duplexToWebWith(new __nodeZlib[codec]({ rejectGarbageAfterEnd: __csRejects(direction, codec) }), undefined, __csHooks());
    }
    get readable() { return this.#transform.readable; }
    get writable() { return this.#transform.writable; }
  } }[name];
  Object.defineProperty(stream.prototype, Symbol.toStringTag, { value: name, configurable: true });
  for (const key of ['readable', 'writable']) {
    Object.defineProperty(stream.prototype, key, { ...Object.getOwnPropertyDescriptor(stream.prototype, key), enumerable: true });
  }
  return stream;
}
Object.defineProperty(globalThis, '__ttCompressionStreams', {
  value: { CompressionStream: __csClass('CompressionStream', 'compress'), DecompressionStream: __csClass('DecompressionStream', 'decompress') },
  configurable: true,
});
