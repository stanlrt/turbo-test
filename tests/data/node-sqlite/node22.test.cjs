// What only Node 22 does: it passes there.
const test = globalThis.it ?? require('node:test').test;
const assert = require('node:assert/strict');
const { DatabaseSync } = require('node:sqlite');

const open = []; // (Node 22 crashes when it collects a database before its statements)
const memory = () => {
  const db = new DatabaseSync(':memory:');
  open.push(db);
  return db;
};
const finalized = { code: 'ERR_INVALID_STATE', message: 'statement has been finalized' };

test('SQL without a statement is prepared, and cannot run', () => {
  for (const sql of ['', '  ', '-- nothing', ';']) {
    const statement = memory().prepare(sql);
    for (const use of [() => statement.get(), () => statement.run(), () => statement.sourceSQL]) assert.throws(use, finalized);
  }
});

test('the iterators of a statement step it together, and begin again', () => {
  const statement = memory().prepare('SELECT 1 AS n UNION ALL SELECT 2 UNION ALL SELECT 3');
  const first = statement.iterate();
  const next = (iterator) => iterator.next().value?.n;
  assert.equal(next(first), 1);
  const second = statement.iterate();
  assert.deepEqual([next(second), next(first), next(second), next(first)], [1, 2, 3, undefined]);
  assert.deepEqual([next(first), next(second)], [1, 2], 'after the end');
  for (const use of [() => statement.get(), () => statement.all(), () => statement.run()]) {
    use();
    assert.equal(next(first), 1);
  }
  first.return();
  assert.deepEqual([next(first), next(second)], [undefined, 1]);
});
