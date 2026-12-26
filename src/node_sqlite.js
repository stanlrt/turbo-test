// node:sqlite, over the engine in node_sqlite.rs. Every call is one JSON request and one JSON
// response (`__ttSqlite`); the functions that SQLite is to call, and the object that a new
// statement or session belongs to, go beside the request. As in Node, the methods are enumerable,
// and the properties with a getter belong to each object.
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
    get defensive() { return nodeAtLeast(24); },
  };
  const UNBINDABLE = { unbindable: true };
  const CONSTRUCT = Symbol('construct');
  const states = new WeakMap();

  function fail(type, code, message) {
    throw makeError({ type, code, message });
  }
  function makeError({ type, code, message, errcode, errstr }) {
    const error = new globalThis[type](message);
    error.code = code;
    if (errcode !== undefined) Object.assign(error, { errcode, errstr });
    return error;
  }
  // Throws what a function that SQLite called has thrown, as the same object.
  const nativeCall = (request, ...values) => nativeText(__nativeJson(request), ...values);
  function nativeText(request, ...values) {
    const reply = __jsonIntrinsicParse(globalThis.__ttSqlite(request, ...values));
    if (reply.error) throw makeError(reply.error);
    return reply.ok;
  }
  // Booleans and ArrayBuffers bind from Node 24.21 / 26.8, `undefined` from Node 26.10; Node 22
  // refuses them all. `--node-features` is read at each use (turbo-test#453).
  const nodeAtLeast = (version) => (globalThis.__ttNodeFeatures || 22) >= version;
  const invalidState = (message) => fail('Error', 'ERR_INVALID_STATE', message);
  const argumentType = (message) => fail('TypeError', 'ERR_INVALID_ARG_TYPE', message);

  // ---- JavaScript values to the engine's cells, and back ----
  const EMPTY_BLOB = { blob: '' };
  function blobCell(buffer, offset, length) {
    return { blob: __bufferBase64String(new Uint8Array(buffer, offset, length)) };
  }
  const isBuffer = (value) => value instanceof ArrayBuffer || value instanceof SharedArrayBuffer;
  // Node 24 binds an empty one as NULL.
  function bufferCell(value) {
    if (value.byteLength > 0) return blobCell(value, 0, value.byteLength);
    return nodeAtLeast(26) ? EMPTY_BLOB : null;
  }
  // Nothing can be read of a detached buffer, not even an offset. Node 22 binds it as NULL.
  function viewCell(view) {
    if (view.buffer.detached) return nodeAtLeast(24) ? EMPTY_BLOB : null;
    return blobCell(view.buffer, view.byteOffset, view.byteLength);
  }
  function encodeObject(value) {
    if (value === null) return null;
    if (ArrayBuffer.isView(value)) return viewCell(value);
    if (nodeAtLeast(24) && isBuffer(value)) return bufferCell(value);
    return UNBINDABLE;
  }
  const ENCODERS = {
    number: (value) => ({ real: Object.is(value, -0) ? '-0' : String(value) }),
    bigint: (value) => ({ int: String(value) }),
    string: (value) => value,
    boolean: (value) => (nodeAtLeast(24) ? { int: value ? '1' : '0' } : UNBINDABLE),
    undefined: () => (nodeAtLeast(26) ? null : UNBINDABLE),
    object: encodeObject,
  };
  const encode = (value) => (ENCODERS[typeof value] || (() => UNBINDABLE))(value);

  const REVIVERS = {
    int: BigInt,
    real: Number,
    blob: (base64) => __bufferBase64Bytes(base64, base64.length),
  };
  function revive(cell) {
    if (cell === null || typeof cell !== 'object') return cell;
    const [[tag, text]] = Object.entries(cell);
    return REVIVERS[tag](text);
  }
  function shapeRow(columns, cells, asArray) {
    const values = cells.map(revive);
    if (asArray) return values;
    const row = Object.create(null);
    columns.forEach((name, index) => { row[name] = values[index]; });
    return row;
  }

  // The first argument is the named-parameter object unless it is a value that binds as a blob.
  function isNamedObject(value) {
    if (!isObject(value) || ArrayBuffer.isView(value)) return false;
    return !(nodeAtLeast(24) && isBuffer(value));
  }
  function splitArguments(args) {
    if (!isNamedObject(args[0])) return { positional: args.map(encode) };
    const named = Object.keys(args[0]).map((key) => [key, encode(args[0][key])]);
    return { named, positional: args.slice(1).map(encode) };
  }

  // ---- DatabaseSync options and arguments ----
  function timeoutOption(options) {
    if (options.timeout === undefined) return 0;
    if (!isInt32(options.timeout)) argumentType('The "options.timeout" argument must be an integer.');
    return options.timeout;
  }
  // Like Node, an `options` that is passed at all must be an object, `undefined` included.
  function readOptions(passed, options) {
    if (passed) requireObject(options, 'options');
    const source = passed ? options : {};
    return { timeout: timeoutOption(source), ...booleanOptions(source, OPTION_DEFAULTS), limits: limitsOption(source.limits) };
  }
  // The names of SQLite's limits, each at the index of its number.
  const LIMITS = [
    'length', 'sqlLength', 'column', 'exprDepth', 'compoundSelect', 'vdbeOp',
    'functionArg', 'attach', 'likePatternLength', 'variableNumber', 'triggerDepth',
  ];
  function limitOption(value, name) {
    if (!isInt32(value)) argumentType(`The "options.limits.${name}" argument must be an integer.`);
    if (value < 0) fail('RangeError', 'ERR_OUT_OF_RANGE', `The "options.limits.${name}" argument must be non-negative.`);
    return value;
  }
  function limitsOption(limits) {
    if (limits === undefined) return [];
    requireObject(limits, 'options.limits');
    const given = LIMITS.map((name, limit) => [limit, limits[name], name]).filter(([, value]) => value !== undefined);
    return given.map(([limit, value, name]) => [limit, limitOption(value, name)]);
  }
  function limitValue(value) {
    if (value === Infinity) return 2 ** 31 - 1;
    if (!isInt32(value)) argumentType('Limit value must be a non-negative integer or Infinity.');
    if (value < 0) fail('RangeError', 'ERR_OUT_OF_RANGE', 'Limit value must be non-negative.');
    return value;
  }
  function limitsOf(database) {
    const limits = {};
    LIMITS.forEach((name, limit) => Object.defineProperty(limits, name, {
      enumerable: true,
      get: () => nativeCall({ op: 'limit', id: openState(database).id, limit }),
      set: (value) => { nativeCall({ op: 'limit', id: usableState(database).id, limit, value: limitValue(value) }); },
    }));
    return limits;
  }
  const isObject = (value) => (typeof value === 'object' && value !== null) || typeof value === 'function';
  function requireObject(value, name) {
    if (!isObject(value)) argumentType(`The "${name}" argument must be an object.`);
  }
  // The named boolean options, in the order Node reads them; the ones not given are `defaults`.
  function booleanOptions(options, defaults) {
    const chosen = { ...defaults };
    for (const key of Object.keys(defaults)) {
      const value = options[key];
      if (value === undefined) continue;
      chosen[key] = requireBoolean(value, `options.${key}`);
    }
    return chosen;
  }
  const isInt32 = (value) => typeof value === 'number' && (value | 0) === value;
  const isBytes = (value) => ArrayBuffer.isView(value) && value[Symbol.toStringTag] === 'Uint8Array';
  function requireFunction(value, name) {
    if (typeof value !== 'function') argumentType(`The "${name}" argument must be a function.`);
    return value;
  }
  function requireString(value, name) {
    if (typeof value !== 'string') argumentType(`The "${name}" argument must be a string.`);
    return value;
  }
  const stringOr = (value, fallback, name) => (value === undefined ? fallback : requireString(value, name));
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
    if (isBytes(path)) return withoutNull(__utf8Decode(path));
    if (!isObject(path)) return withoutNull(path);
    const href = withoutNull(path.href);
    return href === undefined ? undefined : fileUrl(href);
  }
  function locationOf(path) {
    const text = pathText(path);
    if (text === undefined) argumentType('The "path" argument must be a string, Uint8Array, or URL without null bytes.');
    return fromCwd(text);
  }
  function requireBoolean(value, name) {
    if (typeof value !== 'boolean') argumentType(`The "${name}" argument must be a boolean.`);
    return value;
  }
  function openState(database) {
    const state = states.get(database);
    if (!state.id) invalidState('database is not open');
    return state;
  }
  // SQLite's authorizer must not use the connection that calls it.
  const refuseAuthorizer = () => invalidState('database cannot be accessed from an authorizer callback');
  function usableState(database) {
    const state = openState(database);
    if (state.authorizing > 0) refuseAuthorizer();
    return state;
  }
  // A method as Node's are: enumerable, of the length 0 whatever it takes, and for its own objects.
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

  function statementFlags({ returnArrays, readBigInts, allowBareNamedParameters, allowUnknownNamedParameters }, options) {
    const flags = { returnArrays, readBigInts, allowBareNamedParameters, allowUnknownNamedParameters };
    if (options === undefined) return flags;
    requireObject(options, 'options');
    return booleanOptions(options, flags);
  }
  // Node reads a number without its fraction, `true` as 1 and any other value as 0. SQLite refuses
  // the count of what does not fit, and of `undefined`.
  const REFUSED_COUNT = 2 ** 31 - 1;
  function argumentCount({ length }) {
    if (length === undefined) return REFUSED_COUNT;
    if (typeof length !== 'number') return length === true ? 1 : 0;
    const count = Math.trunc(length) + 0;
    return isInt32(count) ? count : REFUSED_COUNT;
  }
  // `DatabaseSync.function(name[, options], fn)`: the options are there only with three arguments.
  const FUNCTION_DEFAULTS = { useBigIntArguments: false, varargs: false, deterministic: false, directOnly: false };
  function functionOptions(args) {
    if (args.length < 3) return FUNCTION_DEFAULTS;
    requireObject(args[1], 'options');
    return booleanOptions(args[1], FUNCTION_DEFAULTS);
  }

  // `DatabaseSync.aggregate(name, options)`. The value of the group is not an argument of the SQL.
  const AGGREGATE_DEFAULTS = { useBigIntArguments: false, varargs: false, directOnly: false };
  function inverseCount(inverse) {
    const count = inverse === undefined ? 0 : argumentCount(inverse);
    return count === REFUSED_COUNT ? 0 : count;
  }
  function aggregateOptions(options) {
    const start = options.start;
    if (start === undefined) argumentType('The "options.start" argument must be a function or a primitive value.');
    const step = requireFunction(options.step, 'options.step');
    const { result } = options;
    const { varargs, ...flags } = booleanOptions(options, AGGREGATE_DEFAULTS);
    const { inverse } = options;
    if (inverse !== undefined) requireFunction(inverse, 'options.inverse');
    const count = varargs ? -1 : Math.max(argumentCount(step) - 1, inverseCount(inverse) - 1, 0);
    return { flags: { ...flags, count }, callbacks: [start, step, inverse, result] };
  }

  // The answer of an authorizer: allow, deny or ignore.
  function authorizationCode(code) {
    if (!isInt32(code)) throw new TypeError('Authorizer callback must return an integer authorization code');
    if (code < 0 || code > 2) throw new RangeError('Authorizer callback returned a invalid authorization code');
    return code;
  }
  function authorizerOf(state, callback) {
    return (...details) => {
      state.authorizing += 1;
      try { return authorizationCode(Reflect.apply(callback, undefined, details)); } finally { state.authorizing -= 1; }
    };
  }

  // Node 26 refuses the row id that a number does not hold exactly; before, it is rounded.
  function rowNumber(text) {
    const number = Number(text);
    if (Number.isSafeInteger(number) || !nodeAtLeast(26)) return number;
    return fail('RangeError', 'ERR_OUT_OF_RANGE', `Value is too large to be represented as a JavaScript number: ${text}`);
  }
  // What each way to run a statement makes of the engine's reply.
  const RESULTS = {
    run({ changes, rowid }, { readBigInts }) {
      const counter = readBigInts ? BigInt : rowNumber;
      const lastInsertRowid = counter(rowid);
      return nodeAtLeast(24) ? { changes: counter(changes), lastInsertRowid } : { lastInsertRowid, changes: counter(changes) };
    },
    get({ columns, rows }, { returnArrays }) {
      return rows.length ? shapeRow(columns, rows[0], returnArrays) : undefined;
    },
    all({ columns, rows }, { returnArrays }) {
      return rows.map((cells) => shapeRow(columns, cells, returnArrays));
    },
    iterate: (generation, flags, stepper) => new StatementSyncIterator(CONSTRUCT, stepper(generation), flags),
  };
  const STEPS = new Set(['run', 'get', 'all', 'iterate', 'next', 'finish']);
  // Runs a statement with the values of a template literal.
  let runTemplate;

  // The engine keeps the statement until `close()`, or until this object is collected.
  class StatementSync {
    #id;
    #state;
    #flags;
    static owns(value) { return #id in value; }

    constructor(token, state, sql, flags, tagged = false) {
      if (token !== CONSTRUCT) fail('Error', 'ERR_ILLEGAL_CONSTRUCTOR', 'Illegal constructor');
      this.#state = state;
      this.#flags = flags;
      this.#id = nativeCall({ op: 'prepare', id: state.id, sql, tagged }, this);
      defineGetters(this, StatementSync.#getters);
    }
    static #getters = {
      sourceSQL() { return this.#call('source'); },
      expandedSQL() { return this.#expanded(); },
    };
    static {
      runTemplate = (statement, op, values) => statement.#run(op, { positional: values.map(encode), template: true });
    }
    #guard(op) {
      if (this.#state.authorizing === 0 || !STEPS.has(op)) return;
      this.#call('source');
      refuseAuthorizer();
    }
    #call(op, request) {
      this.#guard(op);
      return nativeCall({ op, statement: this.#id, bigints: this.#flags.readBigInts, ...request });
    }
    #run(op, values) {
      const { allowBareNamedParameters: bare, allowUnknownNamedParameters: unknown } = this.#flags;
      const reply = this.#call(op, { ...values, bare, unknown });
      return RESULTS[op](reply, this.#flags, (generation) => this.#stepper(generation));
    }
    // An iterator sends the same requests for each row, so their text is made once.
    #stepper(generation) {
      const texts = new Map();
      return (op) => {
        this.#guard(op);
        const bigints = this.#flags.readBigInts;
        const key = bigints ? `${op} bigints` : op;
        if (!texts.has(key)) texts.set(key, __nativeJson({ op, statement: this.#id, bigints, generation }));
        return nativeText(texts.get(key));
      };
    }
    #setFlag(flag, enabled, name = flag) {
      this.#call('source');
      this.#flags[flag] = requireBoolean(enabled, name);
    }
    #expanded() {
      const sql = this.#call('expanded');
      if (sql === null) fail('Error', 'ERR_SQLITE_ERROR', 'Expanded SQL text would exceed configured limits');
      return sql;
    }
    iterate(...args) {
      return this.#run('iterate', splitArguments(args));
    }
    all(...args) {
      return this.#run('all', splitArguments(args));
    }
    get(...args) {
      return this.#run('get', splitArguments(args));
    }
    run(...args) {
      return this.#run('run', splitArguments(args));
    }
    columns() {
      return this.#call('columns').map((column) => Object.assign(Object.create(null), {
        column: column.column, database: column.database, name: column.name, table: column.table, type: column.type,
      }));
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
      this.#call('finalize');
    }
    [Symbol.dispose]() {
      try { this.#call('source'); } catch { return; }
      this.close();
    }
  }

  // Node's iterator results have no prototype.
  const iteratorResult = (value, done) => Object.assign(Object.create(null), { done, value });
  // Rows are stepped one `next()` at a time, with the flags the statement has then.
  const IteratorBase = globalThis.Iterator || Object;
  class StatementSyncIterator extends IteratorBase {
    #call;
    #flags;
    #finished = false;
    static owns(value) { return #call in value; }

    constructor(token, call, flags) {
      super();
      if (token !== CONSTRUCT) fail('Error', 'ERR_ILLEGAL_CONSTRUCTOR', 'Illegal constructor');
      this.#call = call;
      this.#flags = flags;
    }
    next() {
      if (this.#finished) return this.return();
      const reply = this.#call('next');
      if (reply.done) {
        this.#finished = nodeAtLeast(24); // Node 22 begins again
        return iteratorResult(null, true);
      }
      // (kept with the flags of the statement: in Node 22 its iterators share the rows)
      if (reply.columns) this.#flags.columns = reply.columns;
      return iteratorResult(shapeRow(this.#flags.columns, reply.row, this.#flags.returnArrays), false);
    }
    // After the end it only asks whether the statement is still there.
    return() {
      this.#call(this.#finished ? 'source' : 'finish');
      this.#finished = true;
      return iteratorResult(null, true);
    }
    [Symbol.iterator]() {
      return this;
    }
  }

  // `DatabaseSync.createSession()`: records the changes of a table, or of all.
  class Session {
    #id;
    #database;
    static owns(value) { return #id in value; }

    constructor(token, database, options) {
      if (token !== CONSTRUCT) fail('Error', 'ERR_ILLEGAL_CONSTRUCTOR', 'Illegal constructor');
      this.#database = database;
      this.#id = nativeCall({ op: 'session', id: usableState(database).id, ...options }, this);
    }
    #changes(patchset) {
      usableState(this.#database);
      return revive(nativeCall({ op: 'changes', session: this.#id, patchset }));
    }
    changeset() {
      return this.#changes(false);
    }
    patchset() {
      return this.#changes(true);
    }
    close() {
      openState(this.#database);
      nativeCall({ op: 'endSession', session: this.#id });
    }
    [Symbol.dispose]() {
      try { this.close(); } catch { /* it is closed, or in use */ }
    }
  }
  function sessionOptions(args) {
    const [options] = args;
    if (args.length > 0) requireObject(options, 'options');
    const own = (key, fallback) => (args.length > 0 && Object.hasOwn(options, key) ? requireString(options[key], `options.${key}`) : fallback);
    return { table: own('table', ''), db: own('db', 'main') };
  }

  // `DatabaseSync.createTagStore()`: statements by the SQL of a template literal, the least used
  // one first. Closing the database finalizes them, so each is known by the opening it is from.
  class SQLTagStore {
    #database;
    #capacity;
    #statements = new Map();
    static owns(value) { return #capacity in value; }

    constructor(token, database, capacity) {
      if (token !== CONSTRUCT) fail('Error', 'ERR_ILLEGAL_CONSTRUCTOR', 'Illegal constructor');
      this.#database = database;
      this.#capacity = capacity;
      defineGetters(this, SQLTagStore.#getters);
    }
    static #getters = {
      capacity() { return this.#capacity; },
      db() { return this.#database; },
      size() { return this.#statements.size; },
    };
    #cached(sql, { opening }) {
      const entry = this.#statements.get(sql);
      this.#statements.delete(sql);
      return entry?.opening === opening ? entry : undefined;
    }
    #run(op, strings, values) {
      const state = usableState(this.#database);
      const sql = templateSql(strings, values.length);
      const entry = this.#cached(sql, state)
        ?? { opening: state.opening, statement: new StatementSync(CONSTRUCT, state, sql, statementFlags(state), true) };
      this.#statements.set(sql, entry);
      if (this.#statements.size > this.#capacity) this.#statements.delete(this.#statements.keys().next().value);
      return runTemplate(entry.statement, op, values);
    }
    get(strings, ...values) {
      return this.#run('get', strings, values);
    }
    all(strings, ...values) {
      return this.#run('all', strings, values);
    }
    iterate(strings, ...values) {
      return this.#run('iterate', strings, values);
    }
    run(strings, ...values) {
      return this.#run('run', strings, values);
    }
    clear() {
      this.#statements.clear();
    }
  }
  function templateSql(strings, count) {
    if (!Array.isArray(strings)) argumentType('First argument must be an array of strings (template literal).');
    return strings.map((part, index) => {
      if (typeof part !== 'string') argumentType('Template literal parts must be strings.');
      return index < count ? `${part}?` : part;
    }).join('');
  }
  function tagCapacity(maxSize) {
    const message = 'The "maxSize" argument must be a positive integer.';
    if (maxSize === undefined) return 1000;
    if (typeof maxSize !== 'number') argumentType(message);
    if (!isInt32(maxSize) || maxSize <= 0) fail('RangeError', 'ERR_OUT_OF_RANGE', message);
    return maxSize;
  }

  function changesetHandlers(options) {
    if (options === undefined) return [];
    requireObject(options, 'options');
    const { onConflict } = options;
    if (onConflict !== undefined) requireFunction(onConflict, 'options.onConflict');
    const filter = Object.hasOwn(options, 'filter') ? requireFunction(options.filter, 'options.filter') : undefined;
    return [onConflict, filter];
  }
  function databaseNameOption(options) {
    if (options === undefined) return 'main';
    requireObject(options, 'options');
    return stringOr(options.dbName, 'main', 'options.dbName');
  }

  const DATABASE_GETTERS = {
    isOpen() { return states.get(this).id !== 0; },
    isTransaction() { return nativeCall({ op: 'transaction', id: openState(this).id }); },
    limits() { return states.get(this).limitsObject ??= limitsOf(this); },
  };
  class DatabaseSync {
    static owns(value) { return states.has(value); }
    constructor(path, options) {
      const location = locationOf(path);
      const settings = readOptions(arguments.length > 1, options);
      states.set(this, { id: 0, location, authorizing: 0, opening: 0, extensions: settings.allowExtension, ...settings });
      defineGetters(this, DATABASE_GETTERS);
      this[Symbol.for('sqlite-type')] = 'node:sqlite';
      if (settings.open) this.open();
    }
    open() {
      const state = states.get(this);
      if (state.id) invalidState('database is already open');
      state.id = nativeCall({
        op: 'open', location: state.location, defensive: state.defensive, readOnly: state.readOnly, timeout: state.timeout,
        foreignKeys: state.enableForeignKeyConstraints, doubleQuotes: state.enableDoubleQuotedStringLiterals,
        allowExtension: state.allowExtension, limits: state.limits,
      });
      state.opening += 1;
    }
    close() {
      const state = openState(this);
      nativeCall({ op: 'close', id: state.id });
      state.id = 0;
    }
    prepare(sql, options) {
      const state = usableState(this);
      requireString(sql, 'sql');
      return new StatementSync(CONSTRUCT, state, sql, statementFlags(state, options));
    }
    exec(sql) {
      const { id } = usableState(this);
      nativeCall({ op: 'exec', id, sql: requireString(sql, 'sql') });
    }
    function(...args) {
      const { id } = usableState(this);
      const name = requireString(args[0], 'name');
      const { varargs, ...options } = functionOptions(args);
      const callback = requireFunction(args[args.length < 3 ? 1 : 2], 'function');
      nativeCall({ op: 'function', id, name, count: varargs ? -1 : argumentCount(callback), ...options }, undefined, callback);
    }
    createTagStore(...args) {
      usableState(this);
      return new SQLTagStore(CONSTRUCT, this, tagCapacity(args[0]));
    }
    location(...args) {
      const { id } = openState(this);
      return nativeCall({ op: 'location', id, name: stringOr(args[0], 'main', 'dbName') });
    }
    aggregate(...args) {
      const { id } = usableState(this);
      const [name, options] = args;
      const { flags, callbacks } = aggregateOptions(options);
      nativeCall({ op: 'aggregate', id, name: String(name), ...flags }, undefined, ...callbacks);
    }
    createSession(...args) {
      const options = sessionOptions(args);
      return new Session(CONSTRUCT, this, options);
    }
    applyChangeset(...args) {
      const { id } = usableState(this);
      const [changeset, options] = args;
      if (!isBytes(changeset)) argumentType('The "changeset" argument must be a Uint8Array.');
      return nativeCall({ op: 'apply', id, changeset: encode(changeset) }, undefined, ...changesetHandlers(options));
    }
    enableLoadExtension(...args) {
      const state = usableState(this);
      const allow = requireBoolean(args[0], 'allow');
      if (allow && !state.allowExtension) invalidState('Cannot enable extension loading because it was disabled at database creation.');
      state.extensions = allow;
      nativeCall({ op: 'extensions', id: state.id, allow });
    }
    enableDefensive(...args) {
      const { id } = usableState(this);
      nativeCall({ op: 'defensive', id, active: requireBoolean(args[0], 'active') });
    }
    loadExtension(...args) {
      if (!openState(this).extensions) invalidState('extension loading is not allowed');
      const { id } = usableState(this);
      const [path, entry] = args;
      nativeCall({ op: 'load', id, path: requireString(path, 'path'), entry: typeof entry === 'string' ? entry : null });
    }
    serialize(...args) {
      const { id } = usableState(this);
      return revive(nativeCall({ op: 'serialize', id, name: stringOr(args[0], 'main', 'dbName') }));
    }
    deserialize(...args) {
      const state = openState(this);
      nativeCall({ op: 'deserialize', id: state.id });
      const [buffer, options] = args;
      if (!isBytes(buffer)) argumentType('The "buffer" argument must be a Uint8Array.');
      if (buffer.byteLength === 0) fail('TypeError', 'ERR_INVALID_ARG_VALUE', 'The "buffer" argument must not be empty.');
      const name = databaseNameOption(options);
      state.opening += 1;
      nativeCall({ op: 'deserialize', id: state.id, name, bytes: encode(buffer) });
    }
    setAuthorizer(...args) {
      const state = usableState(this);
      const [callback] = args;
      if (callback !== null && typeof callback !== 'function') argumentType('The "callback" argument must be a function or null.');
      const authorizer = callback && authorizerOf(state, callback);
      nativeCall({ op: 'authorize', id: state.id }, undefined, authorizer);
    }
    // As in Node, this says nothing when the database is closed, or cannot close inside a callback.
    [Symbol.dispose]() {
      try { this.close(); } catch { /* it stays as it is */ }
    }
  }
  shown(StatementSyncIterator);
  shown(SQLTagStore);
  const classes = {
    DatabaseSync: shown(DatabaseSync, () => fail('TypeError', 'ERR_CONSTRUCT_CALL_REQUIRED', 'Cannot call constructor without `new`')),
    StatementSync: shown(StatementSync),
    Session: shown(Session),
  };

  const BACKUP_NAMES = { source: 'main', target: 'main' };
  function backupRate(rate) {
    if (rate === undefined) return 100;
    if (!isInt32(rate)) argumentType('The "options.rate" argument must be an integer.');
    if (rate <= 0) fail('RangeError', 'ERR_OUT_OF_RANGE', 'The "options.rate" argument must be a positive integer.');
    return rate;
  }
  function backupOptions(options) {
    const pages = backupRate(options.rate);
    const names = Object.entries(BACKUP_NAMES).map(([key, name]) => [key, stringOr(options[key], name, `options.${key}`)]);
    const { progress } = options;
    if (progress !== undefined) requireFunction(progress, 'options.progress');
    return { pages, progress, ...Object.fromEntries(names) };
  }
  // Node copies each part on another thread; here it is copied between turns of the event loop.
  async function copyPages(backup, pages, progress) {
    for (;;) {
      await __realTick();
      const state = nativeCall({ op: 'copy', backup, pages });
      if (state.remainingPages === 0) return state.totalPages;
      if (progress) Reflect.apply(progress, null, [state]);
    }
  }
  async function runBackup(id, location, { pages, progress, source, target }) {
    const backup = nativeCall({ op: 'backup', id, location, source, target });
    try {
      return await copyPages(backup, pages, progress);
    } finally {
      nativeCall({ op: 'endBackup', backup });
    }
  }
  // The arguments are checked at once; what fails later rejects the promise.
  function backup(sourceDb, path, ...rest) {
    requireObject(sourceDb, 'sourceDb');
    const { id } = openState(sourceDb);
    const location = locationOf(path);
    if (rest.length > 0) requireObject(rest[0], 'options');
    return runBackup(id, location, backupOptions(rest[0] ?? {}));
  }

  // SQLite's authorizer actions, each at the index of its number (0 is no longer used).
  const ACTIONS = [
    'COPY', 'CREATE_INDEX', 'CREATE_TABLE', 'CREATE_TEMP_INDEX', 'CREATE_TEMP_TABLE', 'CREATE_TEMP_TRIGGER',
    'CREATE_TEMP_VIEW', 'CREATE_TRIGGER', 'CREATE_VIEW', 'DELETE', 'DROP_INDEX', 'DROP_TABLE', 'DROP_TEMP_INDEX',
    'DROP_TEMP_TABLE', 'DROP_TEMP_TRIGGER', 'DROP_TEMP_VIEW', 'DROP_TRIGGER', 'DROP_VIEW', 'INSERT', 'PRAGMA', 'READ',
    'SELECT', 'TRANSACTION', 'UPDATE', 'ATTACH', 'DETACH', 'ALTER_TABLE', 'REINDEX', 'ANALYZE', 'CREATE_VTABLE',
    'DROP_VTABLE', 'FUNCTION', 'SAVEPOINT', 'RECURSIVE',
  ];
  const constants = {
    SQLITE_CHANGESET_OMIT: 0,
    SQLITE_CHANGESET_REPLACE: 1,
    SQLITE_CHANGESET_ABORT: 2,
    SQLITE_CHANGESET_DATA: 1,
    SQLITE_CHANGESET_NOTFOUND: 2,
    SQLITE_CHANGESET_CONFLICT: 3,
    SQLITE_CHANGESET_CONSTRAINT: 4,
    SQLITE_CHANGESET_FOREIGN_KEY: 5,
    SQLITE_OK: 0,
    SQLITE_DENY: 1,
    SQLITE_IGNORE: 2,
  };
  ACTIONS.forEach((action, code) => { constants[`SQLITE_${action}`] = code; });
  return { ...classes, constants, backup };
})();
// What `require('node:sqlite')` returns: Node prints its ExperimentalWarning on each load,
// here once per file (a file's loads share one `__loop.gen`).
const __sqliteWarned = { generation: -1 };
function __sqliteLoad() {
  if (__sqliteWarned.generation !== __loop.gen) {
    __sqliteWarned.generation = __loop.gen;
    process.emitWarning('SQLite is an experimental feature and might change at any time', 'ExperimentalWarning');
  }
  return __sqlite;
}
