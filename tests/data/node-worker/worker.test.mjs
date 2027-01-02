import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import crypto from 'node:crypto';
import { once } from 'node:events';
import { BlockList } from 'node:net';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { MessageChannel, SHARE_ENV, Worker, setEnvironmentData } from 'node:worker_threads';

const test = globalThis.it ?? (await import('node:test')).test;
const here = path.dirname(fileURLToPath(import.meta.url));
const local = (name) => path.join(here, name);
const evaluate = (code, options) => new Worker(`const { parentPort, workerData, ...threads } = require('node:worker_threads');\n${code}`, { eval: true, ...options });
const next = async (worker, event = 'message') => (await once(worker, event))[0];

test('a message goes to an eval worker and back; terminate resolves with the exit code', async () => {
  const worker = evaluate("parentPort.on('message', (n) => parentPort.postMessage(n + workerData))", { workerData: 1 });
  worker.postMessage(41);
  assert.equal(await next(worker), 42);
  assert.equal(await worker.terminate(), 1);
  assert.equal(await worker.terminate(), undefined);
  worker.postMessage('to nobody');
});

test('a TypeScript entry given as a URL, with an import of its own', async () => {
  const worker = new Worker(pathToFileURL(local('entry.ts')), { workerData: { factor: 10 } });
  worker.postMessage(2);
  assert.equal(await next(worker), 40);
  await worker.terminate();
});

test('new URL() relative to the test module, and an absolute path', async () => {
  for (const entry of [new URL('./echo.mjs', import.meta.url), local('echo.mjs')]) {
    const worker = new Worker(entry);
    worker.postMessage('hello');
    assert.equal(await next(worker), 'hello');
    await worker.terminate();
  }
});

test('structured clone values keep their types in both directions', async () => {
  const cycle = { list: [1, , undefined], text: 'é€😀', nothing: null };
  cycle.self = cycle;
  const value = {
    map: new Map([[{ key: 1 }, new Set([1n, 2n ** 70n])]]), date: new Date(86400000), pattern: /a+/gi,
    bytes: new Uint8Array([1, 2, 3]).subarray(1), floats: new Float64Array([0.5, NaN]), view: new DataView(new ArrayBuffer(2)), cycle,
  };
  const worker = new Worker(local('echo.mjs'));
  worker.postMessage(value);
  assert.deepEqual(await next(worker), value);
  const failure = new RangeError('too far', { cause: 'distance' });
  worker.postMessage(failure);
  const answer = await next(worker);
  assert.ok(answer instanceof RangeError);
  assert.deepEqual([answer.message, answer.cause], ['too far', 'distance']);
  assert.throws(() => worker.postMessage(() => {}), { name: 'DataCloneError' });
  assert.throws(() => evaluate('', { workerData: Symbol('x') }), { name: 'DataCloneError' });
  await worker.terminate();
});

test('a transferred ArrayBuffer arrives and is detached here', async () => {
  const first = new Uint8Array([7, 8]).buffer;
  const second = new Uint8Array([9]).buffer;
  const worker = evaluate("parentPort.on('message', (b) => parentPort.postMessage([...new Uint8Array(workerData), ...new Uint8Array(b)]))", { workerData: first, transferList: [first] });
  worker.postMessage(second, [second]);
  assert.deepEqual([first.byteLength, second.byteLength], [0, 0]);
  assert.deepEqual(await next(worker), [7, 8, 9]);
  await worker.terminate();
});

test('messages of several megabytes, in order', async () => {
  const worker = new Worker(local('echo.mjs'));
  const large = new Uint8Array(3_000_000).map((_, index) => index * 7);
  const seen = [];
  const done = new Promise((resolve) => worker.on('message', (value) => { if (seen.push(value) === 3) resolve(); }));
  worker.postMessage('before'); worker.postMessage(large); worker.postMessage('after');
  await done;
  assert.deepEqual([seen[0], seen[2]], ['before', 'after']);
  assert.ok(Buffer.from(seen[1].buffer).equals(Buffer.from(large.buffer)));
  await worker.terminate();
});

