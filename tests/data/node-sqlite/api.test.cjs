const test = globalThis.it ?? require('node:test').test;
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { DatabaseSync, Session, backup, constants } = require('node:sqlite');

const SCHEMA = 'CREATE TABLE fruit (id INTEGER PRIMARY KEY, name TEXT); CREATE TABLE box (id INTEGER PRIMARY KEY, size INTEGER)';
const orchard = (options = {}) => {
  const db = new DatabaseSync(':memory:', options);
  db.exec(SCHEMA);
  return db;
};
const numbers = (...list) => {
  const db = new DatabaseSync(':memory:');
  db.exec('CREATE TABLE numbers (n INTEGER)');
  for (const n of list) db.prepare('INSERT INTO numbers VALUES (?)').run(n);
  return db;
};
const value = (db, sql) => db.prepare(`SELECT ${sql} AS v`).get().v;
const values = (db, sql) => db.prepare(sql).all().map((row) => row.v);
const stateError = (message) => ({ name: 'Error', code: 'ERR_INVALID_STATE', message });
const typeError = (message) => ({ name: 'TypeError', code: 'ERR_INVALID_ARG_TYPE', message });
const rangeError = (message) => ({ name: 'RangeError', code: 'ERR_OUT_OF_RANGE', message });

const WINDOW = 'SELECT total(n) OVER (ORDER BY n ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS v FROM numbers';
const total = { start: 0, step: (sum, n) => sum + n };

test('aggregate() folds the rows of a group', () => {
  const db = numbers(1, 2, 3);
  const calls = [];
  db.aggregate('total', {
    start: () => { calls.push('start'); return []; },
    step: (list, n) => { calls.push(n); return [...list, n]; },
    result: (list) => list.join(),
  });
  assert.equal(value(db, '(SELECT total(n) FROM numbers)'), '1,2,3');
  assert.deepEqual(calls, ['start', 1, 2, 3]);
  assert.deepEqual(values(db, 'SELECT total(n) AS v FROM numbers GROUP BY n % 2 ORDER BY n % 2'), ['2', '1,3']);
  assert.equal(value(db, '(SELECT total(n) FROM numbers WHERE 0)'), '');
  db.aggregate('total', { start: 10n, useBigIntArguments: true, varargs: true, step: (sum, ...list) => sum + list.reduce((a, b) => a + b) });
  assert.equal(value(db, '(SELECT total(n, 1) FROM numbers)'), 19);
  db.aggregate('none', { start: 0, step: (count) => count + 1 });
  assert.equal(value(db, '(SELECT none() FROM numbers)'), 3);
});

test('aggregate() with inverse is a window function', () => {
  const db = numbers(1, 2, 3, 4);
  db.aggregate('total', total);
  assert.throws(() => values(db, WINDOW), { code: 'ERR_SQLITE_ERROR', message: 'total() may not be used as a window function' });
  db.aggregate('total', { ...total, inverse: (sum, n) => sum - n, result: (sum) => sum * 10 });
  assert.deepEqual(values(db, WINDOW), [10, 30, 50, 70]);
  assert.equal(value(db, '(SELECT total(n) FROM numbers)'), 100);
  const iterator = db.prepare(WINDOW).iterate();
  assert.equal(iterator.next().value.v, 10);
  iterator.return();
  db.prepare(WINDOW).iterate().next();
  db.close();
});

test('what an aggregate throws comes out as the same object', () => {
  const db = numbers(1, 2, 3);
  const own = new Error('own');
  const fail = () => { throw own; };
  const same = (run) => assert.throws(run, (error) => error === own);
  for (const part of [{ start: fail }, { result: fail }, { inverse: fail }]) {
    db.aggregate('total', { ...total, inverse: (sum) => sum, ...part });
    same(() => values(db, WINDOW));
    same(() => db.exec(WINDOW));
  }
  db.aggregate('total', { start: 0, step: (sum, n) => db.prepare('SELECT ? + ? AS v').get(sum, n).v });
  assert.equal(value(db, '(SELECT total(n) FROM numbers)'), 6);
  db.aggregate('total', { start: 0, step: (sum, n) => { db.close(); return n; } });
  // (Node 24 loses what `step` throws when `result` then returns)
  if (globalThis.it) assert.throws(() => value(db, '(SELECT total(n) FROM numbers)'), stateError('database cannot be closed while in a callback'));
  assert.equal(db.isOpen, true);
});

