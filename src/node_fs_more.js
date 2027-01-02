// ---- fs.readlink / statfs / utimes / chown, mkdtempDisposable and the async cp ----
// readlink and cp's walk reuse the natives that already exist; statfs, utimes and chown are real
// syscalls (src/fs_handles.rs). Argument checks and error messages follow Node 22.
// mkdtempDisposable (Node 24.4) is only visible with `--node-features 24` (turbo-test#453).
const __fsReceivedNumber = (value) => {
  if (!Number.isInteger(value) || Math.abs(value) <= 2 ** 32) return String(value);
  return String(value).replace(/\B(?=(\d{3})+(?!\d))/g, '_');
};
// Node's validateInteger(value, name, min, max)
const __fsInteger = (value, name, min, max) => {
  if (typeof value !== 'number') throw __fsArgumentError('ERR_INVALID_ARG_TYPE', `The "${name}" argument must be of type number.` + __usageReceived(value));
  if (!Number.isInteger(value)) throw __fsArgumentError('ERR_OUT_OF_RANGE', `The value of "${name}" is out of range. It must be an integer. Received ${value}`, RangeError);
  if (value < min || value > max) throw __fsArgumentError('ERR_OUT_OF_RANGE', `The value of "${name}" is out of range. It must be >= ${min} && <= ${max}. Received ${__fsReceivedNumber(value)}`, RangeError);
  return value;
};
// Node's toUnixTimestamp: seconds, numeric strings and Dates; a negative number is now, an
// Invalid Date is NaN (which the native layer reports as EINVAL)
const __fsTime = (time, name = 'time') => {
  if (typeof time === 'string' && +time == time) return +time;
  if (Number.isFinite(time)) return time < 0 ? Date.now() / 1000 : time;
  if (time instanceof Date) return time.getTime() / 1000;
  throw __fsArgumentError('ERR_INVALID_ARG_TYPE', `The "${name}" argument must be an instance of Date or an Time in seconds.` + __usageReceived(time));
};
const __fsOwner = (value, name) => __fsInteger(value, name, -1, 4294967295);
const __utimesWith = (nofollow) => (p, atime, mtime) => {
  const path = __fsCheckedPath(p, 'path');
  __fsNative('__fs_utimes', 'utimes')(path, __fsTime(atime), __fsTime(mtime), nofollow);
};
const __futimesSync = (fd, atime, mtime) => {
  const checked = __fdChecked(fd);
  __fsNative('__fs_futimes', 'futimes')(checked, __fsTime(atime, 'atime'), __fsTime(mtime, 'mtime'));
};
const __chownWith = (nofollow) => (p, uid, gid) => {
  const path = __fsCheckedPath(p, 'path');
  __fsNative('__fs_chown', 'chown')(path, __fsOwner(uid, 'uid'), __fsOwner(gid, 'gid'), nofollow);
};
const __fchownSync = (fd, uid, gid) => {
  const checked = __fdChecked(fd);
  __fsNative('__fs_fchown', 'fchown')(checked, __fsOwner(uid, 'uid'), __fsOwner(gid, 'gid'));
};
const __utimesSync = __utimesWith(false), __lutimesSync = __utimesWith(true);
const __chownSync = __chownWith(false), __lchownSync = __chownWith(true);

const __readlinkEncoding = (options) => {
  __tempOptions(options);
  const encoding = __encodingOf(options) || 'utf8';
  if (encoding === 'buffer' || (typeof encoding === 'string' && __hashEncoding(encoding))) return encoding;
  throw __fsArgumentError('ERR_INVALID_ARG_VALUE', `The argument 'encoding' is invalid encoding. Received '${encoding}'`);
};
// fs.promises.readlink names its path argument 'oldPath', as Node does
const __readlinkNamed = (name) => (p, options) => {
  const path = __fsCheckedPath(p, name), encoding = __readlinkEncoding(options);
  return __fsNamed(globalThis.__fs_readlink(path), encoding);
};
const __readlinkSync = __readlinkNamed('path'), __readlinkPromised = __readlinkNamed('oldPath');

