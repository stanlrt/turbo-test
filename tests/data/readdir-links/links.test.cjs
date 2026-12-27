const test = globalThis.it ?? require('node:test').test;
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const goesIn = (globalThis.__ttNodeFeatures ?? Number(process.versions.node.split('.')[0])) >= 26;

test('before Node 26 only fs.promises.readdir with file types stays out of links to folders', async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'readdir-links-'));
  const top = path.join(root, 'top');
  fs.mkdirSync(path.join(top, 'real/deep'), { recursive: true });
  fs.mkdirSync(path.join(root, 'other'));
  fs.writeFileSync(path.join(top, 'real/one'), '');
  fs.writeFileSync(path.join(root, 'other/two'), '');
  fs.symlinkSync('../other', path.join(top, 'link'));
  fs.symlinkSync('nowhere', path.join(top, 'broken'));
  const byCallback = (options) => new Promise((resolve, reject) => fs.readdir(top, options, (error, found) => (error ? reject(error) : resolve(found))));
  const names = { recursive: true };
  const types = { recursive: true, withFileTypes: true };
  const paths = (found) => found.map((entry) => (typeof entry === 'string' ? entry : path.relative(top, path.join(entry.parentPath, entry.name)))).sort();
  const outside = ['broken', 'link', 'real', 'real/deep', 'real/one'];
  const all = ['broken', 'link', 'link/two', 'real', 'real/deep', 'real/one'];
  assert.deepEqual(paths(fs.readdirSync(top, names)), all);
  assert.deepEqual(paths(fs.readdirSync(top, types)), all);
  assert.deepEqual(paths(await byCallback(names)), all);
  assert.deepEqual(paths(await byCallback(types)), all);
  assert.deepEqual(paths(await fs.promises.readdir(top, names)), all);
  assert.deepEqual(paths(await fs.promises.readdir(top, types)), goesIn ? all : outside);
  fs.rmSync(root, { recursive: true });
});
