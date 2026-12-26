// Backend-only source. This text is never compiled into a DOM runtime.
/* __TT_NODE_KEYS_EC__ */
/* __TT_NODE_KEYS__ */
/* __TT_NODE_KEYS_OKP__ */
/* __TT_NODE_WEBCRYPTO_OKP__ */
/* __TT_NODE_WEBCRYPTO_RSA_EC__ */
/* __TT_NODE_AES__ */
/* __TT_NODE_X509_FACTS__ */
/* __TT_NODE_X509_CHECKS__ */
/* __TT_NODE_X509__ */
/* __TT_NODE_CRYPTO_KDF__ */
// OpenSSL 3.5's, as Node 24 has them
const __cipherList = 'TLS_AES_256_GCM_SHA384:TLS_CHACHA20_POLY1305_SHA256:TLS_AES_128_GCM_SHA256:ECDHE-RSA-AES128-GCM-SHA256:ECDHE-ECDSA-AES128-GCM-SHA256:'
  + 'ECDHE-RSA-AES256-GCM-SHA384:ECDHE-ECDSA-AES256-GCM-SHA384:DHE-RSA-AES128-GCM-SHA256:ECDHE-RSA-AES128-SHA256:DHE-RSA-AES128-SHA256:'
  + 'ECDHE-RSA-AES256-SHA384:DHE-RSA-AES256-SHA384:ECDHE-RSA-AES256-SHA256:DHE-RSA-AES256-SHA256:HIGH:!aNULL:!eNULL:!EXPORT:!DES:!RC4:!MD5:!PSK:!SRP:!CAMELLIA';
