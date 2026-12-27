// Clients that end their side of the connection right after the request. (Passes in Node.)
const test = globalThis.test || require('node:test');
const assert = require('node:assert/strict');
const { spawn } = require('node:child_process');
const http = require('node:http');
const net = require('node:net');

const pause = (ms) => new Promise((done) => { setTimeout(done, ms); });
const get = 'GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n';
const post = 'POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 4\r\n\r\nbody';
const big = 'x'.repeat(2 * 1024 * 1024);

/** A server while `use` runs; its close tells that no connection is left. */
async function serving(answer, use) {
  const seen = [];
  const server = http.createServer((request, response) => {
    seen.push('request');
    request.on('aborted', () => seen.push('aborted')).on('close', () => seen.push('request closed'));
    request.on('error', () => {});
    response.on('finish', () => seen.push('finish')).on('close', () => seen.push('response closed'));
    answer(request, response);
  });
  server.on('clientError', (error, socket) => { seen.push('client error'); socket.destroy(); });
  await new Promise((done) => { server.listen(0, '127.0.0.1', done); });
  const result = await use(server.address().port, seen);
  await new Promise((done) => { server.close(done); });
  return result;
}
/** What a client gets until the connection closes. `send` gets the connected socket. */
const receive = (port, send) => new Promise((done) => {
  const socket = net.connect(port, '127.0.0.1');
  let text = '';
  socket.on('data', (chunk) => { text += chunk; }).on('error', () => {}).on('close', () => done(text));
  send(socket);
});
const program = `
const socket = require('node:net').connect(+process.argv[1], '127.0.0.1');
socket.on('error', () => {}).pipe(process.stdout);
socket.end(process.argv[2]);
`;
const inItsOwnProcess = (port, text) => new Promise((done) => {
  const child = spawn(process.execPath, ['-e', program, String(port), text], { stdio: ['ignore', 'pipe', 'inherit'] });
  let got = '';
  child.stdout.on('data', (chunk) => { got += chunk; });
  child.on('close', () => done(got));
});

const answers = {
  'at once': (request, response) => response.end('done'),
  'after the body': (request, response) => { request.resume().on('end', () => response.end('done')); },
  'in two writes': (request, response) => { response.write('do'); response.end('ne'); },
  'from an immediate': (request, response) => { setImmediate(() => response.end('done')); },
  'with a large body': (request, response) => { request.resume(); response.end(big + 'done'); },
};
for (const [how, answer] of Object.entries(answers)) {
  test(`a client that ends with its request gets an answer ${how}`, () => serving(answer, async (port) => {
    for (const text of [get, post]) {
      const got = [
        await receive(port, (socket) => socket.end(text)),
        await receive(port, (socket) => { socket.write(text); socket.end(); }),
        await receive(port, (socket) => { socket.write(text); setImmediate(() => socket.end()); }),
        await inItsOwnProcess(port, text),
      ];
      for (const one of got) {
        assert.match(one, /^HTTP\/1\.1 200 OK\r\n/);
        assert.ok(one.replace(/\r\n[0-9a-f]+\r\n/g, '').includes('done'));
        assert.ok(how !== 'with a large body' || one.length > big.length);
      }
    }
  }));
}

test('a client that reads late gets all of a large body', () => serving(answers['with a large body'], async (port) => {
  const got = await receive(port, (socket) => {
    socket.end(get);
    socket.pause();
    setTimeout(() => socket.resume(), 60);
  });
  assert.ok(got.length > big.length && got.endsWith('done'));
}));

// Node takes the end as a client that has gone, unless `httpAllowHalfOpen` is set.
for (const [what, leave] of Object.entries({
  'has ended its side': (socket) => socket.end(get),
  'is gone': (socket) => { socket.write(get, () => setTimeout(() => socket.destroy(), 5)); },
})) {
  test(`an answer that comes later finds that the client ${what}`, () => {
    let late;
    return serving((request, response) => {
      late = pause(60).then(() => { response.on('error', () => {}); response.end('late'); });
    }, async (port, seen) => {
      assert.equal(await receive(port, leave), '');
      await late;
      await pause(5);
      assert.deepEqual(seen.sort(), ['aborted', 'request', 'request closed', 'response closed']);
    });
  });
}

test('a request that was read to its end is not aborted', () => serving((request) => request.resume(), async (port, seen) => {
  await receive(port, (socket) => socket.end(post));
  await pause(5);
  assert.deepEqual(seen.sort(), ['request', 'request closed', 'response closed']);
}));

test('a request whose answer is ended twice is not aborted', () => serving((request, response) => {
  response.on('error', () => {});
  response.end('done');
  response.end('again');
}, async (port, seen) => {
  await receive(port, (socket) => socket.end(get));
  await pause(5);
  assert.ok(!seen.includes('aborted'), String(seen));
}));

test('a client that ends without a request is no error', () => serving(() => {}, async (port, seen) => {
  assert.equal(await receive(port, (socket) => socket.end()), '');
  await pause(5);
  assert.deepEqual(seen, []);
}));

test('a request that is cut off is answered when the program has not waited for the rest', () => serving(answers['at once'], async (port) => {
  assert.match(await receive(port, (socket) => socket.end(post.slice(0, -2))), /200 OK/);
}));
