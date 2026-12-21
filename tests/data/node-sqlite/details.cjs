// What Node 22, 24 and 26 have in common, in the details. Also passes under `node --test`.
const testCase = globalThis.test || require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { pathToFileURL } = require('node:url');
const { inspect } = require('node:util');
const { DatabaseSync, StatementSync } = require('node:sqlite');

const open = []; // (Node 22 crashes when it collects a database before its statements)
const memory = (...options) => {
  open.push(new DatabaseSync(':memory:', ...options));
  return open.at(-1);
};
const one = (sql, ...values) => ({ ...memory().prepare(sql).get(...values) });
const finalized = { code: 'ERR_INVALID_STATE', message: 'statement has been finalized' };

testCase('a timeout that is no 32-bit integer is refused', () => {
  const refused = { name: 'TypeError', code: 'ERR_INVALID_ARG_TYPE', message: 'The "options.timeout" argument must be an integer.' };
  for (const timeout of [2 ** 31, 2 ** 53, 0.5, NaN]) assert.throws(() => memory({ timeout }), refused);
  for (const timeout of [2 ** 31 - 1, -1]) memory({ timeout });
});

testCase('parameters by number, and names that conflict', () => {
  assert.deepEqual(one('SELECT ?1 AS a, ?2 AS b', { 1: 5, 2: 6 }), { a: 5, b: 6 });
  const conflict = { code: 'ERR_INVALID_STATE', message: "Cannot create bare named parameter 'a' because of conflicting names ':a' and '$a'." };
  assert.throws(() => one('SELECT :a, $a', { ':a': 1, $a: 2 }), conflict);
});

testCase('text with half a surrogate pair', () => {
  assert.deepEqual(one("SELECT ? AS a, '\ud800' AS b", '\\ud800 \ud800x'), { a: '\\ud800 \ufffdx', b: '\ufffd' });
});

testCase('blobs go both ways, whatever JSON and Buffer are', () => {
  const { parse, stringify } = JSON;
  const { Buffer } = globalThis;
  const select = memory().prepare('SELECT ? AS a, ? AS b, length(?) AS c');
  JSON.parse = JSON.stringify = () => 'mocked';
  globalThis.Buffer = undefined;
  let row;
  try { row = select.get(new Uint8Array([1, 2, 3]).subarray(1), 'text', new Uint8Array(4e6)); } finally {
    Object.assign(JSON, { parse, stringify });
    globalThis.Buffer = Buffer;
  }
  assert.deepEqual({ ...row }, { a: new Uint8Array([2, 3]), b: 'text', c: 4e6 });
});

testCase('files: the working directory, URLs with a query, and location()', () => {
  const directory = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'tt-sqlite-')));
  const file = path.join(directory, 'here.db');
  const before = process.cwd();
  try {
    process.chdir(directory);
    const db = new DatabaseSync('here.db');
    db.exec(`CREATE TABLE t(a); ATTACH '${file}2' AS other; CREATE TABLE other.t(a)`);
    assert.equal(fs.existsSync(file), true);
    assert.equal(db.location(), file);
    assert.deepEqual([db.location('other'), db.location('none')], [`${file}2`, null]);
    assert.throws(() => db.location(1), { code: 'ERR_INVALID_ARG_TYPE', message: 'The "dbName" argument must be a string.' });
    assert.equal(new DatabaseSync('').location(), null);
    const url = pathToFileURL(file);
    url.searchParams.set('mode', 'ro');
    const readOnly = new DatabaseSync(url);
    assert.equal(readOnly.location(), file);
    assert.throws(() => readOnly.exec('DROP TABLE t'), { message: 'attempt to write a readonly database' });
    assert.throws(() => new DatabaseSync(new URL('http://example.com/a.db')), { code: 'ERR_INVALID_URL_SCHEME', message: 'The URL must be of scheme file:' });
    db.close();
    readOnly.close();
  } finally {
    process.chdir(before);
    fs.rmSync(directory, { recursive: true, force: true });
  }
});

