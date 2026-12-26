// CompressionStream and DecompressionStream: formats, chunks and errors, which Node 22 and Node 24
// have in part differently; `--node-features` tells which one it is.
const test = globalThis.test ?? require('node:test').test;
const assert = require('node:assert');
const zlib = require('node:zlib');

const newer = (globalThis.__ttNodeFeatures ?? Number(process.versions.node.split('.')[0])) >= 24;
const PACK = { gzip: ['gzipSync', 'gunzipSync'], deflate: ['deflateSync', 'inflateSync'], 'deflate-raw': ['deflateRawSync', 'inflateRawSync'], brotli: ['brotliCompressSync', 'brotliDecompressSync'] };
const FORMATS = Object.keys(PACK);
const JUNK = ['TypeError', 'ERR_TRAILING_JUNK_AFTER_STREAM_END'];
const told = (error) => [error.constructor.name, error.code];
const wait = (ms) => new Promise((resolve) => { setTimeout(resolve, ms, 'waits'); });

// what a stream gives for the chunks, how its readable side ends, and how each write does
async function through(stream, chunks) {
  const writer = stream.writable.getWriter();
  writer.closed.catch(() => {});
  const writes = chunks.map((chunk) => writer.write(chunk).then(() => 'ok', told));
  writer.close().catch(() => {});
  const read = [];
  const end = (async () => { for await (const chunk of stream.readable) read.push(chunk); return 'end'; })().catch(told);
  const settled = await Promise.race([end, wait(100)]);
  return { data: Buffer.concat(read), end: settled, writes: await Promise.all(writes) };
}
const unpack = async (format, ...chunks) => {
  const { data, end } = await through(new DecompressionStream(format), chunks);
  return [String(data), end];
};

test('every format goes there and back, brotli too', async () => {
  for (const format of FORMATS) {
    const [pack, open] = PACK[format];
    const packed = await through(new CompressionStream(format), [Buffer.from('some '), new Uint8Array([116, 101, 120, 116])]);
    assert.strictEqual(String(zlib[open](packed.data)), 'some text', format);
    assert.deepStrictEqual(await unpack(format, zlib[pack]('some text')), ['some text', 'end'], format);
  }
});

test('a string is a chunk', async () => {
  for (const format of FORMATS) {
    const { data, writes } = await through(new CompressionStream(format), ['text ', '\u20ac']);
    assert.deepStrictEqual(writes, ['ok', 'ok']);
    assert.strictEqual(String(zlib[PACK[format][1]](data)), 'text \u20ac', format);
  }
});

test('buffers without a view are chunks since Node 24, shared ones never', async () => {
  const refused = { end: newer ? ['TypeError', 'ERR_INVALID_ARG_TYPE'] : 'waits', writes: [['TypeError', 'ERR_INVALID_ARG_TYPE']] };
  const ended = { end: 'end', writes: ['ok'] };
  const cases = [
    [new ArrayBuffer(2), newer ? ended : refused],
    [new SharedArrayBuffer(2), refused],
    [new Uint8Array(new SharedArrayBuffer(2)), newer ? refused : ended],
  ];
  for (const [chunk, expected] of cases) {
    const { end, writes } = await through(new CompressionStream('gzip'), [chunk]);
    assert.deepStrictEqual({ end, writes }, expected);
  }
});

test('a wrong chunk says what was received, and fails the readable side since Node 24', async () => {
  const stream = 'must be of type string or an instance of Buffer, TypedArray, or DataView';
  const shared = newer ? 'must be an instance of ArrayBuffer, Buffer, TypedArray, or DataView' : stream;
  const cases = [[1, `The "chunk" argument ${stream}. Received type number (1)`], [undefined, `The "chunk" argument ${stream}. Received undefined`], [null, 'May not write null values to stream'], [new SharedArrayBuffer(1), `The "chunk" argument ${shared}. Received an instance of SharedArrayBuffer`]];
  for (const [chunk, message] of cases) {
    const { readable, writable } = new CompressionStream('gzip');
    const read = readable.getReader().read().catch((error) => error.message);
    await assert.rejects(writable.getWriter().write(chunk), { name: 'TypeError', message });
    assert.strictEqual(await Promise.race([read, wait(20)]), newer ? message : 'waits');
  }
});

test('a wrong format', () => {
  for (const name of ['CompressionStream', 'DecompressionStream']) {
    const start = `Failed to construct '${name}': 1st argument ${newer ? '' : 'value '}`;
    for (const format of ['zip', undefined, 'GZIP', 'toString']) {
      assert.throws(() => new globalThis[name](format), { name: 'TypeError', code: 'ERR_INVALID_ARG_VALUE', message: `${start}'${format}' is not a valid enum value of type CompressionFormat.` });
    }
    const symbol = newer
      ? { code: 'ERR_INVALID_ARG_TYPE', message: `${start}is a Symbol and cannot be converted to a string.` }
      : { code: 'ERR_INVALID_ARG_VALUE', message: `${start}'Symbol(s)' is not a valid enum value of type CompressionFormat.` };
    assert.throws(() => new globalThis[name](Symbol('s')), symbol);
    assert.ok(new globalThis[name]({ toString: () => 'gzip' }).readable);
  }
});

test('bytes after the data', async () => {
  for (const format of FORMATS) {
    const packed = zlib[PACK[format][0]]('data');
    const rejects = newer || format === 'gzip' || format === 'deflate';
    assert.deepStrictEqual(await unpack(format, Buffer.concat([packed, Buffer.alloc(1)])), ['data', rejects ? JUNK : 'end'], format);
    assert.deepStrictEqual(await unpack(format, packed, Buffer.alloc(1)), ['data', rejects ? JUNK : 'end'], format);
    const members = format === 'gzip' && !newer ? ['datadata', 'end'] : ['data', rejects ? JUNK : 'end'];
    assert.deepStrictEqual(await unpack(format, packed, packed), members, format);
  }
});

test('data that is no Brotli', async () => {
  const code = 'ERR__ERROR_FORMAT_PADDING_1';
  assert.deepStrictEqual(await unpack('brotli', Buffer.from('garbage data')), ['', [newer ? 'TypeError' : 'Error', code]]);
  assert.deepStrictEqual(await unpack('brotli', zlib.brotliCompressSync('data').subarray(0, 2)), ['', ['TypeError', 'Z_BUF_ERROR']]);
});
