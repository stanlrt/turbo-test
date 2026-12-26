// A test can work in a folder whose own path is longer than the system takes, as from any other.
// (Passes in Node on Linux.)
const test = globalThis.it ?? require('node:test').test;
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { execFileSync, fork, spawn } = require('node:child_process');
const { once } = require('node:events');

const shallow = 0;
const almost = 3700; // the folder has a path that the system takes, and those of its files are too long
const deep = 5000;
const part = 'd'.repeat(200);

// `work` runs in a new folder with a path of at least `length` bytes.
async function inFolder(length, work) {
  const before = process.cwd();
  const root = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'deep-')));
  try {
    process.chdir(root);
    for (let done = root.length; done < length; done += 1 + part.length) {
      fs.mkdirSync(part);
      process.chdir(part);
    }
    await work(root);
  } finally {
    process.chdir(before);
    fs.rmSync(root, { recursive: true, force: true });
  }
  assert.equal(fs.existsSync(root), false);
}
function inFolders(name, work, lengths = [shallow, almost, deep]) {
  for (const length of lengths) test(`${name} (${length})`, () => inFolder(length, work));
}
const codeOf = (work) => { try { work(); } catch (error) { return error.code; } };
const read = (file) => { try { return fs.readFileSync(file, 'utf8'); } catch (error) { return error.code; } };
const called = (work, ...args) => new Promise((resolve, reject) => {
  work(...args, (error, value) => (error ? reject(error) : resolve(value)));
});

inFolders('files are written, read, listed and removed', () => {
  fs.writeFileSync('f', 'one');
  fs.appendFileSync('f', ' two');
  assert.equal(read('f'), 'one two');
  assert.equal(fs.statSync('f').size, 7);
  fs.copyFileSync('f', 'g');
  fs.renameSync('g', 'h');
  fs.linkSync('h', 'same');
  fs.symlinkSync('h', 's');
  assert.equal(fs.readlinkSync('s'), 'h');
  assert.equal(read('s'), 'one two');
  fs.chmodSync('h', 0o600);
  fs.truncateSync('h', 3);
  fs.utimesSync('h', 1, 2);
  assert.equal(fs.statSync('same').mode & 0o777, 0o600);
  assert.equal(fs.statSync('same').mtimeMs, 2000);
  fs.accessSync('h');
  const fd = fs.openSync('h', 'r');
  assert.equal(fs.fstatSync(fd).size, 3);
  fs.closeSync(fd);
  assert.deepEqual(fs.readdirSync('.').sort(), ['f', 'h', 's', 'same']);
  fs.unlinkSync('s');
  fs.rmSync('h');
  assert.equal(fs.existsSync('h'), false);
});

inFolders('folders are made at once, listed and removed', async () => {
  const inner = 'q'.repeat(200) + '/' + 'r'.repeat(200);
  fs.mkdirSync('a/' + inner, { recursive: true });
  assert.equal(fs.mkdirSync('a/' + inner, { recursive: true }), undefined);
  fs.writeFileSync('a/' + inner + '/f', 'text');
  const names = [];
  for await (const entry of await fs.promises.opendir('a', { recursive: true })) names.push(entry.name);
  assert.equal(names.at(-1), 'f');
  assert.equal(codeOf(() => fs.rmdirSync('a')), 'ENOTEMPTY');
  await fs.promises.rm('a', { recursive: true });
  assert.deepEqual(fs.readdirSync('.'), []);
});

inFolders('what is missing is missing', () => {
  const missing = 'gone/' + 'q'.repeat(200) + '/' + 'r'.repeat(200);
  assert.equal(read(missing), 'ENOENT');
  assert.equal(fs.existsSync(missing), false);
  assert.equal(fs.statSync(missing, { throwIfNoEntry: false }), undefined);
  assert.equal(fs.lstatSync(missing, { throwIfNoEntry: false }), undefined);
  fs.rmSync(missing, { force: true });
  fs.rmSync(missing, { force: true, recursive: true });
  assert.equal(codeOf(() => fs.rmSync(missing)), 'ENOENT');
  assert.equal(codeOf(() => fs.mkdirSync(missing)), 'ENOENT');
  assert.equal(codeOf(() => process.chdir(missing)), 'ENOENT');
  assert.equal(codeOf(() => fs.readFileSync('')), 'ENOENT');
  assert.equal(fs.existsSync(''), false);
});

