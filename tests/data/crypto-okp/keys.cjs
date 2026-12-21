// What Node 22, 24 and 26 do alike with the arguments of the key functions.
const testCase = globalThis.test || require('node:test');
const assert = require('node:assert/strict');
const crypto = require('node:crypto');
const util = require('node:util');
const hex = (text) => Buffer.from(text, 'hex');
const failure = (fn) => { try { fn(); } catch (error) { return `${error.name} ${error.code}: ${error.message}`; } return 'no error'; };
const code = (fn) => { try { fn(); } catch (error) { return error.code; } return 'no error'; };
const wrongType = (name, expected, received) => `TypeError ERR_INVALID_ARG_TYPE: The "${name}" ${name.includes('.') ? 'property' : 'argument'} must be ${expected}. Received ${received}`;
const wrongValue = (name, shown) => `TypeError ERR_INVALID_ARG_VALUE: The property '${name}' is invalid. Received ${shown}`;
// the keys of RFC 8032 (7.1, test 1) and RFC 7748 (6.1)
const seed = '9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60';
const point = 'd75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a';
const plain = hex('302e020100300506032b657004220420' + seed);
const read = (key, type = 'pkcs8') => crypto.createPrivateKey({ key, format: 'der', type });
const ed = read(plain), edPublic = crypto.createPublicKey(ed);
const x = read(hex('302e020100300506032b656e0422042077076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a'));
const pem = ed.export({ type: 'pkcs8', format: 'pem' }), publicPem = edPublic.export({ type: 'spki', format: 'pem' });
const message = Buffer.from('message');

testCase('an argument error names the kind of a value and the start of a long text', () => {
  const equals = (value) => failure(() => ed.equals(value));
  const expected = (received) => wrongType('otherKeyObject', 'an instance of KeyObject', received);
  assert.equal(equals(pem), expected("type string ('-----BEGIN PRIVATE KEY---...')"));
  assert.equal(equals('a'.repeat(28)), expected(`type string ('${'a'.repeat(28)}')`));
  assert.equal(equals('a'.repeat(29)), expected(`type string ('${'a'.repeat(25)}...')`));
  assert.equal(equals("it's"), expected('type string ("it\'s")'));
  assert.equal(equals(5n), expected('type bigint (5n)'));
  assert.equal(equals(-0), expected('type number (-0)'));
  assert.equal(equals(Symbol('q')), expected('type symbol (Symbol(q))'));
  assert.equal(equals(function named() {}), expected('function named'));
  assert.equal(equals(Object.create(null)), expected('[Object: null prototype] {}'));
  assert.equal(equals(plain), expected('an instance of Buffer'));
  assert.equal(failure(() => crypto.diffieHellman(pem)), wrongType('options', 'of type object', "type string ('-----BEGIN PRIVATE KEY---...')"));
  assert.equal(failure(() => crypto.createPrivateKey({ key: pem, format: 'jwk' })), wrongType('key.key', 'of type object', "type string ('-----BEGIN PRIVATE KEY---...')"));
});

testCase('PKCS#8 of version 2 carries the public key', () => {
  const v2 = hex('3051020101300506032b657004220420' + seed + '812100' + point);
  assert.equal(read(v2).equals(ed), true);
  assert.deepEqual(read(v2).export({ type: 'pkcs8', format: 'der' }), plain);
  assert.equal(crypto.createPublicKey({ key: v2, format: 'der', type: 'pkcs8' }).equals(edPublic), true);
  const text = `-----BEGIN PRIVATE KEY-----\n${v2.toString('base64').match(/.{1,64}/g).join('\n')}\n-----END PRIVATE KEY-----\n`;
  assert.equal(crypto.verify(null, message, edPublic, crypto.sign(null, message, text)), true);
  const wrap = (body) => Buffer.concat([hex('30' + (body.length / 2).toString(16).padStart(2, '0')), hex(body)]);
  const key = '300506032b656e04220420' + '07'.repeat(32), extra = '812100' + '08'.repeat(32);
  for (const body of ['020100' + key, '020100' + key + 'a000', '020101' + key, '020101' + key + extra, '020101' + key + 'a000' + extra]) {
    assert.equal(read(wrap(body)).asymmetricKeyType, 'x25519', body);
    assert.equal(read(Buffer.concat([wrap(body), hex('0000')])).asymmetricKeyType, 'x25519', body);
  }
  for (const body of ['020100' + key + extra, '020102' + key, '020101' + key + extra + '0500', '020100' + key + '0500']) assert.notEqual(failure(() => read(wrap(body))), 'no error', body);
  assert.notEqual(failure(() => read(wrap('020101' + key + extra).subarray(0, -1))), 'no error');
});

