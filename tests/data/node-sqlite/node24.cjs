// What `--node-features 24` adds; it passes under `node --test` of Node 24.
const testCase = globalThis.test || require('node:test');
const assert = require('node:assert/strict');

const seen = [];
process.on('warning', (warning) => seen.push(warning));
const { DatabaseSync } = require('node:sqlite');

testCase('values', () => {
  const select = new DatabaseSync(':memory:').prepare('SELECT ? AS v');
  const bytes = new Uint8Array([5, 6]);
  assert.deepEqual([select.get(true).v, select.get(false).v], [1, 0]);
  assert.deepEqual(select.get(bytes.buffer).v, bytes);
  assert.equal(select.get(new SharedArrayBuffer(3)).v.length, 3);
  assert.equal(select.get(new ArrayBuffer(0)).v, null);
  structuredClone(bytes.buffer, { transfer: [bytes.buffer] });
  assert.deepEqual(select.get(bytes).v, new Uint8Array(0));
  assert.equal(select.get('a\0b').v, 'a\0b');
  assert.equal(select.get(-(2n ** 63n)).v, -(2 ** 63));
  assert.throws(() => select.get(undefined), { message: 'Provided value cannot be bound to SQLite parameter 1.' });
  assert.deepEqual(Object.keys(select.run(1)), ['changes', 'lastInsertRowid']);
});

testCase('statements: options, close() and iterators', () => {
  const db = new DatabaseSync(':memory:');
  assert.throws(() => db.prepare('-- nothing'), { name: 'TypeError', code: 'ERR_INVALID_ARG_VALUE', message: 'The SQL query contains no statements.' });
  const select = db.prepare('SELECT 1', { returnArrays: true, readBigInts: true });
  assert.deepEqual(select.get(), [1n]);
  assert.throws(() => db.prepare('SELECT 1', { readBigInts: 1 }), { message: 'The "options.readBigInts" argument must be a boolean.' });
  assert.throws(() => db.prepare('SELECT 1', null), { message: 'The "options" argument must be an object.' });
  const rows = select.iterate();
  select.get();
  assert.throws(() => rows.next(), { code: 'ERR_INVALID_STATE', message: 'iterator was invalidated' });
  select.close();
  select[Symbol.dispose]();
  assert.throws(() => select.close(), { message: 'statement has been finalized' });
});

testCase('databases are defensive', () => {
  const change = 'CREATE TABLE t(a); PRAGMA writable_schema = 1; DELETE FROM sqlite_master';
  assert.throws(() => new DatabaseSync(':memory:').exec(change), { message: 'table sqlite_master may not be modified' });
  new DatabaseSync(':memory:', { defensive: false }).exec(change);
});

testCase('loading it gives no warning', async () => {
  await new Promise((done) => setTimeout(done, 20));
  assert.deepEqual(seen, []);
});
