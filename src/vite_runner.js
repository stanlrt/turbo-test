// Vite module runner (TURBO_VITE_MODULES): app modules are fetched from the project's own Vite
// host as Vitest's worker gets them (scripts/vite-module-fetch.mjs), and evaluated
// with Vitest 5.1.2's evaluator wrapper and CJS globals (module-evaluator.js, MIT), so V8 runs the
// same code Vitest runs. Externalized modules load through the runner's native loader; `vitest`
// is the runtime's own API. Mocks follow Vitest's mocker for factory mocks, importOriginal /
// importActual, doMock / doUnmock and resetModules; automocking fails explicitly.
const __viteRunner = ((Promise) => { // (a test can replace the global one)
  const CODE_DEFINITION = "'use strict';async (__vite_ssr_exports__,__vite_ssr_import_meta__,__vite_ssr_import__,__vite_ssr_dynamic_import__,__vite_ssr_exportAll__,__vite_ssr_exportName__,__filename,__dirname,module,exports,require)=>{{";
  const state = { project: '', env: 'ssr', entry: '', stack: [], viteDebug: false };
  // id -> { exports, promise, evaluated, file, url }
  let modules = new Map();
  let setupMocks = new Map(); // what the setup files of a kept isolate have mocked
  // resolved id -> { raw, factory } (factory undefined: automock)
  const mocks = new Map();
  const mockExports = new Map();
  const mockFiles = new Set(); // the keys of the mocks from files in __mocks__
  const fetchCache = new Map();
  const resolveCache = new Map();
  const externalCache = new Map();

  function viteError(err) {
    const error = new Error(err.message);
    if (err.name) error.name = err.name;
    if (err.stack) error.stack = err.stack;
    if (err.code) error.code = err.code;
    if (err.frame) error.frame = err.frame;
    return error;
  }
  function request(message) {
    const raw = globalThis.__ttViteRequest(JSON.stringify({ project: state.project, env: state.env, ...message }));
    let reply;
    try { reply = JSON.parse(raw); } catch (error) {
      throw new Error(`[turbo-test] unreadable Vite host reply to ${message.op} ${message.url ?? message.id}: ${error.message}: ${String(raw).slice(0, 200)}`);
    }
    if (reply.error) throw viteError(reply.error);
    return reply;
  }
  // Vitest's error for a module that Vite did not find. An import() of a relative path names it from
  // the root of the project, as Vite's runner has resolved it by then.
  const isUnresolved = ({ code, message }) => code === 'ERR_LOAD_URL' || /Failed to load url|^Cannot find module '/.test(message);
  function notFound(cause, url, importer, dynamic) {
    if (!isUnresolved(cause)) return cause;
    if (url.startsWith('node:')) return __refusalError(globalThis.__ttPackageRefusal(url, importer || '', true));
    const fromRoot = dynamic && url.startsWith('.') && importer;
    const id = fromRoot ? '/' + __path.relative('', __path.resolve(globalThis.__dirnameOf(importer), url)) : url;
    const kind = /^(?![a-zA-Z]:)[\w@](?!.*:\/\/)/.test(id) ? 'package' : 'module';
    const error = new Error(`Cannot find ${kind} '${id}'${importer ? ` imported from ${importer}` : ''}`);
    return Object.assign(error, { code: 'ERR_MODULE_NOT_FOUND' });
  }
  function fetchModule(url, importer, dynamic) {
    try { return fetchReply(url, importer); } catch (error) { throw notFound(error, url, importer, dynamic); }
  }
  const fetchReply = (url, importer) => {
    if (state.viteDebug) globalThis.log?.(`[vite] fetch ${url} from ${importer}`);
    const imp = importer || '';
    const globalUrl = url.charCodeAt(0) === 47 || url.startsWith('file://') || url.startsWith('data:') || url.startsWith('node:');
    const key = `${state.project}\0${state.env}\0${globalUrl ? '' : imp}\0${url}`;
    let reply = fetchCache.get(key);
    if (!reply) {
      reply = typeof globalThis.__ttViteFetch === 'function'
        ? globalThis.__ttViteFetch(state.project, state.env, url, imp)
        : request({ op: 'fetch', url, importer });
      fetchCache.set(key, reply);
    }
    return reply;
  };
  const resolveId = (raw, importer) => {
    const imp = importer || '';
    const key = `${state.project}\0${state.env}\0${imp}\0${raw}`;
    let reply = resolveCache.get(key);
    if (!reply) {
      reply = typeof globalThis.__ttViteResolve === 'function'
        ? globalThis.__ttViteResolve(state.project, state.env, raw, imp)
        : request({ op: 'resolve', id: raw, importer });
      resolveCache.set(key, reply);
    }
    return reply;
  };

  const toPath = (value) => (String(value).startsWith('file://') ? globalThis.__fileURLToPath(value) : String(value));
  const isPrimitive = (v) => v === null || (typeof v !== 'object' && typeof v !== 'function');

  function defineExport(exports, key, getter) {
    Object.defineProperty(exports, key, { enumerable: true, configurable: true, get: getter });
  }
  function exportAll(exports, sourceModule) {
    if (exports === sourceModule) return;
    if (isPrimitive(sourceModule) || Array.isArray(sourceModule) || sourceModule instanceof Promise) return;
    for (const key in sourceModule) {
      if (key !== 'default' && !(key in exports)) {
        try { defineExport(exports, key, () => sourceModule[key]); } catch {}
      }
    }
  }

  // Vitest's interopModule + external Proxy (module-evaluator.js): a non-.mjs namespace with a
  // default export reads missing named exports from the default.
  function interopExternal(file, namespace) {
    if (file.endsWith('.mjs') || !('default' in namespace)) return namespace;
    let mod = namespace, defaultExport = 'default' in mod ? mod.default : mod;
    if (!isPrimitive(defaultExport) && '__esModule' in defaultExport) {
      mod = defaultExport;
      if ('default' in defaultExport) defaultExport = defaultExport.default;
    }
    return new Proxy(mod, {
      get(target, prop) { return prop === 'default' ? defaultExport : (target[prop] ?? defaultExport?.[prop]); },
      has(target, prop) { return prop === 'default' ? defaultExport !== undefined : (prop in target || (defaultExport && prop in defaultExport)); },
      getOwnPropertyDescriptor(target, prop) {
        const descriptor = Reflect.getOwnPropertyDescriptor(target, prop);
        if (descriptor) return descriptor;
        if (prop === 'default' && defaultExport !== undefined) return { value: defaultExport, enumerable: true, configurable: true };
      },
    });
  }

  function importExternal(reply) {
    const target = reply.externalize;
    const cached = externalCache.get(target);
    if (cached !== undefined) return cached;
    const pending = (async () => {
      if (reply.type === 'builtin' || reply.type === 'network') return import(target);
      const file = toPath(target).replace(/[?#].*$/, '');
      if (/[\\/]node_modules[\\/]vitest[\\/]dist[\\/]index\.js$/.test(file)) return import('vitest');
      if (/[\\/]node_modules[\\/](vitest|@vitest[\\/][^\\/]+)[\\/]/.test(file)) {
        throw new Error(`[turbo-test] Vitest internal module ${file} is not available in the native runner`);
      }
      return interopExternal(file, await import(/[?#]/.test(target) ? target : file));
    })();
    externalCache.set(target, pending);
    return pending.then(
      (ns) => { externalCache.set(target, Promise.resolve(ns)); return ns; },
      (err) => { externalCache.delete(target); throw err; }
    );
  }

  const ENV_BOOLEAN_KEYS = new Set(['DEV', 'PROD', 'SSR']);
  const SHARED_ENV_PROXY = __standIn(new Proxy(Object.create(null), {
    get(_, key) {
      if (typeof key !== 'string') return;
      const val = globalThis.process.env[key];
      return ENV_BOOLEAN_KEYS.has(key) ? !!val : val;
    },
    set(_, key, value) {
      if (typeof key !== 'string') return true;
      globalThis.process.env[key] = ENV_BOOLEAN_KEYS.has(key) ? (value ? '1' : '') : value;
      return true;
    },
    has(_, key) { return typeof key === 'string' && key in globalThis.process.env; },
    ownKeys() { return Reflect.ownKeys(globalThis.process.env); },
    getOwnPropertyDescriptor(_, key) {
      const desc = Object.getOwnPropertyDescriptor(globalThis.process.env, key);
      return desc ? { ...desc, configurable: true } : undefined;
    },
  }));

  // The config's `define`, as Vitest's worker sets it before each file: a script that makes the names
  // global, and leaves those under `import.meta.` in metaDefines.
  function applyDefines(script) {
    try { (0, eval)(`(() => {${script}\n})()`); } catch (error) {
      throw new Error(`Failed to load custom "defines": ${error.message}`);
    }
  }
  function addMetaDefines(meta) {
    for (const [key, value] of Object.entries(globalThis.__vitest_worker__?.metaDefines ?? {})) {
      const path = key.split('.');
      const name = path.pop();
      let target = meta;
      for (const part of path) target = target[part] ||= {};
      target[name] = value;
    }
  }

  function importMeta(file) {
    const url = globalThis.__pathToFileURL(file).href;
    const meta = { url, filename: file, dirname: globalThis.__dirnameOf(file), env: SHARED_ENV_PROXY, resolve: (id, parent) => globalThis.__ttMetaResolve(id, parent ?? url) };
    addMetaDefines(meta);
    return meta;
  }

  // module-evaluator.js _createCJSGlobals
  function cjsGlobals(exportsObject, file) {
    const NOT_DEFINED = Symbol('not defined');
    let moduleExports = NOT_DEFINED;
    const shouldInterop = (value) => !file.endsWith('.mjs') && 'default' in value;
    const cjsExports = new Proxy(exportsObject, {
      get: (target, p, receiver) => (Reflect.has(target, p) ? Reflect.get(target, p, receiver) : Reflect.get(Object.prototype, p, receiver)),
      getPrototypeOf: () => Object.prototype,
      set: (_, p, value) => {
        if (p === 'default' && shouldInterop({ default: value }) && cjsExports !== value) {
          exportAll(cjsExports, value);
          exportsObject.default = value;
          return true;
        }
        if (!Reflect.has(exportsObject, 'default')) exportsObject.default = {};
        if (moduleExports !== NOT_DEFINED && isPrimitive(moduleExports)) {
          defineExport(exportsObject, p, () => undefined);
          return true;
        }
        if (!isPrimitive(exportsObject.default)) exportsObject.default[p] = value;
        if (p !== 'default') defineExport(exportsObject, p, () => value);
        return true;
      },
    });
    return {
      exports: cjsExports,
      module: {
        set exports(value) { exportAll(cjsExports, value); exportsObject.default = value; moduleExports = value; },
        get exports() { return cjsExports; },
      },
      require: globalThis.__mkRequire(globalThis.__dirnameOf(file), false),
    };
  }

  function newExports() {
    const exports = Object.create(null);
    Object.defineProperty(exports, Symbol.toStringTag, { value: 'Module', enumerable: false, configurable: false });
    return exports;
  }

  async function evaluate(node, reply, callstack) {
    const file = reply.file || reply.id;
    const meta = importMeta(file);
    if (file === state.entry) Object.defineProperty(meta, 'vitest', { get: () => globalThis.__nativeRequire(meta.dirname, 'vitest', true) });
    const exports = node.exports;
    let nextStack;
    const getStack = () => nextStack || (nextStack = callstack.length === 0 ? [reply.id] : callstack.concat(reply.id));
    const ssrImport = (url) => runImport(url, reply.id, getStack());
    const ssrDynamicImport = (url) => importLater(url, reply.id, getStack());
    const ssrExportAll = (source) => exportAll(exports, source);
    const ssrExportName = (name, getter) => defineExport(exports, name, getter);
    const cjs = cjsGlobals(exports, file);
    const fn = typeof reply.handle === 'number'
      ? globalThis.__ttViteCompileHandle(reply.handle)
      : globalThis.__ttViteCompile(CODE_DEFINITION + reply.code + '\n}}', reply.id.startsWith('mock:') ? reply.id.slice(5) : reply.id, file, CODE_DEFINITION.length, reply.coverageMap ? JSON.stringify(reply.coverageMap) : '');
    state.stack.push(file);
    try {
      await fn(exports, meta, ssrImport, ssrDynamicImport, ssrExportAll, ssrExportName, file, meta.dirname, cjs.module, cjs.exports, cjs.require);
    } finally {
      state.stack.pop();
    }
  }

  // Vitest's mocker on rings: the factories running in this async context (the innermost is last),
  // and what waits for each factory that has not finished. An import that would wait for itself gets
  // the original module, or the exports so far of a module still evaluating.
  const runningFactories = () => globalThis.__ttFactoryFrameGet()?.ttViteFactories || [];
  const pendingFactories = new Map(); // mock id -> { promise, waiting: Set of module and mock ids }
  const waitListeners = new Set();
  function inFactory(mockId, run) {
    const frame = globalThis.__ttFactoryFrameGet();
    globalThis.__ttFactoryFrameSet({ ...frame, ttViteFactories: [...runningFactories(), mockId] });
    try { return run(); } finally { globalThis.__ttFactoryFrameSet(frame); }
  }
  function waitsForFactories(id, factories = runningFactories()) {
    const open = [...factories], seen = new Set(factories);
    while (open.length) {
      const waiting = pendingFactories.get(open.pop())?.waiting || [];
      for (const waiter of waiting) {
        if (waiter === id) return true;
        if (pendingFactories.has(waiter) && !seen.has(waiter)) { seen.add(waiter); open.push(waiter); }
      }
    }
    return false;
  }
  function isResolvingMock(mockId) {
    if (!pendingFactories.has(mockId)) return false;
    const factories = runningFactories();
    return factories.includes(mockId) || waitsForFactories(mockId, factories);
  }
  // The module may come to wait for this factory only later: then the factory goes on with the
  // exports so far.
  function awaitEvaluation(id, node) {
    const done = node.promise.then(() => node.exports);
    const factories = runningFactories();
    if (!factories.length) return done;
    let onWait;
    const ring = new Promise((resolve) => {
      onWait = () => { if (waitsForFactories(id, factories)) resolve(node.exports); };
    });
    waitListeners.add(onWait);
    onWait();
    return Promise.race([done, ring]).finally(() => waitListeners.delete(onWait));
  }
  function resolveMockOnce(mockId, callstack, resolve) {
    const waiting = [...callstack, ...runningFactories()];
    const pending = pendingFactories.get(mockId);
    if (pending) {
      for (const waiter of waiting) pending.waiting.add(waiter);
      for (const onWait of [...waitListeners]) onWait();
      return pending.promise;
    }
    const factory = { promise: null, waiting: new Set(waiting) };
    pendingFactories.set(mockId, factory);
    factory.promise = inFactory(mockId, resolve).finally(() => {
      if (pendingFactories.get(mockId) === factory) pendingFactories.delete(mockId);
    });
    return factory.promise;
  }

  // Vite's isCircularRequest: a module below this one waits for one of the importers. Two imports at
  // once can meet so, and would wait for each other.
  function waitsForImporter(node, callstack, seen = new Set()) {
    if (seen.has(node)) return false;
    seen.add(node);
    return [...node.imports].some((id) => {
      const imported = modules.get(id);
      if (!imported || imported.evaluated) return false;
      return callstack.includes(id) || waitsForImporter(imported, callstack, seen);
    });
  }
  function inlinedAgain(id, node, callstack) {
    if (node.resolved) return node.resolved;
    if (node.evaluated) return (node.resolved = Promise.resolve(node.exports));
    if (callstack.includes(id) || waitsForImporter(node, callstack)) return Promise.resolve(node.exports);
    return awaitEvaluation(id, node);
  }
  function inlined(reply, callstack) {
    modules.get(callstack.at(-1))?.imports.add(reply.id);
    let node = modules.get(reply.id);
    if (node) return inlinedAgain(reply.id, node, callstack);
    node = { exports: newExports(), imports: new Set(), evaluated: false, resolved: null, promise: null, file: reply.file, url: reply.url };
    modules.set(reply.id, node);
    // there before the body starts: what the body starts at once can import this module again
    const { promise, resolve } = Promise.withResolvers();
    node.promise = promise;
    resolve(evaluate(node, reply, callstack).then(() => {
      node.evaluated = true;
      node.resolved = Promise.resolve(node.exports);
      return node.exports;
    }, (error) => {
      // it does not run again: a later import rejects with the same error, as in Vite
      node.evaluated = true;
      node.resolved = promise;
      throw error;
    }));
    return node.promise;
  }

  // Node's builtins are one module under both spellings, `fs` and `node:fs`.
  const mockName = (value) => toPath(value).replace(/^node:/, '');
  function mockKey(reply) {
    return reply.externalize ? mockName(reply.externalize) : reply.id;
  }

  function manualMockFile(targetPath) {
    if (!targetPath || typeof globalThis.__fs_existsSync !== 'function') return null;
    const clean = toPath(targetPath);
    const slash = clean.lastIndexOf('/');
    if (slash < 0) return null;
    const dir = clean.slice(0, slash);
    const base = clean.slice(slash + 1);
    const exact = dir + '/__mocks__/' + base;
    if (globalThis.__fs_existsSync(exact)) return exact;
    const dot = base.lastIndexOf('.');
    if (dot > 0) {
      const stem = base.slice(0, dot);
      for (const ext of ['.ts', '.tsx', '.js', '.jsx', '.mts', '.mjs', '.cts', '.cjs']) {
        const candidate = dir + '/__mocks__/' + stem + ext;
        if (globalThis.__fs_existsSync(candidate)) return candidate;
      }
    }
    return null;
  }

  const mockIdOf = (key) => 'mock:' + key;
  // a mock that failed is made anew for the next import
  function keepMock(key, made) {
    mockExports.set(key, made);
    made.catch(() => { if (mockExports.get(key) === made) mockExports.delete(key); });
    return made;
  }
  // the mock of a module without a factory: a file in __mocks__, else one made from the module
  function generatedMock(key, mock, reply, callstack) {
    const mockFile = mock.spy ? null : manualMockFile(reply.file || key);
    if (mockFile) {
      mockFiles.add(key);
      const mockReply = fetchModule(mockFile, mock.importer || state.entry);
      return mockReply.externalize ? importExternal(mockReply) : inlined(mockReply, callstack.concat(key));
    }
    const mockId = mockIdOf(key);
    return resolveMockOnce(mockId, [...callstack, mockId], async () =>
      globalThis.__ttGenerateMock(await importActualReply(reply, [...callstack, mockId]), mock.spy, reply.type === 'builtin'));
  }
  async function factoryExports(mock, original) {
    try { return await mock.factory(original); } catch (error) { throw globalThis.__ttFactoryError(error); }
  }
  async function resolveMock(key, mock, reply, callstack) {
    const mockId = mockIdOf(key);
    if (mockExports.has(key) && !pendingFactories.has(mockId)) return mockExports.get(key);
    if (typeof mock.factory !== 'function') {
      return keepMock(key, (async () => generatedMock(key, mock, reply, callstack))());
    }
    const pending = resolveMockOnce(mockId, [...callstack, mockId], async () => {
      const exports = await factoryExports(mock, () => importActualReply(reply, [...callstack, mockId]));
      if (isPrimitive(exports)) {
        throw new Error(`[vitest] vi.mock("${mock.raw}", factory?) is not returning an object. Did you mean to return an object with a "default" key?`);
      }
      return new Proxy(exports, {
        get(target, prop) {
          const value = target[prop];
          if (prop === 'then') { if (target instanceof Promise) return target.then.bind(target); }
          else if (!(prop in target)) {
            if (['__esModule', Symbol.asyncIterator, Symbol.iterator, Symbol.toStringTag, Symbol.toPrimitive].includes(prop)) return;
            const error = new Error(`[vitest] No "${String(prop)}" export is defined on the "${mock.raw}" mock. Did you forget to return it from "vi.mock"?\nIf you need to partially mock a module, you can use "importOriginal" helper inside:\n`);
            error.name = 'Error';
            throw error;
          }
          return value;
        },
      });
    });
    return keepMock(key, pending);
  }

  // A module that is not there, or that Vite cannot transform, has the error of its import in the
  // place of a reply. A mock knows one that is not there by its specifier, as it is written.
  function missingMock(url, importer, dynamic, error) {
    const missing = error.code === 'ERR_MODULE_NOT_FOUND';
    if (!mocks.size || (missing && dynamic && url.startsWith('.'))) throw error;
    const key = missing ? mockName(url) : resolveMockKey(url, importer);
    const mock = mocks.get(key);
    if (!mock || !(missing || mock.factory)) throw error;
    return [key, mock, { missing: error }];
  }
  async function importActualReply(reply, callstack) {
    if (reply.missing) throw reply.missing;
    if (reply.externalize) return importExternal(reply);
    return inlined(reply, callstack);
  }

  function fetchMocked(url, importer, dynamic) {
    try {
      const reply = fetchModule(url, importer, dynamic);
      const key = mocks.size > 0 ? mockKey(reply) : undefined;
      return [key, mocks.get(key), reply];
    } catch (error) { return missingMock(url, importer, dynamic, error); }
  }
  function runImport(url, importer, callstack, dynamic) {
    try {
      const [key, mock, reply] = fetchMocked(url, importer, dynamic);
      if (mock && !callstack.includes(key) && !callstack.includes(mockIdOf(key)) && !isResolvingMock(mockIdOf(key))) return resolveMock(key, mock, reply, callstack);
      if (reply.missing) throw reply.missing;
      if (reply.externalize) return importExternal(reply);
      return inlined(reply, callstack);
    } catch (error) {
      return Promise.reject(error);
    }
  }

  // The load of an import() starts in a later job, as Vitest asks its server first. (Followed is what
  // it waits for: a handler on its own promise would hide a failure that the test does not handle.)
  async function importLater(specifier, importer, callstack) {
    const url = `${specifier}`;
    await undefined;
    const loading = runImport(url, importer, callstack, true);
    globalThis.__ttTrackImport(loading);
    return loading;
  }

  function callerFile() {
    return globalThis.__ttCallerFile() || state.stack[state.stack.length - 1] || state.entry;
  }

  function resolveMockKey(raw, importer) {
    const resolved = resolveId(String(raw), importer);
    return mockName(resolved.id || raw);
  }

  function mock(raw, factoryOrOptions) {
    const importer = callerFile();
    const key = resolveMockKey(raw, importer);
    const factory = typeof factoryOrOptions === 'function' ? factoryOrOptions : undefined;
    mockFiles.delete(key);
    mocks.set(key, { raw: String(raw), factory, spy: !factory && Boolean(factoryOrOptions?.spy), importer });
    mockExports.delete(key);
    pendingFactories.delete(mockIdOf(key));
    return key;
  }
  function unmock(raw) { forget(resolveMockKey(raw, callerFile())); }
  function forget(key) {
    mocks.delete(key);
    mockExports.delete(key);
    pendingFactories.delete(mockIdOf(key));
  }
  async function importActual(raw) {
    const importer = callerFile();
    const reply = fetchModule(String(raw), importer);
    return importActualReply(reply, [importer]);
  }
  async function importMock(raw) {
    const importer = callerFile();
    const [key, found, reply] = fetchMocked(String(raw), importer);
    if (!found) throw new Error(`[turbo-test] vi.importMock("${raw}") of an unmocked module (automock) is not supported by the native runner`);
    return resolveMock(key, found, reply, [importer]);
  }
  function resetModules() {
    const skip = [/\/vitest\/dist\//, /vitest-virtual-\w+\/dist/, /@vitest\/dist/];
    for (const [id] of modules) if (!skip.some((re) => re.test(id))) modules.delete(id);
    // (what a factory gave stays, and what was made from a module)
    for (const key of mockFiles) mockExports.delete(key);
    mockFiles.clear();
    externalCache.clear(); // Node keeps what it has loaded, and a hook can answer anew
  }

  function install(vi) {
    vi.mock = (raw, factory) => { mock(raw, factory); };
    vi.doMock = (raw, factory) => {
      const key = mock(raw, factory);
      return Symbol.dispose ? { [Symbol.dispose]: () => forget(key) } : {};
    };
    vi.unmock = (raw) => { unmock(raw); };
    vi.doUnmock = (raw) => { unmock(raw); };
    vi.hoisted = (factory) => factory();
    vi.importActual = (raw) => importActual(raw);
    vi.importMock = (raw) => importMock(raw);
    vi.resetModules = () => { resetModules(); return vi; };
  }

  function prepareRunner(project, env, entry, defines) {
    state.project = project;
    state.env = env;
    state.entry = entry;
    state.viteDebug = !!globalThis.process.env.TURBO_VITE_DEBUG;
    install(globalThis.__ttVi());
    // Vitest's transform reads `globalThis.__vitest_worker__?.metaEnv ?? import.meta.env`
    // (its worker state's import.meta.env proxy over process.env).
    const worker = globalThis.__vitest_worker__ || (globalThis.__vitest_worker__ = {});
    worker.metaEnv = SHARED_ENV_PROXY;
    if (defines) applyDefines(defines);
  }

  // As in Vitest, before the setup files, which can add more.
  async function addSerializers(files) {
    const modules = [];
    for (const file of files ?? []) modules.push([file, await runImport(file, undefined, [])]);
    globalThis.__ttAddSnapshotSerializers(modules);
  }

  // Run one test file: its setup files, then the file itself, each through the module runner.
  async function runFile(entry, project, env, setupFiles, defines, serializers) {
    prepareRunner(project, env, entry, defines);
    await addSerializers(serializers);
    for (const file of setupFiles) await runImport(file, undefined, []);
    await runImport(entry, undefined, []);
  }

  // Reused isolate: setup files run once per worker; each test file runs against the kept cache.
  async function runSetup(project, env, setupFiles, defines, serializers) {
    prepareRunner(project, env, '', defines);
    await addSerializers(serializers);
    for (const file of setupFiles) await runImport(file, undefined, []);
    setupMocks = new Map(mocks);
  }

  async function runEntry(entry, project, env, defines) {
    resetMocks();
    prepareRunner(project, env, entry, defines);
    await runImport(entry, undefined, []);
  }

  // The mocks of a file end with it; those of the setup files, which run once, are there again.
  function resetMocks() {
    for (const [key, mock] of mocks) if (setupMocks.get(key) !== mock) mockExports.delete(key);
    mocks.clear();
    for (const [key, mock] of setupMocks) mocks.set(key, mock);
    pendingFactories.clear();
    waitListeners.clear();
    state.stack = [];
  }

  return { runFile, runSetup, runEntry, CODE_DEFINITION };
})(globalThis.Promise);
globalThis.__viteRunner = __viteRunner;