test('aggregate() checks its options in the order of Node', () => {
  const db = numbers();
  const step = () => 1;
  for (const [options, message] of [
    [{}, 'The "options.start" argument must be a function or a primitive value.'],
    [{ start: 1, varargs: 1 }, 'The "options.step" argument must be a function.'],
    [{ start: 1, step, useBigIntArguments: 1, varargs: 1 }, 'The "options.useBigIntArguments" argument must be a boolean.'],
    [{ start: 1, step, varargs: 1, directOnly: 1 }, 'The "options.varargs" argument must be a boolean.'],
    [{ start: 1, step, directOnly: 1, inverse: 1 }, 'The "options.directOnly" argument must be a boolean.'],
    [{ start: 1, step, inverse: 1 }, 'The "options.inverse" argument must be a function.'],
  ]) assert.throws(() => db.aggregate('total', options), typeError(message));
});

test('SQL has the functions of the SQLite in Node', () => {
  const db = numbers();
  assert.deepEqual(['sqrt(9)', 'pow(2, 3)', 'ceil(1.2)', "geopoly_area('[[0,0],[2,0],[2,1],[0,0]]')"].map((sql) => value(db, sql)), [3, 8, 2, 1]);
});

test('a session records changes, which another database applies', () => {
  const source = orchard();
  const target = orchard();
  const session = source.createSession();
  const boxes = source.createSession({ table: 'box', db: 'main' });
  assert.ok(session instanceof Session);
  source.exec("INSERT INTO fruit VALUES (1, 'apple'), (2, 'plum'); INSERT INTO box VALUES (1, 9)");
  const changes = session.changeset();
  assert.equal(changes.constructor, Uint8Array);
  assert.ok(boxes.changeset().length < changes.length && boxes.patchset().length > 0);
  assert.equal(target.applyChangeset(changes), true);
  assert.deepEqual(values(target, 'SELECT name AS v FROM fruit'), ['apple', 'plum']);
  assert.equal(session.close(), undefined);
  assert.throws(() => session.close(), stateError('session is not open'));
  assert.throws(() => session.changeset(), stateError('session is not open'));
  assert.equal(session[Symbol.dispose](), undefined);
  assert.equal(orchard().createSession().changeset().length, 0);
  source.close();
  assert.throws(() => boxes.changeset(), stateError('database is not open'));
  source.open();
  assert.throws(() => boxes.changeset(), stateError('session is not open'));
  assert.throws(() => new Session(), { code: 'ERR_ILLEGAL_CONSTRUCTOR' });
  assert.throws(() => source.createSession(null), typeError('The "options" argument must be an object.'));
  assert.throws(() => source.createSession({ table: 1 }), typeError('The "options.table" argument must be a string.'));
  assert.throws(() => source.createSession({ db: 1 }), typeError('The "options.db" argument must be a string.'));
});

