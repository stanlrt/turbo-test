// An open port stays, also when nothing but the port itself knows its listener. (Passes in Node.)
const test = globalThis.it ?? require('node:test').test;
const assert = require('node:assert');
const v8 = require('node:v8');
const vm = require('node:vm');
const { Worker } = require('node:worker_threads');

v8.setFlagsFromString('--expose-gc');
const gc = vm.runInNewContext('gc');
const turn = (ms = 5) => new Promise((done) => { setTimeout(done, ms); });
async function collect() {
  for (let round = 0; round < 4; round += 1) { await turn(); gc(); }
}

/** Echoes from the port that nobody keeps. */
function echo(listen) {
  const { port1, port2 } = new MessageChannel();
  listen(port2);
  port2.unref();
  return port1;
}
const kinds = {
  on: (port) => port.on('message', (text) => port.postMessage(text)),
  onmessage: (port) => { port.onmessage = ({ data }) => port.postMessage(data); },
  addEventListener: (port) => port.addEventListener('message', ({ data }) => port.postMessage(data)),
};
for (const [name, listen] of Object.entries(kinds)) {
  test(`a port that waits with ${name} answers after a collection`, async () => {
    const port = echo(listen);
    await collect();
    for (const text of ['one', 'two']) {
      const answer = new Promise((done) => { port.once('message', done); });
      port.postMessage(text);
      assert.strictEqual(await Promise.race([answer, turn(1000).then(() => 'lost')]), text);
      await collect();
    }
    port.close();
  });
}

test('a port whose peer nobody keeps does not close', async () => {
  const { port1 } = new MessageChannel();
  let isClosed = false;
  port1.on('close', () => { isClosed = true; });
  await collect();
  await turn();
  assert.strictEqual(isClosed, false);
  port1.close();
  await turn(20);
  assert.strictEqual(isClosed, true);
});

test('messages that wait for a listener stay', async () => {
  const { port1, port2 } = new MessageChannel();
  port1.postMessage('early');
  await collect();
  assert.strictEqual(await new Promise((done) => { port2.once('message', done); }), 'early');
  port1.close();
});

test('a worker that only waits on its port stays and answers', async () => {
  const { port1, port2 } = new MessageChannel();
  const code = "require('node:worker_threads').workerData.on('message', function (n) { this.postMessage(n + 1); })";
  const worker = new Worker(code, { eval: true, workerData: port2, transferList: [port2] });
  const failed = new Promise((done, fail) => { worker.on('error', fail).on('exit', (code) => fail(new Error(`exit ${code}`))); });
  const answer = new Promise((done) => { port1.once('message', done); });
  await turn(100);
  port1.postMessage(1);
  assert.strictEqual(await Promise.race([answer, failed]), 2);
  failed.catch(() => {});
  await worker.terminate();
});
