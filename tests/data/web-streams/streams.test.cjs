// Web streams as the WHATWG standard has them, and Node's adapters between them and node:stream.
// The same file passes under `node --test`.
const test = globalThis.it ?? require('node:test').test;
const assert = require('node:assert');
const { Buffer } = require('node:buffer');
const { Readable, Writable, Duplex, PassThrough, isDisturbed, isErrored } = require('node:stream');
const web = require('node:stream/web');
const consumers = require('node:stream/consumers');

const sleep = (ms = 0) => new Promise((resolve) => setTimeout(resolve, ms));
const sourceOf = (...chunks) => new ReadableStream({ start(c) { for (const chunk of chunks) c.enqueue(chunk); c.close(); } });
const failure = (promise) => promise.then(() => 'fulfilled', (error) => error);
const collect = async (stream) => { const out = []; for await (const chunk of stream) out.push(chunk); return out; };
const bytes = (...values) => new Uint8Array(values);
const code = (run) => { try { run(); } catch (error) { return [error.name, error.code]; } return 'no error'; };

test('a transform waits for an async start()', async () => {
  const events = [];
  const stream = new TransformStream({
    async start() { events.push('start'); await sleep(5); events.push('started'); },
    transform(chunk, c) { events.push(`transform ${chunk}`); c.enqueue(chunk); },
    flush() { events.push('flush'); },
  });
  assert.deepStrictEqual(await collect(sourceOf('a').pipeThrough(stream)), ['a']);
  assert.deepStrictEqual(events, ['start', 'started', 'transform a', 'flush']);
  const boom = new Error('start');
  const failing = new TransformStream({ async start() { throw boom; } });
  assert.strictEqual(await failure(failing.readable.getReader().read()), boom);
  assert.strictEqual(await failure(failing.writable.getWriter().closed), boom);
});

test('a cancel of the readable side reaches the writable side and the source', async () => {
  const reason = new Error('enough');
  const seen = [];
  const stream = new TransformStream({ cancel(e) { seen.push(['transformer', e]); } });
  const source = new ReadableStream({ pull(c) { c.enqueue(1); }, cancel(e) { seen.push(['source', e]); } });
  const reader = source.pipeThrough(stream).getReader();
  assert.deepStrictEqual(await reader.read(), { value: 1, done: false });
  await reader.cancel(reason);
  await sleep(5);
  assert.deepStrictEqual(seen, [['transformer', reason], ['source', reason]]);
  const other = new TransformStream();
  const writer = other.writable.getWriter();
  await other.readable.cancel(reason);
  assert.strictEqual(await failure(writer.closed), reason);
  assert.strictEqual(await failure(writer.write('late')), reason);
});

test('a write after a cancel of the readable side settles', async () => {
  const reason = new Error('enough');
  const stream = new TransformStream();
  const writer = stream.writable.getWriter();
  const reader = stream.readable.getReader();
  reader.read();
  await sleep();
  reader.cancel(reason);
  const write = failure(writer.write(1));
  assert.strictEqual(await write, 'fulfilled');
  assert.strictEqual(await failure(writer.closed), reason);
  await writer.abort();
  for (let turns = 0; turns < 16; turns++) {
    let made = 0;
    const source = new ReadableStream({ async pull(c) { if (++made < 9) await null; c.enqueue(made); } });
    const target = new TransformStream();
    const piped = failure(source.pipeTo(target.writable));
    const early = target.readable.getReader();
    await early.read();
    early.read();
    for (let turn = 0; turn < turns; turn++) await null;
    await early.cancel(reason);
    assert.strictEqual(await piped, reason);
  }
});

test('a stream cannot be cloned', () => {
  for (const make of [() => new ReadableStream(), () => new WritableStream(), () => new TransformStream()]) {
    for (const value of [make(), { inside: [make()] }]) {
      const error = (() => { try { return structuredClone(value); } catch (e) { return e; } })();
      assert.deepStrictEqual([error.name, error.code, error.message], ['DataCloneError', 25, 'Object that needs transfer was found in message but not listed in transferList']);
    }
  }
});

