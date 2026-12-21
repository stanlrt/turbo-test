// What Node 24 does with keys and Node 22 does not: run with --node-features 24.
const testCase = globalThis.test || require('node:test');
const assert = require('node:assert/strict');
const crypto = require('node:crypto');
const util = require('node:util');
const hex = (text) => Buffer.from(text, 'hex');
const failure = (fn) => { try { fn(); } catch (error) { return `${error.name} ${error.code}: ${error.message}`; } return 'no error'; };
const message = Buffer.from('message');
const edPublic = (point) => crypto.createPublicKey({ key: hex('302a300506032b6570032100' + point), format: 'der', type: 'spki' });
const ed = crypto.createPrivateKey({ key: hex('302e020100300506032b6570042204200305334e381af78f141cb666f6199f57bc3495335a256a95bd2a55bf546663f6'), format: 'der', type: 'pkcs8' });

testCase('a context is checked, and other keys have none', () => {
  const sign = (key, context) => failure(() => crypto.sign(null, message, { key, context }));
  const expected = (received) => `TypeError ERR_INVALID_ARG_TYPE: The "options.context" property must be an instance of Buffer, TypedArray, or DataView. Received ${received}`;
  assert.equal(sign(ed, 'c'), expected("type string ('c')"));
  assert.equal(sign(ed, null), expected('null'));
  assert.equal(sign(ed, new ArrayBuffer(1)), expected('an instance of ArrayBuffer'));
  assert.equal(sign(ed, Buffer.alloc(256)), 'RangeError ERR_OUT_OF_RANGE: context string must be at most 255 bytes');
  const { privateKey } = crypto.generateKeyPairSync('ec', { namedCurve: 'P-256' });
  // Node signs with it; turbo-test says that it does not
  if (globalThis.__ttNodeFeatures) assert.equal(sign(ed, Buffer.from('c')), 'Error undefined: turbo-test: The context of an Ed25519 signature is not supported');
  assert.equal(sign(ed, Buffer.alloc(0)), 'no error');
  assert.equal(sign(privateKey, Buffer.from('c')), 'Error ERR_CRYPTO_OPERATION_FAILED: Context parameter is unsupported');
  assert.equal(sign(privateKey, Buffer.alloc(0)), 'no error');
  assert.equal(failure(() => crypto.createSign('sha256').update('a').sign({ key: privateKey, context: Buffer.from('c') })), 'no error');
  assert.equal(failure(() => crypto.createSign('sha256').update('a').sign({ key: privateKey, context: 'c' })), 'no error');
});

testCase('no signature with a point of small order is valid', () => {
  const one = '01' + '00'.repeat(31), points = [one, '00'.repeat(32), 'ec' + 'ff'.repeat(30) + '7f', 'ee' + 'ff'.repeat(31), 'c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a'];
  for (const key of points) {
    for (const point of points) assert.equal(crypto.verify(null, message, edPublic(key), hex(point + '00'.repeat(32))), false);
  }
});

testCase('a JWK has the public key of its private one', () => {
  const jwk = ed.export({ format: 'jwk' }), other = crypto.generateKeyPairSync('ed25519').publicKey.export({ format: 'jwk' });
  const read = (create, key) => failure(() => create({ key, format: 'jwk' }));
  const invalid = 'TypeError ERR_CRYPTO_INVALID_JWK: Invalid JWK OKP key';
  for (const create of [crypto.createPrivateKey, crypto.createPublicKey]) {
    assert.equal(read(create, jwk), 'no error');
    for (const change of [{ x: other.x }, { x: undefined }, { x: 'AAAA' }, { d: 5 }, { d: 'AAAA' }, { crv: 'X25519' }, { crv: 'ed25519' }, { crv: 5 }]) assert.equal(read(create, { ...jwk, ...change }), invalid, JSON.stringify(Object.keys(change)));
    assert.equal(read(create, { ...jwk, kty: 5 }), 'TypeError ERR_CRYPTO_INVALID_JWK: Invalid JWK format');
    assert.equal(read(create, { ...jwk, kty: 'oct' }), 'TypeError ERR_CRYPTO_INVALID_JWK: oct is not a supported JWK key type');
  }
  assert.equal(read(crypto.createPrivateKey, other), 'TypeError ERR_CRYPTO_INVALID_JWK: JWK does not contain private key material');
});

testCase('diffieHellman takes a callback and encoded keys', async () => {
  const a = crypto.generateKeyPairSync('x25519'), b = crypto.generateKeyPairSync('x25519');
  const keys = { privateKey: a.privateKey, publicKey: b.publicKey }, shared = crypto.diffieHellman(keys);
  assert.deepEqual(await util.promisify(crypto.diffieHellman)(keys), shared);
  let later = false;
  const done = new Promise((resolve) => crypto.diffieHellman(keys, (error, secret) => resolve([later, error, secret])));
  later = true;
  assert.deepEqual(await done, [true, null, shared]);
  const pem = { privateKey: a.privateKey.export({ type: 'pkcs8', format: 'pem' }), publicKey: b.publicKey.export({ type: 'spki', format: 'pem' }) };
  assert.deepEqual(crypto.diffieHellman(pem), shared);
  assert.deepEqual(crypto.diffieHellman({ privateKey: { key: a.privateKey.export({ format: 'jwk' }), format: 'jwk' }, publicKey: b.publicKey }), shared);
  assert.equal(failure(() => crypto.diffieHellman(keys, 5)), 'TypeError ERR_INVALID_ARG_TYPE: The "callback" argument must be of type function. Received type number (5)');
  assert.match(failure(() => crypto.diffieHellman({ privateKey: a.privateKey, publicKey: 5 })), /^TypeError ERR_INVALID_ARG_TYPE: The "options.publicKey" property must be of type string or an instance of .* Received type number \(5\)$/);
  const zero = crypto.createPublicKey({ key: hex('302a300506032b656e032100' + '00'.repeat(32)), format: 'der', type: 'spki' });
  await assert.rejects(util.promisify(crypto.diffieHellman)({ privateKey: a.privateKey, publicKey: zero }), /failed during derivation/);
});

// Node 24 has the raw formats and turbo-test does not: it does not call them invalid.
if (globalThis.__ttNodeFeatures) {
  testCase('the raw key formats are named as not supported', () => {
    for (const format of ['raw-public', 'raw-private', 'raw-seed']) {
      const expected = `Error undefined: turbo-test: Key format ${format} is not supported`;
      assert.equal(failure(() => ed.export({ format })), expected);
      assert.equal(failure(() => crypto.createPrivateKey({ key: Buffer.alloc(32), format, asymmetricKeyType: 'ed25519' })), expected);
      assert.equal(failure(() => crypto.generateKeyPairSync('ed25519', { publicKeyEncoding: { format } })), expected);
    }
    assert.match(failure(() => ed.export({ format: 'zz' })), /ERR_INVALID_ARG_VALUE/);
  });
}
