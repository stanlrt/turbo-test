const test = globalThis.it ?? require('node:test').test;
const assert = require('node:assert');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const real = { ...fs };
const names = ['openSync', 'writeSync', 'fsyncSync', 'closeSync', 'writeFileSync'];

// The calls of the public functions that `run(folder)` makes.
function called(run) {
  const folder = real.mkdtempSync(path.join(os.tmpdir(), 'public-'));
  const calls = [];
  for (const name of names) fs[name] = (...args) => { calls.push([name, ...args]); return real[name](...args); };
  try { run(folder); } finally {
    for (const name of names) fs[name] = real[name];
    real.rmSync(folder, { recursive: true, force: true });
  }
  return calls;
}
const order = (run) => called(run).map(([name]) => name);
const text = (folder) => real.readFileSync(path.join(folder, 'a'), 'utf8');

test('writeFileSync goes through the public functions, and syncs with `flush`', () => {
  const write = (data, options) => order((folder) => {
    real.writeFileSync(path.join(folder, 'a'), data, options);
    assert.strictEqual(text(folder), String(data));
  });
  const synced = ['openSync', 'writeSync', 'fsyncSync', 'closeSync'], plain = ['openSync', 'writeSync', 'closeSync'];
  assert.deepStrictEqual(write('x', { flush: true }), synced);
  assert.deepStrictEqual(write(Buffer.from('x'), { flush: true }), synced);
  assert.deepStrictEqual(write(Buffer.alloc(0), { flush: true }), ['openSync', 'fsyncSync', 'closeSync']);
  assert.deepStrictEqual(write('x', { encoding: null, flush: true }), synced);
  for (const options of [{ flush: false }, { flush: null }, { flag: 'a' }, { mode: 0o600 }, {}, 'latin1']) assert.deepStrictEqual(write('x', options), plain);
  assert.deepStrictEqual(write(Buffer.from('x')), plain);
});

test('a text in UTF-8 that says so, or has no options, is one call of the system', () => {
  for (const options of [undefined, null, 'utf8', 'utf-8', { encoding: 'utf8' }, { encoding: 'utf8', flag: 'a' }, { encoding: 'utf8', flush: true }]) {
    assert.deepStrictEqual(order((folder) => {
      real.writeFileSync(path.join(folder, 'a'), 'é', options);
      assert.strictEqual(text(folder), 'é');
    }), []);
  }
});

test('the functions get the arguments that Node gives them', () => {
  const data = Buffer.from('abc');
  let file;
  const calls = called((folder) => {
    file = path.join(folder, 'a');
    real.writeFileSync(file, data, { flag: 'wx', mode: 0o600, flush: true });
  });
  const fd = calls[2][1];
  assert.strictEqual(typeof fd, 'number');
  assert.deepStrictEqual(calls, [['openSync', file, 'wx', 0o600], ['writeSync', fd, data, 0, 3], ['fsyncSync', fd], ['closeSync', fd]]);
});

test('what a replaced function does counts', () => {
  const written = [];
  let closed = 0;
  const calls = order((folder) => {
    const { writeSync, fsyncSync, closeSync } = fs;
    fs.writeSync = (fd, data, offset, length) => { written.push([offset, length]); return writeSync(fd, data, offset, Math.min(2, length)); };
    fs.fsyncSync = (fd) => { fsyncSync(fd); throw new Error('the disk is gone'); };
    fs.closeSync = (fd) => { closed++; closeSync(fd); };
    assert.throws(() => real.writeFileSync(path.join(folder, 'a'), Buffer.from('abcde'), { flush: true }), /the disk is gone/);
    assert.strictEqual(text(folder), 'abcde');
  });
  assert.deepStrictEqual(written, [[0, 5], [2, 3], [4, 1]]);
  assert.deepStrictEqual([calls.at(-1), closed], ['closeSync', 1]);
});

test('a descriptor of the caller stays open', () => {
  assert.deepStrictEqual(order((folder) => {
    const fd = real.openSync(path.join(folder, 'a'), 'w');
    real.writeFileSync(fd, 'one ', { flush: true });
    real.writeFileSync(fd, Buffer.from('two'));
    real.closeSync(fd);
    assert.strictEqual(text(folder), 'one two');
  }), ['writeSync', 'fsyncSync', 'writeSync']);
});

test('appendFileSync goes through writeFileSync', () => {
  const append = (data, options) => order((folder) => {
    real.writeFileSync(path.join(folder, 'a'), '1');
    real.appendFileSync(path.join(folder, 'a'), data, options);
    assert.strictEqual(text(folder), '12');
  });
  assert.deepStrictEqual(append('2'), ['writeFileSync']);
  assert.deepStrictEqual(append('2', 'utf8'), ['writeFileSync']);
  assert.deepStrictEqual(append(Buffer.from('2')), ['writeFileSync', 'openSync', 'writeSync', 'closeSync']);
  assert.deepStrictEqual(append('2', { flush: true }), ['writeFileSync', 'openSync', 'writeSync', 'fsyncSync', 'closeSync']);
  const given = { mode: 0o600 };
  const [[, , , options]] = called((folder) => real.appendFileSync(path.join(folder, 'a'), '2', given));
  assert.deepStrictEqual([options, given], [{ mode: 0o600, flag: 'a' }, { mode: 0o600 }]);
});

test('wrong arguments are refused before a file is opened', () => {
  assert.deepStrictEqual(order((folder) => {
    const file = path.join(folder, 'a');
    assert.throws(() => real.writeFileSync(file, 'x', { flush: 1 }), { code: 'ERR_INVALID_ARG_TYPE', message: 'The "options.flush" property must be of type boolean. Received type number (1)' });
    assert.throws(() => real.writeFileSync(file, 5, { flush: true }), { code: 'ERR_INVALID_ARG_TYPE' });
    assert.strictEqual(real.existsSync(file), false);
  }), []);
});

test('the other forms do not call the public synchronous functions', async () => {
  const folder = real.mkdtempSync(path.join(os.tmpdir(), 'public-'));
  const calls = [];
  for (const name of names) fs[name] = (...args) => { calls.push(name); return real[name](...args); };
  try {
    await new Promise((resolve, reject) => real.writeFile(path.join(folder, 'a'), Buffer.from('1'), { flush: true }, (error) => (error ? reject(error) : resolve())));
    await new Promise((resolve, reject) => real.appendFile(path.join(folder, 'a'), Buffer.from('2'), { flush: true }, (error) => (error ? reject(error) : resolve())));
    await real.promises.appendFile(path.join(folder, 'a'), Buffer.from('3'), { flush: true });
    assert.strictEqual(text(folder), '123');
  } finally {
    for (const name of names) fs[name] = real[name];
    real.rmSync(folder, { recursive: true, force: true });
  }
  assert.deepStrictEqual(calls, []);
});
