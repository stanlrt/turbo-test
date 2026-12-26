// In-memory Node stream lifecycle. Host sockets/processes supply their own I/O.
// Legacy consumers call Stream.call(this); an ES class cannot provide that API.
function __Stream(options) { __EventEmitter.call(this, options); }
Object.setPrototypeOf(__Stream, __EventEmitter);
Object.setPrototypeOf(__Stream.prototype, __EventEmitter.prototype);
__Stream.prototype.pipe = function(destination, options) { return __legacyPipe(this, destination, options); };
function __legacyPipeListen(state, target, name, listener, prepend = false) {
  state.listeners.push([target, name, listener]);
  if (prepend) target.prependListener(name, listener);
  else target.on(name, listener);
}
function __legacyPipeCleanup(state) {
  const listeners = state.listeners.splice(0);
  for (const [target, name, listener] of listeners) target.removeListener(name, listener);
}
function __legacyPipeFinish(state, closed) {
  if (state.completed) return;
  state.completed = true;
  try {
    if (!state.ending) return;
    if (!closed) state.destination.end();
    else if (typeof state.destination.destroy === 'function') state.destination.destroy();
  } finally { __legacyPipeCleanup(state); }
}
function __legacyPipe(source, destination, options = {}) {
  const state = { destination, listeners: [], completed: false, ending: !destination._isStdio && (!options || options.end !== false) };
  const data = (chunk) => { if (destination.writable && destination.write(chunk) === false && source.pause) source.pause(); };
  const drain = () => { if (source.readable && source.resume) source.resume(); };
  const cleanup = () => __legacyPipeCleanup(state);
  const error = function(failure) {
    cleanup();
    if (typeof this.listenerCount === 'function' && this.listenerCount('error') === 0) this.emit('error', failure);
  };
  __legacyPipeListen(state, source, 'data', data);
  __legacyPipeListen(state, destination, 'drain', drain);
  __legacyPipeListen(state, source, 'end', () => __legacyPipeFinish(state, false));
  __legacyPipeListen(state, source, 'close', () => __legacyPipeFinish(state, true));
  __legacyPipeListen(state, source, 'error', error, true);
  __legacyPipeListen(state, destination, 'error', error, true);
  __legacyPipeListen(state, destination, 'close', cleanup);
  destination.emit('pipe', source);
  return destination;
}
const __streamDefer = (fn) => __realJobs.queueMicrotask(fn);
// Node schedules the write/finish/destroy lifecycle with process.nextTick (ahead of promise jobs).
const __streamTick = (fn) => __realJobs.nextTick(fn);
const __streamNoop = () => {};
function __streamError(code, message) { const error = new Error(message); error.code = code; return error; }
function __streamInit(stream, options) {
  stream._life = { destroyed: false, closed: false, errored: null };
  stream._autoDestroy = options.autoDestroy !== false;
  stream._emitClose = options.emitClose !== false;
  if (options.destroy) stream._destroy = options.destroy;
  if (options.construct) stream._construct = options.construct;
  stream._constructed = typeof stream._construct !== 'function';
  if (!stream._constructed) __streamTick(() => __streamConstruct(stream));
}
// As Node's construct(): _construct runs on the next tick. Until its callback (completed on a
// later tick), writes buffer, finish and _read wait, and destroy() defers _destroy.
function __streamConstruct(stream) {
  let called = false;
  const done = (error) => {
    if (called) { __streamErrorOrDestroy(stream, error || __streamError('ERR_MULTIPLE_CALLBACK', 'Callback called multiple times')); return; }
    called = true;
    __streamTick(() => __streamConstructed(stream, error));
  };
  try { stream._construct(done); } catch (error) { done(error); }
}
function __streamConstructed(stream, error) {
  stream._constructed = true;
  if (stream.destroyed) __streamRunDestroy(stream, stream._pendingDestroy || error);
  else if (error) __streamErrorOrDestroy(stream, error, true);
  else __streamResumeConstructed(stream);
}
function __streamResumeConstructed(stream) {
  if (stream._ws) __writableConstructed(stream, stream._ws);
  if (stream._rs) __readableMaybeReadMore(stream, stream._rs);
}
function __streamRecordError(stream, error) {
  if (error && !stream._life.errored) stream._life.errored = error;
}
function __streamEmitError(stream, error) {
  if (stream._errorEmitted) return;
  stream._errorEmitted = true;
  stream.emit('error', error);
}
function __streamEmitClose(stream, error) {
  if (error) __streamEmitError(stream, error);
  if (stream._emitClose) stream.emit('close');
}
// As Node's destroy(): _destroy runs now; 'error' and 'close' follow on the next tick.
function __streamDestroy(stream, error) {
  if (stream.destroyed) return stream;
  if (stream._ws) __writableDestroyBuffered(stream, stream._ws);
  __streamRecordError(stream, error);
  stream._life.destroyed = true;
  if (stream._rs) { stream._rs.buffer.length = 0; stream._rs.length = 0; }
  if (stream._constructed) __streamRunDestroy(stream, error);
  else stream._pendingDestroy = error;
  return stream;
}
function __streamRunDestroy(stream, error) {
  let called = false;
  const done = (failure) => {
    if (called) return;
    called = true;
    __streamRecordError(stream, failure);
    stream._life.closed = true;
    __streamTick(() => __streamEmitClose(stream, failure));
  };
  try { stream._destroy(error || null, done); } catch (failure) { done(failure); }
}
// Node's errorOrDestroy: autoDestroy streams are destroyed, others only emit the error.
function __streamErrorOrDestroy(stream, error, sync) {
  if (stream.destroyed) return;
  if (stream._autoDestroy) { stream.destroy(error); return; }
  if (!error) return;
  __streamRecordError(stream, error);
  if (sync) __streamTick(() => __streamEmitError(stream, error));
  else __streamEmitError(stream, error);
}
function __streamAutoDestroy(stream) {
  if (!stream._autoDestroy) return;
  const readableDone = !stream._rs || stream.readableEnded;
  const writableDone = !stream._ws || stream.writableFinished;
  if (readableDone && writableDone) stream.destroy();
}
function __streamChunk(chunk, state, encoding) {
  if (chunk === null) throw new TypeError('May not write null values to stream');
  if (state.objectMode) return chunk;
  if (typeof chunk === 'string') return Buffer.from(chunk, encoding);
  if (Buffer.isBuffer(chunk)) return chunk;
  if (chunk instanceof Uint8Array) return Buffer.from(chunk.buffer, chunk.byteOffset, chunk.byteLength);
  throw new TypeError('The chunk must be a string, Buffer or Uint8Array');
}
function __streamSize(chunk, state) { return state.objectMode ? 1 : chunk.length; }
const __streamEncodings = new Set(['utf8', 'utf-8', 'hex', 'base64', 'base64url', 'ascii', 'latin1', 'binary', 'ucs2', 'ucs-2', 'utf16le', 'utf-16le']);
function __streamIsEncoding(encoding) { return typeof encoding === 'string' && __streamEncodings.has(encoding.toLowerCase()); }
function __streamUnknownEncoding(encoding) {
  const error = new TypeError('Unknown encoding: ' + encoding);
  error.code = 'ERR_UNKNOWN_ENCODING';
  return error;
}
// Node 22+ defaults: 64 KiB for byte streams, 16 objects in object mode; settable per mode.
const __streamDefaultWatermarks = { bytes: 65536, objects: 16 };
function __getDefaultHighWaterMark(objectMode) {
  return objectMode ? __streamDefaultWatermarks.objects : __streamDefaultWatermarks.bytes;
}
function __setDefaultHighWaterMark(objectMode, value) {
  if (!Number.isInteger(value) || value < 0) throw new RangeError('Invalid highWaterMark');
  __streamDefaultWatermarks[objectMode ? 'objects' : 'bytes'] = value;
}
function __streamWatermark(options, mode, side) {
  const value = options[side + 'HighWaterMark'] ?? options.highWaterMark ?? __getDefaultHighWaterMark(mode);
  if (!Number.isInteger(value) || value < 0) throw new RangeError('Invalid highWaterMark');
  return value;
}
// Readable side, ported from Node v26.11.0 lib/internal/streams/readable.js (#436):
// byte-accurate read(n) via howMuchToRead / fromList, 'readable' first-HWM-cross latched
// through emittedReadable + needReadable, _read throttled on state.reading with
// maybeReadMore, 'end' scheduled on the next tick when the buffer is empty.
function __readableNewState(objectMode, highWaterMark) {
  return { buffer: [], length: 0, objectMode, highWaterMark,
    flowing: null, paused: false, reading: false, sync: false,
    needReadable: false, emittedReadable: false, readableListening: false,
    dataListening: false, readingMore: false, resumeScheduled: false,
    ended: false, endEmitted: false, endScheduled: false,
    readable: true, dataEmitted: false, encoding: null, decoder: null };
}
function __readableInit(stream, options) {
  const objectMode = Boolean(options.objectMode || options.readableObjectMode);
  stream._rs = __readableNewState(objectMode, __streamWatermark(options, objectMode, 'readable'));
  // the options `readable` and `writable` are a Duplex's
  stream._rs.readable = options.readable !== false || !(stream instanceof __Duplex);
  // a Duplex without this side has nothing to wait for on it
  stream._rs.ended = stream._rs.endEmitted = !stream._rs.readable;
  if (options.read) stream._read = options.read;
  if (options.encoding) stream.setEncoding(options.encoding);
}
// Node's computeNewHighWaterMark: round up to the next power of two, capped at 1 GiB.
function __readableNewHWM(n) {
  if (n > 0x40000000) throw new RangeError('size <= 1GiB');
  n--; n |= n >>> 1; n |= n >>> 2; n |= n >>> 4; n |= n >>> 8; n |= n >>> 16;
  return n + 1;
}
function __readableReadEOF(n, state) { return n <= 0 || (state.length === 0 && state.ended); }
function __readableNanToRead(state) {
  if (state.length === 0) return 0;
  // Before Node 26 only a flowing stream gives one chunk; a paused one gives all it has.
  const single = state.flowing || (!state.decoder && globalThis.__ttNodeFeatures >= 26);
  return single ? state.buffer[0].length : state.length;
}
// Node's howMuchToRead: n bytes when buffered, 0 past EOF, NaN = the first chunk or all of them.
function __readableHowMuchToRead(n, state) {
  if (__readableReadEOF(n, state)) return 0;
  if (state.objectMode) return 1;
  if (n !== n) return __readableNanToRead(state);
  if (n <= state.length) return n;
  return state.ended ? state.length : 0;
}
// Node's fromList: pop n bytes (or one object-mode item) off state.buffer.
function __readableFromListAll(state) {
  const buf = state.buffer;
  if (state.decoder) { const ret = buf.join(''); buf.length = 0; return ret; }
  if (buf.length === 1) return buf.shift();
  const ret = Buffer.concat(buf, state.length); buf.length = 0; return ret;
}
function __readableFromListBuffer(n, state) {
  const ret = Buffer.allocUnsafe(n);
  let have = 0;
  while (have < n) {
    const next = state.buffer[0];
    const take = Math.min(next.length, n - have);
    ret.set(next.subarray(0, take), have);
    have += take;
    if (take === next.length) state.buffer.shift();
    else state.buffer[0] = next.slice(take);
  }
  return ret;
}
function __readableFromListString(n, state) {
  let ret = '';
  while (ret.length < n) {
    const str = state.buffer[0];
    const take = n - ret.length;
    if (take >= str.length) { ret += str; state.buffer.shift(); }
    else { ret += str.slice(0, take); state.buffer[0] = str.slice(take); }
  }
  return ret;
}
function __readableFromListFirst(n, state) {
  const first = state.buffer[0];
  if (n < first.length) { state.buffer[0] = first.slice(n); return first.slice(0, n); }
  if (n === first.length) return state.buffer.shift();
  return state.decoder ? __readableFromListString(n, state) : __readableFromListBuffer(n, state);
}
function __readableFromList(n, state) {
  if (state.length === 0) return null;
  if (state.objectMode) return state.buffer.shift();
  if (!n || n >= state.length) return __readableFromListAll(state);
  return __readableFromListFirst(n, state);
}
// Node's push / addChunk: EOF ends the stream; a Buffer/string is coerced (and decoded if
// setEncoding ran), then either emitted straight through — flowing, non-sync, empty queue —
// or buffered. A buffered chunk schedules 'readable' when the first HWM-cross is pending.
function __readableCoerceChunk(stream, state, chunk, encoding) {
  if (state.objectMode) return chunk;
  if (Buffer.isBuffer(chunk)) return chunk;
  if (typeof chunk === 'string') return state.decoder ? chunk : Buffer.from(chunk, encoding || 'utf8');
  if (chunk instanceof Uint8Array) return Buffer.from(chunk.buffer, chunk.byteOffset, chunk.byteLength);
  __streamErrorOrDestroy(stream, new TypeError('chunk must be a string, Buffer or Uint8Array'), false);
  return undefined;
}
function __readableCanPush(state) {
  return !state.ended && (state.length < state.highWaterMark || state.length === 0);
}
function __readableDecoderTail(state) {
  if (!state.decoder) return;
  const tail = state.decoder.end();
  if (tail && tail.length) { state.buffer.push(tail); state.length += tail.length; }
}
function __readablePushEof(stream) {
  const state = stream._rs;
  if (state.ended) return false;
  __readableDecoderTail(state);
  state.ended = true;
  // Async EOF skips the next-tick delay of __readableEmitReadable so 'end' fires on the
  // current tick; __readableEmitReadableNow still runs __readableEmitReadableDeliver which
  // resets emittedReadable, so no pre-set is needed (the earlier assignment was dead).
  if (state.sync) __readableEmitReadable(stream);
  else __readableEmitReadableNow(stream);
  return false;
}
function __readablePushSkipEmpty(stream, state) {
  __readableMaybeReadMore(stream, state);
  return __readableCanPush(state);
}
function __readableIsEmptyValue(state, value) {
  return !state.objectMode && (value === undefined || value.length === 0);
}
function __readableDecodePush(state, value) {
  return state.decoder && Buffer.isBuffer(value) ? state.decoder.write(value) : value;
}
function __readableIsEmptyDecoded(state, chunk) {
  return !state.objectMode && typeof chunk === 'string' && chunk.length === 0;
}
function __readablePushChunk(stream, state, value) {
  if (__readableIsEmptyValue(state, value)) return __readablePushSkipEmpty(stream, state);
  const chunk = __readableDecodePush(state, value);
  if (__readableIsEmptyDecoded(state, chunk)) return __readablePushSkipEmpty(stream, state);
  __readableAddChunk(stream, state, chunk);
  return __readableCanPush(state);
}
function __readablePush(stream, chunk, encoding) {
  const state = stream._rs;
  if (stream.destroyed || state.errored) return false;
  state.reading = false;
  if (chunk === null) return __readablePushEof(stream);
  if (state.ended) {
    __streamErrorOrDestroy(stream, __streamError('ERR_STREAM_PUSH_AFTER_EOF', 'stream.push() after EOF'), false);
    return false;
  }
  return __readablePushChunk(stream, state, __readableCoerceChunk(stream, state, chunk, encoding));
}
function __readableEmitsNow(state) {
  return state.flowing && !state.sync && state.buffer.length === 0 && state.dataListening;
}
function __readableBufferChunk(stream, state, chunk) {
  state.buffer.push(chunk);
  state.length += state.objectMode ? 1 : chunk.length;
  if (state.needReadable) __readableEmitReadable(stream);
}
function __readableEmitValue(state, chunk) {
  if (state.decoder || state.objectMode) return chunk;
  if (state.encoding && Buffer.isBuffer(chunk)) return chunk.toString(state.encoding);
  return chunk;
}
function __readableEmitData(stream, state, chunk) {
  state.dataEmitted = true;
  stream.emit('data', __readableEmitValue(state, chunk));
}
function __readableAddChunk(stream, state, chunk) {
  if (__readableEmitsNow(state)) __readableEmitData(stream, state, chunk);
  else __readableBufferChunk(stream, state, chunk);
  __readableMaybeReadMore(stream, state);
}
// Node's emitReadable / emitReadable_: latch on emittedReadable, schedule to the next tick
// so it never fires inside push()/_read(); re-arm needReadable below HWM.
function __readableEmitReadable(stream) {
  const state = stream._rs;
  state.needReadable = false;
  if (state.emittedReadable) return;
  state.emittedReadable = true;
  __streamTick(() => __readableEmitReadableNow(stream));
}
function __readableEmitReadableDeliver(stream, state) {
  if (state.length || state.ended) { stream.emit('readable'); state.emittedReadable = false; }
  if (!state.flowing && !state.ended && state.length <= state.highWaterMark) state.needReadable = true;
}
function __readableEmitReadableNow(stream) {
  const state = stream._rs;
  if (stream.destroyed || state.errored) return;
  __readableEmitReadableDeliver(stream, state);
  __readableFlow(stream);
}
function __readableFlow(stream) {
  const state = stream._rs;
  while (state.flowing && stream.read() !== null) {}
}
// Node's maybeReadMore: after a push, if there is still room in the buffer, drive extra
// read(0)s on the next tick so _read keeps running until the HWM is reached.
function __readableWantsMore(state) {
  if (state.reading || state.ended) return false;
  return state.length < state.highWaterMark || (state.flowing && state.length === 0);
}
function __readableMaybeReadMoreNow(stream, state) {
  while (__readableWantsMore(state)) {
    const before = state.length;
    stream.read(0);
    if (state.length === before) break;
  }
  state.readingMore = false;
}
function __readableMaybeReadMore(stream, state) {
  if (state.readingMore || state.reading || !stream._constructed) return;
  state.readingMore = true;
  __streamTick(() => __readableMaybeReadMoreNow(stream, state));
}
// Node's _read dispatch: records state.reading and sync for the duration, so addChunk / push
// can dedup synchronous 'readable' emissions.
function __readableCallRead(stream, state) {
  state.reading = true;
  state.sync = true;
  if (state.length === 0) state.needReadable = true;
  try { stream._read(state.highWaterMark); } catch (error) { __streamErrorOrDestroy(stream, error, true); }
  state.sync = false;
}
// Node's read(n): normalise n, bump HWM if n > HWM, handle read(0) as a 'readable' nudge,
// pull from the buffer, call _read when post-read length would fall under HWM, schedule
// 'end' as the last chunk is taken.
function __readableNormaliseN(n) {
  if (n === undefined) return NaN;
  if (Number.isInteger(n)) return n;
  return parseInt(n, 10);
}
function __readableRead0Fires(state) {
  if (!state.needReadable) return false;
  if (state.ended) return true;
  return state.highWaterMark !== 0 ? state.length >= state.highWaterMark : state.length > 0;
}
function __readableRead0Emit(stream) {
  const state = stream._rs;
  if (state.length === 0 && state.ended) __readableEndSchedule(stream);
  else __readableEmitReadable(stream);
  return null;
}
function __readableReadBlocked(stream, state) {
  return state.ended || state.reading || state.errored || stream.destroyed || !stream._constructed;
}
function __readableShouldCallRead(stream, state, n) {
  if (__readableReadBlocked(stream, state)) return false;
  if (state.needReadable) return true;
  return state.length === 0 || state.length - n < state.highWaterMark;
}
function __readablePickRet(state, n) {
  const ret = n > 0 ? __readableFromList(n, state) : null;
  if (ret !== null) state.length -= state.objectMode ? 1 : ret.length;
  return ret;
}
function __readableAfterReadEmpty(stream, state, nOrig, n) {
  if (state.length !== 0) return;
  if (!state.ended) state.needReadable = true;
  if (nOrig !== n && state.ended) __readableEndSchedule(stream);
}
function __readableAfterReadEmit(stream, state, ret) {
  if (ret === null || state.errored || state.endEmitted) return;
  __readableEmitData(stream, state, ret);
}
function __readableAfterRead(stream, state, ret, nOrig, n) {
  if (ret === null && state.length <= state.highWaterMark) state.needReadable = true;
  __readableAfterReadEmpty(stream, state, nOrig, n);
  __readableAfterReadEmit(stream, state, ret);
}
function __readableReadEnded(stream, state) {
  if (state.length === 0) __readableEndSchedule(stream);
  return null;
}
function __readableReadConsume(stream, state, nOrig, n) {
  const ret = __readablePickRet(state, n);
  const taken = ret === null ? 0 : (state.objectMode ? 1 : ret.length);
  __readableAfterRead(stream, state, ret, nOrig, taken);
  return ret;
}
function __readableReadBody(stream, state, nOrig) {
  let n = __readableHowMuchToRead(nOrig, state);
  if (n === 0 && state.ended) return __readableReadEnded(stream, state);
  if (__readableShouldCallRead(stream, state, n)) {
    __readableCallRead(stream, state);
    if (!state.reading) n = __readableHowMuchToRead(nOrig, state);
  }
  return __readableReadConsume(stream, state, nOrig, n);
}
function __readableRead(stream, n) {
  const state = stream._rs;
  const nOrig = __readableNormaliseN(n);
  if (nOrig > state.highWaterMark) state.highWaterMark = __readableNewHWM(nOrig);
  if (nOrig !== 0) state.emittedReadable = false;
  if (nOrig === 0 && __readableRead0Fires(state)) return __readableRead0Emit(stream);
  return __readableReadBody(stream, state, nOrig);
}
// Node's endReadable: schedule 'end' on the next tick once the buffer is empty.
function __readableEndNow(stream) {
  const state = stream._rs;
  if (state.endEmitted || stream.destroyed || state.length > 0) return;
  state.endEmitted = true;
  stream.emit('end');
  if (stream.allowHalfOpen === false && stream._ws) __streamTick(() => { if (!stream.writableEnded && !stream.destroyed) stream.end(); });
  __streamAutoDestroy(stream);
}
function __readableEndSchedule(stream) {
  const state = stream._rs;
  if (state.endEmitted || state.endScheduled) return;
  state.endScheduled = true;
  __streamTick(() => { state.endScheduled = false; __readableEndNow(stream); });
}
// Node's setEncoding: install a StringDecoder and re-decode what is already
// buffered so later fromList calls return strings.
function __readableSetEncoding(stream, encoding) {
  const state = stream._rs;
  state.decoder = new __StringDecoder(encoding);
  state.encoding = state.decoder.encoding;
  const pending = state.buffer.splice(0);
  state.length = 0;
  let content = '';
  for (const chunk of pending) content += Buffer.isBuffer(chunk) ? state.decoder.write(chunk) : chunk;
  if (content) { state.buffer.push(content); state.length = content.length; }
  return stream;
}
// Node's resume / pause: resume turns flowing on and schedules a nudging read(0) on the next
// tick; pause clears flowing and stays passive.
function __readableResumeNow(stream) {
  const state = stream._rs;
  state.resumeScheduled = false;
  if (!state.reading) stream.read(0);
  stream.emit('resume');
  __readableFlow(stream);
  if (state.flowing && !state.reading) stream.read(0);
}
// A 'readable' listener takes the chunks with read(), and a stream that has one does not flow: a
// 'data' listener beside it gets each chunk as it is read.
function __readableResume(stream) {
  const state = stream._rs;
  state.paused = false;
  if (stream.destroyed || state.flowing) return stream;
  state.flowing = !state.readableListening;
  if (state.resumeScheduled) return stream;
  state.resumeScheduled = true;
  __streamTick(() => __readableResumeNow(stream));
  return stream;
}
function __readablePause(stream) {
  const state = stream._rs;
  if (!stream.destroyed && state.flowing !== false) { state.flowing = false; stream.emit('pause'); }
  state.paused = true;
  return stream;
}
// Node's on(): attaching 'data' turns on flowing, unless the stream was paused; attaching the first
// 'readable' stops it, latches needReadable and delivers what is buffered.
function __readableOnData(stream) {
  const state = stream._rs;
  state.dataListening = true;
  if (state.flowing !== false) __readableResume(stream);
}
function __readableOnReadable(stream) {
  const state = stream._rs;
  if (state.readableListening || state.endEmitted) return;
  state.readableListening = state.needReadable = true;
  state.flowing = state.emittedReadable = false;
  if (state.length) __readableEmitReadable(stream);
  else if (!state.reading) __streamTick(() => { if (!stream.destroyed) stream.read(0); });
}
// Node's updateReadableListening: without its last 'readable' listener the stream flows again for
// the 'data' listeners.
function __readableListenerGone(stream, event) {
  const state = stream._rs;
  state.dataListening = stream.listenerCount('data') > 0;
  if (event === undefined || event === 'readable') __streamTick(() => __readableRelisten(stream, state));
}
function __readableRelisten(stream, state) {
  state.readableListening = stream.listenerCount('readable') > 0;
  if (state.resumeScheduled && !state.paused) state.flowing = true;
  else if (state.dataListening) __readableResume(stream);
  else if (!state.readableListening) state.flowing = null;
}
function __readableFrom(iterable, options, Type = __Readable) {
  if (typeof iterable === 'string' || Buffer.isBuffer(iterable)) {
    return new Type({ objectMode: true, ...options, read() { this.push(iterable); this.push(null); } });
  }
  const source = __readableFromIterator(iterable);
  const stream = new Type({ objectMode: true, highWaterMark: 1, ...options });
  let reading = false;
  stream._read = () => {
    if (reading) return;
    reading = true;
    __readableFromPump(stream, source, () => { reading = false; });
  };
  const destroy = stream._destroy;
  stream._destroy = function(error, callback) {
    destroy.call(this, error, (failure) => {
      const reason = failure || error;
      __readableFromClose(source.iterator, reason).then(() => __streamTick(() => callback(reason)), (closing) => __streamTick(() => callback(reason || closing)));
    });
  };
  return stream;
}
function __readableFromIterator(iterable) {
  if (iterable?.[Symbol.asyncIterator]) return { iterator: iterable[Symbol.asyncIterator](), later: true };
  if (iterable?.[Symbol.iterator]) return { iterator: iterable[Symbol.iterator](), later: false };
  throw __webTypeError('iterable', 'an instance of Iterable', iterable);
}
const __isThenable = (value) => Boolean(value) && typeof value.then === 'function';
// Pushes until the stream has enough. The values of a sync iterator go in the same turn, until one
// of them is a promise.
function __readableFromPump(stream, source, rest) {
  try {
    while (!source.later) {
      const item = source.iterator.next();
      if (!item.done && __isThenable(item.value)) {
        source.later = true;
        __readableFromLater(stream, source, rest, item);
        return;
      }
      if (!__readableFromPush(stream, item, rest)) return;
    }
  } catch (error) { stream.destroy(error); return; }
  __readableFromLater(stream, source, rest);
}
async function __readableFromLater(stream, source, rest, first) {
  try {
    for (let item = first ?? await source.iterator.next(); ; item = await source.iterator.next()) {
      const { done } = item;
      const value = !done && __isThenable(item.value) ? await item.value : item.value;
      if (!__readableFromPush(stream, { done, value }, rest)) return;
    }
  } catch (error) { stream.destroy(error); }
}
function __readableFromPush(stream, { done, value }, rest) {
  if (done) { stream.push(null); return false; }
  if (value === null) {
    rest();
    throw __codecError(TypeError, 'ERR_STREAM_NULL_VALUES', 'May not write null values to stream');
  }
  if (stream.push(value)) return true;
  rest();
  return false;
}
// The iterator hears the error of the stream, and is told to return if it goes on after that.
async function __readableFromClose(iterator, error) {
  if (error && typeof iterator.throw === 'function') {
    const { value, done } = await iterator.throw(error);
    await value;
    if (done) return;
  }
  if (typeof iterator.return !== 'function') return;
  const { value } = await iterator.return();
  await value;
}
// As Node's pipe: a destination that finishes, closes or fails is unpiped (emitting 'unpipe'
// on it); the source's end ends it, or unpipes it with { end: false }.
function __readablePipe(source, destination, options = {}) {
  const data = (chunk) => { if (destination.write(chunk) === false && source.pause) source.pause(); };
  const drain = () => { if (source.resume) source.resume(); };
  const unpipe = () => source.unpipe(destination);
  const cleanup = () => {
    source.off('data', data); source.off('end', end);
    destination.off('drain', drain); destination.off('close', unpipe);
    destination.off('finish', unpipe); destination.off('error', error);
  };
  const end = () => {
    source.off('data', data);
    if (options.end !== false && !destination._isStdio) destination.end();
    else unpipe();
  };
  const error = (failure) => {
    unpipe();
    if (destination.listenerCount('error') === 0) destination.emit('error', failure);
  };
  destination.on('drain', drain);
  destination.on('close', unpipe);
  destination.on('finish', unpipe);
  destination.prependListener('error', error);
  source.on('end', end);
  source.on('data', data);
  (source._pipes || (source._pipes = [])).push({ destination, cleanup });
  destination.emit('pipe', source);
  __readablePipeStart(source, destination);
  return destination;
}
function __readablePipeStart(source, destination) {
  if (destination.writableNeedDrain === true) source.pause?.();
  else if (!source._rs?.flowing) source.resume?.();
}
// Readable#unpipe(dest): detach dest (every destination without one), pause the source once
// none is left, and emit 'unpipe' on each detached destination.
function __readableUnpiped(pipes, destination) {
  if (destination === undefined) return pipes.splice(0);
  const index = pipes.findIndex((pipe) => pipe.destination === destination);
  return index < 0 ? [] : pipes.splice(index, 1);
}
function __readableUnpipe(source, destination) {
  const pipes = source._pipes || [];
  const removed = __readableUnpiped(pipes, destination);
  if (removed.length === 0) return source;
  if (pipes.length === 0) source.pause();
  for (const pipe of removed) {
    pipe.cleanup();
    pipe.destination.emit('unpipe', source);
  }
  return source;
}

