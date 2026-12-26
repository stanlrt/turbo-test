// What a stream has to send goes out before the immediates of the turn. (Passes in Node.)
const test = globalThis.test || require('node:test');
const assert = require('node:assert');
const { spawn } = require('node:child_process');
const fs = require('node:fs');
const http = require('node:http');
const net = require('node:net');

const pause = (ms) => new Promise((done) => { setTimeout(done, ms); });
/** Where a program can be when it ends a stream. */
const places = {
  'a timer': (then) => setTimeout(then, 5),
  'an immediate': (then) => setImmediate(then),
  'a file callback': (then) => fs.stat('.', then),
  'a file promise': (then) => fs.promises.stat('.').then(then),
  'the exit of a child': (then) => spawn('true').on('exit', then),
  'data of a socket': (then) => {
    const server = net.createServer((socket) => socket.end('x')).listen(0, () => {
      net.connect(server.address().port).once('data', () => { server.close(); then(); });
    });
  },
};
const childInput = async () => {
  const child = spawn('cat', { stdio: ['pipe', 'ignore', 'ignore'] });
  await pause(5);
  return child.stdin;
};
const connection = () => new Promise((done) => {
  // (a server that closes before it has accepted the connection can reset it)
  const server = net.createServer((socket) => { server.close(); socket.resume(); }).listen(0, () => {
    const socket = net.connect(server.address().port, () => setTimeout(done, 5, socket));
  });
});
const endsFirst = (stream, before) => new Promise((done) => {
  let isFinished = false;
  stream.on('finish', () => { isFinished = true; });
  before();
  stream.end();
  setImmediate(() => done(isFinished));
});

for (const [place, go] of Object.entries(places)) {
  test(`an end from ${place} comes before the next immediate`, async () => {
    for (const open of [childInput, connection]) {
      const stream = await open();
      assert.strictEqual(await new Promise((done) => { go(() => endsFirst(stream, () => {}).then(done)); }), true);
    }
  });
}

test('a write to a child goes out with the end that follows it', async () => {
  const stream = await childInput();
  assert.strictEqual(await new Promise((done) => { fs.stat('.', () => endsFirst(stream, () => stream.write('x')).then(done)); }), true);
});

test('an immediate that was set before stays before the end that another one makes', async () => {
  const stream = await childInput();
  const order = [];
  stream.on('finish', () => order.push('finish'));
  setImmediate(() => { stream.end(); setImmediate(() => order.push('next')); });
  setImmediate(() => order.push('same turn'));
  await pause(30);
  assert.deepStrictEqual(order, ['same turn', 'finish', 'next']);
});

test('a chain of ends does not hold up an immediate', async () => {
  const streams = await Promise.all(Array.from({ length: 25 }, childInput));
  let ended = 0;
  streams.forEach((stream, at) => stream.on('finish', () => { ended += 1; streams[at + 1]?.end(); }));
  const before = await new Promise((done) => { fs.stat('.', () => { streams[0].end(); setImmediate(() => done(ended)); }); });
  assert.ok(before > 0);
  assert.ok(before < 25);
});

test('an HTTP client whose end goes out with its request gets the answer', async () => {
  const server = http.createServer((request, response) => { setImmediate(() => response.end('done')); });
  await new Promise((done) => { server.listen(0, '127.0.0.1', done); });
  const ask = (send) => new Promise((done) => {
    let text = '';
    const socket = net.connect(server.address().port, '127.0.0.1', () => send(socket));
    socket.on('data', (chunk) => { text += chunk; }).on('close', () => done(text.includes('done')));
  });
  const request = 'GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n';
  for (let round = 0; round < 5; round += 1) {
    assert.strictEqual(await ask((socket) => socket.end(request)), true);
    assert.strictEqual(await ask((socket) => { socket.write(request); setImmediate(() => socket.end()); }), true);
  }
  server.close();
});