test('Headers, Request, Response and FormData cannot be cloned', () => {
  class Own extends Headers {}
  for (const value of [new Headers(), new Own(), new Request('http://example.com/'), new Request('http://example.com/').clone(), new Response('x'), new Response('x').clone(), Response.error(), new FormData(), [new Headers()]]) {
    const error = (() => { try { return structuredClone(value); } catch (e) { return e; } })();
    assert.deepStrictEqual([error.name, error.message], ['DataCloneError', 'Cannot clone object of unsupported type.']);
  }
});

test('a write that a compression stream took is not taken back by a cancel', async () => {
  const stream = new CompressionStream('gzip');
  const write = failure(stream.writable.getWriter().write(Buffer.from('a')));
  await stream.readable.cancel(new Error('enough'));
  assert.strictEqual(await write, 'fulfilled');
});

test('close() of a duplex as a web stream waits for its readable side too', async () => {
  const got = [];
  const duplex = new Duplex({ read() {}, write(chunk, encoding, callback) { got.push(chunk.toString()); callback(); } });
  const { readable, writable } = Duplex.toWeb(duplex);
  const writer = writable.getWriter();
  writer.write(new Uint16Array([0x6161]));
  let closed = false;
  const close = writer.close().then(() => { closed = true; });
  await sleep(5);
  assert.deepStrictEqual([got, closed], [['aa'], false]);
  duplex.push(null);
  assert.deepStrictEqual(await collect(readable), []);
  await close;
});

test('close() of a compression stream after a cancel reports the reason until the codec has closed', async () => {
  const reason = new Error('enough');
  for (const Codec of [CompressionStream, DecompressionStream]) {
    for (const started of [false, true]) {
      for (const [wait, late] of [[(cancelled) => cancelled, false], [() => undefined, false], [() => sleep(5), true]]) {
        const stream = new Codec('gzip');
        const writer = stream.writable.getWriter();
        await null;
        if (started) await new Promise((resolve) => setTimeout(() => resolve(null), 2)).then(() => null);
        await wait(stream.readable.getReader().cancel(reason));
        const error = await failure(writer.close());
        assert.strictEqual(late ? error.code : error, late ? 'ERR_INVALID_STATE' : reason);
        assert.strictEqual(await failure(writer.closed), reason);
      }
    }
  }
});

test('an abort of the writable side runs cancel() and errors the readable side', async () => {
  const reason = new Error('stop');
  let given;
  const stream = new TransformStream({ cancel(e) { given = e; }, flush() { given = 'flush'; } });
  const read = failure(stream.readable.getReader().read());
  await stream.writable.abort(reason);
  assert.strictEqual(given, reason);
  assert.strictEqual(await read, reason);
});

test('a write waits until the readable side of a transform wants data', async () => {
  const stream = new TransformStream();
  const writer = stream.writable.getWriter();
  let written = false;
  const write = writer.write('x').then(() => { written = true; });
  await sleep(5);
  assert.strictEqual(written, false);
  assert.strictEqual(writer.desiredSize, 0);
  assert.strictEqual((await stream.readable.getReader().read()).value, 'x');
  await write;
  await writer.ready;
  assert.strictEqual(writer.desiredSize, 1);
});