test('what a worker throws is the error event, with its own properties; the exit code is 1', async () => {
  const worker = evaluate("throw Object.assign(new TypeError('broken'), { code: 'E_BROKEN', details: { at: 3 } })");
  const exit = new Promise((resolve) => worker.once('exit', resolve));
  const error = await next(worker, 'error');
  assert.ok(error instanceof TypeError);
  assert.deepEqual([error.message, error.code, error.details], ['broken', 'E_BROKEN', { at: 3 }]);
  assert.equal(await exit, 1);
  const chained = evaluate("throw new Error('outer', { cause: new RangeError('inner') })");
  const { cause } = await next(chained, 'error');
  assert.ok(cause instanceof RangeError);
  assert.equal(cause.message, 'inner');
  assert.equal(await next(evaluate("throw 'text'"), 'error'), 'text');
  const missing = new Worker('./no-such-worker.js');
  assert.equal((await next(missing, 'error')).code, 'MODULE_NOT_FOUND');
});

test('online, then the messages, then exit with the code of process.exit', async () => {
  const worker = evaluate("parentPort.postMessage('one'); parentPort.postMessage('two'); setTimeout(() => process.exit(7), 20)");
  const seen = [];
  worker.on('online', () => seen.push('online')).on('message', (value) => seen.push(value));
  const code = await next(worker, 'exit');
  assert.deepEqual([...seen, code], ['online', 'one', 'two', 7]);
  assert.deepEqual([worker.threadId, worker.resourceLimits], [-1, {}]);
});

test('stdin, stdout and stderr are streams, complete at the exit', async () => {
  const worker = evaluate("process.stdin.on('data', (d) => process.stdout.write('<' + d + '>')).on('end', () => console.error('ended'))", { stdin: true, stdout: true, stderr: true });
  let out = '', err = '';
  worker.stdout.on('data', (chunk) => { out += chunk; });
  worker.stderr.on('data', (chunk) => { err += chunk; });
  worker.stdin.end('typed');
  assert.equal(await next(worker, 'exit'), 0);
  await new Promise((resolve) => setTimeout(resolve, 10));
  assert.deepEqual([out, err], ['<typed>', 'ended\n']);
  assert.equal(evaluate('').stdin, null);
});

test('env, argv, execArgv, name, threadId and environment data', async () => {
  setEnvironmentData('shared', { from: 'the test' });
  const report = "parentPort.postMessage({ id: threads.threadId, main: threads.isMainThread, name: threads.threadName, data: threads.getEnvironmentData('shared'), env: process.env.WORKER_ONE, two: process.env.WORKER_TWO, argv: process.argv.slice(2), execArgv: process.execArgv })";
  process.env.WORKER_TWO = '2';
  const worker = evaluate(report, { env: { WORKER_ONE: 1 }, argv: ['a', 5], execArgv: ['--no-warnings'], name: 'reporter' });
  const id = worker.threadId;
  assert.deepEqual(await next(worker), { id, main: false, name: 'reporter', data: { from: 'the test' }, env: '1', two: undefined, argv: ['a', '5'], execArgv: ['--no-warnings'] });
  const inheriting = evaluate(report);
  assert.equal(inheriting.threadId, id + 1);
  const defaults = await next(inheriting);
  assert.deepEqual([defaults.id, defaults.env, defaults.two, defaults.execArgv], [id + 1, undefined, '2', process.execArgv]);
});

test('resourceLimits end a worker that uses too much memory', async () => {
  // small objects: with large arrays Node itself aborts or hangs now and then
  const worker = evaluate('const all = []; for (;;) all.push({ n: all.length })', { resourceLimits: { maxOldGenerationSizeMb: 16 }, stdout: true, stderr: true });
  assert.equal(worker.resourceLimits.maxOldGenerationSizeMb, 16);
  assert.equal((await next(worker, 'error')).code, 'ERR_WORKER_OUT_OF_MEMORY');
});

test('terminate ends a worker that never returns, and one that has not started', async () => {
  const busy = evaluate("parentPort.postMessage('up'); for (;;);");
  assert.equal(await next(busy), 'up');
  assert.equal(await busy.terminate(), 1);
  const early = new Worker(local('echo.mjs'));
  early.postMessage('unread');
  assert.equal(typeof await early.terminate(), 'number');
});