// Each call has the file of its own folder, whatever is done between its start and its end.
inFolders('streams and callbacks keep their folder', async () => {
  const count = 12;
  const folder = (index) => `m${index}/${'q'.repeat(200)}/${'r'.repeat(200)}`;
  const all = Array.from({ length: count }, (_, index) => folder(index));
  all.forEach((name, index) => {
    fs.mkdirSync(name, { recursive: true });
    fs.writeFileSync(name + '/f', 'M' + index);
  });
  const others = () => all.slice(1).forEach((name) => read(name + '/f'));
  const having = (name) => all.flatMap((at, index) => (fs.existsSync(at + '/' + name) ? [index] : []));

  const output = fs.createWriteStream(all[0] + '/log');
  others();
  output.end('x');
  await once(output, 'close');
  assert.deepEqual(having('log'), [0]);

  const input = fs.createReadStream(all[0] + '/f', 'utf8');
  others();
  assert.equal((await input.toArray()).join(''), 'M0');

  for (const [name, work] of Object.entries({
    copied: (at) => called(fs.copyFile, at + '/f', at + '/copied'),
    written: (at) => called(fs.writeFile, at + '/written', 'x'),
    opened: async (at) => (await fs.promises.open(at + '/opened', 'w')).close(),
    linked: (at) => fs.promises.symlink('f', at + '/linked'),
    renamed: async (at) => {
      fs.writeFileSync(at + '/x', '');
      await called(fs.rename, at + '/x', at + '/renamed');
    },
  })) {
    const done = work(all[0]);
    others();
    await done;
    assert.deepEqual(having(name), [0], name);
  }
  const removed = called(fs.rm, all[0], { recursive: true });
  others();
  await removed;
  assert.deepEqual(having('f'), all.map((_, index) => index).slice(1));
  await Promise.all(all.slice(1).map((name, index) => called(fs.copyFile, name + '/f', `c${index + 1}`)));
  all.slice(1).forEach((_, index) => assert.equal(read(`c${index + 1}`), `M${index + 1}`));
});

inFolders('a name is looked up at every call', () => {
  const inner = '/' + 'y'.repeat(200) + '/' + 'z'.repeat(200);
  const make = (name, text) => {
    fs.mkdirSync(name + inner, { recursive: true });
    fs.writeFileSync(name + inner + '/f', text);
  };
  make('x', 'old');
  assert.equal(read('x' + inner + '/f'), 'old');
  fs.renameSync('x', 'moved');
  assert.equal(read('x' + inner + '/f'), 'ENOENT');
  make('x', 'new');
  assert.deepEqual([read('x' + inner + '/f'), read('moved' + inner + '/f')], ['new', 'old']);

  fs.renameSync('x', 'other');
  fs.renameSync('moved', 'x');
  fs.renameSync('other', 'moved');
  assert.deepEqual([read('x' + inner + '/f'), read('moved' + inner + '/f')], ['old', 'new']);

  fs.symlinkSync('x', 'link');
  assert.equal(read('link' + inner + '/f'), 'old');
  fs.unlinkSync('link');
  fs.symlinkSync('moved', 'link');
  assert.equal(read('link' + inner + '/f'), 'new');
  fs.unlinkSync('link' + inner + '/f');
  assert.deepEqual([read('x' + inner + '/f'), read('moved' + inner + '/f')], ['old', 'ENOENT']);
});

inFolders('a folder that was made again is the new one', () => {
  fs.mkdirSync('again');
  process.chdir('again');
  fs.writeFileSync('old', '');
  process.chdir('..');
  fs.rmSync('again', { recursive: true });
  fs.mkdirSync('again');
  process.chdir('again');
  assert.deepEqual(fs.readdirSync('.'), []);
  process.chdir('..');
});

inFolders('the working folder is renamed and removed by its name', () => {
  fs.mkdirSync('one/in', { recursive: true });
  process.chdir('one/in');
  fs.renameSync('../../one', '../../two');
  process.chdir('../../two/in');
  fs.rmSync('../in', { recursive: true });
  assert.equal(fs.existsSync('../../two/in'), false);
});

inFolders('a dot is the working folder', () => {
  fs.mkdirSync('work');
  process.chdir('work');
  fs.writeFileSync('f', '');
  for (const dot of ['.', './', 'sub/..', '../work']) {
    fs.mkdirSync('sub', { recursive: true });
    assert.deepEqual(fs.readdirSync(dot).sort(), ['f', 'sub'], dot);
    assert.equal(fs.statSync(dot).ino, fs.statSync('sub/..').ino);
  }
  assert.equal(fs.readdirSync('.', { withFileTypes: true })[0].parentPath, '.');
  assert.equal(codeOf(() => fs.rmdirSync('.')), 'EINVAL');
  assert.equal(codeOf(() => fs.mkdirSync('.')), 'EEXIST');
  fs.mkdirSync('.', { recursive: true });
});