__crypto.constants = Object.assign(Object.create(null), {
  OPENSSL_VERSION_NUMBER: 810549376, SSL_OP_ALL: 2147485776, SSL_OP_ALLOW_NO_DHE_KEX: 1024, SSL_OP_ALLOW_UNSAFE_LEGACY_RENEGOTIATION: 262144,
  SSL_OP_CIPHER_SERVER_PREFERENCE: 4194304, SSL_OP_CISCO_ANYCONNECT: 32768, SSL_OP_COOKIE_EXCHANGE: 8192, SSL_OP_CRYPTOPRO_TLSEXT_BUG: 2147483648,
  SSL_OP_DONT_INSERT_EMPTY_FRAGMENTS: 2048, SSL_OP_LEGACY_SERVER_CONNECT: 4, SSL_OP_NO_COMPRESSION: 131072, SSL_OP_NO_ENCRYPT_THEN_MAC: 524288, SSL_OP_NO_QUERY_MTU: 4096,
  SSL_OP_NO_RENEGOTIATION: 1073741824, SSL_OP_NO_SESSION_RESUMPTION_ON_RENEGOTIATION: 65536, SSL_OP_NO_SSLv2: 0, SSL_OP_NO_SSLv3: 33554432, SSL_OP_NO_TICKET: 16384,
  SSL_OP_NO_TLSv1: 67108864, SSL_OP_NO_TLSv1_1: 268435456, SSL_OP_NO_TLSv1_2: 134217728, SSL_OP_NO_TLSv1_3: 536870912, SSL_OP_PRIORITIZE_CHACHA: 2097152,
  SSL_OP_TLS_ROLLBACK_BUG: 8388608, ENGINE_METHOD_RSA: 1, ENGINE_METHOD_DSA: 2, ENGINE_METHOD_DH: 4, ENGINE_METHOD_RAND: 8, ENGINE_METHOD_EC: 2048, ENGINE_METHOD_CIPHERS: 64,
  ENGINE_METHOD_DIGESTS: 128, ENGINE_METHOD_PKEY_METHS: 512, ENGINE_METHOD_PKEY_ASN1_METHS: 1024, ENGINE_METHOD_ALL: 65535, ENGINE_METHOD_NONE: 0, DH_CHECK_P_NOT_SAFE_PRIME: 2,
  DH_CHECK_P_NOT_PRIME: 1, DH_UNABLE_TO_CHECK_GENERATOR: 4, DH_NOT_SUITABLE_GENERATOR: 8, RSA_PKCS1_PADDING: 1, RSA_SSLV23_PADDING: 2, RSA_NO_PADDING: 3,
  RSA_PKCS1_OAEP_PADDING: 4, RSA_X931_PADDING: 5, RSA_PKCS1_PSS_PADDING: 6, RSA_PSS_SALTLEN_DIGEST: -1, RSA_PSS_SALTLEN_MAX_SIGN: -2, RSA_PSS_SALTLEN_AUTO: -2,
  defaultCoreCipherList: __cipherList,
  TLS1_VERSION: 769, TLS1_1_VERSION: 770, TLS1_2_VERSION: 771, TLS1_3_VERSION: 772, POINT_CONVERSION_COMPRESSED: 2, POINT_CONVERSION_UNCOMPRESSED: 4, POINT_CONVERSION_HYBRID: 6,
  defaultCipherList: __cipherList,
});
Object.assign(__constants, __crypto.constants);
function __cryptoCheckCallback(callback) {
  if (typeof callback !== 'function') throw __usageTypeError('callback', 'argument', 'function', callback);
}
function __cryptoComplete(callback, values) {
  __fsLater(callback, values); // from the event loop, as the result of Node's pool
}
Object.assign(__crypto, __nodeKeys, __nodeX509, { pbkdf2Sync: __cryptoPbkdf2, pbkdf2: __cryptoPbkdf2Async, hkdfSync: __cryptoHkdfSync, hkdf: __cryptoHkdfAsync, scryptSync: __cryptoScryptSync, scrypt: __cryptoScryptAsync });
__utilPromisifyArgs.set(__generateKeyPair, ['publicKey', 'privateKey']);
// http/https/net/tls: enough surface that connection-agent libs (agent-base, https-proxy-agent -
// pulled in transitively by e.g. @playwright/test) load. agent-base does `class X extends
// http.Agent`, so http.Agent MUST be a real (extendable) class. No real networking happens in
// unit tests (request contexts are mocked); these just need to construct + be subclassed.
/* __TT_NODE_HTTP_AGENT__ */
class __ClientRequest extends __EventEmitter { setHeader() {} getHeader() {} end() { return this; } write() { return true; } abort() {} destroy() { return this; } setTimeout() { return this; } }
class __IncomingMessage extends __Readable { constructor() { super(); this.headers = {}; this.statusCode = 200; } }
const __mkServer = () => { const s = new __EventEmitter(); s.listen = (..._a) => { const cb = _a[_a.length - 1]; if (typeof cb === 'function') cb(); return s; }; s.close = (cb) => { if (typeof cb === 'function') cb(); return s; }; s.address = () => ({ port: 0, address: '127.0.0.1' }); return s; };
const __http = { Agent: __Agent, globalAgent: new __Agent(), ClientRequest: __ClientRequest, IncomingMessage: __IncomingMessage, ServerResponse: class extends __EventEmitter { setHeader() {} end() { return this; } write() { return true; } writeHead() { return this; } }, Server: class extends __EventEmitter {}, METHODS: ['GET', 'POST', 'PUT', 'DELETE', 'PATCH', 'HEAD', 'OPTIONS'], STATUS_CODES: {}, createServer: __mkServer, request: () => new __ClientRequest(), get: () => new __ClientRequest() };
__http.default = __http;
const __https = Object.assign({}, __http, { Agent: __Agent, globalAgent: new __Agent() }); __https.default = __https;
// The HTTP transport is asynchronous so a server in the same isolate can make progress.
// fetch resolves once the headers arrive and streams the body with backpressure; the streams
// still open when a file's resources are reset fail with a TypeError, as a dropped connection does.
// Each open stream holds its signal, which an abort must still reach once the request is dropped.
const __fetchOpen = new Map();
function __fetchFailOpen() { for (const fail of [...__fetchOpen.keys()]) fail(new TypeError('terminated')); }
function __fetchBodyStream(incoming, signal, decoders) {
  const source = __fetchDecoded(incoming, decoders);
  const stop = () => { __fetchOpen.delete(fail); incoming.destroy(); source.destroy(); };
  let fail;
  const stream = new __WebReadableStream({
    type: 'bytes',
    start(controller) {
      fail = (error) => { controller.error(error); stop(); };
      __fetchOpen.set(fail, signal);
      source.on('data', (chunk) => { controller.enqueue(new Uint8Array(chunk)); if (controller.desiredSize <= 0) source.pause(); });
      source.on('end', () => { __fetchOpen.delete(fail); __webEndStream(controller); });
      source.on('error', (error) => fail(new TypeError('terminated', { cause: error })));
    },
    pull() { source.resume(); },
    cancel: stop,
  });
  return { stream, fail };
}
// The header lines as received: a repeated name stays apart for Headers to combine.
function __fetchHeaders(incoming) {
  const raw = incoming.rawHeaders, pairs = [];
  for (let i = 0; i < raw.length; i += 2) pairs.push([raw[i], raw[i + 1]]);
  return pairs;
}
// What the server sent, refused where Node's parser refuses it: control characters other than
// tab in a header, and CR or LF in the reason phrase.
function __fetchHead(incoming) {
  if (/[\r\n]/.test(incoming.statusMessage) || incoming.rawHeaders.some((text) => /[\0-\x08\x0a-\x1f\x7f]/.test(text))) throw new TypeError('Invalid response head');
  return new Headers(__fetchHeaders(incoming));
}
function __fetchResponse(init, incoming) {
  const method = String(init.method || 'GET').toUpperCase();
  const bodyless = method === 'HEAD' || incoming.statusCode === 204 || incoming.statusCode === 205 || incoming.statusCode === 304;
  const headers = __fetchHead(incoming);
  const opened = bodyless ? { stream: null, fail: null } : __fetchBodyStream(incoming, init.signal, __fetchDecodersOf(headers));
  if (bodyless) incoming.resume();
  const response = new Response(opened.stream, { status: incoming.statusCode, headers });
  globalThis.__ttSetStatusText(response, incoming.statusMessage);
  return { response, fail: opened.fail };
}
// In a DOM environment fetch stays on this machine.
function __fetchCheckHost(host) {
  if ((globalThis.__ttEnvName || 'node') === 'node' || /^(localhost|127(\.\d+){3}|\[::1\])$/.test(host)) return;
  throw __codecError(Error, 'ERR_FETCH_UNSUPPORTED_HOST', 'fetch in a DOM environment supports loopback addresses only');
}
// The transport behind fetch: a hidden global, as the other hooks the shared runtime reads.
Object.defineProperty(globalThis, '__ttFetchHttp', { configurable: true, writable: true, value: (url, init) => new Promise((resolve, reject) => {
  __fetchCheckHost(new URL(url).hostname);
  const headers = Object.fromEntries(init.headers);
  headers['accept-encoding'] = __fetchAcceptEncoding(headers);
  let fail = null;
  // (not the public one, which a test can replace)
  const request = __httpRequest(url, { method: init.method || 'GET', headers, agent: __httpFetchAgent() }, (incoming) => {
    try {
      const opened = __fetchResponse(init, incoming);
      fail = opened.fail; resolve(opened.response);
    } catch (error) { reject(error); request.destroy(); }
  });
  request.on('error', reject);
  const signal = init.signal;
  if (signal) signal.addEventListener('abort', () => { if (fail) fail(signal.reason); request.destroy(signal.reason); }, __abortListenOptions);
  request.end(init.body == null ? undefined : Buffer.from(init.body));
}) });
/* __TT_NODE_WEBSOCKET__ */
/* __TT_NODE_BLOCKLIST__ */
const __net = { isIP: (input) => globalThis.__ttIsIP(input), isIPv4: (input) => globalThis.__ttIsIP(input) === 4, isIPv6: (input) => globalThis.__ttIsIP(input) === 6 }; __net.BlockList = __NodeBlockList; __net.default = __net;
/* __TT_NODE_TCP__ */
Object.assign(__net, __nodeTcp);
/* __TT_NODE_TLS_IDENTITY__ */
/* __TT_NODE_TLS_OPTIONS__ */
/* __TT_NODE_TLS__ */
/* __TT_NODE_HTTP__ */
Object.assign(__http, __nodeHttp);
/* __TT_NODE_HTTPS__ */
/* __TT_NODE_ZLIB__ */
/* __TT_NODE_FETCH_ENCODING__ */
const __zlib = Object.assign({}, __nodeZlib); __zlib.default = __zlib;
/* __TT_NODE_ZLIB_CONSTANTS__ */
/* __TT_NODE_COMPRESSION_STREAMS__ */
const __tty = {}; __tty.default = __tty;
const __dns = { promises: {} }; __dns.default = __dns;
// Distinct classes: http/1 messages are EventEmitters too, and must not pass `instanceof Http2Server*`.
class __Http2ServerRequest extends __Readable {}
class __Http2ServerResponse extends __EventEmitter {}
const __http2DefaultSettings = () => Object.assign(Object.create(null), { headerTableSize: 4096, enablePush: true, initialWindowSize: 65535, maxFrameSize: 16384, maxConcurrentStreams: 4294967295, maxHeaderSize: 65535, maxHeaderListSize: 65535, enableConnectProtocol: false });
const __http2 = { connect: () => new __EventEmitter(), createServer: __mkServer, createSecureServer: __mkServer, constants: {}, getDefaultSettings: __http2DefaultSettings, Http2ServerRequest: __Http2ServerRequest, Http2ServerResponse: __Http2ServerResponse }; __http2.default = __http2;
/* __TT_NODE_DGRAM__ */
const __readline = {}; __readline.default = __readline;
/* __TT_NODE_READLINE__ */
/* __TT_NODE_TTY__ */
const __heapNames = ['total_heap_size', 'total_heap_size_executable', 'total_physical_size', 'total_available_size', 'used_heap_size', 'heap_size_limit', 'malloced_memory', 'peak_malloced_memory', 'does_zap_garbage', 'number_of_native_contexts', 'number_of_detached_contexts', 'total_global_handles_size', 'used_global_handles_size', 'external_memory'];
function __heapStatistics() {
  const values = globalThis.__ttHeapStatistics();
  return Object.fromEntries(__heapNames.map((name, index) => [name, values[index]]));
}
// V8 takes no flag after its start here. --expose-gc works as in Node: a context made from then on
// has `gc`; the others have no effect.
function __setV8Flags(flags) {
  if (typeof flags !== 'string') throw __codecError(TypeError, 'ERR_INVALID_ARG_TYPE', `The "flags" argument must be of type string.${__usageReceived(flags)}`);
  for (const flag of flags.trim().split(/\s+/)) {
    if (/^--no[-_]?expose[-_]gc$/.test(flag)) __vmExposeGc(false);
    else if (/^--expose[-_]gc$/.test(flag)) __vmExposeGc(true);
  }
}
const __v8 = { getHeapStatistics: __heapStatistics, setFlagsFromString: (flags) => __setV8Flags(flags) }; __v8.default = __v8;
/* __TT_NODE_DNS__ */
/* __TT_NODE_TLS_CA__ */
/* __TT_NODE_ASYNC_CONTEXT__ */
/* __TT_NODE_ASYNC_HOOKS__ */
const __async_hooks = { AsyncLocalStorage: __AsyncLocalStorage, AsyncResource: __AsyncResource,
  createHook: __createAsyncHook, executionAsyncId: () => __hookCurrent.id,
  triggerAsyncId: () => __hookCurrent.trigger, executionAsyncResource: () => __hookCurrent.resource };
