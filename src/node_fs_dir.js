// ---- fs.opendir (Node 12.12) ----
// fs.opendirSync / fs.opendir / fs.promises.opendir and fs.Dir: a directory read once, at the
// first entry asked for, then handed out entry by entry as Dirents (in readdir's order). Dir has readSync /
// read([cb]) / closeSync / close([cb]) / path / [Symbol.asyncIterator] / [Symbol.dispose] /
// [Symbol.asyncDispose]; a closed Dir throws ERR_DIR_CLOSED.
const __dirClosed = () => Object.assign(new Error('Directory handle was closed'), { code: 'ERR_DIR_CLOSED' });
// call `operation` as a promise, or as a callback form (callback after the current tick)
const __dirCall = (operation, callback, shape) => {
  if (callback === undefined) return __promised(operation)();
  __fsLater(__fsCallbackArg([callback]), __fsSettle(operation, shape));
};
class Dir {
  #path;
  #list;
  #entries;
  #next = 0;
  #closed = false;
  constructor(path, list) { this.#path = path; this.#list = list; }
  get path() { return this.#path; }
  readSync() {
    if (this.#closed) throw __dirClosed();
    this.#entries ??= this.#list();
    return this.#next < this.#entries.length ? this.#entries[this.#next++] : null;
  }
  read(callback) { return __dirCall(() => this.readSync(), callback, __cbValue); }
  closeSync() {
    if (this.#closed) throw __dirClosed();
    this.#closed = true;
  }
  close(callback) {
    if (this.#closed && typeof callback === 'function') __fsLater(callback, [__dirClosed()]);
    else return __dirCall(() => this.closeSync(), callback, __cbNone);
  }
  // `using` (Node 22.17) closes one that is still open
  [Symbol.dispose]() { if (!this.#closed) this.closeSync(); }
  async [Symbol.asyncDispose]() { if (!this.#closed) await this.close(); }
  async *[Symbol.asyncIterator]() {
    try {
      for (let entry = await this.read(); entry !== null; entry = await this.read()) yield entry;
    } finally {
      this.closeSync();
    }
  }
}
const __dirBufferSize = (size) => {
  if (size === undefined) return;
  if (typeof size !== 'number') throw __fsArgumentError('ERR_INVALID_ARG_TYPE', 'The "options.bufferSize" property must be of type number.' + __usageReceived(size));
  if (!Number.isInteger(size) || size < 1 || size > 4294967295) throw __fsArgumentError('ERR_OUT_OF_RANGE', `The value of "options.bufferSize" is out of range. It must be >= 1 && <= 4294967295. Received ${size}`, RangeError);
};
// The folder as it is at the first read, as Node's handle has it. Of one that is not there any more, or
// is another one by then, what it held at the opening.
const __dirIdentity = (path) => { const { dev, ino } = __fs.statSync(path, { bigint: true }); return `${dev}:${ino}`; };
function __dirReader(path, named) {
  const names = globalThis.__fs_readdir(path, 'opendir', named), identity = __dirIdentity(path);
  return () => {
    try { return __dirIdentity(path) === identity ? globalThis.__fs_readdir(path, 'opendir') : names; } catch { return names; }
  };
}
const __dirEntries = (names, path, given, { recursive, encoding }) => {
  const entries = recursive === true && names.length ? __readdirEntries(path, true, false) : names.map(([name, type]) => [name, type, path]);
  return __readdirDirents(entries, path, given, encoding);
};
const __opendir = (p, options, named) => {
  const path = __fsCheckedPath(p, 'path');
  const opts = typeof options === 'object' && options !== null ? options : { encoding: options };
  __dirBufferSize(opts.bufferSize);
  const names = __dirReader(path, named);
  return new Dir(__readdirFolder(path, path, p), () => __dirEntries(names(), path, p, opts));
};
const __opendirSync = (p, options) => __opendir(p, options, false);
const __opendirNamed = (p, options) => __opendir(p, options, true); // for the async forms
Object.assign(__fs, { Dir, opendirSync: __opendirSync });
__fs.promises.opendir = __promised(__opendirNamed);
