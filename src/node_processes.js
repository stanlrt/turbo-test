// Synchronous child processes execute on the host; async spawn/fork are installed by their own module.
function __processType(message) { return Object.assign(new TypeError(message), { code: 'ERR_INVALID_ARG_TYPE' }); }
function __processString(value, label) {
  if (typeof value !== 'string') throw __processType(label + ' must be a string');
  if (value.includes('\0')) throw Object.assign(new TypeError(label + ' must not contain null bytes'), { code: 'ERR_INVALID_ARG_VALUE' });
  return value;
}
const __processRange = (name, rule, value) => __codecError(RangeError, 'ERR_OUT_OF_RANGE', `The value of "${name}" is out of range. It must be ${rule}. Received ${__util.inspect(value)}`);
function __processTimeout(value) {
  if (value == null) return 0;
  if (!Number.isInteger(value) || value < 0) throw __processRange('timeout', 'an unsigned integer', value);
  return value;
}
function __processMaxBuffer(value) {
  if (value == null) return 1048576;
  if (typeof value !== 'number' || !(value >= 0)) throw __processRange('options.maxBuffer', 'a positive number', value);
  return Math.min(value, Number.MAX_SAFE_INTEGER);
}
function __processEncoding(value) {
  if (value == null || value === 'buffer') return undefined;
  const encoding = __hashEncoding(value);
  if (!encoding) throw Object.assign(new TypeError('Unknown encoding: ' + value), { code: 'ERR_UNKNOWN_ENCODING' });
  return encoding;
}
function __processHex(value) {
  const bytes = [];
  for (let index = 0; index + 1 < value.length; index += 2) {
    const pair = value.slice(index, index + 2);
    if (!/^[0-9a-f]{2}$/i.test(pair)) break;
    bytes.push(parseInt(pair, 16));
  }
  return new Uint8Array(bytes);
}
function __processInputString(value, encoding) {
  if (encoding === 'hex') return __processHex(value);
  if (encoding === 'base64' || encoding === 'base64url') return new Uint8Array(globalThis.__b64decodeToBytes(value.replace(/-/g, '+').replace(/_/g, '/')));
  return __hashStringBytes(value, encoding);
}
function __processInput(value, encoding) {
  if (value == null) return new Uint8Array();
  if (typeof value === 'string') return __processInputString(value, encoding);
  if (ArrayBuffer.isView(value)) return new Uint8Array(value.buffer, value.byteOffset, value.byteLength);
  throw __processType('input must be a string, Buffer, TypedArray or DataView');
}
function __processEnvironment(value) {
  if (value === undefined) return undefined;
  if (value === null || typeof value !== 'object') throw __processType('env must be an object');
  const result = Object.create(null);
  // the inherited ones too, as Node
  for (const key in value) {
    __processString(key, 'environment key');
    if (value[key] !== undefined) result[key] = __processString(String(value[key]), 'environment value');
  }
  return result;
}
function __processUnsupported(operation) {
  throw new Error('turbo-test: child_process.' + operation + ' is not supported; use a synchronous process API');
}
function __processShellOption(shell) {
  if (shell !== undefined && typeof shell !== 'boolean' && typeof shell !== 'string') throw __processType('shell must be a boolean or string');
}
const __stdioModes = new Set(['pipe', 'ignore', 'inherit', 'ipc']);
const __processInvalidStdio = (mode) => Object.assign(new TypeError(`The argument 'stdio' is invalid. Received ${__util.inspect(mode)}`), { code: 'ERR_INVALID_ARG_VALUE' });
// The parent's descriptor behind a mode: a number, or a stream that has one.
// A socket, or a pipe of another child, lends its own. The child is the one that reads it from then on.
const __stdioLent = new WeakSet();
const __stdioTake = (mode, at) => mode?._stdioTaken?.(at);
const __stdioOf = (mode) => mode._stdioDescriptor?.() ?? mode.fd;
function __stdioDescriptor(mode) {
  const fd = mode !== null && typeof mode === 'object' ? __stdioOf(mode) : mode;
  if (!Number.isInteger(fd) || fd < 0) return undefined;
  try { __fdOp('fstat', fd); } catch { throw Object.assign(new Error('spawn EBADF'), { code: 'EBADF', errno: -9, syscall: 'spawn' }); }
  return fd;
}
// What the child gets at index `fd`: a mode's name, or a descriptor of the parent. One of 0, 1, 2
// at its own index is the parent's stream, i.e. inherit.
function __processStdioMode(mode, fd) {
  if (mode == null) return fd < 3 ? 'pipe' : 'ignore';
  // (-1 has no descriptor to give, and makes a pipe in Node too)
  if (mode === 'overlapped' || mode === -1) return 'pipe';
  if (__stdioModes.has(mode)) return mode;
  return __processStdioFrom(mode, fd);
}
function __processStdioFrom(mode, fd) {
  const from = __stdioDescriptor(mode);
  if (from === undefined) throw __processInvalidStdio(mode);
  return from === fd && fd < 3 ? 'inherit' : from;
}
// One mode for each descriptor, at least stdin, stdout and stderr; a single string applies to those.
function __processStdioModes(stdio) {
  if (stdio != null && typeof stdio !== 'string' && !Array.isArray(stdio)) throw __processInvalidStdio(stdio);
  const modes = Array.isArray(stdio) ? [...stdio] : [stdio, stdio, stdio];
  while (modes.length < 3) modes.push(undefined);
  const taken = modes.map(__processStdioMode);
  modes.forEach(__stdioTake);
  return taken;
}
function __processStdio(stdio) {
  const modes = __processStdioModes(stdio);
  if (modes.includes('ipc')) throw Object.assign(new Error('IPC cannot be used with synchronous forks'), { code: 'ERR_IPC_SYNC_FORK' });
  if (process.platform === 'win32' && modes.includes('pipe', 3)) __processUnsupported('spawnSync with a pipe beyond stderr');
  return modes;
}
function __processExecOptions(options) {
  if (options.uid !== undefined || options.gid !== undefined) __processUnsupported('uid/gid');
  __processShellOption(options.shell);
}
function __processOptions(options) {
  if (options == null) return {};
  if (typeof options !== 'object' || Array.isArray(options)) throw __processType('options must be an object');
  __processExecOptions(options);
  return options;
}
function __processArguments(args) {
  if (!Array.isArray(args)) throw __processType('args must be an array');
  return args.map((value) => {
    if (typeof value === 'symbol') throw __processType('args must not contain symbols');
    return __processString(String(value), 'argument');
  });
}
function __processShell(file, args, shell) {
  if (!shell) return { file, args };
  const windows = process.platform === 'win32';
  const executable = typeof shell === 'string' ? __processString(shell, 'shell') : windows ? process.env.ComSpec || 'cmd.exe' : '/bin/sh';
  return { file: executable, args: windows ? ['/d', '/s', '/c', [file, ...args].join(' ')] : ['-c', [file, ...args].join(' ')] };
}
function __processCwd(value) {
  if (value == null) return process.cwd();
  if (value instanceof globalThis.URL) return __processString(globalThis.__fileURLToPath(value), 'cwd');
  return __fsPath(__processString(value, 'cwd'));
}
// What the child sees as its own name, instead of `file`.
function __processName(argv0) {
  if (argv0 == null) return undefined;
  if (typeof argv0 !== 'string') throw __processType(`The "options.argv0" property must be of type string. Received ${__bufferReceived(argv0)}`);
  if (argv0.includes('\0')) throw __codecError(TypeError, 'ERR_INVALID_ARG_VALUE', `The property 'options.argv0' must be a string without null bytes. Received ${__util.inspect(argv0)}`);
  return argv0;
}
function __processRequest(file, args, options) {
  const command = __processShell(file, args, options.shell);
  return { ...command, argv0: __processName(options.argv0), cwd: __processCwd(options.cwd),
    env: __processEnvironment(options.env === undefined ? process.env : options.env), timeout: __processTimeout(options.timeout),
    maxBuffer: Math.floor(__processMaxBuffer(options.maxBuffer)), killSignal: __processSignal(options.killSignal ?? undefined), stdio: __processStdio(options.stdio) };
}
function __processDecode(bytes, encoding) {
  if (bytes === null) return null;
  const buffer = Buffer.from(bytes, 'base64');
  return encoding ? __hashOutput(buffer, encoding) : buffer;
}
// As in Node, only a piped descriptor has a result.
function __processCollected(bytes, mode, encoding) {
  return mode === 'pipe' ? __processDecode(bytes, encoding) : null;
}
// libuv's error for a child that did not start, or was ended for its time or its output.
function __processSpawnError(call, file, args, details) {
  const numbers = globalThis.__nodeBuiltins.os.constants.errno;
  const errno = details.errno ?? -numbers[details.code];
  const code = details.code === 'UNKNOWN' ? Object.keys(numbers).find((name) => numbers[name] === -errno) ?? details.code : details.code;
  return Object.assign(new Error(`${call} ${file} ${code}`), { errno, code, syscall: `${call} ${file}`, path: file, spawnargs: args });
}
function __processResult(result, { file, args, stdio }, encoding) {
  result.stdout = __processCollected(result.stdout, stdio[1], encoding);
  result.stderr = __processCollected(result.stderr, stdio[2], encoding);
  const { extras = {} } = result;
  delete result.extras;
  result.output = [null, result.stdout, result.stderr, ...stdio.slice(3).map((mode, i) => __processDecode(extras[i + 3] ?? null, encoding))];
  if (result.pid === 0) Object.assign(result, { output: null, stdout: undefined, stderr: undefined }); // never started
  if (result.error) result.error = __processSpawnError('spawnSync', file, args, result.error);
  else delete result.error;
  return result;
}
// A descriptor that is not open is the result's error; a wrong argument is thrown.
function __processNeverStarted({ file, args }, error) {
  if (error.code !== 'EBADF') throw error;
  return { error: __processSpawnError('spawnSync', file, args, error), status: null, signal: null, output: null, pid: 0, stdout: undefined, stderr: undefined };
}
function __processRunSync(file, args, options) {
  const encoding = __processEncoding(options.encoding);
  let request;
  try { request = __processRequest(file, args, options); } catch (error) { return __processNeverStarted(__processShell(file, args, options.shell), error); }
  const input = __processInput(options.input, encoding);
  __loop.outside = true;
  return __processResult(JSON.parse(globalThis.__ttSpawnSync(__nativeJson(request), input)), request, encoding);
}
function __spawnSync(file, args = [], options = {}) {
  file = __processString(file, 'file');
  if (!file) throw Object.assign(new TypeError('file must not be empty'), { code: 'ERR_INVALID_ARG_VALUE' });
  if (!Array.isArray(args) && args && typeof args === 'object') { options = args; args = []; }
  return __processRunSync(file, __processArguments(args), __processOptions(options));
}
function __processChecked(result, command) {
  if (!result.error && result.status === 0) return result.stdout;
  const said = result.stderr?.length ? `\n${result.stderr}` : '';
  throw Object.assign(result.error || new Error(`Command failed: ${command}${said}`), result);
}
// Unless stdio is given, execSync and execFileSync pass the child's stderr on to the parent's.
function __processRelayStderr(options, result) {
  if (options?.stdio === undefined && result.stderr && result.stderr.length) process.stderr.write(result.stderr);
  return result;
}
function __execFileSync(file, args = [], options = {}) {
  if (!Array.isArray(args) && args && typeof args === 'object') { options = args; args = []; }
  const command = [file].concat(args || []).join(' ');
  return __processChecked(__processRelayStderr(options, __spawnSync(file, args, options)), command);
}
function __execSync(command, options = {}) {
  __processString(command, 'command');
  options = __processOptions(options);
  return __processChecked(__processRelayStderr(options, __spawnSync(command, [], { ...options, shell: options.shell || true })), command);
}
const __childProcess = {
  spawnSync: __spawnSync, execFileSync: __execFileSync, execSync: __execSync,
  spawn: () => __processUnsupported('spawn'), exec: () => __processUnsupported('exec'),
  execFile: () => __processUnsupported('execFile'), fork: () => __processUnsupported('fork'),
};
__childProcess.default = __childProcess;
