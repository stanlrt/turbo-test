// A worker that shares memory with the test, or has a port from it.
import assert from 'node:assert/strict';
import { once } from 'node:events';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { receiveMessageOnPort } from 'node:worker_threads';
import { MessageChannel, Worker, test } from './open.mjs';

const HEAD = `const { parentPort, workerData, ...threads } = require('node:worker_threads');\n`;
const evaluate = (code, workerData, transferList) => new Worker(HEAD + code, { eval: true, workerData, transferList });
const memory = () => new Int32Array(new SharedArrayBuffer(16));
const next = async (from, event = 'message') => (await once(from, event))[0];
const local = (name) => path.join(path.dirname(fileURLToPath(import.meta.url)), name);

test('the test waits in Atomics.wait for what the worker writes', async () => {
  const cells = memory();
  const worker = evaluate(`workerData[1] = 42; Atomics.store(workerData, 0, 1); Atomics.notify(workerData, 0);`, cells);
  assert.notEqual(Atomics.wait(cells, 0, 0, 20000), 'timed-out');
  assert.equal(cells[1], 42);
  assert.equal(await worker.ended, 0);
});
test('the worker waits in Atomics.wait for the test', async () => {
  const cells = memory();
  const worker = evaluate(`parentPort.postMessage('waits'); parentPort.postMessage(Atomics.wait(workerData, 0, 0, 20000));`, cells);
  assert.equal(await next(worker), 'waits');
  const answer = next(worker);
  for (let tries = 0; tries < 10000 && Atomics.notify(cells, 0) === 0; tries++) await new Promise((resolve) => setTimeout(resolve, 1));
  assert.equal(await answer, 'ok');
  assert.equal(await worker.ended, 0);
});
test('Atomics.waitAsync hears of a notify in the worker', async () => {
  const cells = memory();
  const { value } = Atomics.waitAsync(cells, 0, 0, 20000);
  const worker = evaluate(`setTimeout(() => Atomics.notify(workerData, 0), 5);`, cells);
  assert.equal(await value, 'ok');
  assert.equal(await worker.ended, 0);
});
for (const entry of ['answer.cjs', 'answer.mjs']) {
  test(`synchronous calls into ${entry}: Atomics.wait and receiveMessageOnPort`, async () => {
    const { port1, port2 } = new MessageChannel();
    const cells = memory();
    const worker = new Worker(local(entry), { workerData: { cells, port: port2 }, transferList: [port2], execArgv: [] });
    worker.unref();
    for (let id = 1; id <= 200; id++) {
      worker.postMessage({ id, text: `t${id}` });
      // We can observe the previous store before its notify. That notify
      // can then wake this wait, before the worker has posted this reply.
      const deadline = performance.now() + 20000;
      do {
        assert.notEqual(Atomics.wait(cells, 0, id - 1, deadline - performance.now()), 'timed-out');
      } while (Atomics.load(cells, 0) === id - 1);
      assert.equal(Atomics.load(cells, 0), id);
      assert.deepEqual(receiveMessageOnPort(port1), { message: { id, text: `T${id}` } });
    }
    assert.equal(receiveMessageOnPort(port1), undefined);
    assert.equal(await worker.terminate(), 1);
  });
}

