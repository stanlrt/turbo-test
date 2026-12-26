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