test('applyChangeset() asks about conflicts and tables', () => {
  const source = orchard();
  const session = source.createSession();
  source.exec("INSERT INTO fruit VALUES (1, 'new'); INSERT INTO box VALUES (1, 9)");
  const changes = session.changeset();
  const taken = () => { const db = orchard(); db.exec("INSERT INTO fruit VALUES (1, 'old')"); return db; };
  assert.equal(taken().applyChangeset(changes), false, 'a conflict ends it');
  const db = taken();
  const kinds = [];
  assert.equal(db.applyChangeset(changes, { onConflict: (kind) => { kinds.push(kind); return constants.SQLITE_CHANGESET_REPLACE; } }), true);
  assert.deepEqual(kinds, [constants.SQLITE_CHANGESET_CONFLICT]);
  assert.equal(value(db, '(SELECT name FROM fruit)'), 'new');
  const only = orchard();
  const tables = [];
  assert.equal(only.applyChangeset(changes, { filter: (table) => { tables.push(table); return table === 'box'; } }), true);
  assert.deepEqual(tables.sort(), ['box', 'fruit']);
  assert.equal(value(only, '(SELECT count(*) FROM fruit) + 10 * (SELECT count(*) FROM box)'), 10);
  const misuse = { code: 'ERR_SQLITE_ERROR', errcode: 21, errstr: undefined, message: 'bad parameter or other API misuse' };
  for (const answer of [undefined, 'x', 1.5, 99]) {
    assert.throws(() => taken().applyChangeset(changes, { onConflict: () => answer }), ({ code, errcode, errstr, message }) => {
      assert.deepEqual({ code, errcode, errstr, message }, misuse);
      return true;
    });
  }
  const own = new Error('own');
  const fail = () => { throw own; };
  for (const options of [{ onConflict: fail }, { filter: fail }]) assert.throws(() => taken().applyChangeset(changes, options), (error) => error === own);
  assert.throws(() => db.applyChangeset(changes, { filter: () => db.close() }), stateError('database cannot be closed while in a callback'));
  assert.throws(() => db.applyChangeset('x'), typeError('The "changeset" argument must be a Uint8Array.'));
  assert.throws(() => db.applyChangeset(changes, null), typeError('The "options" argument must be an object.'));
  assert.throws(() => db.applyChangeset(changes, { onConflict: 1 }), typeError('The "options.onConflict" argument must be a function.'));
  assert.throws(() => db.applyChangeset(changes, { filter: undefined }), typeError('The "options.filter" argument must be a function.'));
});

test('serialize() and deserialize() copy a database', () => {
  const db = orchard();
  db.exec("INSERT INTO fruit VALUES (1, 'apple')");
  const bytes = db.serialize();
  assert.equal(Buffer.from(bytes.subarray(0, 15)).toString(), 'SQLite format 3');
  const copy = new DatabaseSync(':memory:');
  const before = copy.prepare('SELECT 1');
  assert.equal(copy.deserialize(bytes), undefined);
  assert.throws(() => before.get(), stateError('statement has been finalized'));
  copy.exec("INSERT INTO fruit VALUES (2, 'plum')");
  assert.deepEqual(values(copy, 'SELECT name AS v FROM fruit'), ['apple', 'plum']);
  assert.throws(() => copy.serialize(1), typeError('The "dbName" argument must be a string.'));
  assert.throws(() => copy.deserialize('x'), typeError('The "buffer" argument must be a Uint8Array.'));
  assert.throws(() => copy.deserialize(new Uint8Array(0)), { name: 'TypeError', code: 'ERR_INVALID_ARG_VALUE' });
  assert.throws(() => copy.deserialize(bytes, { dbName: 1 }), typeError('The "options.dbName" argument must be a string.'));
  copy.function('swap', () => copy.deserialize(bytes));
  assert.throws(() => value(copy, 'swap()'), stateError('database cannot be deserialized while in a callback'));
});

test('deserialize() leaves a database that is read alone', async () => {
  const locked = { code: 'ERR_SQLITE_ERROR', errcode: 5, message: 'database is locked' };
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'sqlite-busy-'));
  const db = numbers();
  db.exec('WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c WHERE n < 50) INSERT INTO numbers SELECT zeroblob(4000) FROM c');
  const bytes = db.serialize();
  try {
    let asked = 0;
    const progress = () => {
      asked += 1;
      assert.throws(() => db.deserialize(bytes), locked);
      assert.throws(() => db.deserialize(bytes, { dbName: 'main\0x' }), locked);
      db.exec("ATTACH ':memory:' AS other");
      db.deserialize(bytes, { dbName: 'other' });
      db.exec('DETACH other');
    };
    const total = await backup(db, path.join(dir, 'a.db'), { rate: 20, progress });
    assert.ok(asked > 1 && total > 50);
    assert.equal(value(new DatabaseSync(path.join(dir, 'a.db')), '(SELECT count(*) FROM numbers)'), 50);
    db.deserialize(bytes);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
  db.exec('BEGIN; DELETE FROM numbers');
  const select = db.prepare('SELECT 1');
  assert.throws(() => db.deserialize(bytes), locked);
  assert.throws(() => select.get(), stateError('statement has been finalized'));
  db.exec('ROLLBACK; BEGIN');
  db.deserialize(bytes);
  assert.equal(value(db, '(SELECT count(*) FROM numbers)'), 50);
});