testCase('generateKeyPair writes JWK, in the order of the arguments of its callback', async () => {
  const encodings = { publicKeyEncoding: { format: 'jwk' }, privateKeyEncoding: { format: 'jwk' } };
  for (const [type, options, crv] of [['ed25519', {}, 'Ed25519'], ['x25519', {}, 'X25519']]) {
    const pair = crypto.generateKeyPairSync(type, { ...options, ...encodings });
    assert.deepEqual(Object.keys(pair), ['publicKey', 'privateKey']);
    assert.equal(pair.publicKey.crv, crv);
    assert.equal(pair.publicKey.d, undefined);
    assert.equal(crypto.createPublicKey({ key: pair.privateKey, format: 'jwk' }).equals(crypto.createPublicKey({ key: pair.publicKey, format: 'jwk' })), true);
    const later = await util.promisify(crypto.generateKeyPair)(type, { ...options, ...encodings });
    assert.equal(typeof later.privateKey.d, 'string');
  }
  const mixed = crypto.generateKeyPairSync('ed25519', { publicKeyEncoding: { type: 'spki', format: 'pem' }, privateKeyEncoding: { format: 'jwk', cipher: 'aes-256-cbc', passphrase: 'pw' } });
  assert.match(mixed.publicKey, /^-----BEGIN PUBLIC KEY-----/);
  assert.equal(mixed.privateKey.kty, 'OKP');
});

testCase('generateKeyPair checks its arguments', async () => {
  const generate = (...args) => failure(() => crypto.generateKeyPairSync(...args));
  assert.equal(generate('ed25519', []), wrongType('options', 'of type object', 'an instance of Array'));
  assert.equal(generate('ed25519', 'x'), wrongType('options', 'of type object', "type string ('x')"));
  assert.equal(generate('x25519', 5), wrongType('options', 'of type object', 'type number (5)'));
  assert.match(generate('ed25519', null), /^TypeError /);
  assert.equal(generate(5), wrongType('type', 'of type string', 'type number (5)'));
  assert.equal(generate('nope', {}), "TypeError ERR_INVALID_ARG_VALUE: The argument 'type' must be a supported key type. Received 'nope'");
  assert.equal(generate('ed25519', { publicKeyEncoding: 'pem' }), wrongValue('options.publicKeyEncoding', "'pem'"));
  assert.equal(generate('ed25519', { publicKeyEncoding: { type: 'zz', format: 'pem' } }), wrongValue('options.publicKeyEncoding.type', "'zz'"));
  assert.equal(generate('ed25519', { publicKeyEncoding: { type: 'spki', format: 'zz' } }), wrongValue('options.publicKeyEncoding.format', "'zz'"));
  assert.equal(generate('ed25519', { privateKeyEncoding: { type: 'sec1', format: 'pem' } }), 'Error ERR_CRYPTO_INCOMPATIBLE_KEY_OPTIONS: The selected key encoding sec1 can only be used for EC keys.');
  const pair = crypto.generateKeyPairSync('ed25519', { publicKeyEncoding: null, privateKeyEncoding: null });
  assert.deepEqual([pair.publicKey.type, pair.privateKey.type], ['public', 'private']);
  assert.equal(failure(() => crypto.generateKeyPair('ed25519', {}, 5)), wrongType('callback', 'of type function', 'type number (5)'));
  assert.equal(await new Promise((resolve) => crypto.generateKeyPair('ed25519', (error, key) => resolve(key.type), () => resolve('the second'))), 'public');
});

testCase('export checks its options', () => {
  const exported = (key, options) => failure(() => key.export(options));
  assert.equal(exported(ed, undefined), wrongType('options', 'of type object', 'undefined'));
  assert.equal(exported(ed, {}), wrongValue('options.format', 'undefined'));
  assert.equal(exported(ed, { format: 'pem' }), wrongValue('options.type', 'undefined'));
  assert.equal(exported(ed, { format: 'pem', type: 'spki' }), wrongValue('options.type', "'spki'"));
  assert.equal(exported(edPublic, { format: 'pem', type: 'pkcs8' }), wrongValue('options.type', "'pkcs8'"));
  assert.equal(exported(edPublic, { format: 'pem', type: 'pkcs1' }), 'Error ERR_CRYPTO_INCOMPATIBLE_KEY_OPTIONS: The selected key encoding pkcs1 can only be used for RSA keys.');
  assert.equal(exported(ed, { format: 'pem', type: 'pkcs8', cipher: 'aes-256-cbc', passphrase: 5 }), wrongValue('options.passphrase', '5'));
  assert.equal(edPublic.export({ type: 'spki', format: 'pem', cipher: 'aes-256-cbc', passphrase: 'pw' }), publicPem);
});