test('terminate ends a worker that posts without a pause, and one that posted a lot', async () => {
  const endless = evaluate('for (;;) parentPort.postMessage(1)');
  assert.equal(await next(endless), 1);
  const asked = performance.now();
  assert.equal(await endless.terminate(), 1);
  assert.ok(performance.now() - asked < 3000);
  const many = evaluate("for (let i = 0; i < 100_000; i++) parentPort.postMessage(i); setInterval(() => {}, 1000)");
  assert.equal(await next(many), 0);
  assert.equal(await many.terminate(), 1);
});

test('a burst of small messages arrives complete and in order, both ways', async () => {
  const text = (index) => String(index).padStart(20, '.');
  const sender = evaluate("for (let i = 0; i < 60_000; i++) parentPort.postMessage(String(i).padStart(20, '.'))");
  const seen = [];
  sender.on('message', (value) => seen.push(value));
  assert.equal(await next(sender, 'exit'), 0);
  assert.equal(seen.length, 60_000);
  assert.ok(seen.every((value, index) => value === text(index)));
  const receiver = evaluate("let n = 0; parentPort.on('message', (value) => { if (value === 'end') { parentPort.postMessage(n); parentPort.close(); } else if (value === String(n).padStart(20, '.')) n++; })");
  for (let index = 0; index < 60_000; index++) receiver.postMessage(text(index));
  receiver.postMessage('end');
  assert.equal(await next(receiver), 60_000);
});

test('a burst over the IPC channel of a child process arrives complete, both ways', async () => {
  const source = "let n = 0; process.on('message', (value) => { if (value !== 'end') { n++; return; } for (let i = 0; i < 60_000; i++) process.send('x'.repeat(20)); process.send(n, () => process.disconnect()); })";
  const child = spawn(process.execPath, ['-e', source], { stdio: ['ignore', 'inherit', 'inherit', 'ipc'] });
  for (let index = 0; index < 60_000; index++) child.send('x'.repeat(20));
  child.send('end');
  let count = 0, last;
  child.on('message', (value) => { count++; last = value; });
  // the last messages may come after 'exit', but not after 'disconnect'
  const [exit] = await Promise.all([once(child, 'exit'), once(child, 'disconnect')]);
  assert.deepEqual(exit, [0, null]);
  assert.deepEqual([count, last], [60_001, 60_000]);
});

test('jobs run between two messages', async () => {
  const worker = evaluate("for (let i = 0; i < 50; i++) parentPort.postMessage(i); setInterval(() => {}, 1000)");
  for (let index = 0; index < 50; index++) assert.equal(await next(worker), index);
  await worker.terminate();
});

test('40 workers at once', async () => {
  const workers = Array.from({ length: 40 }, (_, index) => evaluate("parentPort.on('message', () => parentPort.postMessage(workerData))", { workerData: index }));
  await Promise.all(workers.map((worker) => once(worker, 'online')));
  const answers = workers.map((worker) => next(worker));
  for (const worker of workers) worker.postMessage('?');
  assert.deepEqual(await Promise.all(answers), workers.map((_, index) => index));
  await Promise.all(workers.map((worker) => worker.terminate()));
}, 60_000);

const trip = async (worker, value) => { worker.postMessage(value); return next(worker); };

