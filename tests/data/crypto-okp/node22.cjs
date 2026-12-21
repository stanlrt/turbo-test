// The default, Node 22, where it differs from --node-features 24; and what turbo-test does of its own.
const testCase = globalThis.test || require('node:test');
const assert = require('node:assert/strict');
const crypto = require('node:crypto');
const { inspect } = require('node:util');
const failure = (fn) => { try { fn(); } catch (error) { return `${error.name} ${error.code}: ${error.message}`; } return 'no error'; };
const message = Buffer.from('message');
const ed = crypto.generateKeyPairSync('ed25519'), x = crypto.generateKeyPairSync('x25519');
const pem = ed.privateKey.export({ type: 'pkcs8', format: 'pem' }), der = ed.privateKey.export({ type: 'pkcs8', format: 'der' });

testCase('a context is not looked at, and a JWK is read by the field that is asked for', () => {
  const signature = crypto.sign(null, message, { key: ed.privateKey, context: Buffer.from('c') });
  assert.equal(crypto.verify(null, message, ed.publicKey, signature), true);
  assert.equal(crypto.sign(null, message, { key: ed.privateKey, context: 5 }).equals(signature), true);
  const jwk = { ...ed.privateKey.export({ format: 'jwk' }), x: crypto.generateKeyPairSync('ed25519').publicKey.export({ format: 'jwk' }).x };
  assert.equal(crypto.createPrivateKey({ key: jwk, format: 'jwk' }).equals(ed.privateKey), true);
});

testCase('diffieHellman refuses a callback that it would never call', () => {
  const keys = { privateKey: x.privateKey, publicKey: x.publicKey };
  assert.match(failure(() => crypto.diffieHellman(keys, () => {})), /^Error ERR_FEATURE_UNAVAILABLE_ON_PLATFORM: .*--node-features 24$/);
  assert.equal(crypto.diffieHellman(keys, undefined).length, 32);
  assert.equal(failure(() => crypto.diffieHellman({ ...keys, privateKey: 'x' })), "TypeError ERR_INVALID_ARG_VALUE: The property 'options.privateKey' is invalid. Received 'x'");
});

