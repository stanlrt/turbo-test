// Queuing strategies of web streams, for this runner and for `node --test`.
const assert = require('node:assert');
const util = require('node:util');
const test = globalThis.test ?? require('node:test').test;

const newer = (globalThis.__ttNodeFeatures ?? Number(process.versions.node.split('.')[0])) >= 24;
const sleep = (ms) => new Promise((resolve) => { setTimeout(resolve, ms); });
const rejection = (promise) => promise.then(() => 'resolved', (error) => error);
const readableWith = (strategy, source = {}) => {
  let controller;
  const stream = new ReadableStream({ ...source, start(c) { controller = c; } }, strategy);
  return { stream, controller };
};
const invalid = (kind, received) => ({ name: 'RangeError', code: 'ERR_INVALID_ARG_VALUE', message: `The ${kind} is invalid. Received ${received}` });
const wrongType = (what, received) => ({ name: 'TypeError', code: 'ERR_INVALID_ARG_TYPE', message: `The ${what}. Received ${received}` });

test('the strategy classes', () => {
  for (const [Strategy, chunk, size] of [[CountQueuingStrategy, 'abc', 1], [ByteLengthQueuingStrategy, new Uint8Array(5), 5]]) {
    const { name } = Strategy;
    const strategy = new Strategy({ highWaterMark: '3' });
    assert.strictEqual(strategy.highWaterMark, 3);
    assert.strictEqual(strategy.size(chunk), size);
    assert.strictEqual(strategy.size, new Strategy({ highWaterMark: 1 }).size);
    assert.throws(() => new strategy.size(chunk), TypeError);
    assert.strictEqual(util.inspect(strategy), `${name} { highWaterMark: 3 }`);
    assert.strictEqual(Object.prototype.toString.call(strategy), `[object ${name}]`);
    assert.deepStrictEqual(Object.keys(Strategy.prototype), ['highWaterMark', 'size']);
    assert.strictEqual(Object.getOwnPropertyDescriptor(globalThis, name).enumerable, false);
    assert.throws(() => Object.getOwnPropertyDescriptor(Strategy.prototype, 'size').get.call({}), TypeError);
    for (const [init, received] of [[undefined, 'undefined'], [null, 'null'], [1n, 'type bigint (1n)'], [[], 'an instance of Array'], [() => {}, 'function ']]) {
      assert.throws(() => new Strategy(init), wrongType('"init" argument must be of type object', received));
    }
    assert.throws(() => new Strategy({}), { name: 'TypeError', code: 'ERR_MISSING_OPTION', message: 'init.highWaterMark is required' });
  }
});

test('highWaterMark is converted and checked', () => {
  const wrong = [[NaN, 'NaN'], [-1, '-1'], ['x', newer ? "'x'" : 'NaN']];
  for (const [given, taken] of [['3', 3], [null, 0], [0, 0], [Infinity, Infinity], [undefined, 1]]) {
    assert.strictEqual(readableWith({ highWaterMark: given }).controller.desiredSize, taken);
    assert.strictEqual(new WritableStream({}, { highWaterMark: given }).getWriter().desiredSize, taken);
  }
  for (const Stream of [ReadableStream, WritableStream]) {
    for (const [given, received] of wrong) assert.throws(() => new Stream({}, { highWaterMark: given }), invalid("property 'strategy.highWaterMark'", received));
    assert.throws(() => new Stream({}, { size: 3 }), wrongType('"strategy.size" property must be of type function', 'type number (3)'));
    assert.throws(() => new Stream({}, { size: null }), wrongType('"strategy.size" property must be of type function', 'null'));
    assert.throws(() => new Stream({}, 5), wrongType('"strategy" argument must be of type object', 'type number (5)'));
    assert.ok(new Stream({}, null));
  }
  assert.throws(() => new TransformStream({}, 5), wrongType('"writableStrategy" argument must be of type object', 'type number (5)'));
  assert.throws(() => new TransformStream({}, {}, 'x'), wrongType('"readableStrategy" argument must be of type object', "type string ('x')"));
});

test('the size of the chunks sets desiredSize', async () => {
  const { stream, controller } = readableWith(new ByteLengthQueuingStrategy({ highWaterMark: 16 }));
  controller.enqueue(new Uint8Array(10));
  assert.strictEqual(controller.desiredSize, 6);
  controller.enqueue(new Uint8Array(10));
  assert.strictEqual(controller.desiredSize, -4);
  const reader = stream.getReader();
  await reader.read();
  assert.strictEqual(controller.desiredSize, 6);
  await reader.read();
  const waiting = reader.read();
  controller.enqueue(new Uint8Array(20));
  await waiting;
  assert.strictEqual(controller.desiredSize, 16);
  let pulls = 0;
  const pull = (c) => { pulls++; c.enqueue(new Uint8Array(4)); };
  new ReadableStream({ pull }, new ByteLengthQueuingStrategy({ highWaterMark: 10 }));
  await sleep(10);
  assert.strictEqual(pulls, 3);
});