inFolders('two dots lead up from the real folder', (root) => {
  fs.mkdirSync('real/in', { recursive: true });
  fs.writeFileSync('real/f', 'real');
  fs.writeFileSync('f', 'start');
  fs.symlinkSync('real/in', 'link');
  assert.equal(read('link/../f'), 'real');
  assert.equal(read('real/../f'), 'start');
  process.chdir('link');
  assert.deepEqual([read('../f'), read('../../f')], ['real', 'start']);
  fs.writeFileSync('../new', '');
  process.chdir('..');
  assert.deepEqual(fs.readdirSync('.').sort(), ['f', 'in', 'new']);
  process.chdir('../link/..');
  assert.equal(read('f'), 'real');
  fs.symlinkSync(root, 'out');
  process.chdir('out');
  assert.equal(process.cwd(), root);
});

inFolders('a temporary folder has the name that was asked for', async () => {
  fs.mkdirSync('dir');
  const name = /^[A-Za-z0-9]{6}$/;
  for (const prefix of ['t-', '', '.', './', 'dir/', 'dir//', 'dir/../t-', 'dir/..', '../']) {
    for (const make of [fs.mkdtempSync, fs.promises.mkdtemp, (given) => called(fs.mkdtemp, given)]) {
      const made = await make(prefix);
      assert.equal(made.slice(0, -6), prefix);
      assert.match(made.slice(-6), name);
      if (prefix !== 'dir/..') assert.equal(fs.statSync(made).isDirectory(), true, made);
      assert.equal(fs.existsSync(`${prefix || './'}${made.slice(-6)}`), true);
      fs.rmdirSync(made);
    }
  }
  assert.equal(String(fs.mkdtempSync('b-', 'buffer')).slice(0, 2), 'b-');
  assert.equal(codeOf(() => fs.mkdtempSync('no/t-')), 'ENOENT');
});

inFolders('a program starts there, and in a folder below', async (root) => {
  fs.mkdirSync('below');
  fs.writeFileSync('below/f', '');
  const list = (cwd) => String(execFileSync('ls', { cwd }));
  assert.equal(list(undefined), 'below\n');
  assert.equal(list('.'), 'below\n');
  assert.equal(list('below'), 'f\n');
  assert.equal(list('below/..'), 'below\n');
  for (const missing of ['', 'no']) assert.equal(codeOf(() => list(missing)), 'ENOENT');
  const [error] = await once(spawn('ls', { cwd: 'no' }), 'error');
  assert.equal(error.code, 'ENOENT');
  const text = await spawn('ls', { cwd: '' }).stdout.toArray(); // (none for this one)
  assert.equal(String(Buffer.concat(text)), 'below\n');

  const program = path.join(root, 'program.cjs');
  fs.writeFileSync(program, "process.send(require('node:fs').readdirSync('.').length)");
  fs.writeFileSync('below/g', '');
  const child = fork(program, { cwd: 'below' });
  const [found] = await once(child, 'message');
  assert.equal(found, 2);
  if (child.exitCode === null) await once(child, 'exit');
});

inFolders('a path with a slash or a dot at its end names a folder only', () => {
  fs.mkdirSync('folder');
  fs.writeFileSync('file', 'kept');
  fs.symlinkSync('folder', 'link');
  fs.mkdirSync('work');
  process.chdir('work');
  for (const name of ['../file/', '../file/.', '../link/', '../link/.']) {
    assert.notEqual(codeOf(() => fs.unlinkSync(name)), undefined, name);
  }
  assert.equal(codeOf(() => fs.readFileSync('../file/')), 'ENOTDIR');
  assert.deepEqual(fs.readdirSync('..').sort(), ['file', 'folder', 'link', 'work']);
});

inFolders('an entry names its folder as it was given', () => {
  fs.mkdirSync('a/b', { recursive: true });
  const foldersOf = (given) => fs.readdirSync(given, { withFileTypes: true, recursive: true }).map((entry) => entry.parentPath);
  assert.deepEqual(foldersOf('.'), ['.', 'a']);
  assert.deepEqual(foldersOf('./a/'), ['./a/']);
  const folder = fs.opendirSync('./a');
  assert.equal(folder.path, './a');
  assert.equal(folder.readSync().parentPath, './a');
  folder.closeSync();
});

inFolders('a path that is too long itself is refused', () => {
  const long = 'x/'.repeat(2100);
  assert.equal(codeOf(() => fs.statSync(long)), 'ENAMETOOLONG');
  assert.equal(codeOf(() => fs.statSync('/' + long)), 'ENAMETOOLONG');
  assert.equal(codeOf(() => fs.mkdirSync('n'.repeat(300))), 'ENAMETOOLONG');
});
