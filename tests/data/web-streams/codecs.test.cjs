// TextEncoderStream and TextDecoderStream, for this runner and for `node --test`.
const assert = require('node:assert');
const util = require('node:util');
const test = globalThis.test ?? require('node:test').test;

const sleep = (ms) => new Promise((resolve) => { setTimeout(resolve, ms); });
// all that a codec gives for the chunks, or its error
async function through(codec, ...chunks) {
  const writer = codec.writable.getWriter();
  writer.closed.catch(() => {});
  for (const chunk of chunks) writer.write(chunk).catch(() => {});
  writer.close().catch(() => {});
  const got = [];
  for await (const chunk of codec.readable) got.push(chunk);
  return got;
}
const encoded = async (...chunks) => Buffer.concat(await through(new TextEncoderStream(), ...chunks)).toString('hex');
const decoded = async (codec, ...chunks) => (await through(codec, ...chunks.map((chunk) => new Uint8Array(chunk)))).join('|');

test('the encoder joins a pair that is split over chunks', async () => {
  assert.strictEqual(await encoded('a\u20ac', '\ud83d', '', '\ude00'), '61e282acf09f9880');
  assert.strictEqual(await encoded('\ud83d', 'x'), 'efbfbd78');
  assert.strictEqual(await encoded('x\ud83d'), '78efbfbd');
  assert.strictEqual(await encoded('\ud83d', '\ud83d', '\ude00'), 'efbfbdf09f9880');
  assert.strictEqual(await encoded(1, null, undefined, {}), Buffer.from('1nullundefined[object Object]').toString('hex'));
  assert.strictEqual(await encoded(Symbol('s')), Buffer.from('Symbol(s)').toString('hex'));
  assert.deepStrictEqual(await through(new TextEncoderStream(), '', '\ud83d'), [new Uint8Array([0xef, 0xbf, 0xbd])]);
});

test('the decoder joins sequences that are split over chunks', async () => {
  assert.strictEqual(await decoded(new TextDecoderStream(), [0xef, 0xbb, 0xbf, 0x61, 0xe2], [0x82], [], [0xac, 0x62]), 'a|\u20acb');
  assert.strictEqual(await decoded(new TextDecoderStream(), [0xe2, 0x82]), '\ufffd');
  assert.strictEqual(await decoded(new TextDecoderStream('utf-8', { ignoreBOM: true }), [0xef, 0xbb, 0xbf, 0x61]), '\ufeffa');
  assert.strictEqual(await decoded(new TextDecoderStream('utf-16le'), [0x3d], [0xd8, 0x00], [0xde, 0x61], [0x00]), '\ud83d\ude00|a');
});

test('what the codec is', () => {
  const plain = new TextDecoderStream();
  assert.deepStrictEqual([plain.encoding, plain.fatal, plain.ignoreBOM], ['utf-8', false, false]);
  const strict = new TextDecoderStream('latin1', { fatal: true, ignoreBOM: true });
  assert.deepStrictEqual([strict.encoding, strict.fatal, strict.ignoreBOM], ['windows-1252', true, true]);
  assert.strictEqual(new TextEncoderStream().encoding, 'utf-8');
  assert.throws(() => new TextDecoderStream('no-such-label'), { name: 'RangeError', code: 'ERR_ENCODING_NOT_SUPPORTED' });
});

test('the shape of the classes', () => {
  for (const [Codec, keys] of [[TextEncoderStream, ['encoding', 'readable', 'writable']], [TextDecoderStream, ['encoding', 'fatal', 'ignoreBOM', 'readable', 'writable']]]) {
    const codec = new Codec();
    assert.strictEqual(Codec.length, 0);
    assert.deepStrictEqual(Object.keys(Codec.prototype), keys);
    assert.deepStrictEqual(Object.keys(codec), []);
    assert.ok(codec.readable instanceof ReadableStream && codec.writable instanceof WritableStream);
    assert.strictEqual(codec.readable, codec.readable);
    assert.strictEqual(Object.getOwnPropertyDescriptor(globalThis, Codec.name).enumerable, false);
    for (const key of keys) assert.throws(() => Object.getOwnPropertyDescriptor(Codec.prototype, key).get.call({}), TypeError);
  }
});

test('inspect', async () => {
  const flat = (value) => util.inspect(value).replace(/\s+/g, ' ');
  const sides = (locked, readable, writable) => `readable: ReadableStream { locked: false, state: '${readable}', supportsBYOB: false }, writable: WritableStream { locked: ${locked}, state: '${writable}' } }`;
  const encoder = new TextEncoderStream();
  assert.strictEqual(flat(encoder), `TextEncoderStream { encoding: 'utf-8', ${sides(false, 'readable', 'writable')}`);
  await encoder.writable.getWriter().close();
  assert.strictEqual(flat(encoder), `TextEncoderStream { encoding: 'utf-8', ${sides(true, 'closed', 'closed')}`);
  const decoder = new TextDecoderStream();
  await decoder.writable.abort(new Error('boom'));
  assert.strictEqual(flat(decoder), `TextDecoderStream { encoding: 'utf-8', fatal: false, ignoreBOM: false, ${sides(false, 'errored', 'errored')}`);
});

test('a wrong chunk fails both sides', async () => {
  const wrong = { name: 'TypeError', code: 'ERR_INVALID_ARG_TYPE' };
  const cases = [
    [new TextDecoderStream(), undefined, { ...wrong, message: 'The "chunk" argument must be of type string. Received undefined' }],
    [new TextDecoderStream(), 'text', wrong],
    [new TextDecoderStream('utf-8', { fatal: true }), new Uint8Array([0xff]), { name: 'TypeError', code: 'ERR_ENCODING_INVALID_ENCODED_DATA' }],
    [new TextEncoderStream(), { toString() { throw new Error('boom'); } }, { message: 'boom' }],
  ];
  for (const [codec, chunk, expected] of cases) {
    const read = assert.rejects(codec.readable.getReader().read(), expected);
    const writer = codec.writable.getWriter();
    const closed = assert.rejects(writer.closed, expected);
    await assert.rejects(writer.write(chunk), expected);
    await Promise.all([read, closed]);
  }
  const cut = new TextDecoderStream('utf-8', { fatal: true });
  await assert.rejects(through(cut, new Uint8Array([0xe2])), { name: 'TypeError', code: 'ERR_ENCODING_INVALID_ENCODED_DATA' });
});

test('an endless source stops with its reader', async () => {
  let pulled = 0;
  const source = new ReadableStream({ pull(c) { pulled++; c.enqueue('x'); } });
  const reader = source.pipeThrough(new TextEncoderStream()).pipeThrough(new TextDecoderStream()).getReader();
  assert.strictEqual((await reader.read()).value, 'x');
  await sleep(10);
  await reader.cancel();
  assert.ok(pulled < 10, String(pulled));
});