test('pipeTo stops with its signal and cleans up both sides', async () => {
  const run = async (options, before) => {
    const seen = [];
    const controller = new AbortController();
    const source = new ReadableStream({ cancel(e) { seen.push(['cancel', e]); } });
    const target = new WritableStream({ abort(e) { seen.push(['abort', e]); } });
    const reason = new Error('signal');
    if (before) controller.abort(reason);
    const piped = failure(source.pipeTo(target, { signal: controller.signal, ...options }));
    await sleep(2);
    controller.abort(reason);
    assert.strictEqual(await piped, reason);
    assert.strictEqual(source.locked || target.locked, false);
    return seen.map(([name, e]) => [name, e === reason]);
  };
  assert.deepStrictEqual(await run({}, false), [['abort', true], ['cancel', true]]);
  assert.deepStrictEqual(await run({}, true), [['abort', true], ['cancel', true]]);
  assert.deepStrictEqual(await run({ preventAbort: true }, false), [['cancel', true]]);
  for (const [given, check] of [[null, (e) => e === null], [undefined, (e) => e.name === 'AbortError' && e.code === 20]]) {
    const stopped = AbortSignal.abort(given);
    assert.ok(check(await failure(new ReadableStream().pipeTo(new WritableStream(), { signal: stopped }))));
  }
  assert.deepStrictEqual(await run({ preventAbort: true, preventCancel: true }, false), []);
  const error = await failure(sourceOf().pipeTo(new WritableStream(), { signal: {} }));
  assert.deepStrictEqual([error.name, error.code], ['TypeError', 'ERR_INVALID_ARG_TYPE']);
});

test('pipeTo ends when its target is closed, also with an idle source', async () => {
  let reason;
  const source = new ReadableStream({ cancel(e) { reason = e; } });
  const target = new WritableStream();
  await target.close();
  const error = await failure(source.pipeTo(target));
  assert.strictEqual(error.name, 'TypeError');
  assert.strictEqual(reason, error);
  const kept = new ReadableStream({ cancel() { reason = 'cancelled'; } });
  assert.strictEqual((await failure(kept.pipeTo(target, { preventCancel: true }))).name, 'TypeError');
  assert.deepStrictEqual([reason, kept.locked], [error, false]);
});

test('pipeTo respects backpressure and finishes the writes it started', async () => {
  let pulled = 0;
  let release;
  const written = [];
  const boom = new Error('source');
  const source = new ReadableStream({ pull(c) { pulled++; if (pulled === 4) c.error(boom); else c.enqueue(pulled); } }, { highWaterMark: 0 });
  const target = new WritableStream({ write(chunk) { written.push(chunk); return new Promise((resolve) => { release = resolve; }); } });
  const piped = failure(source.pipeTo(target));
  await sleep(5);
  assert.deepStrictEqual([pulled, written], [1, [1]]);
  release();
  await sleep(5);
  assert.deepStrictEqual([pulled, written], [2, [1, 2]]);
  release();
  await sleep(5);
  release();
  assert.strictEqual(await piped, boom);
  assert.deepStrictEqual(written, [1, 2, 3]);
});

test('a source is pulled only up to its high water mark', async () => {
  let pulled = 0;
  const make = (strategy) => new ReadableStream({ pull(c) { c.enqueue(new Uint8Array(4).fill(++pulled)); } }, strategy);
  make({ highWaterMark: 3 });
  await sleep(2);
  assert.strictEqual(pulled, 3);
  pulled = 0;
  make(new ByteLengthQueuingStrategy({ highWaterMark: 10 }));
  await sleep(2);
  assert.strictEqual(pulled, 3);
  pulled = 0;
  make({ highWaterMark: 0 });
  await sleep(2);
  assert.strictEqual(pulled, 0);
  assert.strictEqual(code(() => new ReadableStream({}, { highWaterMark: -1 }))[0], 'RangeError');
  assert.deepStrictEqual(code(() => new WritableStream({ type: 'bytes' })), ['RangeError', 'ERR_INVALID_ARG_VALUE']);
});

test('a long value in a message is cut', () => {
  const message = (value) => {
    try { new WritableStream({}, { highWaterMark: value }); } catch (error) { return error.message; }
  };
  const start = "The property 'strategy.highWaterMark' is invalid. Received ";
  assert.strictEqual(message('x'.repeat(300)), `${start}'${'x'.repeat(127)}...`);
  assert.strictEqual(message('x'.repeat(126)), `${start}'${'x'.repeat(126)}'`);
  assert.strictEqual(message({ a: 'x'.repeat(300) }).length, start.length + 131);
});