__async_hooks.default = __async_hooks;
/* __TT_NODE_VM__ */
const __vm = {
  Script: __VmScript,
  runInThisContext: (code) => (0, eval)(String(code)),
  constants: Object.freeze({ USE_MAIN_CONTEXT_DEFAULT_LOADER: __vmDefaultLoader }),
  compileFunction: __vmCompileFunction,
  isContext: __vmIsContext,
  createContext: __vmCreateContext,
  runInContext: __vmRunInContext,
  runInNewContext: __vmRunInNewContext,
};
const __inspectorError = (code, message) => { const e = new Error(message); e.code = code; return e; };
const __inspector = {
  url: () => undefined, // no inspector is active
  open: __unavailable('inspector.open', 'the test isolate exposes no inspector'),
  close: () => {},
  waitForDebugger: () => { throw __inspectorError('ERR_INSPECTOR_NOT_ACTIVE', 'Inspector is not active'); },
  get console() { return globalThis.console; },
  set console(value) { __overwrite(this, 'console', value); },
  Session: class Session extends __EventEmitter {
    connect() { __unavailable('inspector.Session.connect', 'the test isolate exposes no inspector')(); }
    connectToMainThread() { __unavailable('inspector.Session.connectToMainThread', 'the test isolate exposes no inspector')(); }
    post() { throw __inspectorError('ERR_INSPECTOR_NOT_CONNECTED', 'Session is not connected'); }
    disconnect() {}
  },
};
// JSON for the native side. JavaScript text can hold half a surrogate pair; UTF-8 cannot, and there
// Node writes U+FFFD. JSON.stringify gives such a half, and only that, as an escape.
function __nativeJson(value) {
  const text = __jsonIntrinsicStringify(value); // (a test can replace the one of JSON)
  if (!text.includes('\\ud')) return text;
  return text.replace(/\\(?:ud[89a-f][0-9a-f]{2}|.)/g, (escape) => (escape.startsWith('\\ud') ? '\\ufffd' : escape));
}
/* __TT_NODE_PROCESSES__ */
/* __TT_NODE_IPC__ */
/* __TT_NODE_ASYNC_PROCESSES__ */
__activeHandles.push(
  () => Array.from(__asyncChildren.values()).filter((child) => child._refed).map(() => 'ProcessWrap'),
  () => Array.from(__tcpServers.values()).filter((server) => server._tcpRef).map(() => 'TCPServerWrap'),
  () => Array.from(__tcpSockets.values()).filter((socket) => socket._tcpRef).map(() => 'TCPSocketWrap'),
);
/* __TT_NODE_WORKER_SHARED__ */
/* __TT_NODE_WORKER_CHILD__ */
/* __TT_NODE_WORKER__ */
/* __TT_NODE_SQLITE__ */
/* __TT_NODE_SURFACE_BACKEND__ */
/* __TT_NODE_SURFACE_BACKEND_MORE__ */
/* __TT_NODE_SMALL_NAMES_BACKEND__ */
Object.assign(globalThis.__nodeBuiltins, {
  http2: __http2,
  v8: __v8,
  child_process: __childProcess,
  'node:child_process': __childProcess,
  http: __http,
  'node:http': __http,
  https: __https,
  'node:https': __https,
  net: __net,
  'node:net': __net,
  tls: __tls,
  'node:tls': __tls,
  zlib: __zlib,
  'node:zlib': __zlib,
  tty: __tty,
  'node:tty': __tty,
  dns: __dns,
  'node:dns': __dns,
  'dns/promises': __dns.promises,
  'node:dns/promises': __dns.promises,
  'node:http2': __http2,
  dgram: __dgram,
  'node:dgram': __dgram,
  readline: __readline,
  'node:readline': __readline,
  'node:v8': __v8,
  async_hooks: __async_hooks,
  'node:async_hooks': __async_hooks,
  vm: __vm,
  inspector: __inspector,
  'readline/promises': __readlinePromises,
  'node:readline/promises': __readlinePromises,
  'inspector/promises': __inspectorPromises,
  cluster: __cluster,
  trace_events: __traceEvents,
  wasi: __wasi,
});
for (const name of ['sqlite', 'node:sqlite']) {
  Object.defineProperty(globalThis.__nodeBuiltins, name, { get: __sqliteLoad, enumerable: true, configurable: true });
}
// Prefix aliases must replace their DOM capability slots as well as the bare exports.
const __backendSlot = (name, value) => { if (__namedLater.has(value)) __nameLater(name, value); else globalThis.__nodeBuiltins[name] = value; };
const __backendSlots = Object.getOwnPropertyDescriptors(globalThis.__nodeBuiltins);
for (const [name, { value }] of Object.entries(__backendSlots)) {
  if (value === undefined) continue;
  if (__namedLater.has(value)) __nameLater(name, value);
  if (!name.startsWith('node:') && __backendSlots['node:' + name]?.set) __backendSlot('node:' + name, value);
}
__runtimeTaskCapture = __captureBackendAsyncContext;
const __runtimePortResourceClass = __AsyncResource;
__runtimeTaskResource = (type = 'MESSAGEPORT') => new __runtimePortResourceClass(type);
__runtimeBackendResets.push(__resetAsyncHooks, __resetAsyncContext, __httpReset, __asyncProcessReset, __workerReset, __tcpReset, __dnsReset, () => globalThis.__ttZlibClose());
__runtimeBackendInstalled = true;
