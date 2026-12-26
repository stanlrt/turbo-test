// Streaming zlib (turbo-test#404), Brotli and Zstd (Node 22.15) over the native stateful handles
// of src/zlib_stream.rs / src/brotli_stream.rs / src/zstd_stream.rs. Node's shape: function constructors (callable
// without new) whose prototypes chain through ZlibBase to Transform, so subclasses such as
// crc32-stream's `class extends zlib.DeflateRaw` (archiver / zip-stream) override push and
// _transform and call super._transform. Every chunk is compressed as it is written; flush()
// and end() flush the compressor like Node's.
const __zlibModes = { Deflate: 1, Inflate: 2, Gzip: 3, Gunzip: 4, DeflateRaw: 5, InflateRaw: 6, Unzip: 7, BrotliDecompress: 8, BrotliCompress: 9, ZstdCompress: 10, ZstdDecompress: 11 };
const __zlibError = (Type, code, message) => Object.assign(new Type(message), { code });
// Node's Brotli params check: keys 0-8 (BROTLI_PARAM_* / BROTLI_DECODER_PARAM_*), number or
// boolean values. The encoder's NPOSTFIX / NDIRECT (7, 8) have no setting in the Rust port.
const __brotliParamKey = (key) => Number.isInteger(key) && key >= 0 && key <= 8;
function __brotliParam(params, origKey, encode) {
  const key = +origKey;
  if (!__brotliParamKey(key)) throw __zlibError(RangeError, 'ERR_BROTLI_INVALID_PARAM', `${origKey} is not a valid Brotli parameter`);
  const value = params[origKey];
  if (typeof value !== 'number' && typeof value !== 'boolean') throw __zlibError(TypeError, 'ERR_INVALID_ARG_TYPE', `The "options.params[key]" property must be of type number. Received ${__bufferReceived(value)}`);
  if (encode && key > 6) throw __zlibError(Error, 'ERR_TURBO_UNSUPPORTED_ZLIB_OPTION', `turbo-test: Brotli parameter ${key} is unsupported`);
  return [key, Number(value)];
}
// Node's validateFiniteNumber: false leaves the default (undefined, NaN).
function __zlibFinite(value, name) {
  if (value === undefined || Number.isNaN(value)) return false;
  if (typeof value !== 'number') throw __zlibError(TypeError, 'ERR_INVALID_ARG_TYPE', `The "${name}" property must be of type number. Received ${__bufferReceived(value)}`);
  if (!Number.isFinite(value)) throw __zlibOutOfRange(name, 'a finite number', value);
  return true;
}
function __zlibOutOfRange(name, range, value) {
  return __zlibError(RangeError, 'ERR_OUT_OF_RANGE', `The value of "${name}" is out of range. It must be ${range}. Received ${value}`);
}
// The size of the pieces a stream gives, at least Z_MIN_CHUNK.
function __zlibChunkSize({ chunkSize }) {
  if (!__zlibFinite(chunkSize, 'options.chunkSize')) return 16384;
  if (chunkSize < 64) throw __zlibOutOfRange('options.chunkSize', '>= 64', chunkSize);
  return Math.min(Math.trunc(chunkSize), 0xffffffff);
}
// Up to buffer.kMaxLength, its default. The one-shot helpers enforce it.
function __zlibMaxOutput({ maxOutputLength }) {
  const max = __bufferEngineLimits.MAX_LENGTH;
  if (!__zlibFinite(maxOutputLength, 'options.maxOutputLength')) return max;
  if (maxOutputLength >= 1 && maxOutputLength <= max) return maxOutputLength;
  throw __zlibOutOfRange('options.maxOutputLength', `>= 1 and <= ${max}`, maxOutputLength);
}
function __zlibWriteError(stream, error) {
  if (error.code === 'ERR_TRAILING_JUNK_AFTER_STREAM_END') return __zlibError(TypeError, error.code, error.message);
  if (error.code !== 'ERR_BUFFER_TOO_LARGE') return error;
  return __zlibError(RangeError, error.code, `Cannot create a Buffer larger than ${stream._maxOutputLength} bytes`);
}
function __zlibLimit(stream) {
  globalThis.__ttZlibLimit(__zlibHandle(stream), stream._maxOutputLength);
}
// Node's checkRangesOrGetDefault; the native side takes whole numbers.
function __zlibRange(value, name, min, max, fallback) {
  if (!__zlibFinite(value, name)) return fallback;
  if (value < min || value > max) throw __zlibOutOfRange(name, `>= ${min} and <= ${max}`, value);
  return Math.trunc(value);
}
const __zlibLevel = (options) => __zlibRange(options.level, 'options.level', -1, 9, -1);
// zlib's own meaning of the default level -1
const __zlibNativeLevel = (level) => (level === -1 ? 6 : level);
// 0 is the default window: 15 bits, or for the decoders of a header the size it names. Only those
// decoders take 0 (or null) from the caller, and gzip has no window of 8 bits.
const __zlibHeaderDecoders = [2, 4, 7];
function __zlibWindowBits(options, mode) {
  const value = options.windowBits;
  if (__zlibHeaderDecoders.includes(mode) && (value === null || value === 0)) return 0;
  return __zlibRange(value, 'options.windowBits', mode === 3 ? 9 : 8, 15, 0);
}
// The native init's (key, value) pairs of src/zlib_stream.rs.
const __zlibKeys = { rejectGarbageAfterEnd: 1 << 16, windowBits: (1 << 16) + 1, memLevel: (1 << 16) + 2, strategy: (1 << 16) + 3 };
function __zlibParams(options, windowBits) {
  const memLevel = __zlibRange(options.memLevel, 'options.memLevel', 1, 9, 8);
  const strategy = __zlibRange(options.strategy, 'options.strategy', 0, 4, 0);
  return new Uint32Array([
    __zlibKeys.windowBits, windowBits, __zlibKeys.memLevel, memLevel, __zlibKeys.strategy, strategy,
  ]);
}
// rejectGarbageAfterEnd as the native side takes it: bytes after the end of the stream are ignored
// (0) or an ERR_TRAILING_JUNK_AFTER_STREAM_END error, for Node 24 (1) also when they are another gzip
// member, which Node 22 (2) reads. Node 22 ignores a value that is no boolean.
const __zlibNewer = () => globalThis.__ttNodeFeatures >= 24;
function __zlibGarbage({ rejectGarbageAfterEnd: value }) {
  __zlibCheckGarbage(value);
  if (value !== true) return 0;
  return __zlibNewer() ? 1 : 2;
}
function __zlibCheckGarbage(value) {
  if (__zlibNewer() && value !== undefined && typeof value !== 'boolean') throw __zlibError(TypeError, 'ERR_INVALID_ARG_TYPE', `The "options.rejectGarbageAfterEnd" property must be of type boolean. Received ${__bufferReceived(value)}`);
}
// Node's Zstd params check: keys up to the mode's highest ZSTD_c_* / ZSTD_d_* constant, number or
// boolean values. A value of -1 leaves the parameter unset, as in Node.
const __zstdMaxParam = { 10: 402, 11: 100 };
function __zstdParam(params, origKey, mode) {
  const key = +origKey;
  if (!(key >= 0 && key <= __zstdMaxParam[mode])) throw __zlibError(RangeError, 'ERR_ZSTD_INVALID_PARAM', `${origKey} is not a valid zstd parameter`);
  const value = params[origKey];
  if (typeof value !== 'number' && typeof value !== 'boolean') throw __zlibError(TypeError, 'ERR_INVALID_ARG_TYPE', `The "options.params[key]" property must be of type number. Received ${__bufferReceived(value)}`);
  return value >>> 0 === 0xffffffff ? [] : [key, value >>> 0];
}
function __zstdPledgedSize(size) {
  if (size === undefined || size === null) return undefined;
  if (!Number.isInteger(size)) throw __zlibError(TypeError, 'ERR_INVALID_ARG_VALUE', 'pledgedSrcSize should be an integer');
  if (size < 0) throw __zlibError(TypeError, 'ERR_INVALID_ARG_VALUE', 'pledgedSrcSize may not be negative');
  return size;
}
// Node 22 takes a view and ignores anything else; Node 24 also takes an ArrayBuffer and refuses
// the rest.
function __zstdDictionary(value) {
  if (ArrayBuffer.isView(value)) return value;
  if (value === undefined || !(globalThis.__ttNodeFeatures >= 24)) return undefined;
  return __zlibDictionary(value);
}
const __zlibIsArrayBuffer = (value) => value instanceof ArrayBuffer || (typeof SharedArrayBuffer === 'function' && value instanceof SharedArrayBuffer);
function __zlibDictionary(value) {
  if (value === undefined) return undefined;
  if (ArrayBuffer.isView(value)) return new Uint8Array(value.buffer, value.byteOffset, value.byteLength);
  if (__zlibIsArrayBuffer(value)) return new Uint8Array(value);
  throw __zlibError(TypeError, 'ERR_INVALID_ARG_TYPE', `The "options.dictionary" property must be an instance of Buffer, TypedArray, DataView, or ArrayBuffer. Received ${__bufferReceived(value)}`);
}
// The operations of Brotli (process, flush, finish, emit metadata) and Zstd (continue, flush, end)
// as the native side's zlib flushes. Metadata is not written: it is a flush.
const __zlibOperations = [0, 2, 4, 2];
// [each write's flush, the last one's]
function __zlibFlushOptions(options, mode) {
  const [max, last] = mode < 8 ? [5, 4] : [mode < 10 ? 3 : 2, 2];
  const flushes = [__zlibRange(options.flush, 'options.flush', 0, max, 0), __zlibRange(options.finishFlush, 'options.finishFlush', 0, max, last)];
  return mode < 8 ? flushes : flushes.map((operation) => __zlibOperations[operation]);
}
// Node's order of the flushes, weakest first.
const __zlibFlushOrder = [0, 5, 1, 2, 3, 4];
const __zlibMaxFlush = (a, b) => (__zlibFlushOrder.indexOf(a) > __zlibFlushOrder.indexOf(b) ? a : b);
function __zstdConfig(options, mode) {
  const params = options.params || {};
  const dictionary = __zstdDictionary(options.dictionary);
  const pledged = __zstdPledgedSize(options.pledgedSrcSize);
  return [undefined, new Uint32Array(Object.keys(params).flatMap((key) => __zstdParam(params, key, mode))), { pledged, dictionary }];
}
// [level, params, zstd, dictionary]: zlib modes take a level and all modes (key, value) pairs for
// the native init.
function __zlibConfig(options, mode) {
  if (mode < 8) {
    const windowBits = __zlibWindowBits(options, mode);
    return [__zlibLevel(options), __zlibParams(options, windowBits), undefined, __zlibDictionary(options.dictionary)];
  }
  if (mode > 9) return __zstdConfig(options, mode);
  const params = options.params || {};
  return [6, new Uint32Array(Object.keys(params).flatMap((key) => __brotliParam(params, key, mode === 9)))];
}
const __zlibEmpty = Buffer.alloc(0);
// flush() writes one of these distinct empty buffers (Node's kFlushBuffers), so the flush runs
// in order with the writes before it whether the write runs at once or is buffered.
const __zlibFlushBuffers = new Map([0, 1, 2, 3, 4, 5].map((kind) => [kind, Buffer.alloc(0)]));
const __zlibFlushKindOf = (chunk) => { for (const [kind, buf] of __zlibFlushBuffers) if (buf === chunk) return kind; return undefined; };
function __zlibCloseHandle(stream) {
  if (stream._handle) globalThis.__ttZlibClose(stream._handle);
  stream._handle = null;
}
// Node 24 decodes every Zstd frame and fails on input ending inside one; Node 22 stops after the
// first frame and takes what a cut one gives.
function __zlibOpen(stream) {
  const zstd = stream._zstd;
  if (zstd) return globalThis.__ttZstdOpen(stream._zlibMode, stream._params, zstd.pledged, zstd.dictionary, __zlibNewer());
  const params = new Uint32Array([...stream._params, __zlibKeys.rejectGarbageAfterEnd, stream._garbage]);
  return globalThis.__ttZlibOpen(stream._zlibMode, __zlibNativeLevel(stream._level), params, stream._dictionary);
}
// The native state (hundreds of kilobytes for a compressor) is made at the first use, so a stream
// that is never written costs nothing. `_handle` is undefined until then, and null once closed.
function __zlibHandle(stream) {
  if (stream._handle === undefined) stream._handle = __zlibOpen(stream);
  return stream._handle;
}
// What only the native side can refuse is refused by the constructor, as in Node.
function __zlibOpenChecked(stream) {
  if (stream._zlibMode > 7 && (stream._params.length || stream._zstd?.dictionary)) __zlibHandle(stream);
}
// A step of a write: { output } (undefined once the write is over) or { error }. A write gives one piece of chunkSize; the
// next one is made when the reader has taken it, so a reader that stops early stops the work.
function __zlibStep(stream, run) {
  if (__zlibHandle(stream) === null) return { error: __zlibError(Error, 'ERR_ZLIB_BINDING_CLOSED', 'zlib binding closed') };
  try { return { output: run(stream._handle) }; }
  catch (error) { stream._handle = null; return { error: __zlibWriteError(stream, error) }; }
}
function __zlibProcess(stream, chunk, flush, callback) {
  // Native bytes are ready now; Node delivers zlib completion after current promise jobs.
  const result = __zlibStep(stream, (handle) => globalThis.__ttZlibWrite(handle, chunk, flush, stream._chunkSize));
  if (!result.error) stream._zlibUnread = () => __zlibStep(stream, (handle) => globalThis.__ttZlibRead(handle, stream._chunkSize));
  __whenFinished(() => __zlibDeliver(stream, chunk.length, result, callback), 'ZLIB');
}
function __zlibDeliver(stream, size, result, callback) {
  if (stream.destroyed) { if (!result.error) callback(); return; }
  if (result.error) { callback(result.error); return; }
  stream.bytesWritten += size;
  const goOn = () => __zlibGoOn(stream, callback);
  // a piece smaller than chunkSize was the last one: nothing is left to hold back
  if (__zlibPush(stream, result.output) || result.output.length < stream._chunkSize || stream.destroyed) goOn();
  else stream._zlibResume = goOn;
}
// False when the reader has enough for now.
const __zlibPush = (stream, output) => !output.length || stream.push(Buffer.from(output.buffer, output.byteOffset, output.length));
// Only the native side knows whether a piece of chunkSize was the last one.
function __zlibGoOn(stream, callback) {
  if (stream.destroyed) { callback(); return; }
  const next = stream._zlibUnread();
  if (!next.error && next.output === undefined) { callback(); return; }
  __whenFinished(() => __zlibDeliver(stream, 0, next, callback), 'ZLIB');
}
const __zlibFlushKind = (kind) => __zlibRange(kind, 'kind', 0, 5, 3);
// Node: after end() a flush callback waits for 'end', or runs at once when already finished.
function __zlibFlushEnded(stream, callback) {
  if (!callback) return;
  if (stream.writableFinished) __streamDefer(callback);
  else stream.once('end', callback);
}
function __ZlibBase(options, mode) {
  options = options || {};
  // in the order of Node's checks
  const [level, params, zstd, dictionary] = __zlibConfig(options, mode);
  const chunkSize = __zlibChunkSize(options);
  const [flush, finishFlush] = __zlibFlushOptions(options, mode);
  const maxOutputLength = __zlibMaxOutput(options);
  const garbage = __zlibGarbage(options);
  __Transform.call(this, options);
  this._zlibMode = mode;
  this._level = level;
  this._strategy = mode < 8 ? options.strategy || 0 : undefined;
  this._chunkSize = chunkSize;
  this._params = params;
  this._garbage = garbage;
  this._zstd = zstd;
  this._dictionary = dictionary;
  this._writeFlush = flush;
  this._finishFlush = __zlibMaxFlush(flush, finishFlush);
  this._maxOutputLength = maxOutputLength;
  this.bytesWritten = 0;
  this._handle = undefined;
  this._zlibResume = null;
  __zlibOpenChecked(this);
}
Object.setPrototypeOf(__ZlibBase, __Transform);
Object.setPrototypeOf(__ZlibBase.prototype, __Transform.prototype);
Object.assign(__ZlibBase.prototype, {
  _transform(chunk, encoding, callback) {
    if (__zlibLevelMarks.has(chunk)) __zlibMark(this, chunk, callback);
    else __zlibProcess(this, chunk, __zlibFlushKindOf(chunk) ?? this._writeFlush, callback);
  },
  _flush(callback) { __zlibProcess(this, __zlibEmpty, this._finishFlush, callback); },
  // 'finish' does not wait for the flush, as in Node: see __transformPrefinish
  _final(callback) { callback(); },
  // the reader has room again: first for the rest of the write at hand
  _read() {
    const resume = this._zlibResume;
    this._zlibResume = null;
    if (resume) resume();
    // also when that was the end of the write: the next one may go on
    __Transform.prototype._read.call(this);
  },
  _destroy(error, callback) { __zlibCloseHandle(this); callback(error); },
  flush(kind, callback) {
    if (typeof kind === 'function') { callback = kind; kind = undefined; }
    const flush = this._nativeFlush(kind ?? this._defaultFlush);
    if (this.writableEnded) return __zlibFlushEnded(this, callback);
    this.write(__zlibFlushBuffers.get(flush), callback);
  },
  close(callback) { if (callback) __streamDefer(callback); this.destroy(); },
  reset() { __zlibCloseHandle(this); this._handle = undefined; },
  _defaultFlush: 3,
  _nativeFlush: __zlibFlushKind,
});
// Node's params(): the level and strategy of what is written after the call. An empty buffer of its
// own stands for the change among the writes, so that it comes after the ones before it and before
// the ones after it: a flush, and then the new level.
const __zlibLevelMarks = new WeakMap();
function __zlibMark(stream, mark, callback) {
  __zlibProcess(stream, mark, 2, (error) => {
    if (!error) __zlibSetLevel(stream, ...__zlibLevelMarks.get(mark));
    callback(error);
  });
}
const __ZlibParams = Object.create(__ZlibBase.prototype, {
  params: { writable: true, configurable: true, value: function params(level, strategy, callback) {
    __zlibRange(level, 'level', -1, 9);
    __zlibRange(strategy, 'strategy', 0, 4);
    if (this._level === level && this._strategy === strategy) { __streamTick(callback ?? __streamNoop); return; }
    if (this.writableEnded) { __zlibFlushEnded(this, callback); return; }
    const mark = Buffer.alloc(0);
    __zlibLevelMarks.set(mark, [level, strategy]);
    this.write(mark, () => { if (callback && !this.destroyed) callback(); });
  } },
});
function __zlibSetLevel(stream, level, strategy) {
  if (stream.destroyed) return;
  Object.assign(stream, { _level: level, _strategy: strategy });
  if (stream._handle) globalThis.__ttZlibLevel(stream._handle, __zlibNativeLevel(level), strategy);
}
// Brotli streams flush with BROTLI_OPERATION_FLUSH by default; BROTLI_OPERATION_FINISH ends the
// stream and the other operations flush. Zstd's ZSTD_e_flush and ZSTD_e_end have the same values.
const __BrotliBase = Object.create(__ZlibBase.prototype, {
  _defaultFlush: { value: 1, writable: true },
  _nativeFlush: { value: (kind) => (kind === 2 ? 4 : 2), writable: true },
});
function __zlibClass(name) {
  const mode = __zlibModes[name];
  const ctor = { [name]: function(options) {
    if (!(this instanceof ctor)) return new ctor(options);
    __ZlibBase.call(this, options, mode);
  } }[name];
  Object.setPrototypeOf(ctor, __ZlibBase);
  Object.setPrototypeOf(ctor.prototype, mode < 8 ? __ZlibParams : __BrotliBase);
  return ctor;
}
function __zlibBytes(input) {
  if (typeof input === 'string') return Buffer.from(input);
  if (__zlibIsArrayBuffer(input)) return new Uint8Array(input);
  if (ArrayBuffer.isView(input)) return new Uint8Array(input.buffer, input.byteOffset, input.byteLength);
  throw __zlibError(TypeError, 'ERR_INVALID_ARG_TYPE', `The "buffer" argument must be of type string or an instance of Buffer, TypedArray, DataView, or ArrayBuffer. Received ${__bufferReceived(input)}`);
}
// One-shot helpers run the buffer through a stream, as Node's zlibBuffer / zlibBufferSync.
function __zlibAsync(ctor) {
  return function(input, options, callback) {
    if (typeof options === 'function') { callback = options; options = {}; }
    if (typeof callback !== 'function') throw __zlibError(TypeError, 'ERR_INVALID_ARG_TYPE', `The "callback" argument must be of type function. Received ${__bufferReceived(callback)}`);
    const stream = new ctor(options);
    __zlibLimit(stream);
    const chunks = [];
    stream.on('data', (chunk) => chunks.push(chunk));
    stream.on('error', (error) => callback(error));
    stream.on('end', () => callback(null, Buffer.concat(chunks)));
    stream.end(__zlibIsArrayBuffer(input) ? new Uint8Array(input) : input);
  };
}
// Node 22's sync helpers do not look at bytes after the end.
const __zlibSyncOptions = (options) => (__zlibNewer() || Object(options) !== options ? options : Object.create(options, { rejectGarbageAfterEnd: { value: undefined } }));
function __zlibSync(ctor) {
  return function(input, options) {
    const bytes = __zlibBytes(input);
    const stream = new ctor(__zlibSyncOptions(options));
    __zlibLimit(stream);
    const { output, error } = __zlibStep(stream, (handle) => globalThis.__ttZlibWrite(handle, bytes, stream._finishFlush));
    __zlibCloseHandle(stream);
    if (error) throw error;
    return Buffer.from(output);
  };
}
const __nodeZlib = {};
for (const name of Object.keys(__zlibModes)) {
  const ctor = __zlibClass(name);
  const call = name[0].toLowerCase() + name.slice(1);
  Object.assign(__nodeZlib, { [name]: ctor, ['create' + name]: (options) => new ctor(options), [call]: __zlibAsync(ctor) });
  __nodeZlib[call + 'Sync'] = __zlibSync(ctor);
}
