// What only Node 22 does (turbo-test#453). The tests pass there under `node --test`; the process can
// crash afterwards, when it collects a database before its statements.
const testCase = globalThis.test || require('node:test');
const assert = require('node:assert/strict');
const { DatabaseSync, StatementSync } = require('node:sqlite');

const db = new DatabaseSync(':memory:');

testCase('values that Node 22 refuses, and how it reads others', () => {
  const select = db.prepare('SELECT ? AS v');
  const refused = { message: 'Provided value cannot be bound to SQLite parameter 1.' };
  for (const value of [true, undefined, Symbol('s')]) assert.throws(() => select.get(value), refused);
  assert.throws(() => db.prepare('SELECT $v').get({ v: new ArrayBuffer(1) }), refused);
  assert.equal(select.get(-(2n ** 63n)).v, -(2 ** 63));
  assert.equal(select.get('a\0b').v, 'a');
  assert.equal(db.prepare('SELECT hex(?) AS v').get('a\0b').v, '610062', 'it is bound whole');
  const bytes = new Uint8Array(2);
  structuredClone(bytes.buffer, { transfer: [bytes.buffer] });
  assert.equal(select.get(bytes).v, null);
  assert.deepEqual(Object.keys(select.run(1)), ['lastInsertRowid', 'changes']);
});

testCase('the iterators of a statement step it together, and begin again', () => {
  const select = db.prepare('SELECT 1 AS n UNION ALL SELECT 2 UNION ALL SELECT 3');
  const next = (iterator) => iterator.next().value?.n;
  const first = select.iterate();
  assert.equal(next(first), 1);
  const second = select.iterate();
  assert.deepEqual([next(second), next(first), next(second), next(first)], [1, 2, 3, undefined]);
  assert.deepEqual([next(first), next(second)], [1, 2], 'after the end');
  select.get();
  assert.equal(next(first), 1);
  first.return();
  assert.deepEqual([next(first), next(second)], [undefined, 1]);
});

testCase('what Node 24 added is not there', () => {
  assert.throws(() => db.prepare('-- nothing').get(), { message: 'statement has been finalized' });
  assert.deepEqual(db.prepare('SELECT 1 AS a', { returnArrays: true }).get().a, 1);
  assert.equal('close' in StatementSync.prototype, false);
  db.exec('CREATE TABLE t(a); PRAGMA writable_schema = 1; DELETE FROM sqlite_master');
});