test('ready and desiredSize of a writer follow the queue', async () => {
  let release;
  const stream = new WritableStream({ write() { return new Promise((resolve) => { release = resolve; }); } }, new CountQueuingStrategy({ highWaterMark: 2 }));
  const writer = stream.getWriter();
  await writer.ready;
  const first = writer.write('a');
  writer.write('b');
  assert.strictEqual(writer.desiredSize, 0);
  let ready = false;
  writer.ready.then(() => { ready = true; });
  await sleep();
  assert.strictEqual(ready, false);
  release();
  await first;
  await writer.ready;
  assert.strictEqual(writer.desiredSize, 1);
  release();
  await writer.close();
  assert.strictEqual(writer.desiredSize, 0);
});

test('abort() signals the sink, waits for its write and rejects what is queued', async () => {
  const reason = new Error('abort');
  const events = [];
  let release;
  const stream = new WritableStream({
    write(chunk, controller) {
      controller.signal.addEventListener('abort', () => events.push(['signal', controller.signal.reason === reason]));
      return new Promise((resolve) => { release = resolve; });
    },
    abort(e) { events.push(['abort', e === reason]); },
  });
  const writer = stream.getWriter();
  const first = writer.write(1);
  const second = failure(writer.write(2));
  await sleep();
  const aborted = writer.abort(reason);
  assert.deepStrictEqual(events, [['signal', true]]);
  release();
  await first;
  await aborted;
  assert.strictEqual(await second, reason);
  assert.strictEqual(await failure(writer.closed), reason);
  assert.deepStrictEqual(events, [['signal', true], ['abort', true]]);
});

test('a byte stream reads into the view of a BYOB reader', async () => {
  const stream = new ReadableStream({ type: 'bytes', start(c) { c.enqueue(bytes(1, 2, 3, 4, 5)); c.close(); } });
  const reader = stream.getReader({ mode: 'byob' });
  assert.ok(reader instanceof web.ReadableStreamBYOBReader);
  const buffer = new ArrayBuffer(3);
  const first = await reader.read(new Uint8Array(buffer));
  assert.deepStrictEqual([...first.value], [1, 2, 3]);
  assert.strictEqual(buffer.byteLength, 0);
  const second = await reader.read(new Uint8Array(first.value.buffer));
  assert.deepStrictEqual([[...second.value], second.value.buffer.byteLength], [[4, 5], 3]);
  const end = await reader.read(new Uint8Array(2));
  assert.deepStrictEqual([end.done, end.value.byteLength], [true, 0]);
  const error = await failure(reader.read(new Uint8Array(0)));
  assert.deepStrictEqual([error.name, error.code], ['TypeError', 'ERR_INVALID_STATE']);
  assert.deepStrictEqual(code(() => sourceOf().getReader({ mode: 'byob' })), ['TypeError', 'ERR_INVALID_ARG_VALUE']);
});

test('a source fills the view of a BYOB request, whole elements at a time', async () => {
  const sizes = [];
  const stream = new ReadableStream({
    type: 'bytes',
    pull(c) {
      const { view } = c.byobRequest;
      sizes.push(view.byteLength);
      view[0] = 7;
      c.byobRequest.respond(1);
    },
  });
  const reader = stream.getReader({ mode: 'byob' });
  const { value } = await reader.read(new Uint16Array(2));
  assert.deepStrictEqual([value.constructor.name, [...value], sizes], ['Uint16Array', [0x0707], [4, 3]]);
  const full = await reader.read(new Uint8Array(3), { min: 3 });
  assert.deepStrictEqual([...full.value], [7, 7, 7]);
  let request;
  const other = new ReadableStream({
    type: 'bytes', autoAllocateChunkSize: 8,
    pull(c) { request = c.byobRequest; const view = new Uint8Array(request.view.buffer, 0, 2); view.set([8, 9]); request.respondWithNewView(view); },
  });
  assert.deepStrictEqual([...(await other.getReader().read()).value], [8, 9]);
  assert.strictEqual(request.view, null);
  assert.deepStrictEqual(code(() => request.respond(1)), ['TypeError', 'ERR_INVALID_STATE']);
});

