// node:sqlite (DatabaseSync, StatementSync, constants), over the engine in node_sqlite.rs. Every
// call is one JSON request and one JSON response (`__ttSqlite`), with the blobs beside them. As in
// Node, the methods are enumerable, and the properties with a getter belong to each object.
const __sqlite = (() => {
  const OPTION_DEFAULTS = {
    open: true,
    readOnly: false,
    enableForeignKeyConstraints: true,
    enableDoubleQuotedStringLiterals: false,
    allowExtension: false,
    readBigInts: false,
    returnArrays: false,
    allowBareNamedParameters: true,
    allowUnknownNamedParameters: false,
  };
  const UNBINDABLE = { unbindable: true };
  const CONSTRUCT = Symbol('construct');
  const states = new WeakMap();
  // Newer behaviour is opt-in: `--node-features` is read at each use (turbo-test#453).
  const nodeAtLeast = (version) => (globalThis.__ttNodeFeatures || 22) >= version;

  function fail(type, code, message) {
    throw makeError({ type, code, message });
  }
  function makeError({ type, code, message, errcode, errstr }) {
    const error = new globalThis[type](message);
    error.code = code;
    if (errcode !== undefined) Object.assign(error, { errcode, errstr });
    return error;
  }
  const invalidState = (message) => fail('Error', 'ERR_INVALID_STATE', message);
  const argumentType = (message) => fail('TypeError', 'ERR_INVALID_ARG_TYPE', message);

  // ---- requests ----
  // A test can replace the functions of JSON. Half a surrogate pair is an escape in JSON, which the
  // native side cannot read; Node writes U+FFFD.
  const { stringify } = JSON;
  function requestText(request) {
    const text = stringify(request);
    if (!text.includes('\\ud')) return text;
    return text.replace(/\\(?:ud[89a-f][0-9a-f]{2}|.)/g, (escape) => (escape.startsWith('\\ud') ? '\\ufffd' : escape));
  }
  // `owner` is the object that a new statement belongs to.
  function nativeCall(request, blobs = [], owner = undefined) {
    const response = globalThis.__ttSqlite(requestText(request), owner, ...blobs);
    if (response === undefined) fail('Error', 'ERR_STRING_TOO_LONG', 'Cannot create a string longer than 0x1fffffe8 characters');
    const [text, ...found] = typeof response === 'string' ? [response] : response;
    const reply = __jsonIntrinsicParse(text);
    if (reply.error) throw makeError(reply.error);
    return { value: reply.ok, blobs: found };
  }
  const ask = (request) => nativeCall(request).value;

  // ---- JavaScript values to the engine's cells, and back ----
  // Booleans and ArrayBuffers bind from Node 24.21 / 26.8, `undefined` from Node 26.10; Node 22
  // refuses them all.
  function blobCell(view, blobs) {
    if (view.buffer.detached && !nodeAtLeast(24)) return null;
    return { blob: blobs.push(view) - 1 };
  }
  // Node 24 binds an empty one as NULL.
  function bufferCell(buffer, blobs) {
    if (buffer.byteLength > 0) return blobCell(new Uint8Array(buffer), blobs);
    return nodeAtLeast(26) ? blobCell(new Uint8Array(0), blobs) : null;
  }
  const isBuffer = (value) => value instanceof ArrayBuffer || value instanceof SharedArrayBuffer;
  function objectCell(value, blobs) {
    if (value === null) return null;
    if (ArrayBuffer.isView(value)) return blobCell(value, blobs);
    return nodeAtLeast(24) && isBuffer(value) ? bufferCell(value, blobs) : UNBINDABLE;
  }
  const ENCODERS = {
    number: (value) => ({ real: Object.is(value, -0) ? '-0' : String(value) }),
    bigint: (value) => ({ int: String(value) }),
    string: (value) => value,
    boolean: (value) => (nodeAtLeast(24) ? { int: value ? '1' : '0' } : UNBINDABLE),
    undefined: () => (nodeAtLeast(26) ? null : UNBINDABLE),
    object: objectCell,
  };
  const encode = (value, blobs) => (ENCODERS[typeof value] || (() => UNBINDABLE))(value, blobs);

  const REVIVERS = { int: BigInt, real: Number, blob: (index, blobs) => blobs[index] };
  function revive(cell, blobs) {
    if (cell === null || typeof cell !== 'object') return cell;
    const [[tag, value]] = Object.entries(cell);
    return REVIVERS[tag](value, blobs);
  }
  function shapeRow(columns, cells, blobs, asArray) {
    const values = cells.map((cell) => revive(cell, blobs));
    if (asArray) return values;
    const row = Object.create(null);
    columns.forEach((name, index) => { row[name] = values[index]; });
    return row;
  }

  const isObject = (value) => (typeof value === 'object' && value !== null) || typeof value === 'function';
  // The first argument is the named-parameter object unless it is a value that binds as a blob.
  function isNamedObject(value) {
    if (!isObject(value) || ArrayBuffer.isView(value)) return false;
    return !(nodeAtLeast(24) && isBuffer(value));
  }
  function splitArguments(args, blobs) {
    if (!isNamedObject(args[0])) return { positional: args.map((value) => encode(value, blobs)) };
    const named = Object.keys(args[0]).map((key) => [key, encode(args[0][key], blobs)]);
    return { named, positional: args.slice(1).map((value) => encode(value, blobs)) };
  }

  // ---- options and arguments ----
  function requireObject(value, name) {
    if (!isObject(value)) argumentType(`The "${name}" argument must be an object.`);
  }
  function requireString(value, name) {
    if (typeof value !== 'string') argumentType(`The "${name}" argument must be a string.`);
    return value;
  }
  function requireBoolean(value, name) {
    if (typeof value !== 'boolean') argumentType(`The "${name}" argument must be a boolean.`);
    return value;
  }
  // The named boolean options; the ones not given are `defaults`.
  function booleanOptions(options, defaults) {
    const chosen = { ...defaults };
    for (const key of Object.keys(defaults)) {
      const value = options[key];
      if (value !== undefined) chosen[key] = requireBoolean(value, `options.${key}`);
    }
    return chosen;
  }
  function timeoutOption({ timeout = 0 }) {
    if ((timeout | 0) !== timeout) argumentType('The "options.timeout" argument must be an integer.');
    return timeout;
  }
  // Like Node, an `options` that is passed at all must be an object, `undefined` included.
  function readOptions(passed, options) {
    if (passed) requireObject(options, 'options');
    const source = passed ? options : {};
    const newer = nodeAtLeast(24) ? { defensive: true } : {};
    return { timeout: timeoutOption(source), ...booleanOptions(source, { ...OPTION_DEFAULTS, ...newer }) };
  }
  // `prepare()` takes options from Node 24 on.
  function statementFlags({ readBigInts, returnArrays, allowBareNamedParameters, allowUnknownNamedParameters }, options) {
    const flags = { returnArrays, readBigInts, allowBareNamedParameters, allowUnknownNamedParameters };
    if (options === undefined || !nodeAtLeast(24)) return flags;
    requireObject(options, 'options');
    return booleanOptions(options, flags);
  }

  // SQLite reads a `file:` URL itself, with its query.
  function fileUrl(href) {
    if (!URL.canParse(href)) fail('TypeError', 'ERR_INVALID_URL', 'Invalid URL');
    if (!href.startsWith('file:')) fail('TypeError', 'ERR_INVALID_URL_SCHEME', 'The URL must be of scheme file:');
    return href;
  }
  // `process.chdir()` moves only this isolate, and SQLite would use the directory of the process.
  function fromCwd(text) {
    if (!globalThis.__ttChdirActive || !text || /^(:memory:$|file:)/.test(text)) return text;
    return __path.resolve(text);
  }
  const withoutNull = (text) => (typeof text === 'string' && !text.includes('\0') ? text : undefined);
  function pathText(path) {
    if (ArrayBuffer.isView(path)) return withoutNull(__utf8Decode(new Uint8Array(path.buffer, path.byteOffset, path.byteLength)));
    if (!isObject(path)) return withoutNull(path);
    const href = withoutNull(path.href);
    return href === undefined ? undefined : fileUrl(href);
  }
  function locationOf(path) {
    const text = pathText(path);
    if (text === undefined) argumentType('The "path" argument must be a string, Uint8Array, or URL without null bytes.');
    return fromCwd(text);
  }
  function openState(database) {
    const state = states.get(database);
    if (!state.id) invalidState('database is not open');
    return state;
  }

  // ---- the shape of Node's classes ----
  // A method is enumerable, of the length 0 whatever it takes, and for its own objects.
  function showMethod(prototype, key, owns) {
    const method = prototype[key];
    const { [key]: value } = {
      [key](...args) {
        if (!isObject(this) || !owns(this)) throw new TypeError('Illegal invocation');
        return Reflect.apply(method, this, args);
      },
    };
    Object.defineProperty(value, 'length', { value: 0 });
    Object.defineProperty(prototype, key, { value, enumerable: true });
  }
  const refuseCall = () => fail('Error', 'ERR_ILLEGAL_CONSTRUCTOR', 'Illegal constructor');
  // The class with such methods; `refuse` answers a call without `new`.
  function shown(Class, refuse = refuseCall) {
    const { prototype, owns } = Class;
    delete Class.owns;
    Object.defineProperty(Class, 'length', { value: 0 });
    for (const key of Reflect.ownKeys(prototype)) if (key !== 'constructor') showMethod(prototype, key, owns);
    prototype.constructor = new Proxy(Class, { apply: refuse });
    return prototype.constructor;
  }
  // The objects of a class share the functions: V8 would keep a hidden class for each object.
  function defineGetters(object, getters) {
    for (const [key, get] of Object.entries(getters)) Object.defineProperty(object, key, { get, enumerable: true });
  }

  // Node 26 refuses the row id that a number does not hold exactly; before, it is rounded.
  function rowNumber(text) {
    const number = Number(text);
    if (Number.isSafeInteger(number) || !nodeAtLeast(26)) return number;
    return fail('RangeError', 'ERR_OUT_OF_RANGE', `Value is too large to be represented as a JavaScript number: ${text}`);
  }

  // The engine keeps the statement until `close()`, or until this object is collected.
  class StatementSync {
    #id;
    #flags;
    static owns(value) { return #id in value; }

    constructor(token, id, sql, flags) {
      if (token !== CONSTRUCT) refuseCall();
      this.#flags = flags;
      this.#id = nativeCall({ op: 'prepare', id, sql }, [], this).value;
      if (this.#id === null && nodeAtLeast(24)) fail('TypeError', 'ERR_INVALID_ARG_VALUE', 'The SQL query contains no statements.');
      defineGetters(this, StatementSync.#getters);
    }
    static #getters = {
      sourceSQL() { return this.#ask('source'); },
      expandedSQL() { return this.#ask('expanded'); },
    };
    #ask(op) {
      return ask({ op, statement: this.#id });
    }
    #run(op, args) {
      const { allowBareNamedParameters: bare, allowUnknownNamedParameters: unknown, readBigInts: bigints } = this.#flags;
      const blobs = [];
      return nativeCall({ op, statement: this.#id, ...splitArguments(args, blobs), bare, unknown, bigints }, blobs);
    }
    #rows(op, args) {
      const { value: { columns, rows }, blobs } = this.#run(op, args);
      return rows.map((cells) => shapeRow(columns, cells, blobs, this.#flags.returnArrays));
    }
    #setFlag(flag, enabled, name = flag) {
      this.#ask('source');
      this.#flags[flag] = requireBoolean(enabled, name);
    }
    iterate(...args) {
      const generation = this.#run('iterate', args).value;
      return new StatementSyncIterator(CONSTRUCT, this, { statement: this.#id, generation }, this.#flags);
    }
    all(...args) {
      return this.#rows('all', args);
    }
    get(...args) {
      return this.#rows('get', args)[0];
    }
    run(...args) {
      const { changes, rowid } = this.#run('run', args).value;
      const counter = this.#flags.readBigInts ? BigInt : rowNumber;
      const lastInsertRowid = counter(rowid);
      return nodeAtLeast(24) ? { changes: counter(changes), lastInsertRowid } : { lastInsertRowid, changes: counter(changes) };
    }
    columns() {
      return this.#ask('columns').map(({ column, database, name, table, type }) => Object.assign(Object.create(null), { column, database, name, table, type }));
    }
    setAllowBareNamedParameters(enabled) {
      this.#setFlag('allowBareNamedParameters', enabled);
    }
    setAllowUnknownNamedParameters(enabled) {
      this.#setFlag('allowUnknownNamedParameters', enabled, 'enabled');
    }
    setReadBigInts(enabled) {
      this.#setFlag('readBigInts', enabled);
    }
    setReturnArrays(enabled) {
      this.#setFlag('returnArrays', enabled);
    }
    close() {
      this.#ask('finalize');
    }
    [Symbol.dispose]() {
      try { this.close(); } catch { /* it is closed */ }
    }
  }

  // Node's iterator results have no prototype.
  const iteratorResult = (value, done) => Object.assign(Object.create(null), { done, value });
  // Rows are stepped one `next()` at a time, with the flags the statement has then.
  const IteratorBase = globalThis.Iterator || Object;
  class StatementSyncIterator extends IteratorBase {
    #statement; // (only held: the engine drops a statement whose object is collected)
    #request;
    #flags;
    #finished = false;
    static owns(value) { return #request in value; }

    constructor(token, statement, request, flags) {
      super();
      if (token !== CONSTRUCT) refuseCall();
      this.#statement = statement;
      this.#request = request;
      this.#flags = flags;
    }
    next() {
      if (this.#finished) return this.return();
      const flags = this.#flags;
      const { value, blobs } = nativeCall({ op: 'next', ...this.#request, bigints: flags.readBigInts });
      if (value.done) {
        this.#finished = nodeAtLeast(24); // Node 22 begins again
        return iteratorResult(null, true);
      }
      // (kept with the flags of the statement: in Node 22 its iterators share the rows)
      if (value.columns) flags.columns = value.columns;
      return iteratorResult(shapeRow(flags.columns, value.row, blobs, flags.returnArrays), false);
    }
    // After the end it only asks whether the statement is still there.
    return() {
      ask({ op: this.#finished ? 'source' : 'finish', ...this.#request });
      this.#finished = true;
      return iteratorResult(null, true);
    }
    [Symbol.iterator]() {
      return this;
    }
  }

  const DATABASE_GETTERS = {
    isOpen() { return states.get(this).id !== 0; },
    isTransaction() { return ask({ op: 'transaction', id: openState(this).id }); },
  };
  class DatabaseSync {
    static owns(value) { return states.has(value); }

    constructor(path, options) {
      const location = locationOf(path);
      const settings = readOptions(arguments.length > 1, options);
      states.set(this, { id: 0, location, ...settings });
      defineGetters(this, DATABASE_GETTERS);
      this[Symbol.for('sqlite-type')] = 'node:sqlite';
      if (settings.open) this.open();
    }
    open() {
      const state = states.get(this);
      if (state.id) invalidState('database is already open');
      const { location, defensive, readOnly, timeout, enableForeignKeyConstraints: foreignKeys, enableDoubleQuotedStringLiterals: doubleQuotes } = state;
      state.id = ask({ op: 'open', location, defensive, readOnly, timeout, foreignKeys, doubleQuotes });
    }
    close() {
      const state = openState(this);
      ask({ op: 'close', id: state.id });
      state.id = 0;
    }
    prepare(sql, options) {
      const state = openState(this);
      requireString(sql, 'sql');
      return new StatementSync(CONSTRUCT, state.id, sql, statementFlags(state, options));
    }
    exec(sql) {
      const { id } = openState(this);
      ask({ op: 'exec', id, sql: requireString(sql, 'sql') });
    }
    location(name = 'main') {
      const { id } = openState(this);
      return ask({ op: 'location', id, name: requireString(name, 'dbName') });
    }
    [Symbol.dispose]() {
      if (states.get(this).id) this.close();
    }
  }

  const constants = {
    SQLITE_CHANGESET_OMIT: 0,
    SQLITE_CHANGESET_REPLACE: 1,
    SQLITE_CHANGESET_ABORT: 2,
    SQLITE_CHANGESET_DATA: 1,
    SQLITE_CHANGESET_NOTFOUND: 2,
    SQLITE_CHANGESET_CONFLICT: 3,
    SQLITE_CHANGESET_CONSTRAINT: 4,
    SQLITE_CHANGESET_FOREIGN_KEY: 5,
  };
  shown(StatementSyncIterator);
  return {
    DatabaseSync: shown(DatabaseSync, () => fail('TypeError', 'ERR_CONSTRUCT_CALL_REQUIRED', 'Cannot call constructor without `new`')),
    StatementSync: shown(StatementSync),
    constants,
  };
})();
// What `require('node:sqlite')` returns. Node 22 prints its ExperimentalWarning once per process,
// here once per file (a file's loads share one `__loop.gen`).
const __sqliteLoaded = { generation: -1 };
function __sqliteLoad() {
  if (__sqliteLoaded.generation === __loop.gen) return __sqlite;
  __sqliteLoaded.generation = __loop.gen;
  if (globalThis.__ttNodeFeatures >= 24) return __sqlite;
  // Only Node 24 can close a statement.
  for (const key of ['close', Symbol.dispose]) delete __sqlite.StatementSync.prototype[key];
  process.emitWarning('SQLite is an experimental feature and might change at any time', 'ExperimentalWarning');
  return __sqlite;
}
