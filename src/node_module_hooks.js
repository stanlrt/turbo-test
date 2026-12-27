// module.registerHooks (Node 24): synchronous resolve and load hooks, the last registered first. They
// see what Node's own loader loads under Vitest: the requests of packages, require(), and an app
// module's import of a package or a built-in module. src/module_hooks.rs asks __ttHookRequest for the
// module of such a request, and only while a hook is registered.
const __moduleHooks = { resolve: [], load: [], required: new Map() };
const __hookConditions = {
  import: ['node', 'import', 'module-sync', 'node-addons', 'node', 'development'],
  require: ['require', 'node', 'node-addons', 'node', 'development', 'module-sync'],
};

function __hookCheckFunction(value, name) {
  if (!value || typeof value === 'function') return;
  throw __codecError(TypeError, 'ERR_INVALID_ARG_TYPE', `The "hooks.${name}" property must be of type function. Received ${__bufferReceived(value)}`);
}
class ModuleHooks {
  constructor(resolve, load) {
    this.resolve = resolve;
    this.load = load;
    if (resolve) __moduleHooks.resolve.push(this);
    if (load) __moduleHooks.load.push(this);
    Object.freeze(this);
    __hooksChanged();
  }
  deregister() {
    for (const list of [__moduleHooks.resolve, __moduleHooks.load]) {
      const index = list.indexOf(this);
      if (index !== -1) list.splice(index, 1);
    }
    __hooksChanged();
  }
}
function __hooksChanged() {
  globalThis.__ttHooksOn(__moduleHooks.resolve.length + __moduleHooks.load.length > 0);
}
__module.registerHooks = function registerHooks(hooks) {
  const { resolve, load } = hooks;
  __hookCheckFunction(resolve, 'resolve');
  __hookCheckFunction(load, 'load');
  return new ModuleHooks(resolve, load);
};

function __hookWrong(expected, hook, property, value) {
  return __codecError(TypeError, 'ERR_INVALID_RETURN_PROPERTY_VALUE', `Expected ${expected} to be returned for the "${property}" from the "${hook}" hook but got ${__bufferReceived(value)}.`);
}
// A hook that does not call the next one says so with `shortCircuit`: else it forgot to.
function __runHooks(name, last, check, subject, context) {
  const hooks = __moduleHooks[name];
  let latest = hooks.length;
  const step = (index, run, next) => (given, changed) => {
    latest = index;
    if (changed && changed !== context) Object.assign(context, changed);
    const result = run(given, context, next);
    if (latest > 0 && latest === index && !result.shortCircuit) throw __hookWrong('true', name, 'shortCircuit', result.shortCircuit);
    return check(given, result);
  };
  const chain = hooks.reduce((next, hook, index) => step(index + 1, hook[name], next), step(0, last));
  return chain(subject, context);
}
function __hookCheckOptional(hook, property, value, type, expected) {
  if (value && typeof value !== type) throw __hookWrong(expected, hook, property, value);
}
function __hookCheckResolve(specifier, { url, format, importAttributes }) {
  if (typeof url !== 'string') throw __hookWrong('a URL string', 'resolve', 'url', url);
  __hookCheckOptional('resolve', 'format', format, 'string', 'a string');
  __hookCheckOptional('resolve', 'importAttributes', importAttributes, 'object', 'an object');
  return { __proto__: null, url, format, importAttributes };
}
const __hookIsBytes = (value) => ArrayBuffer.isView(value) || value instanceof ArrayBuffer || (typeof SharedArrayBuffer === 'function' && value instanceof SharedArrayBuffer);
function __hookNeedsSource(url, { source, format }, kind) {
  if (url.startsWith('node:') || format === 'addon') return false;
  return !(kind === 'import' && format === 'commonjs' && source == null);
}
const __hookCheckLoad = (kind) => (url, result) => {
  const { source, format } = result;
  if (__hookNeedsSource(url, result, kind) && typeof source !== 'string' && !__hookIsBytes(source)) {
    throw __hookWrong('a string, an ArrayBuffer, or a TypedArray', 'load', 'source', source);
  }
  if (typeof format !== 'string' && format !== undefined) throw __hookWrong('a string', 'load', 'format', format);
  return result;
};

