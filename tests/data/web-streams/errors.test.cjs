// Errors through web TransformStreams and pipes, for this runner and for `node --test`.
const assert = require('node:assert');
const test = globalThis.test ?? require('node:test').test;

const rejection = (promise) => promise.then(() => 'resolved', (e) => e);
const collect = async (readable) => {
  const reader = readable.getReader();
  const out = [];
  for (;;) { const r = await reader.read(); if (r.done) return out; out.push(r.value); }
};
const sourceOf = (...chunks) => new ReadableStream({ start(c) { for (const chunk of chunks) c.enqueue(chunk); c.close(); } });
test('a transform or flush that fails errors the readable', async () => {
  const boom = new Error('boom');
  const through = (transformer, ...chunks) => collect(sourceOf(...chunks).pipeThrough(new TransformStream(transformer)));
  assert.strictEqual(await rejection(through({ transform() { throw boom; } }, 'x')), boom);
  assert.strictEqual(await rejection(through({ async transform() { throw boom; } }, 'x')), boom);
  assert.strictEqual(await rejection(through({ transform(chunk, c) { c.enqueue(chunk); throw boom; } }, 'x')), boom);
  assert.strictEqual(await rejection(through({ flush() { throw boom; } })), boom);
});
test('the chunks before an error arrive first, for a fast, a slow and a late reader', async () => {
  const boom = new Error('boom');
  const failing = () => sourceOf(1, 2, 3, 4, 5).pipeThrough(new TransformStream({ transform(chunk, c) { if (chunk === 5) throw boom; c.enqueue(chunk); } }));
  const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  for (const [late, slow] of [[0, 0], [0, 2], [10, 0]]) {
    const reader = failing().getReader();
    const got = [];
    if (late) await wait(late);
    for (let i = 0; i < 5; i++) {
      got.push(await reader.read().then((r) => r.value, (error) => error));
      if (slow) await wait(slow);
    }
    assert.deepStrictEqual(got, [1, 2, 3, 4, boom]);
  }
});
test('terminate() closes the readable and rejects what was queued behind it', async () => {
  const calls = [];
  const first = () => new TransformStream({
    transform(chunk, c) { calls.push(chunk); c.enqueue(chunk); c.terminate(); },
    flush() { calls.push('flush'); },
  });
  const late = sourceOf(1, 2).pipeThrough(first());
  await new Promise((resolve) => setTimeout(resolve, 10));
  assert.deepStrictEqual(await collect(late), [1]);
  const stream = first();
  const writer = stream.writable.getWriter();
  const settled = (promise) => promise.then(() => 'ok', (e) => e.constructor.name);
  const results = [settled(writer.write(3)), settled(writer.write(4)), settled(writer.close())];
  assert.deepStrictEqual(await collect(stream.readable), [3]);
  assert.deepStrictEqual(await Promise.all(results), ['ok', 'TypeError', 'TypeError']);
  assert.deepStrictEqual(calls, [1, 3]);
  const early = new TransformStream({ start(c) { c.terminate(); }, transform(chunk) { calls.push(chunk); } });
  assert.strictEqual(await settled(early.writable.getWriter().write(5)), 'TypeError');
  assert.deepStrictEqual(await collect(early.readable), []);
  assert.deepStrictEqual(calls, [1, 3]);
});
test('controller.error() in start() errors both sides', async () => {
  const boom = new Error('boom');
  const stream = new TransformStream({ start(c) { c.error(boom); } });
  const writer = stream.writable.getWriter();
  assert.strictEqual(await rejection(writer.closed), boom);
  assert.strictEqual(await rejection(writer.write(1)), boom);
  assert.strictEqual(await rejection(stream.readable.getReader().read()), boom);
});
test('controller.error() in flush() rejects close(), closed and pipeTo()', async () => {
  const boom = new Error('boom');
  const failing = () => new TransformStream({ flush(c) { c.error(boom); } });
  const writer = failing().writable.getWriter();
  const closed = rejection(writer.closed);
  assert.strictEqual(await rejection(writer.close()), boom);
  assert.strictEqual(await closed, boom);
  assert.strictEqual(await rejection(sourceOf().pipeTo(failing().writable)), boom);
});
test('terminate() in start() closes the writable side and cancels a piped source', async () => {
  const stream = new TransformStream({ start(c) { c.terminate(); } });
  let reason;
  const source = new ReadableStream({ cancel(e) { reason = e; } });
  source.pipeThrough(stream);
  await new Promise((resolve) => setTimeout(resolve, 10));
  assert.strictEqual(reason.constructor, TypeError);
  const writer = new TransformStream({ start(c) { c.terminate(); } }).writable.getWriter();
  assert.strictEqual((await rejection(writer.closed)).constructor, TypeError);
});
test('an errored destination cancels the source of a pipe, even an idle one', async () => {
  const boom = new Error('boom');
  const pipe = (options) => {
    const seen = { cancelled: [] };
    let sink;
    seen.source = new ReadableStream({ start(c) { seen.feed = c; }, cancel(e) { seen.cancelled.push(e); } });
    const destination = new WritableStream({ start(c) { sink = c; } });
    seen.piped = rejection(seen.source.pipeTo(destination, options));
    seen.fail = () => sink.error(boom);
    return seen;
  };
  const idle = pipe();
  await new Promise((resolve) => setTimeout(resolve, 10));
  idle.fail();
  assert.strictEqual(await idle.piped, boom);
  assert.deepStrictEqual(idle.cancelled, [boom]);
  const kept = pipe({ preventCancel: true });
  await new Promise((resolve) => setTimeout(resolve, 10));
  kept.fail();
  assert.strictEqual(await kept.piped, boom);
  assert.deepStrictEqual(kept.cancelled, []);
  kept.feed.enqueue('next');
  assert.strictEqual((await kept.source.getReader().read()).value, 'next');
});
test('a pipe into a closed destination', async () => {
  const closed = async () => {
    const destination = new WritableStream();
    await destination.close();
    return destination;
  };
  const refused = { name: 'TypeError', code: 'ERR_INVALID_STATE', message: 'Invalid state: Destination WritableStream is closed' };
  for (const [chunks, preventCancel] of [[[], false], [[1], false], [[], true]]) {
    const cancelled = [];
    const source = new ReadableStream({ start(c) { for (const chunk of chunks) c.enqueue(chunk); }, cancel(e) { cancelled.push(e); } });
    const error = await rejection(source.pipeTo(await closed(), { preventCancel }));
    assert.throws(() => { throw error; }, refused);
    assert.deepStrictEqual(cancelled, preventCancel ? [] : [error]);
    assert.strictEqual(source.locked, false);
  }
  assert.strictEqual(await rejection(sourceOf().pipeTo(await closed())), 'resolved');
  const boom = new Error('boom');
  const errored = new ReadableStream({ start(c) { c.error(boom); } });
  assert.strictEqual(await rejection(errored.pipeTo(await closed())), boom);
});
test('a pipe looks at the source before the destination', async () => {
  const [ours, theirs, third] = ['source', 'destination', 'cancel'].map((name) => new Error(name));
  const calls = [];
  const source = (start, cancel = () => { calls.push('cancel'); }) => new ReadableStream({ start, cancel });
  const errored = () => source((c) => c.error(ours));
  const broken = async () => {
    const destination = new WritableStream({ start(c) { c.error(theirs); } });
    await new Promise((resolve) => setTimeout(resolve, 2));
    return destination;
  };
  assert.strictEqual(await rejection(errored().pipeTo(await broken())), ours);
  // An ended source is not cancelled.
  assert.strictEqual(await rejection(source((c) => c.close()).pipeTo(await broken())), theirs);
  await source((c) => c.close()).cancel();
  assert.deepStrictEqual(calls, []);
  // A close that has begun runs to its end, without an abort.
  const closing = new WritableStream({
    async close() { await new Promise((resolve) => setTimeout(resolve, 5)); calls.push('closed'); },
    abort() { calls.push('abort'); },
  });
  const closed = closing.close();
  await new Promise((resolve) => setTimeout(resolve, 2));
  assert.strictEqual(await rejection(errored().pipeTo(closing)), ours);
  await closed;
  assert.deepStrictEqual(calls, ['closed']);
  // A cancel that fails gives the pipe its error.
  assert.strictEqual(await rejection(source(undefined, () => { throw third; }).pipeTo(await broken())), third);
});
test('a cancel of the readable side cancels the source with the reason', async () => {
  const reason = new Error('enough');
  let cancelled;
  const source = new ReadableStream({ cancel(e) { cancelled = e; } });
  const reader = source.pipeThrough(new TransformStream()).getReader();
  const read = reader.read();
  await reader.cancel(reason);
  assert.deepStrictEqual({ ...(await read) }, { value: undefined, done: true });
  await new Promise((resolve) => setTimeout(resolve, 10));
  assert.strictEqual(cancelled, reason);
  const { readable, writable } = new TransformStream();
  await readable.cancel('text');
  assert.strictEqual(await rejection(writable.getWriter().write(1)), 'text');
});
test('the reason of an abort stays as it is', async () => {
  for (const reason of ['text', undefined, null, 7]) {
    const { readable, writable } = new TransformStream();
    const writer = writable.getWriter();
    await writer.abort(reason);
    assert.strictEqual(await rejection(writer.closed), reason);
    assert.strictEqual(await rejection(writer.write(1)), reason);
    assert.strictEqual(await rejection(readable.getReader().read()), reason);
  }
});
