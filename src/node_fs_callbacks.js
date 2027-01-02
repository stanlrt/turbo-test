// ---- fs callback API (turbo-test#433) ----
// fs.readFile / stat / open / read / ... (cb) over the same sync implementations as fs.*Sync and
// fs.promises: an argument error throws at the call as in Node, every other outcome reaches the
// callback later, from the event loop (a real-clock internal macrotask: after the current tick,
// its nextTicks and promise jobs; never moved by fake timers), with Node's arguments.
function __fsCallbackArg(args) {
  const callback = args.pop();
  if (typeof callback !== 'function') throw __fsArgumentError('ERR_INVALID_ARG_TYPE', 'The "cb" argument must be of type function.' + __usageReceived(callback));
  return callback;
}
const __fsLater = (callback, args) => __whenFinished(() => callback(...args));
// Work that is done at the call here, and on another thread in Node: the loop tells it as finished work,
// so what the callback makes ready comes before the next look at the sockets.
const __whenFinished = (tell, type) => { __scheduleInternal(__finishing(tell, type), 0); };
// The callback of work that is asked for now, for the turn that tells its result.
function __finishing(tell, type = 'FSREQCALLBACK') {
  const run = __captureAsyncContext(tell);
  const resource = __runtimeTaskResource(type);
  __poolCalls++;
  return (...result) => {
    __poolCalls--;
    // an error is told before the ticks and jobs of the callback run (`run` knows the test that it belongs to)
    try { resource.runInAsyncScope(run, undefined, ...result); } catch (error) { __reportUncaught(error, run); }
    resource.emitDestroy();
    __loop.drainNextTicks();
  };
}
// Node validates arguments before the operation starts: those errors throw synchronously; an
// ERR_FS_* (rm's EISDIR) is an operation result
const __fsThrowsNow = (error) => typeof (error && error.code) === 'string' && /^ERR_(?!FS_)/.test(error.code);
function __fsPathArg(value) {
  if (typeof value === 'string' || __fsIsBytes(value) || value instanceof URL) return;
  throw __fsArgumentError('ERR_INVALID_ARG_TYPE', 'The "path" argument must be of type string or an instance of Buffer or URL.' + __usageReceived(value));
}
function __fsSettle(operation, shape) {
  try { return [null, ...shape(operation())]; }
  catch (error) { if (__fsThrowsNow(error)) throw error; return [error]; }
}
const __cbNone = () => [];
const __cbValue = (value) => [value];
const __cbOptional = (value) => (value === undefined ? [] : [value]);
const __fsFileArg = (value) => { if (typeof value !== 'number') __fsPathArg(value); };
// fs.<name>(...args, cb) from its sync form; `check` checks the first argument's type first, and `waiting`
// gives the call for a thread (src/node_fs_waits.js)
function __fsCallbackForm(sync, shape, check, waiting) {
  return function (...args) {
    const callback = __fsCallbackArg(args);
    check?.(args[0]);
    const wait = waiting && __fsCanWait(args[0]) && waiting(...args);
    if (wait) wait(__finishing((error, value) => callback(...(error ? [error] : [null, ...shape(value)]))));
    else __fsLater(callback, __fsSettle(() => sync(...args), shape));
  };
}
// fs.close(fd[, cb]): without a callback a failure is thrown from the event loop, as in Node
function __fsClose(fd, callback = (error) => { if (error) throw error; }) {
  __fsLater(callback, __fsSettle(() => __fs.closeSync(fd), __cbNone));
}
// fs.exists(path, cb): cb(boolean), no error argument
function __fsExists(path, callback) {
  __fsLater(__fsCallbackArg([callback]), [__fs.existsSync(path)]);
}
const __fsFdResult = (key) => (result) => [result[key], result.buffer];
function __fsInstallCallbacks() {
  const path = __fsPathArg, file = __fsFileArg;
  const forms = {
    readFile: [__readFile, __cbValue, file], writeFile: [(p, data, options) => __writeFile(p, data, false, options), __cbNone, file], appendFile: [(p, data, options) => __writeFile(p, data, true, options), __cbNone, file],
    mkdir: [__mkdir, __cbOptional, path], rm: [__rm, __cbNone, path], rmdir: [__fs.rmdirSync, __cbNone, path], unlink: [__fs.unlinkSync, __cbNone, path],
    stat: [__fs.statSync, __cbValue, path], lstat: [__fs.lstatSync, __cbValue, path], readdir: [__readdir, __cbValue, path],
    realpath: [__realpathSync, __cbValue, path], symlink: [__fs.symlinkSync, __cbNone, path], access: [__accessSync, __cbNone, path],
    chmod: [__chmodSync, __cbNone, path], rename: [__renameSync, __cbNone, path], open: [__openSync, __cbValue, path, __openWait],
    read: [(fd, ...a) => __fdRead(__fdChecked(fd), ...a), __fsFdResult('bytesRead'), undefined, __fdReadWait], write: [(fd, ...a) => __fdWrite(__fdChecked(fd), ...a), __fsFdResult('bytesWritten'), undefined, __fdWriteWait],
    fstat: [__fs.fstatSync, __cbValue], ftruncate: [__fs.ftruncateSync, __cbNone], fsync: [__fs.fsyncSync, __cbNone],
    fdatasync: [__fs.fdatasyncSync, __cbNone], fchmod: [__fs.fchmodSync, __cbNone],
    link: [__linkSync, __cbNone], truncate: [__truncateChecked, __cbNone], opendir: [__opendirNamed, __cbValue, path],
    readlink: [__readlinkSync, __cbValue, path], statfs: [__statfsSync, __cbValue, path], utimes: [__utimesSync, __cbNone, path],
    lutimes: [__lutimesSync, __cbNone, path], futimes: [__futimesSync, __cbNone], chown: [__chownSync, __cbNone, path],
    lchown: [__lchownSync, __cbNone, path], fchown: [__fchownSync, __cbNone],
  };
  for (const [name, form] of Object.entries(forms)) __fs[name] = __fsCallbackForm(...form);
  __fs.realpath.native = __fsCallbackForm(__realpathNative, __cbValue, path);
  __fs.close = __fsClose;
  __fs.exists = __fsExists;
}
__fsInstallCallbacks();