testCase('a key is read from any kind of bytes, and a PEM with text around it', () => {
  const same = (key) => crypto.createPrivateKey(key).equals(ed);
  const bytes = new Uint8Array(Buffer.from(pem)), der = new Uint8Array(plain);
  for (const key of [bytes, bytes.buffer, new DataView(bytes.buffer), { key: bytes.buffer }, { key: Buffer.from(pem).toString('hex'), encoding: 'hex' }]) assert.equal(same(key), true);
  for (const key of [der, der.buffer, new DataView(der.buffer)]) assert.equal(same({ key, format: 'der', type: 'pkcs8' }), true);
  assert.equal(same({ key: plain.toString('hex'), encoding: 'hex', format: 'der', type: 'pkcs8' }), true);
  for (const text of ['Subject: a test\n' + pem, pem + 'the end\n', pem.trimEnd(), pem.replaceAll('\n', '\r\n'), publicPem + pem, pem + pem, '\uFEFF' + pem]) assert.equal(same(text), true, text);
  for (const text of [publicPem, pem, publicPem + publicPem, pem + publicPem, '\uFEFF' + publicPem]) assert.equal(crypto.createPublicKey(text).equals(edPublic), true, text);
});

testCase('what is not a key fails with the codes of Node', () => {
  const unreadable = 'Error ERR_OSSL_UNSUPPORTED: error:1E08010C:DECODER routines::unsupported';
  for (const create of [crypto.createPrivateKey, crypto.createPublicKey]) {
    assert.equal(failure(() => create('x')), unreadable);
    assert.equal(failure(() => create('')), unreadable);
    assert.match(failure(() => create()), /^TypeError ERR_INVALID_ARG_TYPE: The "key" argument must be of type string or an instance of ArrayBuffer, .* Received undefined$/);
    assert.match(failure(() => create({})), /^TypeError ERR_INVALID_ARG_TYPE: The "key.key" property must be of type string or an instance of ArrayBuffer, .* Received undefined$/);
    assert.equal(code(() => create({ key: 5, format: 'der', type: 'pkcs8' })), 'ERR_INVALID_ARG_TYPE');
    assert.equal(code(() => create({ key: plain, format: 'der' })), 'ERR_INVALID_ARG_VALUE');
    assert.equal(code(() => create({ key: plain, format: 'zz' })), 'ERR_INVALID_ARG_VALUE');
    assert.equal(code(() => create({ key: pem, passphrase: 5 })), 'ERR_INVALID_ARG_VALUE');
  }
  assert.equal(failure(() => crypto.createPrivateKey(publicPem)), unreadable);
  assert.equal(code(() => crypto.createPrivateKey(ed)), 'ERR_INVALID_ARG_TYPE');
  assert.equal(code(() => crypto.createPrivateKey({ key: plain, format: 'der', type: 'spki' })), 'ERR_INVALID_ARG_VALUE');
  assert.equal(failure(() => crypto.createPublicKey(edPublic)), 'TypeError ERR_CRYPTO_INVALID_KEY_OBJECT_TYPE: Invalid key object type public, expected private.');
});

// what a call hands to its callback, and whether that came later
const called = (start) => new Promise((resolve) => {
  let later = false;
  start((error, value) => resolve([later, error, value]));
  later = true;
});

testCase('sign and verify take a callback', async () => {
  const signature = crypto.sign(null, message, ed);
  assert.deepEqual(await called((done) => crypto.sign(null, message, ed, done)), [true, null, signature]);
  assert.deepEqual(await called((done) => crypto.verify(null, message, edPublic, signature, done)), [true, null, true]);
  assert.deepEqual(await called((done) => crypto.verify(null, Buffer.from('other'), edPublic, signature, done)), [true, null, false]);
  assert.deepEqual(await util.promisify(crypto.sign)(null, message, ed), signature);
  assert.equal(await util.promisify(crypto.verify)(null, message, edPublic, signature), true);
  const { privateKey, publicKey } = crypto.generateKeyPairSync('ec', { namedCurve: 'P-256' });
  const [, , ecdsa] = await called((done) => crypto.sign('sha256', message, { key: privateKey, dsaEncoding: 'ieee-p1363' }, done));
  assert.equal(crypto.verify('sha256', message, { key: publicKey, dsaEncoding: 'ieee-p1363' }, ecdsa), true);
});