// fs.statfs: the seven fields of Node 22's StatFs, numbers or (with { bigint: true }) BigInts
const __statFsFields = ['type', 'bsize', 'blocks', 'bfree', 'bavail', 'files', 'ffree'];
class StatFs {
  constructor(values, bigint) {
    __statFsFields.forEach((name, index) => { this[name] = bigint ? BigInt(values[index]) : values[index]; });
  }
}
const __statfsSync = (p, options) => {
  const values = __fsNative('__fs_statfs', 'statfs')(__fsCheckedPath(p, 'path'));
  return new StatFs(values, !!(options && options.bigint));
};

// FileHandle.utimes / chown over the descriptor calls
const __handleFd = (handle, syscall) => {
  if (handle.fd < 0) throw __fileClosed(syscall);
  return handle.fd;
};
Object.assign(FileHandle.prototype, {
  async utimes(atime, mtime) { __futimesSync(__handleFd(this, 'futime'), atime, mtime); },
  async chown(uid, gid) { __fchownSync(__handleFd(this, 'fchown'), uid, gid); },
});

// mkdtempDisposable (Node 24.4): { path, remove, [Symbol.dispose] }; remove is idempotent
const __mkdtempDisposableSync = (prefix, options) => {
  const path = __mkdtempSync(prefix, options);
  // Node resolves against the working directory; the prefix is normally absolute already
  const made = __fsPathValue(path);
  const full = /^(?:[A-Za-z]:)?[\\/]/.test(made) ? made : __path.join(process.cwd(), made);
  let removed = false;
  const remove = () => {
    if (removed) return;
    __rm(full, { recursive: true, force: true });
    removed = true;
  };
  return { path, remove, [Symbol.dispose]: remove };
};
const __mkdtempDisposable = async (prefix, options) => {
  const { path, remove } = __mkdtempDisposableSync(prefix, options);
  const removeLater = async () => remove();
  return { path, remove: removeLater, [Symbol.asyncDispose]: removeLater };
};
// (plain properties, as in Node, which get their value when a run has set the version)
const __newerNames = [];
const __sinceNode = (version, owner, name, value) => {
  owner[name] = undefined;
  __newerNames.push({ version, owner, name, value });
};
globalThis.__ttNodeFeaturesSet = () => {
  for (const { version, owner, name, value } of __newerNames) owner[name] = globalThis.__ttNodeFeatures >= version ? value : undefined;
};

// the async cp: its own walker, so the filter runs per entry while the copy goes on (the parent
// exists and the earlier siblings are copied before a child's filter is called), as in Node
async function __cpEntryAsync(source, destination, options, ancestors, top) {
  if (options.filter !== undefined && !(await options.filter(__fsText(source), __fsText(destination)))) return;
  const stats = __cpCheckPaths(source, destination, options);
  if (top) __cpCheckParents(source, stats.srcStat, destination);
  await __cpDispatch(source, destination, options, ancestors, stats, __cpCheckedDirectoryAsync);
}
async function __cpDirectoryAsync(source, destination, options, ancestors, stats) {
  const created = __cpPrepareDirectory(source, destination, options, stats.destStat);
  for (const name of __readdirNames(source)) await __cpEntryAsync(__path.join(source, name), __path.join(destination, name), options, ancestors, false);
  __cpFinishDirectory(destination, stats.srcStat, created);
}
async function __cpCheckedDirectoryAsync(source, destination, options, ancestors, stats) {
  const real = __cpEnter(source, destination, ancestors);
  try { await __cpDirectoryAsync(source, destination, options, ancestors, stats); } finally { ancestors.delete(real); }
}
async function __cpRun({ src, dest, opts }) {
  await __cpEntryAsync(src, dest, opts, new Set(), true);
}
// Node validates the options and paths in the call: they throw, only the copy is asynchronous
async function __cpAsync(source, destination, options) { await __cpRun(__cpArguments(source, destination, options)); }
function __cpCallback(source, destination, options, callback) {
  if (typeof options === 'function') { callback = options; options = undefined; }
  const done = __fsCallbackArg([callback]);
  const args = __cpArguments(source, destination, options);
  __cpRun(args).then(() => __fsLater(done, [null, undefined]), (error) => __fsLater(done, [error]));
}