test('tee gives both branches every chunk and cancels once', async () => {
  const reasons = [];
  let pulled = 0;
  const source = () => new ReadableStream({ pull(c) { c.enqueue(++pulled); }, cancel(e) { reasons.push(e); } }, { highWaterMark: 0 });
  const [left, right] = source().tee();
  const one = left.getReader();
  const two = right.getReader();
  assert.deepStrictEqual([(await one.read()).value, (await one.read()).value, (await two.read()).value], [1, 2, 1]);
  const cancelled = one.cancel('left');
  await sleep();
  assert.deepStrictEqual(reasons, []);
  await Promise.all([cancelled, two.cancel('right')]);
  assert.deepStrictEqual(reasons, [['left', 'right']]);
  const [a, b] = new ReadableStream({ type: 'bytes', start(c) { c.enqueue(bytes(1, 2)); c.close(); } }).tee();
  const [first, second] = await Promise.all([a.getReader({ mode: 'byob' }).read(new Uint8Array(4)), collect(b)]);
  assert.deepStrictEqual([[...first.value], [...second[0]]], [[1, 2], [1, 2]]);
  assert.notStrictEqual(first.value.buffer, second[0].buffer);
});

test('async iteration cancels on break, unless told not to', async () => {
  let reason = 'none';
  const make = () => new ReadableStream({ start(c) { c.enqueue(1); c.enqueue(2); }, cancel(e) { reason = e; } });
  const broken = make();
  for await (const chunk of broken) { assert.strictEqual(chunk, 1); break; }
  assert.deepStrictEqual([reason, broken.locked], [undefined, false]);
  reason = 'none';
  const kept = make();
  for await (const chunk of kept.values({ preventCancel: true })) { assert.strictEqual(chunk, 1); break; }
  assert.strictEqual(reason, 'none');
  assert.strictEqual((await kept.getReader().read()).value, 2);
  assert.strictEqual(ReadableStream.prototype[Symbol.asyncIterator], ReadableStream.prototype.values);
});

test('ReadableStream.from takes sync and async iterables', async () => {
  assert.deepStrictEqual(await collect(ReadableStream.from([1, Promise.resolve(2)])), [1, 2]);
  let returned;
  async function* numbers() { try { yield 1; yield 2; } finally { returned = true; } }
  const stream = ReadableStream.from(numbers());
  const reader = stream.getReader();
  assert.strictEqual((await reader.read()).value, 1);
  await reader.cancel();
  assert.strictEqual(returned, true);
  assert.deepStrictEqual(code(() => ReadableStream.from(5)), ['TypeError', 'ERR_ARG_NOT_ITERABLE']);
});

test('releaseLock rejects what is pending and lets the next reader go on', async () => {
  let controller;
  const stream = new ReadableStream({ start(c) { controller = c; } });
  const reader = stream.getReader();
  const pending = failure(reader.read());
  reader.releaseLock();
  assert.strictEqual((await pending).code, 'ERR_INVALID_STATE');
  assert.strictEqual((await failure(reader.closed)).code, 'ERR_INVALID_STATE');
  controller.enqueue('next');
  assert.strictEqual((await stream.getReader().read()).value, 'next');
  assert.strictEqual((await failure(stream.cancel())).code, 'ERR_INVALID_STATE');
});

test('the classes check their receiver and cannot be made by hand', async () => {
  assert.deepStrictEqual(code(() => new web.ReadableStreamDefaultController()), ['TypeError', 'ERR_ILLEGAL_CONSTRUCTOR']);
  assert.deepStrictEqual(code(() => new web.ReadableStreamBYOBRequest()), ['TypeError', 'ERR_ILLEGAL_CONSTRUCTOR']);
  assert.deepStrictEqual(code(() => ReadableStream.prototype.tee.call({})), ['TypeError', 'ERR_INVALID_THIS']);
  assert.strictEqual((await failure(web.ReadableStreamDefaultReader.prototype.read.call({}))).code, 'ERR_INVALID_THIS');
  assert.deepStrictEqual(code(() => sourceOf().pipeThrough({ readable: sourceOf() })), ['TypeError', 'ERR_INVALID_ARG_TYPE']);
  for (const name of ['ReadableStreamBYOBReader', 'ReadableStreamBYOBRequest', 'ReadableByteStreamController']) assert.strictEqual(web[name], globalThis[name]);
  assert.strictEqual(require('node:util').inspect(new ReadableStream()), "ReadableStream { locked: false, state: 'readable', supportsBYOB: false }");
});