testCase('an error of the signature goes to the callback, one of the arguments is thrown', async () => {
  const digest = 'error:1C80007A:Provider routines::invalid digest', keyType = 'error:03000096:digital envelope routines::operation not supported for this keytype';
  for (const [start, expected] of [
    [(done) => crypto.sign('sha256', message, ed, done), digest],
    [(done) => crypto.verify('sha256', message, edPublic, Buffer.alloc(64), done), digest],
    [(done) => crypto.sign(null, message, x, done), keyType],
    [(done) => crypto.sign('sha256', message, x, done), keyType],
  ]) {
    const [later, error] = await called(start);
    assert.deepEqual([later, error.message], [true, expected]);
  }
  await assert.rejects(util.promisify(crypto.sign)('sha256', message, ed), { message: digest });
  const never = () => assert.fail('the callback is called');
  assert.equal(failure(() => crypto.sign('nope', message, ed, never)), 'TypeError ERR_CRYPTO_INVALID_DIGEST: Invalid digest: nope');
  assert.equal(code(() => crypto.sign(null, 5, ed, never)), 'ERR_INVALID_ARG_TYPE');
  assert.equal(code(() => crypto.sign(null, message, 'x', never)), 'ERR_OSSL_UNSUPPORTED');
  assert.equal(code(() => crypto.sign('sha256', message, { key: ed, dsaEncoding: 'zz' }, never)), 'ERR_INVALID_ARG_VALUE');
});

testCase('sign and verify check their arguments in the order of Node', () => {
  const sign = (...args) => failure(() => crypto.sign(...args)), verify = (...args) => failure(() => crypto.verify(...args));
  assert.equal(sign(5, message, ed), wrongType('algorithm', 'of type string', 'type number (5)'));
  assert.equal(sign(5, 5, 5, 5), wrongType('algorithm', 'of type string', 'type number (5)'));
  assert.equal(sign(null, 5, 5), wrongType('data', 'of type string or an instance of ArrayBuffer, Buffer, TypedArray, or DataView', 'type number (5)'));
  assert.equal(sign('', message, ed), 'TypeError ERR_CRYPTO_INVALID_DIGEST: Invalid digest: ');
  assert.equal(sign('nope', message, x), 'TypeError ERR_CRYPTO_INVALID_DIGEST: Invalid digest: nope');
  assert.equal(code(() => crypto.sign('sha256', message, ed)), 'ERR_OSSL_INVALID_DIGEST');
  assert.equal(code(() => crypto.sign('sha256', message, x)), 'ERR_OSSL_EVP_OPERATION_NOT_SUPPORTED_FOR_THIS_KEYTYPE');
  assert.equal(sign(null, message, { key: 'x', dsaEncoding: 'zz' }), wrongValue('options.dsaEncoding', "'zz'"));
  assert.equal(sign(null, message, { key: ed, padding: 'x' }), wrongValue('options.padding', "'x'"));
  assert.equal(verify(null, message, { key: edPublic, saltLength: 'x' }, Buffer.alloc(64)), wrongValue('options.saltLength', "'x'"));
  assert.equal(sign(null, message, edPublic), 'TypeError ERR_CRYPTO_INVALID_KEY_OBJECT_TYPE: Invalid key object type public, expected private.');
  assert.equal(code(() => crypto.sign(null, message)), 'ERR_CRYPTO_SIGN_KEY_REQUIRED');
  assert.equal(sign(null, message, ed, 5), wrongType('callback', 'of type function', 'type number (5)'));
  assert.equal(verify(null, message, edPublic, Buffer.alloc(64), 5), wrongType('callback', 'of type function', 'type number (5)'));
  assert.match(sign(null, message, { key: 5 }), /^TypeError ERR_INVALID_ARG_TYPE: The "key.key" property must be of type string or an instance of .* Received type number \(5\)$/);
});

testCase('the functions have the names of Node', () => {
  const names = ['generateKeyPair', 'generateKeyPairSync', 'createPrivateKey', 'createPublicKey', 'diffieHellman'];
  assert.deepEqual(names.map((name) => crypto[name].name), names);
  assert.deepEqual([crypto.sign.name, crypto.verify.name], ['signOneShot', 'verifyOneShot']);
});