// Node shows up to 128 characters of a wrong value. Here a text is always cut after 25, and of an object the kind is shown.
testCase('an error message has no more than the start of a key', async () => {
  const jwk = ed.privateKey.export({ format: 'jwk' }), seed = der.subarray(-32), body = pem.split('\n')[1];
  const bytes = seed.toString('hex').match(/../g);
  // what comes after the first 25 characters of the key as a text, in every form that a message could have it
  const secrets = [body.slice(-20), jwk.d.slice(-15), bytes.slice(-8).join(''), bytes.slice(-8).join(' '), ...['latin1', 'utf8'].map((encoding) => seed.toString(encoding).slice(-8)), seed.toString('base64').slice(-15), seed.subarray(-6).join()];
  const values = [pem, der, seed, new Uint8Array(seed), jwk, { key: pem }, { key: seed }, [pem], body, jwk.d, seed.toString('hex'), Object.assign(Object.create(null), { key: pem }), Object.assign(() => {}, { key: pem }), Object.create(null), Symbol('q'), [[...seed]], { [inspect.custom]: () => pem }, { toString: () => pem }];
  const curve = crypto.generateKeyPairSync('ec', { namedCurve: 'P-256' }).privateKey;
  const calls = {
    equals: (value) => ed.privateKey.equals(value),
    'diffieHellman options': (value) => crypto.diffieHellman(value),
    'diffieHellman privateKey': (value) => crypto.diffieHellman({ privateKey: value, publicKey: x.publicKey }),
    'diffieHellman publicKey': (value) => crypto.diffieHellman({ privateKey: x.privateKey, publicKey: value }),
    'jwk': (value) => crypto.createPrivateKey({ key: value, format: 'jwk' }),
    'jwk kty': (value) => crypto.createPrivateKey({ key: { kty: value }, format: 'jwk' }),
    'jwk crv': (value) => crypto.createPrivateKey({ key: { ...jwk, crv: value }, format: 'jwk' }),
    'jwk d': (value) => crypto.createPrivateKey({ key: { ...jwk, d: [value] }, format: 'jwk' }),
    'jwk ec crv': (value) => crypto.createPrivateKey({ key: { kty: 'EC', crv: value, x: 'a', y: 'a' }, format: 'jwk' }),
    'import format': (value) => crypto.createPrivateKey({ key: der, format: value }),
    'import type': (value) => crypto.createPrivateKey({ key: der, format: 'der', type: value }),
    'import passphrase': (value) => crypto.createPrivateKey({ key: 'x', passphrase: value }),
    'import twice': (value) => crypto.createPrivateKey({ key: { key: value } }),
    'export options': (value) => ed.privateKey.export(value),
    'export format': (value) => ed.privateKey.export({ format: value, type: 'pkcs8' }),
    'export type': (value) => ed.privateKey.export({ format: 'pem', type: value }),
    'export cipher': (value) => ed.privateKey.export({ format: 'pem', type: 'pkcs8', cipher: value, passphrase: 'pw' }),
    'export passphrase': (value) => ed.privateKey.export({ format: 'pem', type: 'pkcs8', cipher: 'zz', passphrase: value }),
    'generate type': (value) => crypto.generateKeyPairSync(value),
    'generate encoding': (value) => crypto.generateKeyPairSync('ed25519', { privateKeyEncoding: { format: value } }),
    'generate curve': (value) => crypto.generateKeyPairSync('ec', { namedCurve: value }),
    'sign digest': (value) => crypto.sign(value, message, curve),
    'sign dsaEncoding': (value) => crypto.sign('sha256', message, { key: curve, dsaEncoding: value }),
    'sign padding': (value) => crypto.sign('sha256', message, { key: curve, padding: value }),
    'sign callback': (value) => crypto.sign('sha256', message, curve, value),
    'import encoding': (value) => crypto.createPrivateKey({ key: pem, encoding: value }),
    'import passphrase encoding': (value) => crypto.createPrivateKey({ key: pem, passphrase: 'pw', encoding: value }),
    'secret encoding': (value) => crypto.createSecretKey('a', value),
    'ecdh encoding': (value) => crypto.createECDH('prime256v1').setPrivateKey('a', value),
    'cipher encoding': (value) => crypto.createCipheriv('aes-256-gcm', Buffer.alloc(32), Buffer.alloc(12)).update('a', 'utf8', value),
    createSign: (value) => crypto.createSign(value),
    createHmac: (value) => crypto.createHmac(value, 'key'),
    createHash: (value) => crypto.createHash(value),
    'pbkdf2 digest': (value) => crypto.pbkdf2Sync('password', 'salt', 1, 16, value),
  };
  for (const [name, call] of Object.entries(calls)) {
    for (const value of values) {
      const text = failure(() => call(value));
      for (const secret of secrets) assert.equal(text.includes(secret), false, name);
    }
  }
  const { subtle } = crypto.webcrypto, hmac = { name: 'HMAC', hash: 'SHA-256' };
  const later = {
    'importKey format': (value) => subtle.importKey(value, seed, hmac, true, ['sign']),
    'importKey algorithm': (value) => subtle.importKey('raw', seed, value, true, ['sign']),
    'importKey hash': (value) => subtle.importKey('raw', seed, { name: 'HMAC', hash: value }, true, ['sign']),
    'generateKey algorithm': (value) => subtle.generateKey(value, true, ['sign']),
    'generateKey hash': (value) => subtle.generateKey({ name: 'HMAC', hash: value }, true, ['sign']),
    digest: (value) => subtle.digest(value, message),
  };
  const folded = secrets.map((secret) => secret.toLowerCase());
  for (const [name, call] of Object.entries(later)) {
    for (const value of values) {
      const text = await call(value).then(() => '', (error) => String(error.message).toLowerCase());
      for (const secret of folded) assert.equal(text.includes(secret), false, name);
    }
  }
  for (const name of ['equals', 'diffieHellman privateKey', 'jwk kty', 'jwk crv', 'import format', 'export type', 'sign dsaEncoding']) {
    for (const value of [Object.create(null), Symbol('q')]) assert.match(failure(() => calls[name](value)), /^TypeError ERR_INVALID_ARG_(TYPE|VALUE): /, name);
  }
});

testCase('a text that only begins like a PEM is refused at once', () => {
  const start = Date.now();
  for (const text of ['-----BEGIN PRIVATE KEY-----' + ' '.repeat(200000), '-----BEGIN PUBLIC KEY-----\n' + '\n'.repeat(200000) + '!', '\n'.repeat(200000)]) {
    assert.equal(failure(() => crypto.createPrivateKey(text)).startsWith('Error ERR_OSSL_UNSUPPORTED'), true);
    assert.equal(failure(() => crypto.createPublicKey(text)).startsWith('Error ERR_OSSL_UNSUPPORTED'), true);
    assert.notEqual(failure(() => new crypto.X509Certificate(text.replace(/P[A-Z]+ KEY/, 'CERTIFICATE'))), 'no error');
  }
  assert.equal(Date.now() - start < 3000, true);
});