test('messages go both ways through a port, those from before the transfer first', async () => {
  const { port1, port2 } = new MessageChannel();
  port1.postMessage('early 1'); port1.postMessage('early 2');
  const worker = evaluate(`workerData.on('message', (value) => workerData.postMessage('got ' + value));`, port2, [port2]);
  port1.postMessage('late');
  const heard = [];
  await new Promise((resolve) => port1.on('message', (value) => { heard.push(value); if (heard.length === 3) resolve(); }));
  assert.deepEqual(heard, ['got early 1', 'got early 2', 'got late']);
  port1.close();
  assert.equal(await worker.ended, 0);
});
test('a port that one side closes closes for the other, after its last message', async () => {
  const { port1, port2 } = new MessageChannel();
  const worker = evaluate(`workerData.postMessage('last'); workerData.close(); setInterval(() => {}, 1000);`, port2, [port2]);
  const heard = [];
  port1.on('message', (value) => heard.push(value));
  await once(port1, 'close');
  assert.deepEqual(heard, ['last']);
  await worker.terminate();
});
test('the end of a worker closes its ports', async () => {
  for (const code of ['', 'process.exit(0)', `setInterval(() => {}, 1000);`]) {
    const { port1, port2 } = new MessageChannel();
    const worker = evaluate(code, port2, [port2]);
    const closed = once(port1, 'close');
    port1.on('message', () => {});
    if (code.startsWith('setInterval')) { await once(worker, 'online'); worker.terminate(); }
    await closed;
  }
});
test('two workers talk to each other', async () => {
  const { port1, port2 } = new MessageChannel();
  const one = evaluate(`workerData.on('message', (value) => { parentPort.postMessage(value); workerData.close(); });`, port1, [port1]);
  const two = evaluate(`workerData.postMessage('from two');`, port2, [port2]);
  assert.equal(await next(one), 'from two');
  assert.deepEqual([await one.ended, await two.ended], [0, 0]);
});
test('a port and memory in later messages, and a port that comes back', async () => {
  const worker = evaluate(`parentPort.on('message', ({ port, cells }) => { cells[0] = 5; port.postMessage('in between'); parentPort.postMessage({ port, cells }, [port]); parentPort.close(); });`, memory());
  const { port1, port2 } = new MessageChannel();
  const cells = memory();
  port1.postMessage('sent');
  worker.postMessage({ port: port2, cells }, [port2]);
  const { port, cells: same } = await next(worker);
  assert.equal(cells[0], 5);
  same[1] = 6;
  assert.equal(cells[1], 6);
  assert.deepEqual([receiveMessageOnPort(port).message, receiveMessageOnPort(port1).message], ['sent', 'in between']);
  port.postMessage('home');
  assert.equal(receiveMessageOnPort(port1).message, 'home');
  port1.close();
  await once(port, 'close');
});
test('a port in a message through a port, with a value of every kind', async () => {
  const { port1, port2 } = new MessageChannel();
  const inner = new MessageChannel();
  const worker = evaluate(`workerData.once('message', ({ port, map, bytes, big }) => { port.postMessage([map.get('a'), bytes.length, big]); port.close(); });`, port2, [port2]);
  const bytes = new Uint8Array([1, 2, 3]);
  port1.postMessage({ port: inner.port1, map: new Map([['a', new Date(5)]]), bytes, big: 7n }, [inner.port1, bytes.buffer]);
  assert.equal(bytes.length, 0);
  assert.deepEqual(await next(inner.port2), [new Date(5), 3, 7n]);
  port1.close();
  await worker.terminate();
});
test('WebAssembly memory that is shared', async () => {
  const wasm = new WebAssembly.Memory({ initial: 1, maximum: 2, shared: true });
  const worker = evaluate(`new Int32Array(workerData.buffer)[3] = 9;`, wasm);
  assert.equal(await worker.ended, 0);
  assert.equal(new Int32Array(wasm.buffer)[3], 9);
});
test('what is transferred must be in the list, and once', () => {
  const { port1 } = new MessageChannel();
  assert.throws(() => evaluate('', { port1 }), (error) => error.name === 'TypeError' || error.name === 'DataCloneError');
  assert.throws(() => evaluate('', port1, [port1, port1]), { name: 'DataCloneError' });
  port1.postMessage('still usable');
  port1.close();
});