test('a size() that fails or gives no size errors the stream', async () => {
  const boom = new Error('boom');
  const cases = [
    [() => { throw boom; }, (error) => error === boom],
    [() => -1, invalid("argument 'size'", '-1')],
    [() => Infinity, invalid("argument 'size'", 'Infinity')],
    [() => undefined, invalid("argument 'size'", newer ? 'undefined' : 'NaN')],
    [() => 2n, TypeError],
  ];
  for (const [size, expected] of cases) {
    const { stream, controller } = readableWith({ highWaterMark: 5, size });
    assert.throws(() => controller.enqueue(1), expected);
    await assert.rejects(stream.getReader().read(), expected);
    const writer = new WritableStream({}, { highWaterMark: 5, size }).getWriter();
    writer.closed.catch(() => {});
    writer.ready.catch(() => {});
    await assert.rejects(writer.write(1), expected);
    await assert.rejects(writer.ready, expected);
  }
});

test('a long value in a message is cut', () => {
  const long = 'x'.repeat(300);
  const received = newer ? `'${'x'.repeat(127)}...` : 'NaN';
  for (const Stream of [ReadableStream, WritableStream]) assert.throws(() => new Stream({}, { highWaterMark: long }), invalid("property 'strategy.highWaterMark'", received));
  const { controller } = readableWith({ size: () => long });
  assert.throws(() => controller.enqueue(1), invalid("argument 'size'", received));
});

test('a size() that throws ends the writes that wait', async () => {
  const boom = new Error('boom');
  const failing = { highWaterMark: 5, size(chunk) { if (chunk === 'bad') throw boom; return 1; } };
  const transform = () => {
    const seen = [];
    const stream = new TransformStream({ transform(chunk, c) { seen.push(chunk); c.enqueue(chunk); } }, failing);
    const writer = stream.writable.getWriter();
    writer.closed.catch(() => {});
    writer.ready.catch(() => {});
    return { readable: stream.readable, writer, seen };
  };
  const soon = (promise) => Promise.race([rejection(promise), sleep(200).then(() => 'waits')]);
  const at = transform();
  const writes = ['a', 'b', 'bad'].map((chunk) => at.writer.write(chunk));
  for (const write of writes) assert.strictEqual(await soon(write), boom);
  assert.deepStrictEqual(at.seen, []);
  // A write that has begun ends with the next read, and its chunk is not transformed.
  const later = transform();
  const begun = ['a', 'b'].map((chunk) => later.writer.write(chunk));
  for (const write of begun) write.catch(() => {});
  await sleep(5);
  assert.strictEqual(await soon(later.writer.write('bad')), boom);
  later.readable.getReader().read().catch(() => {});
  for (const write of begun) assert.strictEqual(await soon(write), boom);
  assert.deepStrictEqual(later.seen, []);
  // A sink gets no chunk after the failure.
  const got = [];
  let release;
  const writer = new WritableStream({ write(chunk) { got.push(chunk); return new Promise((resolve) => { release = resolve; }); } }, failing).getWriter();
  writer.closed.catch(() => {});
  writer.ready.catch(() => {});
  const [first, second] = ['a', 'b'].map((chunk) => rejection(writer.write(chunk)));
  await sleep(5);
  assert.strictEqual(await soon(writer.write('bad')), boom);
  release();
  assert.strictEqual(await first, 'resolved');
  assert.strictEqual(await second, boom);
  assert.deepStrictEqual(got, ['a']);
});

test('ready waits while the queue is full', async () => {
  const release = [];
  const sink = { write: () => new Promise((resolve) => { release.push(resolve); }) };
  const writer = new WritableStream(sink, new ByteLengthQueuingStrategy({ highWaterMark: 10 })).getWriter();
  const states = [];
  const look = async () => { states.push([writer.desiredSize, await Promise.race([writer.ready.then(() => 'ready'), sleep(5).then(() => 'waits')])]); };
  await look();
  writer.write(new Uint8Array(4));
  await look();
  writer.write(new Uint8Array(6));
  await look();
  release[0]();
  await sleep(5);
  await look();
  assert.deepStrictEqual(states, [[10, 'ready'], [6, 'ready'], [0, 'waits'], [4, 'ready']]);
});

test('a producer that waits for ready holds no more than highWaterMark', async () => {
  let held = 0;
  let most = 0;
  const writer = new WritableStream({ async write() { await sleep(1); held--; } }, { highWaterMark: 3 }).getWriter();
  for (let i = 0; i < 12; i++) {
    await writer.ready;
    most = Math.max(most, ++held);
    writer.write(i);
  }
  await writer.close();
  assert.deepStrictEqual([held, most], [0, 3]);
});

test('ready ends with the stream', async () => {
  const stuck = { write: () => new Promise(() => {}) };
  const boom = new Error('boom');
  const aborted = new WritableStream(stuck).getWriter();
  aborted.write(1).catch(() => {});
  aborted.closed.catch(() => {});
  const ready = rejection(aborted.ready);
  aborted.abort(boom);
  assert.strictEqual(await ready, boom);
  const closed = new WritableStream({}, { highWaterMark: 0 }).getWriter();
  const waits = rejection(closed.ready);
  await closed.close();
  assert.strictEqual(await waits, 'resolved');
});
