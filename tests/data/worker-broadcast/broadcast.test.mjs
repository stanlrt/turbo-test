import assert from 'node:assert/strict';
import { createSecretKey } from 'node:crypto';
import { once } from 'node:events';
import { BroadcastChannel, Worker } from 'node:worker_threads';

const test = globalThis.it ?? (await import('node:test')).test;
const HEAD = "const { BroadcastChannel, parentPort, workerData, ...threads } = require('node:worker_threads');\n";
// A worker in a process of its own here, and one on a thread of the test process.
const apart = (code) => new Worker(HEAD + code, { eval: true });
const beside = (code) => new Worker(HEAD + code, { eval: true, workerData: new Int32Array(new SharedArrayBuffer(8)) });
const kinds = { apart, beside };
const next = async (target, event = 'message') => (await once(target, event))[0];
const heard = (channel) => new Promise((resolve) => channel.addEventListener('message', (event) => resolve(event.data), { once: true }));
// Says everything that it hears on `name`, and broadcasts what it is told.
const echo = (name) => `const channel = new BroadcastChannel('${name}');
  channel.onmessage = ({ data, type, target }) => parentPort.postMessage(['heard', data, type, target === channel]);
  parentPort.on('message', (value) => channel.postMessage(value));
  parentPort.postMessage('ready');`;

for (const [kind, start] of Object.entries(kinds)) {
  test(`${kind}: a message goes to a worker and back`, async () => {
    const worker = start(echo(`there ${kind}`));
    const channel = new BroadcastChannel(`there ${kind}`);
    assert.equal(await next(worker), 'ready');
    channel.postMessage({ map: new Map([[1, 2n]]), key: 'é' });
    assert.deepEqual(await next(worker), ['heard', { map: new Map([[1, 2n]]), key: 'é' }, 'message', true]);
    const back = heard(channel);
    worker.postMessage([new Date(5), undefined]);
    assert.deepEqual(await back, [new Date(5), undefined]);
    channel.close();
    await worker.terminate();
  });

  test(`${kind}: every message arrives once and in order, the last before its channel closes`, async () => {
    const worker = start(`const got = [];
      new BroadcastChannel('order').onmessage = ({ data }) => { got.push(data); if (data === 'end') parentPort.postMessage(got); };
      parentPort.on('message', () => {});
      parentPort.postMessage('ready');`);
    await next(worker);
    const [one, same] = [new BroadcastChannel('order'), new BroadcastChannel('order')];
    const local = [];
    one.onmessage = ({ data }) => local.push(['one', data]);
    same.onmessage = ({ data }) => local.push(['same', data]);
    for (let index = 0; index < 50; index++) one.postMessage(index);
    one.postMessage('end');
    one.close();
    assert.deepEqual(await next(worker), [...Array(50).keys(), 'end']);
    assert.deepEqual(local, [...Array(50).keys(), 'end'].map((data) => ['same', data]));
    same.close();
    await worker.terminate();
  });

  test(`${kind}: what a worker broadcasts last comes before its end`, async () => {
    const channel = new BroadcastChannel('last');
    const got = [];
    channel.onmessage = ({ data }) => got.push(data);
    const worker = start("const c = new BroadcastChannel('last'); c.postMessage(1); c.postMessage(2); c.close();");
    assert.equal(await next(worker, 'exit'), 0);
    assert.deepEqual(got, [1, 2]);
    channel.close();
  });

  test(`${kind}: a channel keeps its worker alive until it is closed or unreferenced`, async () => {
    const channel = new BroadcastChannel('life');
    const worker = start("const c = new BroadcastChannel('life'); c.onmessage = () => c.close(); parentPort.postMessage('ready');");
    await next(worker);
    let ended = false;
    worker.once('exit', () => { ended = true; });
    await new Promise((resolve) => setTimeout(resolve, 100));
    assert.equal(ended, false);
    channel.postMessage('go');
    await next(worker, 'exit');
    assert.equal(await next(start("new BroadcastChannel('life').unref()"), 'exit'), 0);
    channel.close();
  });

  test(`${kind}: a worker that is unreferenced is heard`, async () => {
    const channel = new BroadcastChannel('loose');
    const message = heard(channel);
    const worker = start("new BroadcastChannel('loose').postMessage('hello'); setInterval(() => {}, 1000);");
    worker.unref();
    assert.equal(await message, 'hello');
    channel.close();
    await worker.terminate();
  });
}