test('KeyObject and CryptoKey arrive as keys, both ways', async () => {
  const worker = new Worker(local('echo.mjs'));
  const secret = crypto.createSecretKey(Buffer.from('a secret of some length'));
  const pairs = [crypto.generateKeyPairSync('ed25519'), crypto.generateKeyPairSync('ec', { namedCurve: 'P-256' }), crypto.generateKeyPairSync('rsa', { modulusLength: 2048 })];
  const back = await trip(worker, { secret, map: new Map([['pairs', pairs]]), again: [secret] });
  assert.ok(back.secret instanceof crypto.KeyObject);
  assert.ok(back.secret.equals(secret));
  assert.equal(back.again[0], back.secret);
  for (const [index, { privateKey, publicKey }] of back.map.get('pairs').entries()) {
    assert.deepEqual([privateKey.type, publicKey.type, privateKey.asymmetricKeyType], ['private', 'public', pairs[index].privateKey.asymmetricKeyType]);
    assert.ok(privateKey.equals(pairs[index].privateKey) && publicKey.equals(pairs[index].publicKey));
  }
  const { subtle } = globalThis.crypto;
  const data = Buffer.from('signed');
  const hmac = await subtle.generateKey({ name: 'HMAC', hash: 'SHA-256' }, false, ['sign', 'verify']);
  const ed = await subtle.generateKey('Ed25519', false, ['sign', 'verify']);
  const [hmacBack, privateBack] = await trip(worker, [hmac, ed.privateKey]);
  assert.ok(hmacBack instanceof CryptoKey);
  assert.deepEqual([hmacBack.type, hmacBack.extractable, hmacBack.usages, hmacBack.algorithm], [hmac.type, false, hmac.usages, hmac.algorithm]);
  assert.ok(await subtle.verify('HMAC', hmac, await subtle.sign('HMAC', hmacBack, data), data));
  assert.ok(await subtle.verify('Ed25519', ed.publicKey, await subtle.sign('Ed25519', privateBack, data), data));
  await worker.terminate();
  const given = evaluate("parentPort.postMessage([workerData.export().toString(), require('node:crypto').createSecretKey('made there', 'utf8')])", { workerData: secret });
  const [exported, made] = await next(given);
  assert.deepEqual([exported, made.export().toString()], ['a secret of some length', 'made there']);
});

test('Blob, File and DOMException arrive as what they are, both ways and in order', async () => {
  const worker = new Worker(local('echo.mjs'));
  const seen = [];
  const done = new Promise((resolve) => worker.on('message', (value) => { if (seen.push(value) === 4) resolve(); }));
  const file = new File(['line'], 'a.txt', { type: 'text/plain', lastModified: 5 });
  for (const value of ['before', new Set([new Blob(['é', new Uint8Array([33])], { type: 'text/x' })]), { file }, 'after']) worker.postMessage(value);
  await done;
  const [blob] = seen[1];
  assert.deepEqual([seen[0], seen[3]], ['before', 'after']);
  assert.ok(blob instanceof Blob && seen[2].file instanceof File);
  assert.deepEqual([blob.type, blob.size, await blob.text()], ['text/x', 3, 'é!']);
  assert.deepEqual([seen[2].file.name, seen[2].file.type, seen[2].file.lastModified, await seen[2].file.text()], ['a.txt', 'text/plain', 5, 'line']);
  worker.removeAllListeners('message');
  const failure = new Error('outer', { cause: new DOMException('stopped', 'AbortError') });
  const { cause } = await trip(worker, failure);
  assert.ok(cause instanceof DOMException);
  assert.deepEqual([cause.name, cause.message], ['AbortError', 'stopped']);
  await worker.terminate();
});

test('what Node cannot clone throws a DataCloneError and does not arrive empty', async () => {
  const worker = new Worker(local('echo.mjs'));
  const refused = [new URL('http://example.com/'), new URLSearchParams('a=1'), new Headers(), new Request('http://example.com/'), new Response(''), new FormData()];
  for (const value of refused) assert.throws(() => worker.postMessage({ value }), { name: 'DataCloneError' });
  assert.throws(() => evaluate('', { workerData: refused[0] }), { name: 'DataCloneError' });
  assert.equal(await trip(worker, 'still there'), 'still there');
  await worker.terminate();
});

test('waiting for a worker takes real time, ahead of a later timer', async () => {
  const worker = evaluate("setTimeout(() => parentPort.postMessage('late'), 300)");
  const timer = new Promise((resolve) => setTimeout(resolve, 6000, 'timer').unref());
  assert.equal(await Promise.race([next(worker), timer]), 'late');
});

test('an unreferenced worker still answers while something else waits', async () => {
  const worker = new Worker(local('echo.mjs'));
  worker.unref();
  const answer = next(worker);
  const other = setInterval(() => {}, 1000);
  worker.postMessage('hello');
  assert.equal(await answer, 'hello');
  clearInterval(other);
  worker.ref();
  await worker.terminate();
});

