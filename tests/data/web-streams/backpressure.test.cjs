// Backpressure of web TransformStreams, for this runner and for `node --test`.
const assert = require('node:assert');
const test = globalThis.test ?? require('node:test').test;

const sleep = (ms) => new Promise((resolve) => { setTimeout(resolve, ms); });
const upper = (seen = []) => ({ transform(chunk, c) { seen.push(chunk); c.enqueue(chunk.toUpperCase()); } });
// what each promise has come to by now
const states = async (promises) => {
  const out = promises.map(() => 'waits');
  promises.forEach((promise, i) => promise.then(() => { out[i] = 'done'; }, (error) => { out[i] = error; }));
  await sleep(5);
  return out;
};

test('a write waits for a read', async () => {
  const seen = [];
  const { readable, writable } = new TransformStream(upper(seen));
  const writer = writable.getWriter();
  const writes = [writer.write('a'), writer.write('b')];
  assert.deepStrictEqual(await states(writes), ['waits', 'waits']);
  assert.deepStrictEqual(seen, []);
  const reader = readable.getReader();
  assert.strictEqual((await reader.read()).value, 'A');
  assert.deepStrictEqual(await states(writes), ['done', 'waits']);
  const closed = writer.close();
  assert.strictEqual((await reader.read()).value, 'B');
  assert.strictEqual((await reader.read()).done, true);
  await closed;
});

test('the readable side holds what its strategy allows', async () => {
  for (const strategy of [{ highWaterMark: 2 }, { get highWaterMark() { return 2; } }, Object.create({ highWaterMark: 2 })]) {
    const seen = [];
    const { readable, writable } = new TransformStream(upper(seen), undefined, strategy);
    const writer = writable.getWriter();
    const writes = ['a', 'b', 'c'].map((chunk) => writer.write(chunk));
    assert.deepStrictEqual(await states(writes), ['done', 'done', 'waits']);
    await readable.getReader().read();
    assert.deepStrictEqual(await states(writes), ['done', 'done', 'done']);
    assert.deepStrictEqual(seen, ['a', 'b', 'c']);
  }
});

test('a transform may give nothing or many chunks for one', async () => {
  const { readable, writable } = new TransformStream({ transform(chunk, c) { for (let i = 0; i < chunk; i++) c.enqueue(chunk); } });
  const writer = writable.getWriter();
  for (const chunk of [0, 0, 3, 0, 1]) writer.write(chunk);
  writer.close();
  const got = [];
  for await (const chunk of readable) { got.push(chunk); await sleep(1); }
  assert.deepStrictEqual(got, [3, 3, 3, 1]);
});

test('a source is not pulled far ahead of its reader', async () => {
  let pulled = 0;
  let cancelled;
  const source = new ReadableStream({ pull(c) { if (++pulled < 1000) c.enqueue('x'); }, cancel(reason) { cancelled = reason; } });
  const reader = source.pipeThrough(new TransformStream(upper())).pipeThrough(new TransformStream()).getReader();
  assert.strictEqual((await reader.read()).value, 'X');
  await sleep(10);
  assert.ok(pulled < 10, String(pulled));
  await reader.cancel('enough');
  await sleep(10);
  assert.strictEqual(cancelled, 'enough');
});

test('a write that waits ends with the stream', async () => {
  const boom = new Error('boom');
  const ends = {
    cancel: ({ readable }) => readable.cancel(boom),
    error: ({ controller }) => controller.error(boom),
  };
  for (const [name, end] of Object.entries(ends)) {
    const seen = [];
    let controller;
    const { readable, writable } = new TransformStream({ ...upper(seen), start(c) { controller = c; } });
    const writer = writable.getWriter();
    writer.closed.catch(() => {});
    const writes = [writer.write('a'), writer.write('b')];
    await sleep(2);
    end({ readable, controller });
    assert.deepStrictEqual(await states(writes), [boom, boom], name);
    assert.deepStrictEqual(seen, [], name);
  }
  let controller;
  const { writable } = new TransformStream({ start(c) { controller = c; } });
  const writer = writable.getWriter();
  writer.closed.catch(() => {});
  const write = writer.write('a');
  await sleep(2);
  controller.terminate();
  assert.strictEqual((await states([write]))[0].code, 'ERR_INVALID_STATE');
});