test('bodies and blobs are byte streams', async () => {
  const response = new Response('hello');
  const reader = response.body.getReader({ mode: 'byob' });
  assert.strictEqual(response.bodyUsed, false);
  const { value } = await reader.read(new Uint8Array(10));
  assert.strictEqual(Buffer.from(value).toString(), 'hello');
  assert.strictEqual(response.bodyUsed, true);
  assert.strictEqual((await reader.read(new Uint8Array(1))).done, true);
  const piped = new Response('piped');
  assert.deepStrictEqual(await collect(piped.body.pipeThrough(new TextDecoderStream())), ['piped']);
  assert.strictEqual(piped.bodyUsed, true);
  const blob = new Blob(['ab', 'c']).stream().getReader({ mode: 'byob' });
  assert.strictEqual(Buffer.from((await blob.read(new Uint8Array(3), { min: 3 })).value).toString(), 'abc');
  const original = new Response('twice');
  const copy = original.clone();
  assert.deepStrictEqual([await original.text(), await copy.text()], ['twice', 'twice']);
  assert.deepStrictEqual(await collect(new Response('').body), []);
});

test('compression and consumers work over the streams', async () => {
  const packed = new Blob(['text '.repeat(1000)]).stream().pipeThrough(new CompressionStream('gzip'));
  assert.strictEqual(await consumers.text(packed.pipeThrough(new DecompressionStream('gzip'))), 'text '.repeat(1000));
  assert.deepStrictEqual(await consumers.json(sourceOf('{"a":', '1}')), { a: 1 });
});

test('Readable.toWeb carries chunks, end, error and cancel', async () => {
  const copied = await collect(Readable.toWeb(Readable.from([Buffer.from('ab'), Buffer.from('c')], { objectMode: false })));
  assert.deepStrictEqual(copied.map((chunk) => [chunk.constructor.name, ...chunk]), [['Uint8Array', 97, 98], ['Uint8Array', 99]]);
  assert.deepStrictEqual(await collect(Readable.toWeb(Readable.from([{ a: 1 }, 'b']))), [{ a: 1 }, 'b']);
  const boom = new Error('boom');
  const failing = new Readable({ read() { this.destroy(boom); } });
  assert.strictEqual(await failure(collect(Readable.toWeb(failing))), boom);
  const early = new Readable({ read() {} });
  const reading = failure(Readable.toWeb(early).getReader().read());
  early.destroy();
  assert.strictEqual((await reading).name, 'AbortError');
  const source = new Readable({ read() {} });
  const closed = new Promise((resolve) => source.on('error', resolve));
  await Readable.toWeb(source).cancel(boom);
  assert.strictEqual(await closed, boom);
  assert.strictEqual(source.destroyed, true);
  assert.deepStrictEqual(code(() => Readable.toWeb({})), ['TypeError', 'ERR_INVALID_ARG_TYPE']);
});

test('Readable.toWeb holds the source back and can be a byte stream', async () => {
  let made = 0;
  const source = new Readable({ highWaterMark: 4, read() { made++; this.push(Buffer.alloc(4, made)); } });
  const stream = Readable.toWeb(source);
  await sleep(10);
  assert.ok(made < 8, `${made} chunks without a reader`);
  await stream.cancel().catch(() => {});
  const byob = Readable.toWeb(Readable.from([Buffer.from('xyz')], { objectMode: false }), { type: 'bytes' }).getReader({ mode: 'byob' });
  assert.strictEqual(Buffer.from((await byob.read(new Uint8Array(3))).value).toString(), 'xyz');
  assert.strictEqual((await byob.read(new Uint8Array(1))).done, true);
});