test('an iterator gets the names again after an older one ended', () => {
  const db = numbers(1, 2);
  const select = db.prepare('SELECT * FROM numbers');
  const older = select.iterate();
  const newer = select.iterate();
  newer.next();
  older.return();
  db.exec('ALTER TABLE numbers ADD COLUMN m DEFAULT 5');
  assert.deepEqual({ ...newer.next().value }, { n: 1, m: 5 });
});

test('setAuthorizer() allows, denies and ignores', () => {
  const db = orchard();
  db.exec("INSERT INTO fruit VALUES (1, 'apple')");
  const calls = [];
  assert.equal(db.setAuthorizer((...details) => { calls.push(details); return constants.SQLITE_OK; }), undefined);
  const select = db.prepare('SELECT name FROM fruit');
  assert.deepEqual(calls, [[constants.SQLITE_SELECT, null, null, null, null], [constants.SQLITE_READ, 'fruit', 'name', 'main', null]]);
  select.get();
  select.all();
  assert.equal(calls.length, 2, 'only prepare() asks');
  const onRead = (answer) => db.setAuthorizer((action) => (action === constants.SQLITE_READ ? answer : constants.SQLITE_OK));
  onRead(constants.SQLITE_DENY);
  const denied = { code: 'ERR_SQLITE_ERROR', errcode: 23, message: 'access to fruit.name is prohibited' };
  assert.throws(() => db.prepare('SELECT name FROM fruit'), denied);
  assert.throws(() => select.get(), denied, 'a prepared statement asks again');
  onRead(constants.SQLITE_IGNORE);
  assert.equal(value(db, '(SELECT name FROM fruit)'), null);
  for (const [answer, name, message] of [['x', 'TypeError', 'Authorizer callback must return an integer authorization code'], [3, 'RangeError', 'Authorizer callback returned a invalid authorization code']]) {
    db.setAuthorizer(() => answer);
    assert.throws(() => db.prepare('SELECT 1'), { name, message });
  }
  const own = new Error('own');
  db.setAuthorizer(() => { throw own; });
  assert.throws(() => db.exec('SELECT 1'), (error) => error === own);
  db.setAuthorizer(null);
  assert.equal(value(db, '1'), 1);
  assert.throws(() => db.setAuthorizer(undefined), typeError('The "callback" argument must be a function or null.'));
});

test('an authorizer cannot use its database', () => {
  const db = orchard();
  const select = db.prepare('SELECT 1 AS v');
  const store = db.createTagStore();
  const session = db.createSession();
  const refused = stateError('database cannot be accessed from an authorizer callback');
  let checked = 0;
  db.setAuthorizer(() => {
    for (const use of [
      () => db.exec('SELECT 1'), () => db.prepare('SELECT 1'), () => select.get(), () => select.iterate(), () => db.function('f', () => 1), () => db.createSession(),
      () => db.setAuthorizer(null), () => db.serialize(), () => store.get`SELECT 1`, () => session.changeset(), () => { db.limits.attach = 1; }, () => db.enableDefensive(true),
    ]) assert.throws(use, refused);
    assert.throws(() => db.close(), stateError('database cannot be closed while in a callback'));
    assert.equal(select.sourceSQL, 'SELECT 1 AS v');
    checked += 1;
    return constants.SQLITE_OK;
  });
  db.exec('SELECT 2');
  assert.equal(checked, 1);
});

