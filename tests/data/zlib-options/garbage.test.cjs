// Bytes after the end of a zlib stream, with and without rejectGarbageAfterEnd: Node 22 and Node 24
// differ, and `--node-features` tells which one it is.
const test = globalThis.test ?? require('node:test').test;
const assert = require('node:assert');
const zlib = require('node:zlib');

const newer = (globalThis.__ttNodeFeatures ?? Number(process.versions.node.split('.')[0])) >= 24;
const REJECT = { rejectGarbageAfterEnd: true };
const JUNK = 'TypeError ERR_TRAILING_JUNK_AFTER_STREAM_END';
const join = (...parts) => Buffer.concat(parts.map((part) => Buffer.from(part)));
const one = { gunzip: zlib.gzipSync('one'), inflate: zlib.deflateSync('one'), inflateRaw: zlib.deflateRawSync('one'), brotliDecompress: zlib.brotliCompressSync('one') };
// the data a stream gives, and how it ends
const read = (name, input, options) => new Promise((resolve) => {
  let data = '';
  const codec = new zlib[name[0].toUpperCase() + name.slice(1)](options);
  codec.on('data', (chunk) => { data += chunk; });
  codec.on('error', (error) => resolve([data, `${error.name} ${error.code}`])).on('end', () => resolve([data, 'end']));
  codec.end(input);
});
const sync = (name, input, options) => { try { return String(zlib[`${name}Sync`](input, options)); } catch (error) { return `${error.name} ${error.code}`; } };

test('a stream gives its data before it reports the junk', async () => {
  for (const name of Object.keys(one)) {
    for (const junk of [[0], [0, 0, 0]]) {
      assert.deepStrictEqual(await read(name, join(one[name], junk), REJECT), ['one', JUNK], name);
      assert.deepStrictEqual(await read(name, join(one[name], junk)), ['one', 'end'], name);
    }
    assert.deepStrictEqual(await read(name, one[name], REJECT), ['one', 'end'], name);
  }
});

test('a second gzip member is junk since Node 24', async () => {
  const two = join(one.gunzip, zlib.gzipSync('two'));
  for (const name of ['gunzip', 'unzip']) {
    assert.deepStrictEqual(await read(name, two, REJECT), newer ? ['one', JUNK] : ['onetwo', 'end'], name);
    assert.deepStrictEqual(await read(name, two), ['onetwo', 'end'], name);
  }
});

test('one byte after a gzip member can be the start of another', async () => {
  const cut = join(one.gunzip, 'x');
  assert.deepStrictEqual(await read('gunzip', cut), ['one', 'Error Z_BUF_ERROR']);
  assert.deepStrictEqual(await read('gunzip', cut, REJECT), ['one', newer ? JUNK : 'Error Z_BUF_ERROR']);
  assert.deepStrictEqual(await read('gunzip', join(one.gunzip, 'xx')), ['', 'Error Z_DATA_ERROR']);
  assert.strictEqual(sync('gunzip', 'x'), 'Error Z_BUF_ERROR');
});

test('the sync helpers take the option since Node 24', () => {
  for (const name of ['gunzip', 'inflate', 'inflateRaw', 'brotliDecompress']) {
    const input = join(one[name], [0]);
    assert.strictEqual(sync(name, input), 'one', name);
    assert.strictEqual(sync(name, input, REJECT), newer ? JUNK : 'one', name);
    assert.strictEqual(sync(name, input, { ...REJECT, chunkSize: 64 }), newer ? JUNK : 'one', name);
  }
});

test('a value that is no boolean is an error since Node 24', async () => {
  for (const value of [null, 1, 'true', {}]) {
    const options = { rejectGarbageAfterEnd: value };
    const make = () => new zlib.Gunzip(options);
    if (newer) assert.throws(make, { name: 'TypeError', code: 'ERR_INVALID_ARG_TYPE' });
    else assert.deepStrictEqual(await read('gunzip', join(one.gunzip, [0]), options), ['one', 'end']);
  }
});