Object.assign(__fs, {
  readlinkSync: __readlinkSync, statfsSync: __statfsSync, utimesSync: __utimesSync, lutimesSync: __lutimesSync,
  futimesSync: __futimesSync, chownSync: __chownSync, lchownSync: __lchownSync, fchownSync: __fchownSync, cp: __cpCallback,
});
Object.assign(__fs.promises, {
  readlink: __promised(__readlinkPromised), statfs: __promised(__statfsSync), utimes: __promised(__utimesSync),
  lutimes: __promised(__lutimesSync), chown: __promised(__chownSync), lchown: __promised(__lchownSync), cp: __cpAsync,
});
__sinceNode(24, __fs, 'mkdtempDisposableSync', __mkdtempDisposableSync);
__sinceNode(24, __fs.promises, 'mkdtempDisposable', __mkdtempDisposable);

// writeFile / appendFile with a `flag`, `flush` or a non-UTF-8 `encoding` go through a descriptor
// (open, write every byte, fsync, close); the plain call stays one native call
const __isUtf8 = (encoding) => encoding === undefined || encoding === null || encoding === 'utf8' || encoding === 'utf-8';
function __writeNeedsFd(options) {
  return options.flag !== undefined || options.flush !== undefined || !__isUtf8(options.encoding);
}
function __writeFlush(options) {
  if (options.flush === undefined || options.flush === null || typeof options.flush === 'boolean') return options.flush;
  throw __fsArgumentError('ERR_INVALID_ARG_TYPE', 'The "options.flush" property must be of type boolean.' + __usageReceived(options.flush));
}
// The public writeFileSync. Node writes a text that is said to be UTF-8 with one call of the system, and
// all else through the functions of `fs`, where a test can have put its own.
function __writeFileSync(p, data, options) {
  const given = __fsGiven(options);
  __fsCheckData(data);
  const flush = __writeFlush(given);
  const asked = options === given ? given.encoding : given.encoding ?? 'utf8';
  if (typeof data === 'string' && (asked === 'utf8' || asked === 'utf-8')) return __writeText(p, data, given);
  return __writeInPublic(p, __bytesOf(data, given.encoding), given, flush);
}
function __writeText(p, text, given) {
  const append = given.flag === 'a';
  return __writeFile(p, text, append, append ? { ...given, flag: undefined } : given);
}
function __writeInPublic(p, bytes, { flag, mode }, flush) {
  const own = typeof p !== 'number';
  const fd = own ? __fs.openSync(p, flag || 'w', mode) : p;
  try {
    for (let done = 0; done < bytes.byteLength;) done += __fs.writeSync(fd, bytes, done, bytes.byteLength - done);
    if (flush) __fs.fsyncSync(fd);
  } finally { if (own) __fs.closeSync(fd); }
}
function __appendFileSync(p, data, options) {
  const given = __fsGiven(options);
  const copy = options === given ? { ...given } : { encoding: 'utf8', mode: 0o666, flag: 'a', ...given };
  if (!copy.flag || typeof p === 'number') copy.flag = 'a';
  __fs.writeFileSync(p, data, copy);
}
function __writeThroughFd(p, data, append, options) {
  const flush = __writeFlush(options);
  const bytes = __bytesOf(data, options.encoding);
  const fd = __openSync(p, options.flag || (append ? 'a' : 'w'), options.mode);
  try {
    __fdWriteAll(fd, bytes);
    if (flush) __fdOp('fsync', fd);
  } finally { __fdOp('close', fd); }
}