test('a worker hears another one, and nothing under another name', async () => {
  const channel = new BroadcastChannel('all');
  const workers = [apart(echo('all')), apart(echo('all')), beside(echo('all')), apart(echo('others'))];
  const got = workers.map(() => []);
  workers.forEach((worker, index) => worker.on('message', (value) => got[index].push(value[1])));
  await Promise.all(workers.map((worker) => next(worker)));
  got.forEach((list) => { list.length = 0; });
  for (const [from, worker] of workers.slice(0, 3).entries()) {
    const here = heard(channel);
    const there = workers.slice(0, 3).filter((other) => other !== worker).map((other) => next(other));
    worker.postMessage(from);
    assert.equal(await here, from);
    await Promise.all(there);
  }
  assert.deepEqual(got, [[1, 2], [0, 2], [0, 1], []]);
  channel.close();
  await Promise.all(workers.map((worker) => worker.terminate()));
});

test('workers on both kinds of place hear each other without a channel of the test', async () => {
  const [one, two] = [beside(echo('between')), apart(echo('between'))];
  await Promise.all([next(one), next(two)]);
  const there = next(one);
  two.postMessage('from the process');
  assert.deepEqual(await there, ['heard', 'from the process', 'message', true]);
  const back = next(two);
  one.postMessage('from the thread');
  assert.deepEqual(await back, ['heard', 'from the thread', 'message', true]);
  await Promise.all([one.terminate(), two.terminate()]);
});

test('objects of Node arrive as what they are, and shared memory is shared on a thread', async () => {
  const channel = new BroadcastChannel('objects');
  const worker = apart(`new BroadcastChannel('objects').onmessage = async ({ data }) => parentPort.postMessage([data.key.export().toString(), await data.blob.text()]);
    parentPort.on('message', () => {}); parentPort.postMessage('ready');`);
  await next(worker);
  const answer = next(worker);
  channel.postMessage({ key: createSecretKey(Buffer.from('secret')), blob: new Blob(['blob']) });
  assert.deepEqual(await answer, ['secret', 'blob']);
  await worker.terminate();
  const thread = beside("new BroadcastChannel('objects').onmessage = ({ data }) => { Atomics.store(data, 0, 7); parentPort.postMessage('stored'); }; parentPort.on('message', () => {}); parentPort.postMessage('ready');");
  await next(thread);
  const cells = new Int32Array(new SharedArrayBuffer(4));
  const stored = next(thread);
  channel.postMessage(cells);
  await stored;
  assert.equal(cells[0], 7);
  await thread.terminate();
  for (const start of [apart, beside]) {
    const back = heard(channel);
    const sender = start("new BroadcastChannel('objects').postMessage(new Blob(['from a worker'])); setInterval(() => {}, 1000);");
    assert.equal(await (await back).text(), 'from a worker');
    await sender.terminate();
  }
  channel.close();
});

test('what cannot be cloned reaches nobody', async () => {
  const worker = apart(echo('refused'));
  await next(worker);
  const channel = new BroadcastChannel('refused');
  assert.throws(() => channel.postMessage(() => {}), { name: 'DataCloneError' });
  channel.postMessage('after');
  assert.deepEqual(await next(worker), ['heard', 'after', 'message', true]);
  channel.close();
  assert.throws(() => channel.postMessage(1), { name: 'InvalidStateError' });
  await worker.terminate();
});
