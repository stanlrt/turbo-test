const test = globalThis.it ?? require('node:test').test;
const assert = require('node:assert');
const childProcess = require('node:child_process');
const diagnostics = require('node:diagnostics_channel');
const { once } = require('node:events');
const path = require('node:path');
const { Worker } = require('node:worker_threads');
const { spawn } = childProcess;
const traced = (event) => `tracing:child_process.spawn:${event}`;
const names = ['child_process', ...['start', 'end', 'asyncStart', 'asyncEnd', 'error'].map(traced)];

// What the channels tell while `run` runs, with what is known of the child at that time.
async function told(run) {
  const events = [];
  const hear = (message, name) => {
    const { process: child, ...rest } = message;
    events.push({ name: name.replace(traced(''), ''), child, pid: child.pid, file: child.spawnfile, args: child.spawnargs, ...rest });
  };
  names.forEach((name) => diagnostics.subscribe(name, hear));
  try { await run(events); } finally { names.forEach((name) => diagnostics.unsubscribe(name, hear)); }
  return events;
}
const order = (events) => events.map(({ name }) => name);

test('a spawn is told before it returns: the child, the start with its options, the end', async () => {
  const given = { stdio: ['ignore', 'pipe', 'inherit'], argv0: 'shown', env: { ONE: '1' }, mine: true };
  let child;
  const events = await told(async (sofar) => {
    child = spawn(process.execPath, ['--version'], given);
    assert.deepStrictEqual(order(sofar), ['child_process', 'start', 'end']);
    child.stdout.resume();
    await once(child, 'close');
  });
  assert.deepStrictEqual(order(events), ['child_process', 'start', 'end']);
  const [created, start, end] = events;
  for (const event of events) assert.ok(event.child === child && event.child instanceof childProcess.ChildProcess && event.pid === undefined);
  assert.deepStrictEqual([created.file, created.args], [null, undefined]);
  for (const event of [start, end]) assert.deepStrictEqual([event.file, event.args], [process.execPath, ['shown', '--version']]);
  const { options } = start;
  assert.notStrictEqual(options, given);
  assert.deepStrictEqual([options.file, options.args, options.cwd, options.detached, options.windowsHide, options.mine], [process.execPath, ['shown', '--version'], undefined, false, false, true]);
  assert.ok(options.envPairs.includes('ONE=1'));
  assert.deepStrictEqual(options.stdio.map(({ type }) => type), ['ignore', 'pipe', 'inherit']);
  assert.deepStrictEqual(Object.keys(given), ['stdio', 'argv0', 'env', 'mine']);
  assert.strictEqual('options' in end, false);
});

test('a file that is not there is told as an error, at once and without an end', async () => {
  const events = await told(async (sofar) => {
    const child = spawn('/no/such/file', ['a']);
    assert.deepStrictEqual(order(sofar), ['child_process', 'start', 'error']);
    const [error] = await once(child, 'error');
    assert.strictEqual(error.message, 'spawn /no/such/file ENOENT');
  });
  assert.deepStrictEqual(order(events), ['child_process', 'start', 'error']);
  const { error, args } = events[2];
  assert.ok(error instanceof Error);
  assert.deepStrictEqual([error.message, error.code, error.errno, error.syscall, args], ['spawn ENOENT', 'ENOENT', -2, 'spawn', ['/no/such/file', 'a']]);
});

test('what spawn throws for the system is told first', { skip: process.platform !== 'linux' }, async () => {
  const events = await told(() => assert.throws(() => spawn(process.execPath, ['x'.repeat(200_000)]), { code: 'E2BIG' }));
  assert.deepStrictEqual(order(events), ['child_process', 'start', 'error']);
  assert.deepStrictEqual([events[2].error.message, events[2].error.code], ['spawn E2BIG', 'E2BIG']);
});

test('exec, execFile and fork tell theirs', async () => {
  const events = await told(async () => {
    await new Promise((resolve) => childProcess.exec('exit 0', resolve));
    await new Promise((resolve) => childProcess.execFile(process.execPath, ['--version'], resolve));
    await once(childProcess.fork(path.join(__dirname, 'nothing.cjs'), ['b'], { silent: true }), 'close');
  });
  assert.deepStrictEqual(order(events), ['child_process', 'start', 'end', 'child_process', 'start', 'end', 'child_process', 'start', 'end']);
  const starts = events.filter(({ name }) => name === 'start');
  assert.deepStrictEqual(starts.map(({ args }) => args), [['/bin/sh', '-c', 'exit 0'], [process.execPath, '--version'], [process.execPath, ...process.execArgv, path.join(__dirname, 'nothing.cjs'), 'b']]);
  const { stdio, envPairs } = starts[2].options;
  assert.deepStrictEqual([stdio.length, stdio[3].ipc], [4, true]);
  assert.ok(envPairs.includes('NODE_CHANNEL_FD=3') && envPairs.includes('NODE_CHANNEL_SERIALIZATION_MODE=json'));
});

test('a synchronous child, a Worker and wrong arguments are not told', async () => {
  const events = await told(async () => {
    childProcess.spawnSync(process.execPath, ['--version']);
    await once(new Worker('', { eval: true }), 'exit');
    assert.throws(() => spawn(''), { code: 'ERR_INVALID_ARG_VALUE' });
  });
  assert.deepStrictEqual(order(events), []);
});