test('Readable.fromWeb carries chunks, end, error and destroy', async () => {
  assert.strictEqual(await consumers.text(Readable.fromWeb(sourceOf(bytes(104, 105)))), 'hi');
  assert.deepStrictEqual(await collect(Readable.fromWeb(sourceOf({ a: 1 }), { objectMode: true })), [{ a: 1 }]);
  assert.deepStrictEqual(await collect(Readable.fromWeb(sourceOf(bytes(195), bytes(169)), { encoding: 'utf8' })), ['é']);
  const boom = new Error('boom');
  assert.strictEqual(await failure(collect(Readable.fromWeb(new ReadableStream({ pull() { throw boom; } })))), boom);
  let reason;
  const readable = Readable.fromWeb(new ReadableStream({ cancel(e) { reason = e; } }));
  const failed = new Promise((resolve) => readable.on('error', resolve));
  readable.destroy(boom);
  assert.strictEqual(await failed, boom);
  assert.strictEqual(reason, boom);
  const controller = new AbortController();
  const stopped = Readable.fromWeb(new ReadableStream(), { signal: controller.signal });
  const aborted = new Promise((resolve) => stopped.on('error', resolve));
  controller.abort();
  assert.strictEqual((await aborted).name, 'AbortError');
  assert.deepStrictEqual(code(() => Readable.fromWeb({})), ['TypeError', 'ERR_INVALID_ARG_TYPE']);
  assert.deepStrictEqual(code(() => Readable.fromWeb(sourceOf(), { encoding: 'nope' })), ['TypeError', 'ERR_INVALID_ARG_VALUE']);
});

test('Writable.toWeb writes, waits for drain, closes and aborts', async () => {
  const got = [];
  const slow = new Writable({ highWaterMark: 2, write(chunk, encoding, callback) { got.push(chunk.toString()); setTimeout(callback, 2); } });
  const writer = Writable.toWeb(slow).getWriter();
  await writer.write(Buffer.from('abc'));
  assert.strictEqual(slow.writableLength, 0);
  await writer.write(bytes(100).buffer);
  await writer.close();
  assert.deepStrictEqual([got, slow.writableFinished], [['abc', 'd'], true]);
  const boom = new Error('boom');
  const failing = new Writable({ write(chunk, encoding, callback) { callback(boom); } });
  const bad = Writable.toWeb(failing).getWriter();
  await failure(bad.write('x'));
  assert.strictEqual(await failure(bad.closed), boom);
  const stopped = new Writable({ write(chunk, encoding, callback) { callback(); } });
  const error = new Promise((resolve) => stopped.on('error', resolve));
  await Writable.toWeb(stopped).abort(boom);
  assert.strictEqual(await error, boom);
  assert.deepStrictEqual(code(() => Writable.toWeb({})), ['TypeError', 'ERR_INVALID_ARG_TYPE']);
});

test('Writable.fromWeb writes, finishes, fails and aborts', async () => {
  const got = [];
  let closed = false;
  const writable = Writable.fromWeb(new WritableStream({ write(chunk) { got.push(chunk); }, close() { closed = true; } }));
  writable.write('é');
  writable.cork();
  writable.write(Buffer.from('b'));
  writable.write('63', 'hex');
  writable.uncork();
  await new Promise((resolve) => writable.end(resolve));
  assert.deepStrictEqual(got.map((chunk) => [...chunk]), [[195, 169], [98], [99]]);
  assert.strictEqual(closed, true);
  const texts = [];
  const plain = Writable.fromWeb(new WritableStream({ write(chunk) { texts.push(chunk); } }), { decodeStrings: false });
  await new Promise((resolve) => plain.end('text', resolve));
  assert.deepStrictEqual(texts, ['text']);
  const boom = new Error('boom');
  const failing = Writable.fromWeb(new WritableStream({ write() { throw boom; } }));
  const failed = new Promise((resolve) => failing.on('error', resolve));
  failing.write('x');
  assert.strictEqual(await failed, boom);
  let reason;
  const aborted = Writable.fromWeb(new WritableStream({ abort(e) { reason = e; } }));
  aborted.on('error', () => {});
  aborted.destroy(boom);
  await new Promise((resolve) => aborted.on('close', resolve));
  assert.strictEqual(reason, boom);
  assert.deepStrictEqual(code(() => Writable.fromWeb({})), ['TypeError', 'ERR_INVALID_ARG_TYPE']);
});