test('an error that nobody handles reaches the error event with its class and properties', async () => {
  for (const code of [
    `throw Object.assign(new RangeError('broken'), { code: 'E_MINE', cause: new Error('why') });`,
    `setTimeout(() => { throw Object.assign(new RangeError('broken'), { code: 'E_MINE', cause: new Error('why') }); }, 1);`,
    `Promise.reject(Object.assign(new RangeError('broken'), { code: 'E_MINE', cause: new Error('why') }));`,
    `require('node:events').prototype.emit.call(new (require('node:events'))(), 'error', Object.assign(new RangeError('broken'), { code: 'E_MINE', cause: new Error('why') }));`,
  ]) {
    const worker = evaluate(`setInterval(() => {}, 1000);\n${code}`, memory());
      const error = await next(worker, 'error');
    assert.ok(error instanceof RangeError);
    assert.deepEqual([error.message, error.code, error.cause.message], ['broken', 'E_MINE', 'why']);
    assert.equal(await worker.ended, 1);
  }
});
test('an entry that does not exist, and a module that fails', async () => {
  for (const [entry, part] of [['./no-such-worker.cjs', 'no-such-worker'], ['./no-such-worker.mjs', 'no-such-worker'], [local('fails.mjs'), 'module broken']]) {
    const worker = new Worker(entry, { workerData: memory() });
      assert.ok((await next(worker, 'error')).message.includes(part));
    assert.equal(await worker.ended, 1);
  }
});
test('a top-level await that never settles ends the worker with 13', async () => {
  const worker = new Worker(local('stuck.mjs'), { workerData: memory() });
  assert.equal(await worker.ended, 13);
});
test('a worker that needs too much memory', async () => {
  const worker = new Worker(`const all = []; for (;;) all.push(new Array(10000).fill(Math.random()));`, { eval: true, workerData: memory(), resourceLimits: { maxOldGenerationSizeMb: 32 } });
  assert.equal((await next(worker, 'error')).code, 'ERR_WORKER_OUT_OF_MEMORY');
  assert.equal(await worker.ended, 1);
});
test('an error that is none, and a rejection with one', async () => {
  const wrapped = (text) => `ERR_UNHANDLED_REJECTION The promise rejected with the reason "${text}".`;
  for (const [code, expected] of [
    ['throw null;', null], ['throw undefined;', undefined], [`throw 'text';`, 'text'],
    ['Promise.reject(null);', wrapped('null')], [`Promise.reject('text');`, wrapped('text')], ['Promise.reject({ a: 1 });', wrapped('#<Object>')],
  ]) {
    const error = await next(evaluate(code, memory()), 'error');
    assert.equal(error instanceof Error ? `${error.code} ${error.message.slice(error.message.indexOf('The promise rejected'))}` : error, expected);
  }
});
test('an error that a listener handles is not printed', async () => {
  const worker = new Worker(`process.on('uncaughtException', () => {}); setTimeout(() => { throw new Error('handled'); }, 1);`, { eval: true, workerData: memory(), stderr: true });
  let text = '';
  worker.stderr.on('data', (chunk) => { text += chunk; });
  assert.equal(await worker.ended, 0);
  assert.equal(text, '');
});

test('all messages of a burst arrive, in their order', async () => {
  const worker = evaluate(`for (let i = 0; i < 5000; i++) parentPort.postMessage(i);`, memory());
  const heard = [];
  worker.on('message', (value) => heard.push(value));
  assert.equal(await worker.ended, 0);
  assert.deepEqual(heard, Array.from({ length: 5000 }, (_, at) => at));
});