test('createTagStore() keeps statements by their SQL', () => {
  const db = orchard();
  const sql = db.createTagStore(2);
  assert.deepEqual([sql.capacity, sql.size, sql.db === db], [2, 0, true]);
  assert.deepEqual(sql.run`INSERT INTO fruit (name) VALUES (${'apple'})`, { changes: 1, lastInsertRowid: 1 });
  sql.run`INSERT INTO fruit (name) VALUES (${'plum'})`;
  assert.equal(sql.size, 1);
  assert.equal(sql.get`SELECT name FROM fruit WHERE id = ${2}`.name, 'plum');
  assert.equal(sql.all`SELECT name FROM fruit`.length, 2);
  assert.equal(sql.size, 2);
  const iterator = sql.iterate`SELECT name FROM fruit`;
  assert.equal(iterator.next().value.name, 'apple');
  sql.get`SELECT name FROM fruit`;
  assert.throws(() => iterator.next(), stateError('iterator was invalidated'));
  assert.throws(() => sql.get`SELECT ${1}, :named`, { code: 'ERR_INVALID_ARG_VALUE', message: 'SQLite parameters must be bound using template literal placeholders.' });
  assert.throws(() => sql.get`SELECT ${{}}`, typeError('Provided value cannot be bound to SQLite parameter 1.'));
  assert.throws(() => sql.get('SELECT 1'), typeError('First argument must be an array of strings (template literal).'));
  sql.clear();
  assert.equal(sql.size, 0);
  sql.get`SELECT 1`;
  db.close();
  assert.throws(() => sql.get`SELECT 1`, stateError('database is not open'));
  db.open();
  assert.equal(sql.get`SELECT 1 AS v`.v, 1);
  assert.throws(() => db.createTagStore('x'), typeError('The "maxSize" argument must be a positive integer.'));
  assert.throws(() => db.createTagStore(0), rangeError('The "maxSize" argument must be a positive integer.'));
});

test('a running iterator of a tag store goes on', () => {
  if (!globalThis.it && !process.version.startsWith('v24.')) return; // Node 26 ends it
  const db = numbers(1, 2, 3);
  const bytes = db.serialize();
  const running = db.createTagStore().iterate`SELECT n FROM numbers`;
  running.next();
  assert.throws(() => db.deserialize(bytes), { errcode: 5, message: 'database is locked' });
  assert.equal(running.next().value.n, 2);
  db.close();
  assert.equal(running.next().value.n, 3);
  assert.equal(running.next().done, true);
});

test('limits are read, set and given to the constructor', () => {
  const db = orchard({ limits: { attach: 0 } });
  assert.equal(db.limits.attach, 0);
  assert.throws(() => db.exec("ATTACH ':memory:' AS other"), { message: 'too many attached databases - max 0' });
  db.limits.attach = 3;
  assert.equal(db.limits.attach, 3);
  db.limits.attach = Infinity;
  assert.equal(db.limits.attach, 10);
  assert.throws(() => { db.limits.attach = 1.5; }, typeError('Limit value must be a non-negative integer or Infinity.'));
  assert.throws(() => { db.limits.attach = -1; }, rangeError('Limit value must be non-negative.'));
  assert.throws(() => orchard({ limits: { attach: 'x' } }), typeError('The "options.limits.attach" argument must be an integer.'));
  assert.throws(() => orchard({ limits: { attach: -1 } }), rangeError('The "options.limits.attach" argument must be non-negative.'));
  db.close();
  assert.throws(() => db.limits.attach, stateError('database is not open'));
});

test('the first value is an object of names unless it is bytes', () => {
  const db = orchard();
  const first = (sql, given) => db.prepare(sql).get(given).v;
  assert.equal(first('SELECT ? AS v', () => {}), null);
  assert.equal(first('SELECT $a AS v', Object.assign(() => {}, { a: 5 })), 5);
  assert.deepEqual(first('SELECT ? AS v', new SharedArrayBuffer(2)), new Uint8Array(2));
  assert.throws(() => db.prepare('SELECT ?, ?').get(1, () => {}), typeError('Provided value cannot be bound to SQLite parameter 2.'));
});