// ---- Node's own steps, the last of each chain ----
const __hookFormats = { mjs: 'module', cjs: 'commonjs', json: 'json', wasm: 'wasm', node: 'addon', mts: 'module-typescript', cts: 'commonjs-typescript' };
const __hookExtension = (path) => /[^/]\.([^./]*)$/.exec(path)?.[1] ?? '';
// the format that a file's name and package say; undefined when its source has to tell
function __hookFileFormat(path) {
  const extension = __hookExtension(path);
  if (Object.hasOwn(__hookFormats, extension)) return __hookFormats[extension];
  if (!['js', 'ts', ''].includes(extension)) return undefined;
  const type = globalThis.__ttNodePackageType(path);
  return type && extension === 'ts' ? type + '-typescript' : type;
}
const __hookFile = (url) => (url.startsWith('file:') ? globalThis.__fileURLToPath(url) : undefined);
const __hookName = (url) => __hookFile(url) ?? url;
function __hookMissing(what, name, parentURL) {
  return __codecError(Error, 'ERR_MODULE_NOT_FOUND', `Cannot find ${what} '${name}' imported from ${__hookName(parentURL ?? '')}`);
}
function __hookResolveFile(url, parentURL) {
  if (url.protocol !== 'file:') return { url: url.href, format: undefined };
  const path = globalThis.__fileURLToPath(url.href);
  const real = globalThis.__ttNodeFile(path);
  if (real === null) throw __codecError(Error, 'ERR_UNSUPPORTED_DIR_IMPORT', `Directory import '${path}' is not supported resolving ES modules imported from ${__hookName(parentURL ?? '')}`);
  if (real === undefined) throw __hookMissing('module', path, parentURL);
  return { url: globalThis.__pathToFileURL(real).href + url.search + url.hash, format: __hookFileFormat(real) };
}
function __hookParsed(text) {
  try { return new __nodeURL(text); } catch { return null; }
}
function __hookUrl(specifier, parentURL) {
  if (/^(\.{1,2}(\/|$)|\/)/.test(specifier)) return new __nodeURL(specifier, parentURL);
  return specifier.startsWith('#') ? null : __hookParsed(specifier);
}
// undefined for the conditions that every request has: then a package resolves as without hooks
const __hookOwnConditions = (kind, conditions) => (conditions === __hookConditions[kind] ? undefined : [...conditions]);
function __hookPackage(specifier, context, kind) {
  const parent = __hookFile(context.parentURL ?? '');
  return parent && globalThis.__ttNodePackage(specifier, parent, kind === 'import', __hookOwnConditions(kind, context.conditions));
}
function __hookResolveImport(specifier, context) {
  if (__isBuiltinModule(specifier)) return { url: 'node:' + specifier.replace(/^node:/, ''), format: undefined };
  const url = __hookUrl(specifier, context.parentURL);
  if (url) return __hookResolveFile(url, context.parentURL);
  const path = __hookPackage(specifier, context, 'import');
  if (!path) throw __hookMissing('package', specifier, context.parentURL);
  return { url: globalThis.__pathToFileURL(path).href, format: __hookFileFormat(path) };
}
function __hookResolveRequire(specifier, context) {
  if (__isBuiltinModule(specifier)) {
    const named = specifier.startsWith('node:');
    return { url: named ? specifier : 'node:' + specifier, format: named ? 'builtin' : undefined };
  }
  const path = __hookPackage(specifier, context, 'require');
  if (!path) throw globalThis.__ttModuleNotFound(specifier, __hookFile(context.parentURL ?? ''));
  return { url: globalThis.__pathToFileURL(path).href, format: undefined };
}
function __hookResolve(specifier, parentURL, kind, importAttributes) {
  const last = kind === 'import' ? __hookResolveImport : __hookResolveRequire;
  const context = { parentURL, importAttributes, conditions: __hookConditions[kind] };
  return __runHooks('resolve', last, __hookCheckResolve, specifier, context);
}

function __hookData(url) {
  const [, type, base64, body] = /^data:([^,;]*)[^,]*?(;base64)?,(.*)$/s.exec(url) ?? [];
  const formats = { 'text/javascript': 'module', 'application/javascript': 'module', 'application/json': 'json', 'application/wasm': 'wasm' };
  const format = formats[type?.trim().toLowerCase()];
  return { format, source: Buffer.from(decodeURIComponent(body ?? ''), base64 ? 'base64' : 'utf8') };
}
function __hookScheme(url) {
  const { protocol } = new __nodeURL(url);
  if (['file:', 'data:', 'node:'].includes(protocol)) return protocol;
  throw __codecError(Error, 'ERR_UNSUPPORTED_ESM_URL_SCHEME', `Only URLs with a scheme in: file, data, and node are supported by the default ESM loader. Received protocol '${protocol}'`);
}
function __hookDetect(path, source) {
  const extension = __hookExtension(path);
  if (!['js', 'ts', ''].includes(extension)) throw __codecError(TypeError, 'ERR_UNKNOWN_FILE_EXTENSION', `Unknown file extension ".${extension}" for ${path}`);
  const format = globalThis.__ttNodeHasModuleSyntax(String(source)) ? 'module' : 'commonjs';
  return extension === 'ts' ? format + '-typescript' : format;
}
function __hookLoadImport(url, { format }) {
  const scheme = __hookScheme(url);
  if (scheme === 'node:') return { format: format ?? 'builtin', responseURL: url, source: null };
  if (scheme === 'data:') return { responseURL: url, ...__hookData(url), ...(format && { format }) };
  if (format === 'addon') return { format, responseURL: url, source: null };
  const path = globalThis.__fileURLToPath(url);
  const source = globalThis.__nodeBuiltins.fs.readFileSync(path);
  return { format: format ?? __hookDetect(path, source), responseURL: url, source };
}
function __hookLoadRequire(url, { format }) {
  if (format === 'builtin' || format === 'addon') return { source: null, format };
  return { source: globalThis.__nodeBuiltins.fs.readFileSync(__hookName(url), 'utf8'), format };
}
const __hookScripts = ['module', 'commonjs', 'json', 'module-typescript', 'commonjs-typescript'];
const __hookKnownFormats = [...__hookScripts, 'builtin', 'wasm', 'addon'];
function __hookUnknown(format, url) {
  return __codecError(RangeError, 'ERR_UNKNOWN_MODULE_FORMAT', `Unknown module format: ${format} for URL ${url}`);
}
// the format of what the hooks gave: require() finds out what they leave open, import() does not
function __hookFinalFormat({ format, source }, url, kind) {
  if (!format && url.startsWith('node:')) return 'builtin';
  if (format === undefined && kind === 'require') return globalThis.__ttNodeHasModuleSyntax(String(source)) ? 'module' : 'commonjs';
  if (!__hookKnownFormats.includes(format)) throw __hookUnknown(format, url);
  return format;
}
const __hookText = (source) => (__hookIsBytes(source) ? new TextDecoder().decode(source) : source);