test('Duplex.toWeb and Duplex.fromWeb connect both sides', async () => {
  const pair = Duplex.toWeb(new PassThrough());
  const writer = pair.writable.getWriter();
  writer.write(Buffer.from('through'));
  writer.close();
  assert.strictEqual(await consumers.text(pair.readable), 'through');
  const upper = new TransformStream({ transform(chunk, c) { c.enqueue(Buffer.from(Buffer.from(chunk).toString().toUpperCase())); } });
  const duplex = Duplex.fromWeb(upper, { encoding: 'utf8' });
  duplex.end('loud');
  assert.deepStrictEqual(await collect(duplex), ['LOUD']);
  const boom = new Error('boom');
  const seen = [];
  const broken = Duplex.fromWeb({ readable: new ReadableStream({ cancel(e) { seen.push(e); } }), writable: new WritableStream({ abort(e) { seen.push(e); } }) });
  broken.on('error', () => {});
  broken.destroy(boom);
  await new Promise((resolve) => broken.on('close', resolve));
  assert.deepStrictEqual(seen, [boom, boom]);
  const ended = new PassThrough();
  ended.destroy();
  const gone = Duplex.toWeb(ended);
  assert.strictEqual((await gone.readable.getReader().read()).done, true);
  await gone.writable.getWriter().closed;
  assert.deepStrictEqual(code(() => Duplex.toWeb(new Readable())), ['TypeError', 'ERR_INVALID_ARG_TYPE']);
  assert.deepStrictEqual(code(() => Duplex.fromWeb({ readable: sourceOf() })), ['TypeError', 'ERR_INVALID_ARG_TYPE']);
});

test('node:stream tells the state of a web stream', async () => {
  const stream = sourceOf(1);
  assert.strictEqual(isDisturbed(stream), false);
  await collect(stream);
  assert.strictEqual(isDisturbed(stream), true);
  assert.strictEqual(isErrored(stream), false);
  assert.strictEqual(isErrored(new ReadableStream({ start(c) { c.error(new Error('x')); } })), true);
});

test('the init of a strategy is an object and no array, and the message says what was given', () => {
  for (const Strategy of [CountQueuingStrategy, ByteLengthQueuingStrategy]) {
    for (const [init, received] of [[[], 'an instance of Array'], [1n, 'type bigint (1n)'], ['x', "type string ('x')"], [null, 'null'], [function name() {}, 'function name']]) {
      assert.throws(() => new Strategy(init), { name: 'TypeError', code: 'ERR_INVALID_ARG_TYPE', message: `The "init" argument must be of type object. Received ${received}` });
    }
  }
});

test('an AbortError is of the class AbortError', async () => {
  const cancelled = new CompressionStream('gzip');
  const writer = cancelled.writable.getWriter();
  await cancelled.readable.cancel();
  const waiting = new CompressionStream('gzip');
  const read = failure(waiting.readable.getReader().read());
  await waiting.writable.abort();
  const early = AbortSignal.abort('why');
  const errors = [await failure(writer.closed), await read, await failure(require('node:events').once(new EventTarget(), 'x', { signal: early })), await failure(require('node:timers/promises').setTimeout(1, 0, { signal: early }))];
  for (const error of errors) {
    assert.deepStrictEqual([error.constructor.name, error.name, error.code, error.message, Object.keys(error)], ['AbortError', 'AbortError', 'ABORT_ERR', 'The operation was aborted', ['code', 'name']]);
  }
  assert.deepStrictEqual(errors.map(({ cause }) => cause), [undefined, undefined, 'why', 'why']);
});