test('a length that is no count is refused', () => {
  if (!globalThis.it && !process.version.startsWith('v24.')) return; // Node 26 converts it
  const db = orchard();
  for (const length of [undefined, Infinity, NaN, 2 ** 40, 5000]) {
    const callback = Object.defineProperty(() => 1, 'length', { value: length });
    assert.throws(() => db.function('f', callback), { code: 'ERR_SQLITE_ERROR', errcode: 0, message: 'not an error' });
    assert.throws(() => db.aggregate('f', { start: 0, step: callback }), { code: 'ERR_SQLITE_ERROR', errcode: 0, message: 'not an error' });
  }
});

test('a length that is no whole number still gives a count', () => {
  if (!globalThis.it && !process.version.startsWith('v24.')) return;
  for (const [length, call] of [[1.5, 'f(1)'], [true, 'f(1)'], ['2', 'f()'], [null, 'f()'], [{}, 'f()']]) {
    const db = orchard();
    assert.equal(db.function('f', Object.defineProperty(() => 7, 'length', { value: length })), undefined);
    assert.equal(value(db, call), 7);
  }
  assert.throws(() => orchard().aggregate('f'), { name: 'TypeError', message: "Cannot read properties of undefined (reading 'start')" });
});

test('extensions load only when they are allowed', () => {
  const db = orchard();
  assert.throws(() => db.loadExtension('/nowhere/x'), stateError('extension loading is not allowed'));
  assert.throws(() => db.enableLoadExtension(true), stateError('Cannot enable extension loading because it was disabled at database creation.'));
  assert.throws(() => db.enableLoadExtension(1), typeError('The "allow" argument must be a boolean.'));
  const open = orchard({ allowExtension: true });
  assert.throws(() => open.loadExtension('/nowhere/x'), { code: 'ERR_LOAD_SQLITE_EXTENSION' });
  assert.throws(() => open.loadExtension(1), typeError('The "path" argument must be a string.'));
  open.enableLoadExtension(false);
  assert.throws(() => open.loadExtension('/nowhere/x'), stateError('extension loading is not allowed'));
});

