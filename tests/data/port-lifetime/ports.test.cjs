// An open port stays, also when nothing but the port itself knows its listener. (Passes in Node with
// --expose-gc.)
const test = globalThis.test || require('node:test');
const assert = require('node:assert/strict');

const turn = (ms = 5) => new Promise((done) => { setTimeout(done, ms); });
async function collect() {
  assert.equal(typeof gc, 'function');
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
  addEventListener: (port) => {
    port.addEventListener('message', ({ data }) => port.postMessage(data));
    port.start();
  },
};
for (const [name, listen] of Object.entries(kinds)) {
  test(`a port that waits with ${name} answers after a collection`, async () => {
    const port = echo(listen);
    await collect();
    for (const text of ['one', 'two']) {
      const answer = new Promise((done) => { port.once('message', done); });
      port.postMessage(text);
      assert.equal(await Promise.race([answer, turn(1000).then(() => 'lost')]), text);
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
  assert.equal(isClosed, false);
  port1.close();
  await turn(20);
  assert.equal(isClosed, true);
});

test('messages that wait for a listener stay', async () => {
  const { port1, port2 } = new MessageChannel();
  port1.postMessage('early');
  await collect();
  assert.equal(await new Promise((done) => { port2.once('message', done); }), 'early');
  port1.close();
});

test('a port whose peer has closed is given back after its last message', async () => {
  let heard = 0;
  function leave(text) {
    const { port1, port2 } = new MessageChannel();
    port2.on('message', () => { heard += 1; });
    if (text) port1.postMessage(text);
    port1.close();
    return new WeakRef(port2);
  }
  const refs = [leave(), leave('last')];
  await turn(20);
  await collect();
  assert.equal(heard, 1);
  assert.deepEqual(refs.map((ref) => ref.deref()), [undefined, undefined]);
});