testCase('run() steps once', () => {
  const failsLater = "SELECT CASE a WHEN 2 THEN abs(-9223372036854775808) ELSE a END FROM (SELECT 1 AS a UNION ALL SELECT 2)";
  assert.equal(memory().prepare(failsLater).run().changes, 0);
  assert.throws(() => memory().prepare(failsLater).all(), { message: 'integer overflow' });
});

testCase('closing a database ends its statements for good', () => {
  const db = memory();
  const select = db.prepare('SELECT 1');
  const iterator = select.iterate();
  db.close();
  db.open();
  const uses = [() => select.get(), () => select.expandedSQL, () => select.setReadBigInts(1), () => iterator.next(), () => iterator.return()];
  for (const use of uses) assert.throws(use, finalized);
});

testCase('the SQL of a statement', () => {
  const select = memory().prepare(' SELECT ? AS a, ? AS b; SELECT 2');
  assert.equal(select.sourceSQL, ' SELECT ? AS a, ? AS b;');
  assert.throws(() => select.get(1n, Symbol('none')));
  assert.equal(select.expandedSQL, ' SELECT 1 AS a, NULL AS b;');
});

testCase('an iterator follows the switches of its statement and goes on after an error', () => {
  const select = memory().prepare('SELECT 1 AS a UNION ALL SELECT 9007199254740993 UNION ALL SELECT 3');
  const rows = select.iterate();
  rows.next();
  assert.throws(() => rows.next(), { code: 'ERR_OUT_OF_RANGE' });
  select.setReadBigInts(true);
  select.setReturnArrays(true);
  assert.deepEqual(rows.next().value, [3n]);
  assert.throws(() => select.setAllowUnknownNamedParameters(1), { message: 'The "enabled" argument must be a boolean.' });
});

testCase('an iterator keeps its statement', () => {
  const db = memory();
  const iterators = Array.from({ length: 300 }, () => db.prepare('SELECT 1 AS a UNION ALL SELECT 2').iterate());
  for (const iterator of iterators) iterator.next();
  // Each round leaves garbage, and `prepare` looks for statements whose object was collected.
  for (let round = 0; round < 100; round++) {
    Array.from({ length: 1e5 }, (_, index) => ({ index }));
    for (let count = 0; count < 20; count++) open.push(db.prepare('SELECT 1'));
  }
  assert.deepEqual(new Set(iterators.map((iterator) => iterator.next().value?.a)), new Set([2]));
});

testCase('classes and methods look as in Node', () => {
  const db = memory(() => {});
  const select = db.prepare('SELECT 1');
  assert.deepEqual(Object.keys(select), ['sourceSQL', 'expandedSQL']);
  assert.deepEqual(Object.keys(db).slice(0, 2), ['isOpen', 'isTransaction']);
  assert.match(inspect(db), /^Database(Sync)? \{\s+isOpen: \[Getter\]/);
  assert.equal(DatabaseSync.length + db.prepare.length, 0);
  assert.ok(Object.keys(DatabaseSync.prototype).includes('exec'));
  assert.ok(db.constructor === DatabaseSync && select instanceof StatementSync);
  class Own extends DatabaseSync { ask() { return this.prepare('SELECT 7 AS v').get().v; } }
  open.push(new Own(':memory:'));
  assert.equal(open.at(-1).ask(), 7);
  assert.throws(() => DatabaseSync(':memory:'), { name: 'TypeError', code: 'ERR_CONSTRUCT_CALL_REQUIRED' });
  assert.throws(() => StatementSync(), { name: 'Error', code: 'ERR_ILLEGAL_CONSTRUCTOR' });
  const illegal = { name: 'TypeError', message: 'Illegal invocation' };
  for (const other of [undefined, {}, select]) assert.throws(() => db.exec.call(other, 'SELECT 1'), illegal);
  assert.throws(() => select.get.call(db), illegal);
  assert.throws(() => select.iterate().next.call({}), illegal);
});
