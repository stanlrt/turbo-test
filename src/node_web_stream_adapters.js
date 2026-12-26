// Readable, Writable and Duplex .toWeb() and .fromWeb() (Node 17): the two kinds of stream over one
// another, with the errors, options and end conditions of Node 24.
const __adaptIsEncoding = (encoding) => encoding === undefined || Buffer.isEncoding(encoding);
function __adaptBoolean(options, key, fallback) {
  const { [key]: value = fallback } = options;
  if (typeof value !== 'boolean') throw __webTypeError(`options.${key}`, 'of type boolean', value);
  return value;
}
function __adaptOptions(options) {
  if (options === undefined) return {};
  if (options === null || typeof options !== 'object') throw __webTypeError('options', 'of type object', options);
  return options;
}
// Node 22 leaves the errors of the Brotli decoder as they are.
const __adaptIsCodecError = (code) => /^Z_(?!OK$|STREAM_END$)/.test(code) || (globalThis.__ttNodeFeatures >= 24 && /^ERR__ERROR_/.test(code));
// What a codec or a stream that closed early reports, as the web streams' own kind of error.
function __adaptError(error) {
  const code = error?.code;
  if (code === 'ERR_STREAM_PREMATURE_CLOSE') return Object.assign(__abortError(), { cause: error });
  if (__adaptIsCodecError(code)) return Object.assign(new TypeError(undefined, { cause: error }), { code });
  return error;
}
// Calls back once the stream has ended or failed; an 'error' that comes after that has a listener.
function __adaptFinished(stream, options, callback) {
  const cleanup = __finished(stream, options, (error) => {
    cleanup();
    stream.on('error', __streamNoop);
    callback(__adaptError(error));
  });
}
// ---- Node stream to web stream ----
function __adaptReadableType(type) {
  if (type !== undefined && type !== 'bytes') throw __webValueError('options.type', type, "must be one of: 'bytes', undefined");
  return type;
}
function __adaptReadableStrategy(stream, options, type) {
  const highWaterMark = stream.readableHighWaterMark;
  if (type === 'bytes') return { highWaterMark };
  if (options.strategy !== undefined && options.strategy !== null) return options.strategy;
  const Strategy = stream.readableObjectMode ? globalThis.CountQueuingStrategy : globalThis.ByteLengthQueuingStrategy;
  return new Strategy({ highWaterMark });
}
// The chunks go over one by one; the copy keeps a byte stream from detaching the Buffer pool.
function __adaptReadableData(stream, adapter) {
  stream.on('data', (chunk) => {
    if (adapter.done) return;
    adapter.controller.enqueue(Buffer.isBuffer(chunk) && !stream.readableObjectMode ? new Uint8Array(chunk) : chunk);
    if (adapter.controller.desiredSize <= 0) stream.pause();
  });
  // after the listener, which starts the flow here
  stream.pause();
}
function __adaptReadableEnd(adapter, error) {
  if (adapter.done) return;
  adapter.done = true;
  if (error) { adapter.controller.error(error); return; }
  __webEndStream(adapter.controller);
}
function __readableToWeb(stream, options = undefined) {
  if (!stream?._rs) throw __webTypeError('streamReadable', 'an instance of stream.Readable', stream);
  options = __adaptOptions(options);
  const type = __adaptReadableType(options.type);
  const adapter = { controller: undefined, done: false };
  const source = {
    type,
    start(controller) { adapter.controller = controller; },
    cancel(reason) { adapter.done = true; __destroyStream(stream, reason); },
  };
  const readable = __isStreamReadable(stream);
  if (readable) source.pull = () => { stream.resume(); };
  const web = new __WebReadableStream(source, readable ? __adaptReadableStrategy(stream, options, type) : undefined);
  __adaptFinished(stream, { writable: false }, (error) => __adaptReadableEnd(adapter, error));
  if (readable) __adaptReadableData(stream, adapter);
  return web;
}
const __adaptChunkSize = (chunk) => chunk?.byteLength ?? chunk?.length ?? 1;
const __adaptIsBuffer = (chunk) => chunk instanceof ArrayBuffer || __webIsShared(chunk);
function __adaptClosedWritable() {
  const web = new __WebWritableStream();
  web.close();
  return web;
}
function __adaptSettle(adapter, key, error) {
  const waiting = adapter[key];
  adapter[key] = undefined;
  if (waiting === undefined) return false;
  if (error) waiting.reject(error); else waiting.resolve(undefined);
  return true;
}
function __adaptWritableEnd(adapter, error) {
  if (error) __adaptSettle(adapter, 'drain', error);
  if (__adaptSettle(adapter, 'closing', error) && !error) return;
  if (adapter.controller !== undefined) adapter.controller.error(error || __abortError());
  adapter.controller = undefined;
}
// `hooks` can refuse a chunk, and say that a refused chunk fails the stream too: its readable side
// would wait for ever.
function __adaptWrite(stream, adapter, hooks, chunk) {
  try {
    hooks.validate?.(chunk);
    return __adaptWriteChunk(stream, adapter, chunk);
  } catch (error) { if (hooks.failsStream) __destroyStream(stream, error); throw error; }
}
function __adaptWriteChunk(stream, adapter, chunk) {
  const { objectMode } = stream._ws;
  const value = !objectMode && __adaptIsBuffer(chunk) ? new Uint8Array(chunk) : chunk;
  if (!stream.writableNeedDrain && stream.write(value)) return undefined;
  if (!stream.writableNeedDrain) return undefined;
  adapter.drain = __webDeferred();
  return adapter.drain.promise;
}
function __writableToWeb(stream) { return __writableToWebWith(stream, {}); }
function __writableToWebWith(stream, hooks) {
  if (!stream?._ws) throw __webTypeError('streamWritable', 'an instance of stream.Writable', stream);
  if (!__isStreamWritable(stream)) return __adaptClosedWritable();
  const { objectMode } = stream._ws;
  const highWaterMark = stream.writableHighWaterMark;
  const adapter = { controller: undefined, drain: undefined, closing: undefined };
  __adaptFinished(stream, {}, (error) => __adaptWritableEnd(adapter, error));
  stream.on('drain', () => __adaptSettle(adapter, 'drain'));
  return new __WebWritableStream({
    start(controller) { adapter.controller = controller; },
    write: (chunk) => __adaptWrite(stream, adapter, hooks, chunk),
    abort(reason) { __destroyStream(stream, reason); },
    close() {
      if (stream.writableEnded) { adapter.controller = undefined; return undefined; }
      adapter.closing = __webDeferred();
      const { promise } = adapter.closing;
      stream.end();
      return promise;
    },
  }, objectMode ? new globalThis.CountQueuingStrategy({ highWaterMark }) : { highWaterMark, size: __adaptChunkSize });
}
function __adaptClosedReadable(type) {
  const web = new __WebReadableStream({ type });
  web.cancel();
  return web;
}
function __duplexToWeb(stream, options = undefined) { return __duplexToWebWith(stream, options, {}); }
function __duplexToWebWith(stream, options, hooks) {
  if (!stream?._ws || !stream._rs) throw __webTypeError('duplex', 'an instance of stream.Duplex', stream);
  options = __adaptOptions(options);
  const type = __adaptReadableType(options.readableType ?? options.type);
  return {
    writable: __writableToWebWith(stream, hooks),
    readable: __isStreamReadable(stream) ? __readableToWeb(stream, { type }) : __adaptClosedReadable(type),
  };
}
// ---- web stream to Node stream ----
// A throw of a callback must not end as the rejection of the promise it ran in.
const __adaptCall = (callback, error) => { try { callback(error); } catch (failure) { __streamTick(() => { throw failure; }); } };
const __adaptAfter = (promise, callback) => __webReact(promise, () => callback(), callback);
// Reading side: one read at a time, and the chunk is pushed a reaction later, so that an error or a
// destroy() made meanwhile comes first.
function __adaptReader(web) {
  const side = { reader: __webReaderOf(web.getReader()), closed: false };
  side.read = (stream) => {
    __webReact(__webReadPromise((request) => __webReaderRead(side.reader, request)),
      ({ value, done }) => stream.push(done ? null : value), (error) => __destroyStream(stream, error));
  };
  side.end = (error) => (side.closed ? undefined : __webReaderCancel(side.reader, error));
  return side;
}
function __adaptWatch(side, promise, stream, closed) {
  __webReact(promise, () => { side.closed = true; closed(); }, (error) => { side.closed = true; __destroyStream(stream, error); });
}
function __adaptWriter(web) {
  const side = { writer: __webWriterOf(web.getWriter()), closed: false };
  side.write = (chunks, callback) => {
    __adaptAfter(__WebPromise.all(chunks.map((chunk) => __webWriterWrite(side.writer, chunk))), (error) => __adaptCall(callback, error));
  };
  side.close = () => __webWriterCloseOnce(side.writer);
  side.abort = (error) => (side.closed ? undefined : __webWritableAbort(side.writer.stream, error));
  return side;
}
function __adaptWatchWriter(side, stream) {
  __adaptWatch(side, side.writer.closed.promise, stream, () => {
    if (!stream.writableEnded) __destroyStream(stream, __streamError('ERR_STREAM_PREMATURE_CLOSE', 'Premature close'));
  });
}
// A web stream has no strings of bytes: they are encoded, unless the options keep them.
function __adaptChunk(chunk, encoding, encode) {
  if (typeof chunk === 'string' && encode) return new Uint8Array(Buffer.from(chunk, encoding));
  return Buffer.isBuffer(chunk) && encode ? new Uint8Array(chunk.buffer, chunk.byteOffset, chunk.byteLength) : chunk;
}
const __adaptWriteMethods = (side, encode) => ({
  write(chunk, encoding, callback) { side.write([__adaptChunk(chunk, encoding, encode)], callback); },
  writev(chunks, callback) { side.write(chunks.map(({ chunk, encoding }) => __adaptChunk(chunk, encoding, encode)), callback); },
  final(callback) {
    if (side.closed) return;
    __adaptAfter(side.close(), (error) => __adaptCall(callback, error));
  },
});
function __adaptSignal(stream, signal) {
  return signal === undefined ? stream : __addAbortSignal(signal, stream);
}
function __adaptCommonOptions(options) {
  options = __adaptOptions(options);
  const { encoding, highWaterMark, signal } = options;
  __validateAbortSignal(signal, 'options.signal');
  if (!__adaptIsEncoding(encoding)) throw __webValueError('options.encoding', encoding);
  return { objectMode: __adaptBoolean(options, 'objectMode', false), decodeStrings: __adaptBoolean(options, 'decodeStrings', true), encoding, highWaterMark, signal };
}
function __adaptWeb(value, slotsOf, name, kind) {
  if (slotsOf(value) === undefined) throw __webTypeError(name, `an instance of ${kind}`, value);
}
function __readableFromWeb(web, options = undefined) {
  __adaptWeb(web, __webReadableOf, 'readableStream', 'ReadableStream');
  const { objectMode, encoding, highWaterMark, signal } = __adaptCommonOptions(options);
  const side = __adaptReader(web);
  const stream = new __Readable({
    objectMode, encoding, highWaterMark,
    read() { side.read(this); },
    destroy(error, callback) { __adaptAfter(__webResolved(side.end(error)), () => __adaptCall(callback, error)); },
  });
  __adaptWatch(side, side.reader.closed.promise, stream, __webNoop);
  return __adaptSignal(stream, signal);
}
function __writableFromWeb(web, options = undefined) {
  __adaptWeb(web, __webWritableOf, 'writableStream', 'WritableStream');
  const { objectMode, decodeStrings, highWaterMark, signal } = __adaptCommonOptions(options);
  const side = __adaptWriter(web);
  const stream = new __Writable({
    objectMode, decodeStrings, highWaterMark, ...__adaptWriteMethods(side, decodeStrings && !objectMode),
    destroy(error, callback) {
      const ended = error ? side.abort(error) : side.closed || side.close();
      __adaptAfter(__webResolved(ended), () => __adaptCall(callback, error));
    },
  });
  __adaptWatchWriter(side, stream);
  return __adaptSignal(stream, signal);
}
function __duplexFromWeb(pair, options = undefined) {
  if (pair === null || typeof pair !== 'object') throw __webTypeError('pair', 'of type object', pair);
  __adaptWeb(pair.readable, __webReadableOf, 'pair.readable', 'ReadableStream');
  __adaptWeb(pair.writable, __webWritableOf, 'pair.writable', 'WritableStream');
  const { objectMode, decodeStrings, encoding, highWaterMark, signal } = __adaptCommonOptions(options);
  const writer = __adaptWriter(pair.writable);
  const reader = __adaptReader(pair.readable);
  const stream = new __Duplex({
    objectMode, decodeStrings, encoding, highWaterMark, ...__adaptWriteMethods(writer, decodeStrings && !objectMode),
    read() { reader.read(this); },
    destroy(error, callback) {
      __adaptAfter(__WebPromise.all([writer.abort(error), reader.end(error)]), () => __adaptCall(callback, error));
    },
  });
  if (!options?.allowHalfOpen) stream.on('end', () => { if (!stream.writableEnded) stream.end(); });
  __adaptWatchWriter(writer, stream);
  __adaptWatch(reader, reader.reader.closed.promise, stream, __webNoop);
  return __adaptSignal(stream, signal);
}
for (const [Type, toWeb, fromWeb] of [[__Readable, __readableToWeb, __readableFromWeb], [__Writable, __writableToWeb, __writableFromWeb], [__Duplex, __duplexToWeb, __duplexFromWeb]]) {
  for (const [name, value] of Object.entries({ toWeb, fromWeb })) {
    Object.defineProperty(value, 'name', { value: name, configurable: true });
    Object.defineProperty(Type, name, { value, writable: true, enumerable: true, configurable: true });
  }
}