function __readableIteratorOptions(options) {
  if (options === undefined) return {};
  if (options === null || typeof options !== 'object' || Array.isArray(options)) {
    throw Object.assign(new TypeError('options must be an object'), { code: 'ERR_INVALID_ARG_TYPE' });
  }
  return options;
}
function __readableIteratorState(stream) {
  const state = { error: undefined, wake: __streamNoop };
  state.readable = () => { const wake = state.wake; state.wake = __streamNoop; wake(); };
  stream.on('readable', state.readable);
  state.cleanup = __finished(stream, { writable: false }, (error) => {
    state.error = error || null;
    state.readable();
  });
  return state;
}
// A server's request that a loop, a pipeline or stream.destroy() ends early gives its socket up
// first: the answer still goes out on it.
function __streamLetGo(stream) {
  if (stream.socket && typeof stream._dumped === 'boolean' && stream.req === undefined) stream.socket = null;
}
function __readableIteratorAbort(stream) {
  if (stream.errored) return stream.errored;
  if (stream.readableEnded) return null;
  return __abortError();
}
function __readableIteratorFinish(stream, state, options) {
  if ((state.error || options.destroyOnReturn !== false) && (state.error === undefined || stream._autoDestroy)) {
    // Retain the finished observer to consume destroy's later error/close, as Node does.
    if (!stream.destroyed) { __streamLetGo(stream); stream.destroy(__readableIteratorAbort(stream)); }
  } else {
    stream.off('readable', state.readable);
    state.cleanup();
  }
}
async function* __readableIteratorValues(stream, options) {
  const state = __readableIteratorState(stream);
  try {
    while (true) {
      const chunk = stream.destroyed ? null : stream.read();
      if (chunk !== null) { yield chunk; continue; }
      if (state.error) throw state.error;
      if (state.error === null) return;
      await new Promise((resolve) => { state.wake = resolve; });
    }
  } catch (error) {
    state.error = error;
    throw error;
  } finally { __readableIteratorFinish(stream, state, options); }
}
function __readableIterator(stream, options) {
  const iterator = __readableIteratorValues(stream, __readableIteratorOptions(options));
  iterator.stream = stream;
  return iterator;
}
function __readableStateOf(stream) {
  const { endEmitted, ended, length, flowing, objectMode, buffer, encoding, decoder } = stream._rs;
  return { endEmitted, ended, length, flowing, objectMode, buffer, bufferIndex: 0, encoding, decoder, destroyed: stream.destroyed, closeEmitted: Boolean(stream.closed) };
}
function __writableStateOf(stream) {
  const { length, needDrain, corked, objectMode } = stream._ws;
  return { length, needDrain, corked, objectMode, ended: stream.writableEnded, finished: stream.writableFinished, errorEmitted: Boolean(stream._errorEmitted) };
}
function __readableIsReadable(stream) {
  const state = stream._rs;
  return Boolean(state) && state.readable && !stream.destroyed && !state.endEmitted && !stream._errorEmitted;
}
// destroyed or failed before its end
function __streamCutShort(stream, state, done) {
  return Boolean(state) && state.readable !== false && state.writable !== false && Boolean(stream.destroyed || stream.errored) && !done;
}
// What a stream's prototype tells of its life. A setter for `destroyed`, as in Node; the others
// only read.
const __lifeGetters = Object.getOwnPropertyDescriptors({
  get destroyed() { return Boolean(this._life?.destroyed); },
  set destroyed(value) { if (this._life) this._life.destroyed = value; },
  get closed() { return Boolean(this._life?.closed); },
  get errored() { return this._life?.errored ?? null; },
});
const __writableGetters = Object.getOwnPropertyDescriptors({
  get writable() { return __writableIsWritable(this); },
  set writable(value) { if (this._ws) this._ws.writable = Boolean(value); },
  get writableFinished() { return Boolean(this._ws?.finished); },
  get writableEnded() { return Boolean(this._ws?.ended); },
  get writableObjectMode() { return Boolean(this._ws?.objectMode); },
  get writableBuffer() { return this._ws?.buffered.map(({ chunk, encoding, callback }) => ({ chunk, encoding, callback })); },
  get writableLength() { return this._ws?.length; },
  get writableHighWaterMark() { return this._ws?.highWaterMark; },
  get writableNeedDrain() { return Boolean(this._ws?.needDrain); },
  get writableCorked() { return this._ws?.corked ?? 0; },
  get _writableState() { return this._ws && __writableStateOf(this); },
});
function __streamGetters(prototype, getters) {
  for (const [name, getter] of Object.entries(getters)) Object.defineProperty(prototype, name, { ...getter, enumerable: false });
}
class __ReadableMethods extends __Stream {
  [Symbol.asyncIterator]() { return __readableIterator(this); }
  iterator(options) { return __readableIterator(this, options); }
  static from(iterable, options = {}) { return __readableFrom(iterable, options); }
  _read() { this.destroy(__streamError('ERR_METHOD_NOT_IMPLEMENTED', '_read() is not implemented')); }
  _destroy(error, callback) { callback(error); }
  push(chunk, encoding) { return __readablePush(this, chunk, encoding); }
  unshift(chunk, encoding) { return __readableUnshift(this, chunk, encoding); }
  read(n) { return __readableRead(this, n); }
  on(event, listener) {
    super.on(event, listener);
    if (event === 'data') __readableOnData(this);
    else if (event === 'readable') __readableOnReadable(this);
    return this;
  }
  addListener(event, listener) { return this.on(event, listener); }
  removeListener(event, listener) { super.removeListener(event, listener); __readableListenerGone(this, event); return this; }
  removeAllListeners(...events) { super.removeAllListeners(...events); __readableListenerGone(this, events[0]); return this; }
  off(event, listener) { return this.removeListener(event, listener); }
  pipe(destination, options) { return __readablePipe(this, destination, options); }
  unpipe(destination) { return __readableUnpipe(this, destination); }
  pause() { return __readablePause(this); }
  resume() { return __readableResume(this); }
  isPaused() { return this._rs.paused || this._rs.flowing === false; }
  setEncoding(encoding) { return __readableSetEncoding(this, encoding); }
  destroy(error) { return __streamDestroy(this, error); }
  get readableLength() { return this._rs.length; }
  get readableHighWaterMark() { return this._rs.highWaterMark; }
  get readableFlowing() { return this._rs.flowing; }
  get readableObjectMode() { return this._rs.objectMode; }
  get readableEncoding() { return this._rs.encoding; }
  get readable() { return __readableIsReadable(this); }
  set readable(value) { if (this._rs) this._rs.readable = Boolean(value); }
  get readableEnded() { return Boolean(this._rs?.endEmitted); }
  get readableDidRead() { return Boolean(this._rs?.dataEmitted); }
  get readableAborted() { return __streamCutShort(this, this._rs, this._rs?.endEmitted); }
  get readableBuffer() { return this._rs?.buffer; }
  // Node's state object, as far as code outside the stream reads it (the packages `ws` and `undici` do).
  get _readableState() { return __readableStateOf(this); }
}
// Keep class method home objects for super, with Node's callable public constructor.
function __Readable(options = {}) {
  if (!(this instanceof __Readable)) return new __Readable(options);
  __Stream.call(this, options); __streamInit(this, options); __readableInit(this, options);
}
Object.setPrototypeOf(__Readable, __Stream);
__Readable.prototype = __ReadableMethods.prototype;
Object.defineProperty(__Readable.prototype, 'constructor', { value: __Readable });
__streamGetters(__Readable.prototype, __lifeGetters);
__Readable.from = __ReadableMethods.from;
// Node's unshift(): push to the front of the buffer so a consumer can put back what read()
// returned. Only used from user code; forwards to the buffer tail of push semantics.
function __readableUnshiftStore(stream, state, value) {
  const chunk = state.decoder && Buffer.isBuffer(value) ? state.decoder.write(value) : value;
  state.buffer.unshift(chunk);
  // Count the length of what's actually buffered (the decoded string under a decoder), so
  // state.length matches __readableBufferChunk / __readableSetEncoding and later read(n)
  // accounting is consistent whether a chunk entered via push or unshift.
  state.length += state.objectMode ? 1 : chunk.length;
  if (state.needReadable) __readableEmitReadable(stream);
}
function __readableUnshift(stream, chunk, encoding) {
  const state = stream._rs;
  if (chunk === null) return __readablePushEof(stream);
  if (state.endEmitted) {
    __streamErrorOrDestroy(stream, __streamError('ERR_STREAM_UNSHIFT_AFTER_END_EVENT', 'stream.unshift() after end event'), false);
    return false;
  }
  const value = __readableCoerceChunk(stream, state, chunk, encoding);
  if (__readableIsEmptyValue(state, value)) return __readableCanPush(state);
  __readableUnshiftStore(stream, state, value);
  return __readableCanPush(state);
}
// Writable side, ported from Node v26.11.0 lib/internal/streams/writable.js: _write runs inside
// write() when nothing is pending or corked; later chunks buffer until its callback (a batch
// goes to _writev); a callback made during _write is completed on the next tick, a later one
// at once. 'drain' only follows a buffer that was full and has emptied.
function __writableInit(stream, options) {
  const objectMode = Boolean(options.objectMode || options.writableObjectMode);
  stream._ws = { buffered: [], length: 0, objectMode, highWaterMark: __streamWatermark(options, objectMode, 'writable'),
    writing: false, corked: 0, sync: true, bufferProcessing: false, writelen: 0, writecb: null, expectCallback: false,
    pendingcb: 0, afterWritePending: false, tickInfo: null, needDrain: false, ending: false, finalCalled: false,
    prefinished: false, onFinished: [], onwrite: (error) => __writableOnwrite(stream, error),
    decodeStrings: options.decodeStrings !== false, defaultEncoding: __writableDefaultEncoding(options.defaultEncoding) };
  const writable = options.writable !== false || !(stream instanceof __Duplex);
  Object.assign(stream._ws, { writable, ended: !writable, finished: !writable });
  if (options.write) stream._write = options.write;
  if (options.writev) stream._writev = options.writev;
  if (options.final) stream._final = options.final;
}
function __writableDefaultEncoding(encoding) {
  if (encoding == null) return 'utf8';
  if (!__streamIsEncoding(encoding)) throw __streamUnknownEncoding(encoding);
  return encoding;
}
function __writableSetDefaultEncoding(stream, encoding) {
  if (typeof encoding === 'string') encoding = encoding.toLowerCase();
  if (!__streamIsEncoding(encoding)) throw __streamUnknownEncoding(encoding);
  stream._ws.defaultEncoding = encoding;
  return stream;
}
// As Node's _write(): a string is decoded with its (or the default) encoding unless
// decodeStrings is false, a Buffer passes as is, and an unknown encoding throws.
function __writableEncoding(state, encoding) {
  if (!encoding) return state.defaultEncoding;
  if (encoding !== 'buffer' && !__streamIsEncoding(encoding)) throw __streamUnknownEncoding(encoding);
  return encoding;
}
function __writableString(state, chunk, encoding) {
  if (encoding === 'buffer') throw __streamUnknownEncoding(encoding);
  if (!state.decodeStrings) return { chunk, encoding };
  return { chunk: Buffer.from(chunk, encoding), encoding: 'buffer' };
}
function __writableChunk(state, chunk, encoding) {
  if (chunk === null) throw Object.assign(new TypeError('May not write null values to stream'), { code: 'ERR_STREAM_NULL_VALUES' });
  if (state.objectMode) return { chunk, encoding };
  encoding = __writableEncoding(state, encoding);
  if (typeof chunk === 'string') return __writableString(state, chunk, encoding);
  if (Buffer.isBuffer(chunk)) return { chunk, encoding: 'buffer' };
  if (ArrayBuffer.isView(chunk)) return { chunk: Buffer.from(chunk.buffer, chunk.byteOffset, chunk.byteLength), encoding: 'buffer' };
  throw Object.assign(new TypeError(`The "chunk" argument must be of type string or an instance of Buffer, TypedArray, or DataView. Received ${__bufferReceived(chunk)}`), { code: 'ERR_INVALID_ARG_TYPE' });
}
function __writableIsWritable(stream) {
  const state = stream._ws;
  return Boolean(state) && state.writable !== false && !state.ending && !stream.destroyed && !stream.errored;
}
function __writableConstructed(stream, state) {
  if (!state.writing) __writableClearBuffer(stream, state);
  if (state.ending) __writableFinishMaybe(stream, state, false);
}
function __writableWrite(stream, chunk, encoding, callback) {
  if (typeof encoding === 'function') { callback = encoding; encoding = undefined; }
  return __writableAccept(stream, chunk, encoding, callback) === true;
}
function __writableAccept(stream, chunk, encoding, callback) {
  if (typeof callback !== 'function') callback = __streamNoop;
  const state = stream._ws;
  const value = __writableChunk(state, chunk, encoding);
  const refusal = __writableRefusal(stream, state);
  if (refusal) {
    __streamTick(() => callback(refusal));
    __streamErrorOrDestroy(stream, refusal, true);
    return refusal;
  }
  state.pendingcb++;
  return __writableWriteOrBuffer(stream, state, { size: __streamSize(value.chunk, state), chunk: value.chunk,
    encoding: value.encoding, callback });
}
function __writableRefusal(stream, state) {
  if (state.ending) return __streamError('ERR_STREAM_WRITE_AFTER_END', 'write after end');
  if (stream.destroyed) return __streamError('ERR_STREAM_DESTROYED', 'Cannot call write after a stream was destroyed');
  return null;
}
function __writableBusy(stream, state) { return state.writing || state.corked > 0 || Boolean(stream.errored) || !stream._constructed; }
function __writableWriteOrBuffer(stream, state, job) {
  state.length += job.size;
  if (__writableBusy(stream, state)) state.buffered.push(job);
  else __writableDo(stream, state, job);
  const ready = state.length < state.highWaterMark || state.length === 0;
  if (!ready) state.needDrain = true;
  return ready && !stream.destroyed && !stream.errored;
}
function __writableDo(stream, state, job) {
  state.writelen = job.size; state.writecb = job.callback;
  state.writing = true; state.sync = true; state.expectCallback = true;
  if (stream.destroyed) state.onwrite(__streamError('ERR_STREAM_DESTROYED', 'Cannot call write after a stream was destroyed'));
  else if (job.chunks) stream._writev(job.chunks, state.onwrite);
  else stream._write(job.chunk, job.encoding, state.onwrite);
  state.sync = false;
}
function __writableOnwrite(stream, error) {
  const state = stream._ws;
  if (!state.expectCallback) {
    __streamErrorOrDestroy(stream, __streamError('ERR_MULTIPLE_CALLBACK', 'Callback called multiple times'));
    return;
  }
  const { sync, writecb: callback } = state;
  state.writecb = null; state.writing = false; state.expectCallback = false;
  state.length -= state.writelen; state.writelen = 0;
  if (error) __writableOnwriteFailure(stream, state, error, sync, callback);
  else __writableOnwriteSuccess(stream, state, sync, callback);
}
function __writableOnwriteFailure(stream, state, error, sync, callback) {
  __streamRecordError(stream, error);
  const fail = () => {
    state.pendingcb--;
    callback(error);
    __writableErrorBuffer(stream, state);
    __streamErrorOrDestroy(stream, error);
  };
  if (sync) __streamTick(fail); else fail();
}
function __writableOnwriteSuccess(stream, state, sync, callback) {
  if (state.buffered.length) __writableClearBuffer(stream, state);
  if (!sync) __writableAfterWrite(stream, state, 1, callback);
  else if (state.tickInfo && state.tickInfo.callback === callback) state.tickInfo.count++;
  else if (__writableNeedsTick(stream, state, callback)) __writableScheduleAfterWrite(stream, state, callback);
  else __writableSettle(stream, state);
}
// Node's onwrite tests `state[kState] & kDestroyed !== 0`, which binds as `& 1`: its object-mode
// bit. So object mode (not a destroyed stream) is what makes a callback-less write tick.
function __writableNeedsTick(stream, state, callback) {
  if (callback !== __streamNoop) return true;
  if (state.afterWritePending) return false;
  return (state.needDrain && state.length === 0) || state.objectMode;
}
function __writableScheduleAfterWrite(stream, state, callback) {
  const info = { count: 1, callback };
  const counted = callback !== __streamNoop;
  if (counted) state.tickInfo = info;
  state.afterWritePending = true;
  __streamTick(() => {
    if (counted) state.tickInfo = null;
    __writableAfterWrite(stream, state, info.count, callback);
  });
}
function __writableSettle(stream, state) {
  state.pendingcb--;
  if (state.ending) __writableFinishMaybe(stream, state);
}
function __writableNeedsDrain(stream, state) {
  return state.needDrain && !state.ending && !stream.destroyed && state.length === 0;
}
function __writableAfterWrite(stream, state, count, callback) {
  state.afterWritePending = false;
  if (__writableNeedsDrain(stream, state)) { state.needDrain = false; stream.emit('drain'); }
  for (; count > 0; count--) { state.pendingcb--; callback(null); }
  if (stream.destroyed) __writableErrorBuffer(stream, state);
  if (state.ending) __writableFinishMaybe(stream, state);
}
function __writableErrorBuffer(stream, state) {
  if (state.writing) return;
  for (const job of state.buffered.splice(0)) {
    state.length -= job.size;
    job.callback(stream.errored || __streamError('ERR_STREAM_DESTROYED', 'Cannot call write after a stream was destroyed'));
  }
  __writableCallFinished(state, stream.errored || __streamError('ERR_STREAM_DESTROYED', 'Cannot call end after a stream was destroyed'));
}
function __writableDestroyBuffered(stream, state) {
  if (state.buffered.length || state.onFinished.length) __streamTick(() => __writableErrorBuffer(stream, state));
}
function __writableCallFinished(state, error) {
  for (const callback of state.onFinished.splice(0)) callback(error);
}
function __writableCanFlush(stream, state) {
  return !stream.destroyed && stream._constructed && !state.bufferProcessing && !state.corked && state.buffered.length > 0;
}
function __writableClearBuffer(stream, state) {
  if (!__writableCanFlush(stream, state)) return;
  state.bufferProcessing = true;
  if (state.buffered.length > 1 && stream._writev) __writableFlushBatch(stream, state);
  else __writableFlushEach(stream, state);
  state.bufferProcessing = false;
}
function __writableFlushBatch(stream, state) {
  const chunks = state.buffered.splice(0);
  state.pendingcb -= chunks.length - 1;
  const silent = chunks.every((job) => job.callback === __streamNoop);
  const callback = silent ? __streamNoop : (error) => { for (const job of chunks) job.callback(error); };
  chunks.allBuffers = chunks.every((job) => job.encoding === 'buffer');
  __writableDo(stream, state, { size: state.length, chunks, callback });
}
function __writableFlushEach(stream, state) {
  do __writableDo(stream, state, state.buffered.shift());
  while (state.buffered.length && !state.writing);
}
function __writableUncork(stream) {
  const state = stream._ws;
  if (!state.corked) return;
  state.corked--;
  if (!state.writing) __writableClearBuffer(stream, state);
}
function __writableEnd(stream, chunk, encoding, callback) {
  if (typeof chunk === 'function') { callback = chunk; chunk = undefined; }
  else if (typeof encoding === 'function') { callback = encoding; encoding = undefined; }
  const state = stream._ws;
  const written = chunk != null ? __writableAccept(stream, chunk, encoding) : null;
  if (state.corked) { state.corked = 1; stream.uncork(); }
  const error = written instanceof Error ? written : __writableEnding(stream, state);
  __writableEndCallback(stream, state, error, callback);
  return stream;
}
function __writableEnding(stream, state) {
  if (!state.ending && !stream.errored) {
    state.ending = true;
    state.ended = true;
    __writableFinishMaybe(stream, state);
    return null;
  }
  if (stream.writableFinished) return __streamError('ERR_STREAM_ALREADY_FINISHED', 'Cannot call end after a stream was finished');
  if (stream.destroyed) return __streamError('ERR_STREAM_DESTROYED', 'Cannot call end after a stream was destroyed');
  return null;
}
function __writableEndCallback(stream, state, error, callback) {
  if (typeof callback !== 'function') return;
  const failure = error || stream.errored;
  if (failure) __streamTick(() => callback(failure));
  else if (stream.writableFinished) __streamTick(() => callback(null));
  else state.onFinished.push(callback);
}
function __writableIdle(state) { return !state.writing && !state.buffered.length && state.length === 0; }
function __writableNeedFinish(stream, state) {
  return state.ending && stream._constructed && !stream.destroyed && !stream.writableFinished && !stream.errored && __writableIdle(state);
}
function __writablePrefinish(stream, state) {
  if (state.prefinished || state.finalCalled) return;
  state.finalCalled = true;
  if (typeof stream._final !== 'function' || stream.destroyed) { state.prefinished = true; stream.emit('prefinish'); return; }
  state.sync = true;
  state.pendingcb++;
  try { stream._final((error) => __writableOnFinish(stream, state, error)); }
  catch (error) { __writableOnFinish(stream, state, error); }
  state.sync = false;
}
function __writableOnFinish(stream, state, error) {
  if (state.prefinished) {
    __streamErrorOrDestroy(stream, error || __streamError('ERR_MULTIPLE_CALLBACK', 'Callback called multiple times'));
    return;
  }
  state.pendingcb--;
  if (error) { __writableCallFinished(state, error); __streamErrorOrDestroy(stream, error, state.sync); return; }
  if (!__writableNeedFinish(stream, state)) return;
  state.prefinished = true;
  stream.emit('prefinish');
  state.pendingcb++;
  __streamTick(() => __writableFinish(stream, state));
}
function __writableFinishMaybe(stream, state, sync = true) {
  if (!__writableNeedFinish(stream, state)) return;
  __writablePrefinish(stream, state);
  if (state.pendingcb !== 0) return;
  if (sync) { state.pendingcb++; __streamTick(() => __writableFinishTick(stream, state)); }
  else if (__writableNeedFinish(stream, state)) { state.pendingcb++; __writableFinish(stream, state); }
}
function __writableFinishTick(stream, state) {
  if (__writableNeedFinish(stream, state)) __writableFinish(stream, state);
  else state.pendingcb--;
}
function __writableFinish(stream, state) {
  state.pendingcb--;
  state.finished = true;
  __writableCallFinished(state, null);
  stream.emit('finish');
  __streamAutoDestroy(stream);
}
function __writableDefaultWrite(stream, chunk, encoding, callback) {
  if (!stream._writev) throw __streamError('ERR_METHOD_NOT_IMPLEMENTED', 'The _write() method is not implemented');
  stream._writev([{ chunk, encoding }], callback);
}
class __WritableMethods extends __Stream {
  _write(chunk, encoding, callback) { __writableDefaultWrite(this, chunk, encoding, callback); }
  _destroy(error, callback) { callback(error); }
  write(chunk, encoding, callback) { return __writableWrite(this, chunk, encoding, callback); }
  end(chunk, encoding, callback) { return __writableEnd(this, chunk, encoding, callback); }
  cork() { this._ws.corked++; }
  uncork() { __writableUncork(this); }
  setDefaultEncoding(encoding) { return __writableSetDefaultEncoding(this, encoding); }
  destroy(error) { return __streamDestroy(this, error); }
}
function __Writable(options = {}) {
  if (!(this instanceof __Writable)) return new __Writable(options);
  __Stream.call(this, options); __streamInit(this, options); __writableInit(this, options);
}
Object.setPrototypeOf(__Writable, __Stream);
__Writable.prototype = __WritableMethods.prototype;
Object.defineProperty(__Writable.prototype, 'constructor', { value: __Writable });
__streamGetters(__Writable.prototype, { ...__lifeGetters, ...__writableGetters });
Object.defineProperty(__Writable.prototype, 'writableAborted', { get() { return __streamCutShort(this, this._ws, this._ws?.finished); }, configurable: true });
// a Duplex is one too
Object.defineProperty(__Writable, Symbol.hasInstance, { value(object) {
  return Function.prototype[Symbol.hasInstance].call(this, object) || (this === __Writable && Boolean(object) && object._ws !== undefined);
} });
__Writable.prototype._writev = null;
class __DuplexMethods extends __Readable {
  _write(chunk, encoding, callback) { __writableDefaultWrite(this, chunk, encoding, callback); }
  write(chunk, encoding, callback) { return __writableWrite(this, chunk, encoding, callback); }
  end(chunk, encoding, callback) { return __writableEnd(this, chunk, encoding, callback); }
  cork() { this._ws.corked++; }
  uncork() { __writableUncork(this); }
  setDefaultEncoding(encoding) { return __writableSetDefaultEncoding(this, encoding); }
  destroy(error) { return __streamDestroy(this, error); }
}
function __Duplex(options = {}) {
  if (!(this instanceof __Duplex)) return new __Duplex(options);
  __Readable.call(this, options); __writableInit(this, options);
  this.allowHalfOpen = options.allowHalfOpen !== false;
}
Object.setPrototypeOf(__Duplex, __Readable);
__Duplex.prototype = __DuplexMethods.prototype;
Object.defineProperty(__Duplex.prototype, 'constructor', { value: __Duplex });
__streamGetters(__Duplex.prototype, { destroyed: __lifeGetters.destroyed, ...__writableGetters });
__Duplex.prototype._writev = null;
// Whether the next write has to wait for the reader: not after end(), as in Node, not when this one
// gave nothing (`before` is the length before it), and not when a _read() is still open, as no
// other comes until a push.
function __transformWaits({ _ws, _rs }, before) {
  return !_ws.ending && !_rs.reading && _rs.length !== before && _rs.length >= _rs.highWaterMark;
}
function __transformComplete(stream, before, callback, error, value) {
  if (error) return callback(error);
  if (value !== undefined && value !== null) stream.push(value);
  if (__transformWaits(stream, before)) stream._transformCallback = callback;
  else callback();
}
function __Transform(options = {}) {
  if (!(this instanceof __Transform)) return new __Transform(options);
  __Stream.call(this, options);
  __streamInit(this, options);
  __readableInit(this, options);
  __writableInit(this, options);
  this.allowHalfOpen = options.allowHalfOpen !== false;
  // functions only, as in Node: zlib's `flush` option is a number
  if (typeof options.transform === 'function') this._transform = options.transform;
  if (typeof options.flush === 'function') this._flush = options.flush;
  this.on('prefinish', __transformPrefinish);
}
// As in Node, a _final of its own does not replace the flush, which then follows it and does not
// hold back 'finish'.
function __transformPrefinish() {
  const final = __Transform.prototype._final;
  if (this._final !== final) Reflect.apply(final, this, [(error) => { if (error) this.destroy(error); }]);
}
Object.setPrototypeOf(__Transform, __Duplex);
Object.setPrototypeOf(__Transform.prototype, __Duplex.prototype);
Object.assign(__Transform.prototype, {
  _read() {
    const callback = this._transformCallback;
    this._transformCallback = null;
    if (callback) callback();
  },
  _transform(chunk, encoding, callback) { callback(__streamError('ERR_METHOD_NOT_IMPLEMENTED', '_transform() is not implemented')); },
  _write(chunk, encoding, callback) {
    const before = this._rs.length;
    this._transform(chunk, encoding, (error, value) => __transformComplete(this, before, callback, error, value));
  },
  _final(callback) {
    if (!this._flush) { this.push(null); return callback(); }
    this._flush((error, value) => {
      if (error) return callback(error);
      if (value !== undefined && value !== null) this.push(value);
      this.push(null); callback();
    });
  },
});
class __PassThrough extends __Transform {
  _transform(chunk, encoding, callback) { callback(null, chunk); }
}
// An HTTP message being sent is writable without being a Writable; as in Node its end is 'close',
// since the answer to a request, or its failure, comes after the last write.
function __finishedState(stream, options) {
  const message = !stream._rs && !stream._ws && typeof stream.writableFinished === 'boolean';
  return {
    closes: message,
    readable: options.readable !== false && Boolean(stream._rs),
    writable: options.writable !== false && (Boolean(stream._ws) || message),
  };
}
function __finishedDone(stream, state) {
  if (state.closes && !stream.closed) return false;
  return (!state.readable || stream.readableEnded) && (!state.writable || stream.writableFinished);
}
function __finished(stream, options, callback) {
  if (typeof options === 'function') { callback = options; options = {}; }
  options = __finishedOptions(options);
  if (typeof callback !== 'function') throw __webTypeError('callback', 'of type function', callback);
  const web = __webReadableOf(stream) ?? __webWritableOf(stream);
  if (web !== undefined) return __finishedWeb(web, options.signal, callback);
  if (!__isAnyNodeStream(stream)) throw __webTypeError('stream', 'an instance of ReadableStream, WritableStream, or Stream', stream);
  if (options.signal === undefined) return __finishedWatch(stream, options, callback);
  return __finishedAbortable(stream, options, callback);
}
function __finishedOptions(options) {
  if (options === undefined || options === null) return {};
  if (typeof options !== 'object') throw __webTypeError('options', 'of type object', options);
  __validateAbortSignal(options.signal, 'options.signal');
  return options;
}
// Reports the abort of `signal` through `report`, also one that came before, until released.
function __finishedSignal(signal, report) {
  if (signal === undefined) return __streamNoop;
  const abort = () => report(__abortError(signal));
  if (signal.aborted) { __streamTick(abort); return __streamNoop; }
  signal.addEventListener('abort', abort, __abortListenOptions);
  return () => signal.removeEventListener('abort', abort);
}
function __finishedAbortable(stream, options, callback) {
  let release = __streamNoop, stop = __streamNoop, active = true;
  const settle = (...args) => {
    if (!active) return;
    active = false;
    release(); stop();
    callback(...args);
  };
  stop = __finishedWatch(stream, options, settle);
  release = __finishedSignal(options.signal, settle);
  return () => { active = false; release(); stop(); };
}
// The cleanup of a web stream does nothing in Node: the callback still comes.
function __finishedWeb(stream, signal, callback) {
  let release = __streamNoop, active = true;
  const settle = (...args) => {
    if (!active) return;
    active = false;
    release();
    callback(...args);
  };
  release = __finishedSignal(signal, settle);
  const report = (value) => __streamTick(() => settle(value));
  __webReact(__webFinished(stream).promise, report, report);
  return __streamNoop;
}
function __finishedWatch(stream, options, callback) {
  const state = __finishedState(stream, options);
  let active = true;
  const complete = (error) => { if (!active) return; active = false; callback(error); };
  const check = () => { if (__finishedDone(stream, state)) complete(); };
  const error = (failure) => complete(failure);
  const close = () => {
    if (__finishedDone(stream, state)) complete();
    else complete(__streamError('ERR_STREAM_PREMATURE_CLOSE', 'Premature close'));
  };
  stream.on('end', check); stream.on('finish', check);
  stream.on('error', error); stream.on('close', close);
  const cleanup = () => {
    active = false;
    stream.off('end', check); stream.off('finish', check);
    stream.off('error', error); stream.off('close', close);
  };
  // only what the stream has reported by now counts here: the listeners hear the rest
  if (stream.closed || stream._errorEmitted || __finishedDone(stream, state)) __streamTick(() => __finishedInitial(stream, state, check, error, close));
  return cleanup;
}
function __finishedInitial(stream, state, check, error, close) {
  if (stream.errored) error(stream.errored);
  else if (__finishedDone(stream, state)) check();
  else if (stream.closed) close();
}
function __finishedPromise(stream, options = {}) {
  return new Promise((resolve, reject) => {
    const cleanup = __finished(stream, options, (error) => {
      if (options?.cleanup) cleanup();
      if (error) reject(error);
      else resolve();
    });
  });
}
function __pipelineNeedsClose(stream) {
  if (!stream._autoDestroy) return false;
  const readableDone = !stream._rs || stream.readableEnded;
  const writableDone = !stream._ws || stream.writableFinished;
  return readableDone && writableDone;
}
function __pipelineWatch(stream, options, complete) {
  let awaitingClose = false;
  const failure = (error) => complete(error);
  const close = () => complete(stream.errored || undefined);
  stream.on('error', failure);
  const cleanup = __finished(stream, options, (error) => {
    if (error) return complete(error);
    if (!__pipelineNeedsClose(stream) || stream.closed) return close();
    awaitingClose = true;
    stream.once('close', close);
  });
  return () => {
    cleanup(); stream.off('error', failure);
    if (awaitingClose) stream.off('close', close);
  };
}
function __pipelineRun(streams, callback) {
  let settled = false;
  let remaining = streams.length;
  const cleanups = [];
  const complete = (error) => {
    if (settled) return;
    if (error) { settled = true; __pipelineDestroy(streams, error, callback); return; }
    remaining--;
    if (remaining) return;
    settled = true;
    cleanups.forEach((cleanup) => cleanup());
    __streamDefer(() => callback());
  };
  streams.forEach((stream, index) => {
    cleanups.push(__pipelineWatch(stream, { readable: index !== streams.length - 1, writable: index !== 0 }, complete));
  });
  // A flowing source may emit again before the next microtask.
  try { for (let index = 0; index < streams.length - 1; index++) streams[index].pipe(streams[index + 1]); }
  catch (error) { complete(error); }
  __pipelineEndStdio(streams);
  return streams[streams.length - 1];
}
function __pipelineDestroy(streams, error, callback) {
  let remaining = streams.length;
  const closed = () => { if (--remaining === 0) __streamDefer(() => callback(error)); };
  streams.forEach((stream) => {
    if (stream.closed) closed();
    else { stream.once('close', closed); __streamLetGo(stream); stream.destroy(error); }
  });
}
const __streamPromises = { pipeline: __pipelinePromise, finished: __finishedPromise };
__streamPromises.default = __streamPromises;
const __stream = Object.assign(__Stream, { Readable: __Readable, Writable: __Writable, Duplex: __Duplex, Transform: __Transform,
  PassThrough: __PassThrough, Stream: __Stream, pipeline: __pipeline, finished: __finished, promises: __streamPromises,
  getDefaultHighWaterMark: __getDefaultHighWaterMark, setDefaultHighWaterMark: __setDefaultHighWaterMark });
__stream.default = __stream;