test('getHeapStatistics, cpuUsage and eventLoopUtilization', async () => {
  const worker = new Worker(local('echo.mjs'));
  await once(worker, 'online');
  assert.ok((await worker.getHeapStatistics()).used_heap_size > 0);
  assert.ok((await worker.cpuUsage()).user > 0);
  worker.performance.eventLoopUtilization();
  await new Promise((resolve) => setTimeout(resolve, 250));
  const load = worker.performance.eventLoopUtilization();
  assert.ok(load.idle > 0 && load.utilization < 1);
  assert.equal(worker.performance.eventLoopUtilization(load, { idle: 0, active: 0 }).active, load.active);
  await worker.terminate();
  await assert.rejects(worker.getHeapStatistics(), { code: 'ERR_WORKER_NOT_RUNNING' });
});

test('arguments are checked as Node checks them', () => {
  const thrown = (...args) => { try { new Worker(...args); } catch (error) { return [error.name, error.code]; } };
  assert.deepEqual(thrown('worker.js'), ['TypeError', 'ERR_WORKER_PATH']);
  assert.deepEqual(thrown('file:///worker.js'), ['TypeError', 'ERR_WORKER_PATH']);
  assert.deepEqual(thrown(5), ['TypeError', 'ERR_INVALID_ARG_TYPE']);
  assert.deepEqual(thrown(new URL('http://example.com/worker.js')), ['TypeError', 'ERR_INVALID_URL_SCHEME']);
  assert.deepEqual(thrown(new URL('file:///worker.js'), { eval: true }), ['TypeError', 'ERR_INVALID_ARG_VALUE']);
  assert.deepEqual(thrown('./worker.js', { env: 3 }), ['TypeError', 'ERR_INVALID_ARG_TYPE']);
  assert.deepEqual(thrown('./worker.js', { argv: 3 }), ['TypeError', 'ERR_INVALID_ARG_TYPE']);
  assert.deepEqual(thrown('./worker.js', { name: 3 }), ['TypeError', 'ERR_INVALID_ARG_TYPE']);
});

// What needs memory of the test's own process: Node has it, turbo-test says that it does not.
const onlyInProcess = async (create, part) => {
  if (!process.env.WORKER_TEST_UNSUPPORTED) { await create()?.terminate(); return; }
  assert.throws(create, (error) => error.code === 'ERR_WORKER_UNSUPPORTED' && error.message.includes(part));
};

const emptyModule = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]);
test('what a worker in a process of its own cannot get or send', async () => {
  const shared = new Int32Array(new SharedArrayBuffer(4));
  const { port1, port2 } = new MessageChannel();
  await onlyInProcess(() => evaluate('', { env: SHARE_ENV }), 'SHARE_ENV');
  const worker = new Worker(local('echo.mjs'));
  await onlyInProcess(() => { worker.postMessage(shared); }, 'SharedArrayBuffer');
  await onlyInProcess(() => { worker.postMessage(port1, [port1]); }, 'MessagePort');
  port2.close();
  await onlyInProcess(() => { worker.postMessage([new WebAssembly.Module(emptyModule)]); }, 'WebAssembly.Module');
  await onlyInProcess(() => { worker.postMessage([new BlockList()]); }, 'BlockList');
  const stream = new ReadableStream();
  await onlyInProcess(() => { worker.postMessage(stream, [stream]); }, 'ReadableStream');
  await worker.terminate();
  for (const [code, part] of [
    ['new SharedArrayBuffer(4)', 'SharedArrayBuffer'],
    [`{ module: new WebAssembly.Module(new Uint8Array([${emptyModule}])) }`, 'WebAssembly.Module'],
    ["new (require('node:net').BlockList)()", 'BlockList'],
  ]) {
    const sender = evaluate(`parentPort.postMessage(${code}); parentPort.postMessage('after'); setInterval(() => {}, 1000)`);
    if (process.env.WORKER_TEST_UNSUPPORTED) {
      const error = await next(sender, 'error');
      assert.equal(error.code, 'ERR_WORKER_UNSUPPORTED');
      assert.ok(error.message.includes(part));
    } else assert.equal(typeof await next(sender), 'object');
    assert.equal(await next(sender), 'after');
    await sender.terminate();
  }
});

test('a worker that still runs at the end of the file does not hold the run', async () => {
  const worker = evaluate("parentPort.postMessage('up'); setInterval(() => {}, 1000)");
  assert.equal(await next(worker), 'up');
  worker.unref();
});