test('import() in the code of a worker', async () => {
  const folder = JSON.stringify(new URL('.', import.meta.url).href);
  const worker = evaluate(`(async () => {
    const { readFileSync } = await import('node:fs');
    const { upper } = await import(new URL('upper.cjs', ${folder}));
    const { main } = await import(new URL('main.mjs', ${folder}));
    const missing = await import('./no-such-module.mjs').catch((error) => error.code);
    parentPort.postMessage([typeof readFileSync, upper('a'), main, missing]);
  })();`, memory());
  assert.deepEqual(await next(worker), ['function', 'A', false, 'ERR_MODULE_NOT_FOUND']);
});
test('which module is the main one', async () => {
  const say = async (entry) => next(new Worker(local(entry), { workerData: memory() }));
  assert.deepEqual(await say('main.cjs'), ['.', true, true, false, true]);
  assert.equal(await say('main.mjs'), true);
});
test('the names of the test framework are not there', async () => {
  const worker = evaluate(`parentPort.postMessage(['it', 'describe', 'test', 'expect', 'beforeEach', 'vi'].filter((name) => typeof globalThis[name] !== 'undefined'));`, memory());
  assert.deepEqual(await next(worker), []);
});
test('a worker does not change what belongs to the process', async () => {
  const before = process.umask();
  const worker = evaluate(`const refused = (run) => { try { run(); return 'done'; } catch (error) { return error.code + ' ' + error.message; } };
    parentPort.postMessage([process.umask(), refused(() => process.umask(0o777)), refused(() => process.chdir('/')), refused(() => process.setuid(0)), refused(() => process.setgroups([]))]);`, memory());
  const refusal = (what) => `ERR_WORKER_UNSUPPORTED_OPERATION ${what} is not supported in workers`;
  assert.deepEqual(await next(worker), [before, refusal('Setting process.umask()'), refusal('process.chdir()'), refusal('process.setuid()'), refusal('process.setgroups()')]);
  assert.equal(process.umask(), before);
});
test('the arguments of a worker whose entry is a path, a URL or its code', async () => {
  const say = async (entry, options) => next(new Worker(entry, { workerData: memory(), ...options }));
  const expected = [[local('argv.cjs'), 'a'], []];
  for (const entry of [local('argv.cjs'), new URL('./argv.cjs', import.meta.url)]) assert.deepEqual(await say(entry, { argv: ['a'], execArgv: [] }), expected);
  assert.deepEqual(await say(local('argv.cjs'), { execArgv: ['--no-warnings'] }), [[local('argv.cjs')], ['--no-warnings']]);
  assert.deepEqual(await say(`require('node:worker_threads').parentPort.postMessage(process.argv.slice(1));`, { eval: true }), ['[worker eval]']);
  assert.deepEqual(await say(new URL(`data:text/javascript,import { parentPort } from 'node:worker_threads'; parentPort.postMessage(process.argv.slice(1));`)), []);
});
test('--no-warnings: a warning is an event, and is not printed', async () => {
  const worker = new Worker(`process.on('warning', (warning) => require('node:worker_threads').parentPort.postMessage(warning.message)); process.emitWarning('careful');`,
    { eval: true, workerData: memory(), execArgv: ['--no-warnings'], stderr: true });
  let text = '';
  worker.stderr.on('data', (chunk) => { text += chunk; });
  assert.equal(await next(worker), 'careful');
  await worker.ended;
  assert.equal(text, '');
});
test('empty flags say nothing', async () => {
  const worker = new Worker(`require('node:worker_threads').parentPort.postMessage(process.execArgv);`, { eval: true, workerData: memory(), execArgv: [''] });
  assert.deepEqual(await next(worker), []);
});
test('its environment, arguments, output and input', async () => {
  const code = `process.env.CHANGED = 'there'; process.stdin.on('data', (chunk) => console.log(process.env.OWN + process.argv.slice(2) + chunk));`;
  const worker = new Worker(code, { eval: true, workerData: memory(), env: { OWN: 'own ' }, argv: ['a', 'b'], stdin: true, stdout: true });
  worker.stdin.end(' in');
  let text = '';
  worker.stdout.on('data', (chunk) => { text += chunk; });
  await worker.ended;
  assert.equal(text, 'own a,b in\n');
  assert.equal(process.env.CHANGED, undefined);
});
test('terminate ends a synchronous child process', async () => {
  const worker = evaluate(`parentPort.postMessage('up'); require('node:child_process').spawnSync('sleep', ['1']);`, memory());
  assert.equal(await next(worker), 'up');
  assert.equal(await worker.terminate(), 1);
});