test('backup() copies to a file, a part at a time', async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'sqlite-backup-'));
  const file = (name) => path.join(dir, name);
  const db = numbers();
  db.exec('WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c WHERE n < 50) INSERT INTO numbers SELECT zeroblob(4000) FROM c');
  try {
    const seen = [];
    const total = await backup(db, file('a.db'), { rate: 30, progress: (state) => seen.push(state) });
    assert.deepEqual(seen, [{ totalPages: total, remainingPages: total - 30 }]);
    const copy = new DatabaseSync(new URL(`file://${file('a.db')}?mode=ro`));
    assert.equal(value(copy, '(SELECT count(*) FROM numbers)'), 50);
    assert.equal(copy.location(), fs.realpathSync(file('a.db')));
    assert.throws(() => copy.exec('DROP TABLE numbers'), { message: 'attempt to write a readonly database' });
    copy.close();
    const before = process.cwd();
    process.chdir(dir);
    try { assert.equal(new DatabaseSync('a.db').location(), fs.realpathSync(file('a.db'))); } finally { process.chdir(before); }
    const own = new Error('own');
    await assert.rejects(backup(db, file('b.db'), { rate: 1, progress: () => { throw own; } }), (error) => error === own);
    await assert.rejects(backup(db, file('none/c.db')), { code: 'ERR_SQLITE_ERROR', errcode: 14, message: 'unable to open database file' });
    await assert.rejects(backup(db, file('d.db'), { source: 'nope' }), { message: 'unknown database nope' });
    const running = backup(db, file('e.db'), { rate: 1 });
    db.close();
    assert.equal(await running, total, 'the source can close meanwhile');
    assert.throws(() => backup(db, file('f.db')), stateError('database is not open'));
    assert.throws(() => backup(), { code: 'ERR_INVALID_ARG_TYPE' });
    assert.throws(() => backup(orchard(), 1), typeError('The "path" argument must be a string, Uint8Array, or URL without null bytes.'));
    assert.throws(() => backup(orchard(), 'x', { rate: 0 }), rangeError('The "options.rate" argument must be a positive integer.'));
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('a timeout that is no 32-bit integer is refused', () => {
  const refused = typeError('The "options.timeout" argument must be an integer.');
  for (const timeout of [2 ** 31, -(2 ** 31) - 1, 2 ** 53, 1e300, 0.5, NaN]) {
    assert.throws(() => new DatabaseSync(':memory:', { timeout }), refused);
  }
  for (const timeout of [2 ** 31 - 1, -(2 ** 31), -1]) new DatabaseSync(':memory:', { timeout }).close();
});

test('it uses its own JSON and Buffer', () => {
  const db = new DatabaseSync(':memory:');
  const { parse, stringify } = JSON;
  const { Buffer } = globalThis;
  JSON.parse = () => 'mocked';
  JSON.stringify = () => 'mocked';
  globalThis.Buffer = undefined;
  let row;
  try { row = db.prepare('SELECT ? AS a, ? AS b').get('text', new Uint8Array([1, 2, 3]).subarray(1)); } finally {
    Object.assign(JSON, { parse, stringify });
    globalThis.Buffer = Buffer;
  }
  assert.deepEqual({ ...row }, { a: 'text', b: new Uint8Array([2, 3]) });
});

test('SQL without a statement is refused', () => {
  for (const sql of ['', '  ', '-- nothing']) {
    assert.throws(() => orchard().prepare(sql), { name: 'TypeError', code: 'ERR_INVALID_ARG_VALUE', message: 'The SQL query contains no statements.' });
  }
});

test('the smallest integer, empty buffers and null characters', () => {
  const db = orchard();
  const select = db.prepare('SELECT ? AS v');
  if (globalThis.it || process.version.startsWith('v24.')) { // Node 26 does otherwise
    assert.equal(select.get(-(2n ** 63n)).v, -(2 ** 63));
    assert.equal(select.get(new ArrayBuffer(0)).v, null);
  }
  assert.deepEqual(select.get(new Uint8Array(0)).v, new Uint8Array(0));
  const bytes = new DataView(new ArrayBuffer(2));
  structuredClone(bytes.buffer, { transfer: [bytes.buffer] });
  assert.deepEqual(select.get(bytes).v, new Uint8Array(0));
  assert.equal(select.get('a\0b').v, 'a\0b');
  assert.equal(db.prepare('SELECT $a AS v').get({ 'a\0x': 1 }).v, 1);
  assert.deepEqual(Object.keys(select.run(1)), ['changes', 'lastInsertRowid']);
});

test('a call without new and one for another object are refused', () => {
  const illegal = { name: 'TypeError', message: 'Illegal invocation' };
  const db = orchard();
  const statement = db.prepare('SELECT 1 AS v');
  const iterator = statement.iterate();
  assert.throws(() => DatabaseSync(':memory:'), { name: 'TypeError', code: 'ERR_CONSTRUCT_CALL_REQUIRED', message: 'Cannot call constructor without `new`' });
  for (const Class of [statement.constructor, Session]) assert.throws(() => Class(), { name: 'Error', code: 'ERR_ILLEGAL_CONSTRUCTOR' });
  for (const other of [undefined, 1, {}, statement]) assert.throws(() => db.exec.call(other, 'SELECT 1'), illegal);
  for (const other of [null, {}, db]) {
    assert.throws(() => statement.get.call(other), illegal);
    assert.throws(() => iterator.next.call(other), illegal);
  }
  class Own extends DatabaseSync { ask() { return this.prepare('SELECT 7 AS v').get().v; } }
  assert.equal(new Own(':memory:').ask(), 7);
  assert.ok(db instanceof DatabaseSync && db.constructor === DatabaseSync);
});