function __hookLoad(url, format, importAttributes, kind) {
  const last = kind === 'import' ? __hookLoadImport : __hookLoadRequire;
  const context = { format, importAttributes, conditions: __hookConditions[kind] };
  const result = __runHooks('load', last, __hookCheckLoad(kind), url, context);
  return { format: __hookFinalFormat(result, url, kind), source: __hookText(result.source) };
}
// import() loads a built-in module once, require() asks the hooks each time.
const __hooksLoadBuiltin = (url, kind) => __moduleHooks.load.length > 0 && !(kind === 'import' && globalThis.__ttNodeLoaded(url));
// A built-in module stays one unless the hooks give another format for it.
function __hookBuiltin(url, format, importAttributes, kind) {
  if (!__hooksLoadBuiltin(url, kind)) return url;
  const named = kind === 'require' ? format ?? 'builtin' : format;
  const loaded = __hookLoad(url, named, importAttributes, kind);
  return loaded.format === 'builtin' ? url : globalThis.__ttNodeModule(url, loaded.format, loaded.source);
}
function __hookModule({ url, format, importAttributes }, kind, onLoad) {
  if (url.startsWith('node:')) return __hookBuiltin(url, format, importAttributes, kind);
  const named = format ?? (url.startsWith('file:') ? __hookFileFormat(__hookFile(url)) : undefined);
  const known = globalThis.__ttNodeLoaded(url, named);
  if (known) return known;
  const { format: found, source } = __hookLoad(url, named, importAttributes, kind);
  onLoad();
  return globalThis.__ttNodeModule(url, found, __hookScripts.includes(found) ? source : undefined);
}
// Node asks no hook again for what the same folder has required before and is still there, when that
// request loaded it.
function __hookRequired(parentURL, specifier) {
  const before = __moduleHooks.required.get(`${parentURL}\0${specifier}`);
  return before && globalThis.__ttNodeLoaded(...before);
}
function __hookKeepRequired(parentURL, specifier, { url, format }) {
  if (url.startsWith('node:')) return;
  __moduleHooks.required.set(`${parentURL}\0${specifier}`, [url, format ?? __hookFileFormat(__hookName(url))]);
}
// The module of a request that hooks see: its id, or the `node:` name of a built-in module.
globalThis.__ttHookRequest = (specifier, parentURL, kind, importAttributes) => {
  const before = kind === 'require' && __hookRequired(parentURL, specifier);
  if (before) return before;
  const resolved = __hookResolve(specifier, parentURL, kind, importAttributes);
  const keep = () => { if (kind === 'require') __hookKeepRequired(parentURL, specifier, resolved); };
  return __hookModule({ ...resolved, importAttributes: resolved.importAttributes ?? importAttributes }, kind, keep);
};
// require.resolve and import.meta.resolve ask the resolve hooks too
function __ttHooksResolve(specifier, parent, kind) {
  if (!__moduleHooks.resolve.length) return undefined;
  const parentURL = parent.startsWith('/') ? globalThis.__pathToFileURL(parent).href : parent;
  const { url } = __hookResolve(specifier, parentURL, kind, kind === 'import' ? {} : undefined);
  if (kind === 'import') return url;
  // (a built-in module keeps the form it was asked for in)
  return __hookName(specifier.startsWith('node:') ? url : url.replace(/^node:/, ''));
}
// `Module`, which Node exports as the module itself, has all of its functions
for (const [name, descriptor] of Object.entries(Object.getOwnPropertyDescriptors(__module))) {
  Object.defineProperty(__module.Module, name, descriptor);
}
