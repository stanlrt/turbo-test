// Owned EC/RSA KeyObjects with real native signing and standard PKCS#8/SPKI encodings.
const __keyRecords = new WeakMap();
const __keyToken = {};
function __keyUnsupported(message) { throw new Error('turbo-test: ' + message + ' is not supported'); }
// what `--node-features` 24 or later changes about keys
const __keysOfNode24 = () => globalThis.__ttNodeFeatures >= 24;
function __keyOptions(options) {
  if (options === null || typeof options !== 'object') throw __keyArgType('options', 'of type object', options);
  return options;
}
// Node's ERR_INVALID_ARG_VALUE for an export option
function __keyInvalidOption(name, value, reason = 'is invalid') {
  return __codecError(TypeError, 'ERR_INVALID_ARG_VALUE', `The property 'options.${name}' ${reason}. Received ${__shownValue(value)}`);
}
// the ciphers an encrypted PKCS#8 export takes (OpenSSL names and aliases, any case), as the
// canonical name __ttEncryptPkcs8 knows
const __KEY_EXPORT_CIPHERS = {
  'aes-128-cbc': 'aes-128-cbc', aes128: 'aes-128-cbc',
  'aes-192-cbc': 'aes-192-cbc', aes192: 'aes-192-cbc',
  'aes-256-cbc': 'aes-256-cbc', aes256: 'aes-256-cbc',
  'des-ede3-cbc': 'des-ede3-cbc', des3: 'des-ede3-cbc',
};
function __keyExportCipher(cipher) {
  const name = cipher.toLowerCase();
  if (Object.hasOwn(__KEY_EXPORT_CIPHERS, name)) return __KEY_EXPORT_CIPHERS[name];
  // another OpenSSL cipher family: real in Node, not offered here
  if (/^(aes|aria|bf|blowfish|camellia|cast|chacha20|des|idea|rc2|rc4|seed|sm4)/.test(name)) __keyUnsupported('Encrypted key export with cipher ' + __shownText(cipher));
  throw Object.assign(new Error('Unknown cipher'), { code: 'ERR_CRYPTO_UNKNOWN_CIPHER' });
}
const __keyIsData = (value) => typeof value === 'string' || ArrayBuffer.isView(value) || value instanceof ArrayBuffer || value instanceof SharedArrayBuffer;
// The bytes of a text. An error shows the start of an unknown encoding only, where Buffer.from shows it all.
function __keyText(text, encoding) {
  const known = typeof encoding !== 'string' || ['', 'buffer'].includes(encoding) || Buffer.isEncoding(encoding);
  if (!known) throw __codecError(TypeError, 'ERR_UNKNOWN_ENCODING', `Unknown encoding: ${__shownText(encoding)}`);
  return Buffer.from(text, encoding === 'buffer' ? 'utf8' : encoding);
}
// the bytes of a key or a passphrase
function __keyData(value, encoding) {
  if (ArrayBuffer.isView(value)) return new Uint8Array(value.buffer, value.byteOffset, value.byteLength);
  return typeof value === 'string' ? __keyText(value, encoding) : new Uint8Array(value);
}
function __keyIncompatible(encoding, reason) {
  return __codecError(Error, 'ERR_CRYPTO_INCOMPATIBLE_KEY_OPTIONS', `The selected key encoding ${encoding} ${reason}.`);
}
// A private key export's encryption (Node's parseKeyEncoding): none, or the cipher and the
// passphrase bytes (in `encoding`, utf8 by default). `at` is where the options are, for an error.
function __keyExportEncryption(options, at) {
  const { cipher, passphrase } = options;
  if (cipher == null) {
    if (passphrase !== undefined) throw __keyInvalidOption(at + 'cipher', cipher, 'is required when a passphrase is specified');
    return null;
  }
  if (typeof cipher !== 'string') throw __keyInvalidOption(at + 'cipher', cipher);
  if (!__keyIsData(passphrase)) throw __keyInvalidOption(at + 'passphrase', passphrase);
  return options.format === 'jwk' ? null : { cipher: __keyExportCipher(cipher), passphrase: __keyData(passphrase, options.encoding) };
}
// the raw formats of Node 24 are not offered here
function __keyWrongFormat(name, format) {
  if (__keysOfNode24() && ['raw-public', 'raw-private', 'raw-seed'].includes(format)) __keyUnsupported('Key format ' + format);
  throw __keyInvalidOption(name, format);
}
const __KEY_EXPORT_TYPES = { private: ['pkcs8', 'sec1', 'pkcs1'], public: ['spki', 'pkcs1'] };
const __KEY_TYPE_OWNERS = { pkcs1: 'rsa', sec1: 'ec' };
function __keyExportType(type, encoding, algorithm, at) {
  if (!__KEY_EXPORT_TYPES[type].includes(encoding)) throw __keyInvalidOption(at + 'type', encoding);
  const owner = __KEY_TYPE_OWNERS[encoding];
  if (owner && owner !== algorithm) throw __keyIncompatible(encoding, `can only be used for ${owner.toUpperCase()} keys`);
  if (owner) __keyUnsupported('Key ' + type + ' export type ' + encoding);
}
// the encryption of an export (null for a plain one), after checking its options
function __keyExportOptions(type, options, algorithm, at = '') {
  __keyOptions(options);
  if (!['pem', 'der', 'jwk'].includes(options.format)) __keyWrongFormat(at + 'format', options.format);
  if (options.format !== 'jwk' || options.type !== undefined) __keyExportType(type, options.type, algorithm, at);
  return type === 'private' ? __keyExportEncryption(options, at) : null;
}
function __keyPem(bytes, label) {
  const body = Buffer.from(bytes).toString('base64').match(/.{1,64}/g).join('\n');
  return '-----BEGIN ' + label + '-----\n' + body + '\n-----END ' + label + '-----\n';
}
class __KeyObject {
  constructor(token, type, der, algorithm = 'ec') {
    if (token !== __keyToken) throw new TypeError('KeyObject cannot be constructed directly');
    __keyRecords.set(this, { type, der: Buffer.from(der), algorithm });
    Object.defineProperties(this, {
      type: { value: type, enumerable: true },
      asymmetricKeyType: { value: algorithm, enumerable: true },
    });
  }
  get asymmetricKeyDetails() {
    const record = __keyRecords.get(this);
    if (__okpIs(record.algorithm)) return {};
    if (record.algorithm === 'ec') return { namedCurve: 'prime256v1' };
    const [modulusLength, exponent] = globalThis.__ttRsa('details-' + record.type, record.der);
    return { modulusLength, publicExponent: BigInt(exponent) };
  }
  equals(other) { return __keyEquals(this, other); }
  export(options) {
    const record = __keyRecords.get(this);
    if (options && options.format === 'jwk') return __keyExportJwk(record, options);
    const encryption = __keyExportOptions(record.type, options, record.algorithm);
    const der = encryption ? globalThis.__ttEncryptPkcs8(record.der, encryption.passphrase, encryption.cipher) : record.der;
    if (options.format === 'der') return Buffer.from(der);
    return __keyPem(der, encryption ? 'ENCRYPTED PRIVATE KEY' : record.type === 'private' ? 'PRIVATE KEY' : 'PUBLIC KEY');
  }
}
Object.defineProperty(__KeyObject, 'name', { value: 'KeyObject' });
function __keyObject(type, der, algorithm) { return new __KeyObject(__keyToken, type, der, algorithm); }
// The first PEM block with one of the labels, with any text around it (the file may begin with a byte
// order mark). A public key is looked for before a private one, which holds it too.
const __keyPemBlock = (labels) => new RegExp(`(?:^(?:\\xEF\\xBB\\xBF)?|\\n)[ \\t]*-----BEGIN (${labels})-----(\\s[A-Za-z0-9+/=\\s]+)-----END \\1-----`);
const __KEY_PEM_PRIVATE = __keyPemBlock('ENCRYPTED PRIVATE KEY|PRIVATE KEY');
const __KEY_PEM_BLOCKS = { private: [__KEY_PEM_PRIVATE], public: [__keyPemBlock('PUBLIC KEY'), __KEY_PEM_PRIVATE] };
function __keyNotPem(text) {
  const known = /-----BEGIN ((?:RSA|DSA|EC) (?:PRIVATE|PUBLIC) KEY|CERTIFICATE)-----/.exec(text);
  if (known) __keyUnsupported('A PEM ' + known[1]);
  throw __codecError(Error, 'ERR_OSSL_UNSUPPORTED', 'error:1E08010C:DECODER routines::unsupported');
}
function __keyDecodePem(bytes, context) {
  const text = Buffer.from(bytes).toString('latin1');
  const match = __KEY_PEM_BLOCKS[context].map((block) => block.exec(text)).find(Boolean) ?? __keyNotPem(text);
  const [, label, body] = match;
  return { type: label === 'PUBLIC KEY' ? 'public' : 'private', encrypted: label === 'ENCRYPTED PRIVATE KEY', der: Buffer.from(body, 'base64') };
}
const __KEY_DER_TYPES = { private: ['pkcs8', 'sec1', 'pkcs1'], public: ['spki', 'pkcs8', 'sec1', 'pkcs1'] };
function __keyDecodeDer(der, type, context) {
  if (!__KEY_DER_TYPES[context].includes(type)) throw __keyInvalidOption('type', type);
  if (type === 'pkcs1' || type === 'sec1') __keyUnsupported('Key encoding type ' + type);
  return { type: type === 'spki' ? 'public' : 'private', der };
}
function __keyDecodeFormat(descriptor, context) {
  const { key, format = 'pem', type, encoding } = descriptor;
  if (format === 'jwk') return __keyDecodeJwk(key, context);
  if (format !== 'pem' && format !== 'der') __keyWrongFormat('format', format);
  return format === 'pem' ? __keyDecodePem(__keyData(key, encoding), context) : __keyDecodeDer(__keyData(key, encoding), type, context);
}
// a JWK's key type. Node 24 reads it natively, with errors of its own.
function __jwkType(jwk) {
  const known = ['RSA', 'EC', 'OKP'];
  if (!__keysOfNode24()) __jwkOneOf(jwk.kty, 'key.kty', known);
  if (typeof jwk.kty !== 'string') throw __jwkInvalid('Invalid JWK format');
  if (!known.includes(jwk.kty)) throw __jwkInvalid(__shownText(jwk.kty) + ' is not a supported JWK key type');
  return jwk.kty;
}
function __jwkInvalid(message) { return __codecError(TypeError, 'ERR_CRYPTO_INVALID_JWK', message); }
function __keyDecodeJwk(jwk, context) {
  if (jwk === null || typeof jwk !== 'object' || Array.isArray(jwk)) throw __keyArgType('key.key', 'of type object', jwk);
  const type = __jwkType(jwk);
  if (type !== 'OKP') __keyUnsupported('JWK import of ' + type + ' keys');
  return __okpDecodeJwk(jwk, context);
}
function __keyDecode(input, context, names) {
  const descriptor = __keyDescriptor(input, names), { passphrase } = descriptor;
  if (passphrase !== undefined && !__keyIsData(passphrase)) throw __keyInvalidOption('passphrase', passphrase);
  const decoded = __keyDecodeFormat(descriptor, context);
  if (decoded.encrypted && passphrase === undefined) throw new Error('Encrypted PKCS8 key requires a passphrase');
  if (passphrase !== undefined && decoded.type === 'private') {
    decoded.der = new Uint8Array(globalThis.__ttDecryptPkcs8(decoded.der, __keyData(passphrase, descriptor.encoding)));
  }
  return decoded;
}
// what a key argument is called, and what it may be
const __keyBytesTypes = 'of type string or an instance of ArrayBuffer, Buffer, TypedArray, ';
const __KEY_CREATED = { name: 'key', types: __keyBytesTypes + 'or DataView' };
const __KEY_CONSUMED = { name: 'key', types: __keyBytesTypes + 'DataView, KeyObject, or CryptoKey' };
function __keyDescriptor(input, { name, types }) {
  if (__keyIsData(input)) return { key: input };
  if (input === null || typeof input !== 'object' || __keyRecords.has(input)) throw __keyArgType(name, types, input);
  if (input.format === 'jwk' || __keyIsData(input.key)) return input;
  throw __keyArgType(name + '.key', types, input.key);
}
function __keyBackend(algorithm) {
  if (algorithm === 'rsa') return globalThis.__ttRsa;
  return __okpIs(algorithm) ? __okpBackend(algorithm) : globalThis.__ttEc;
}
function __keyImport(type, der, operation) {
  const okp = __okpImport(type, der, operation);
  if (okp) return okp;
  try { return __keyObject(type, globalThis.__ttEc(operation, der), 'ec'); }
  catch { return __keyObject(type, globalThis.__ttRsa(operation, der), 'rsa'); }
}
function __privateKeyOf(input, names) { return __keyImport('private', __keyDecode(input, 'private', names).der, 'private'); }
const __createPrivateKey = function createPrivateKey(input) { return __privateKeyOf(input, __KEY_CREATED); };
function __keyObjectRecord(input) {
  return __keyRecords.get(input) || (input && __keyRecords.get(input.key));
}
function __publicFromRecord(record) {
  if (record.type !== 'private') throw Object.assign(new TypeError('Invalid key object type ' + record.type + ', expected private.'), { code: 'ERR_CRYPTO_INVALID_KEY_OBJECT_TYPE' });
  return __keyObject('public', __keyBackend(record.algorithm)('derive', record.der), record.algorithm);
}
function __publicKeyOf(input, names) {
  const own = __keyObjectRecord(input);
  if (own) return __publicFromRecord(own);
  const record = __keyDecode(input, 'public', names);
  return __keyImport('public', record.der, record.type === 'private' ? 'derive' : 'public');
}
const __createPublicKey = function createPublicKey(input) { return __publicKeyOf(input, __KEY_CONSUMED); };
function __keyEncoded(key, encoding) {
  if (encoding == null) return key;
  return key.export(encoding.format === 'jwk' ? { format: 'jwk' } : encoding);
}
function __keyGenerationEncoding(options, name, type, algorithm) {
  const encoding = options[name];
  if (encoding == null) return;
  if (typeof encoding !== 'object') throw __keyInvalidOption(name, encoding);
  __keyExportOptions(type, encoding, algorithm, name + '.');
}
function __keyGenerated([privateDer, publicDer], algorithm, options) {
  return {
    publicKey: __keyEncoded(__keyObject('public', publicDer, algorithm), options.publicKeyEncoding),
    privateKey: __keyEncoded(__keyObject('private', privateDer, algorithm), options.privateKeyEncoding),
  };
}
function __rsaInteger(value, name, minimum, maximum) {
  if (typeof value !== 'number') throw new TypeError(name + ' must be a number');
  if (!Number.isInteger(value) || value < minimum || value > maximum) throw new RangeError(name + ' must be an integer between ' + minimum + ' and ' + maximum);
  return value;
}
function __generateRsaKeyPair(options) {
  __keyOptions(options);
  const bits = __rsaInteger(options.modulusLength, 'modulusLength', 512, 4096);
  const exponent = __rsaInteger(options.publicExponent === undefined ? 65537 : options.publicExponent, 'publicExponent', 3, 4294967295);
  if (exponent % 2 === 0) throw new RangeError('publicExponent must be odd');
  return __keyGenerated(globalThis.__ttRsa('generate', undefined, undefined, undefined, bits, exponent), 'rsa', options);
}
function __generateEcKeyPair(options) {
  __keyOptions(options);
  if (typeof options.namedCurve !== 'string') throw __keyArgType('options.namedCurve', 'of type string', options.namedCurve);
  if (options.namedCurve !== 'prime256v1' && options.namedCurve !== 'P-256') __keyUnsupported('EC curve ' + __shownText(options.namedCurve));
  if (options.paramEncoding !== undefined && options.paramEncoding !== 'named') __keyUnsupported('Explicit EC parameters');
  return __keyGenerated(globalThis.__ttEc('generate'), 'ec', options);
}
const __KEY_GENERATORS = {
  rsa: __generateRsaKeyPair, ec: __generateEcKeyPair,
  ed25519: (options) => __okpGenerateKeyPair('ed25519', options), x25519: (options) => __okpGenerateKeyPair('x25519', options),
};
function __keyGenerator(type) {
  if (Object.hasOwn(__KEY_GENERATORS, type)) return __KEY_GENERATORS[type];
  if (/^(dsa|dh|rsa-pss|ed448|x448|ml-(dsa-(44|65|87)|kem-(512|768|1024))|slh-dsa-.{1,12})$/.test(type)) __keyUnsupported('Key generation algorithm ' + type);
  throw __codecError(TypeError, 'ERR_INVALID_ARG_VALUE', `The argument 'type' must be a supported key type. Received ${__shownValue(type)}`);
}
const __generateKeyPairSync = function generateKeyPairSync(type, options) {
  if (typeof type !== 'string') throw __keyArgType('type', 'of type string', type);
  const given = options === undefined ? {} : __keyOptions(options);
  if (Array.isArray(given)) throw __keyArgType('options', 'of type object', given);
  __keyGenerationEncoding(given, 'publicKeyEncoding', 'public', type);
  __keyGenerationEncoding(given, 'privateKeyEncoding', 'private', type);
  return __keyGenerator(type)(options);
};
// Computation retains the bounded native sync backend; successful callbacks use real jobs.
const __generateKeyPair = function generateKeyPair(type, options, callback) {
  if (typeof options === 'function') [options, callback] = [undefined, options];
  __cryptoCheckCallback(callback);
  const pair = __generateKeyPairSync(type, options);
  __cryptoComplete(callback, [null, pair.publicKey, pair.privateKey]);
};
// A digest by its name: SHA-256 signs, another that Node knows is not supported here.
const __KEY_DIGESTS = /^(?:rsa-)?(?:md5|sha-?(?:1|224|256|384|512)|sha512-(?:224|256)|sha3-(?:224|256|384|512)|ripemd160|rmd160|blake2b512|blake2s256|sm3)$/i;
function __keyCheckDigest(algorithm, invalid = 'Invalid digest') {
  if (typeof algorithm !== 'string') throw __usageTypeError('algorithm', 'argument', 'string', algorithm);
  if (!__KEY_DIGESTS.test(algorithm)) throw __codecError(TypeError, 'ERR_CRYPTO_INVALID_DIGEST', invalid);
}
function __keyAlgorithm(algorithm) {
  if (!/^(?:rsa-)?sha-?256$/i.test(algorithm)) __keyUnsupported('Signing digest ' + algorithm);
}
// the `dsaEncoding` of a key argument, which is DER by default
function __keyDsaEncoding(input) {
  const encoding = input?.dsaEncoding;
  if (![undefined, 'der', 'ieee-p1363'].includes(encoding)) throw __keyInvalidOption('dsaEncoding', encoding);
  return encoding;
}
function __signInteger(input, name) {
  const value = input?.[name];
  if (value !== undefined && value !== value >> 0) throw __keyInvalidOption(name, value);
}
function __privateRecord(input, names = __KEY_CONSUMED) {
  if (__keyRecords.has(input)) {
    const record = __keyRecords.get(input);
    if (record.type !== 'private') throw __codecError(TypeError, 'ERR_CRYPTO_INVALID_KEY_OBJECT_TYPE', `Invalid key object type ${record.type}, expected private.`);
    return record;
  }
  if (input && __keyRecords.has(input.key)) return __privateRecord(input.key);
  return __keyRecords.get(__privateKeyOf(input, names));
}
function __publicRecord(input, names = __KEY_CONSUMED) {
  const record = __keyObjectRecord(input);
  if (record && record.type === 'public') return record;
  return __keyRecords.get(__publicKeyOf(input, names));
}
// Node: an Ed25519 key signs without a digest, the others default to SHA-256. The suffix of the native
// operation's name is for an ECDSA signature of another form than DER.
function __signPlan(input, record, algorithm) {
  if (__okpIs(record.algorithm)) { __okpCheckSigning(record.algorithm, algorithm); return ''; }
  if (algorithm != null) __keyAlgorithm(algorithm);
  if (record.algorithm === 'ec') return __keyDsaEncoding(input) === 'ieee-p1363' ? '-p1363' : '';
  if (![undefined, 1].includes(input.padding)) __keyUnsupported('RSA signature padding ' + input.padding);
  return '';
}
function __signBytes(input, record, algorithm, data) {
  const form = __signPlan(input, record, algorithm);
  return Buffer.from(__keyBackend(record.algorithm)('sign' + form, data, record.der));
}
function __verifyBytes(input, record, algorithm, data, signature) {
  const form = __signPlan(input, record, algorithm);
  return __keyBackend(record.algorithm)('verify' + form, data, record.der, signature);
}
// a copy of the bytes that are the argument `name`
function __signData(name, value) {
  if (!__keyIsData(value)) throw __usageTypeError(name, 'argument', 'string or an instance of ArrayBuffer, Buffer, TypedArray, or DataView', value);
  return new Uint8Array(__keyData(value));
}
const __signKeyTypes = 'string or an instance of ArrayBuffer, Buffer, TypedArray, DataView, KeyObject, or CryptoKey';
function __signKeyArgument(input) {
  if (typeof input === 'string' || (input !== null && typeof input === 'object')) return input;
  throw __usageTypeError('key', 'argument', __signKeyTypes, input);
}
function __signKey(input) {
  if (!input) throw __codecError(Error, 'ERR_CRYPTO_SIGN_KEY_REQUIRED', 'No key provided to sign');
  return __privateRecord(__signKeyArgument(input));
}
// the result of `compute`, or with a callback its outcome from the event loop
function __cryptoResult(callback, compute) {
  if (callback === undefined) return compute();
  let outcome;
  try { outcome = [null, compute()]; } catch (error) { outcome = [error]; }
  __cryptoComplete(callback, outcome);
}
function __cryptoOptionalCallback(callback) {
  if (callback !== undefined && typeof callback !== 'function') throw __usageTypeError('callback', 'argument', 'function', callback);
}
// The `context` of a key argument, which Node has from version 24 on; one of no bytes is none.
function __signContext(input) {
  const context = __keysOfNode24() ? input?.context : undefined;
  if (context === undefined) return undefined;
  if (!ArrayBuffer.isView(context)) throw __keyArgType('options.context', 'an instance of Buffer, TypedArray, or DataView', context);
  if (context.byteLength > 255) throw __codecError(RangeError, 'ERR_OUT_OF_RANGE', 'context string must be at most 255 bytes');
  return context.byteLength ? new Uint8Array(__keyData(context)) : undefined;
}
// What sign and verify check in Node's order, before the key is read. An error of the signature itself
// comes later: with a callback, to the callback.
function __signStart(algorithm, callback, data) {
  if (algorithm != null && typeof algorithm !== 'string') throw __usageTypeError('algorithm', 'argument', 'string', algorithm);
  __cryptoOptionalCallback(callback);
  return __signData('data', data);
}
function __signOptions(key) {
  __keyDsaEncoding(key);
  for (const name of ['padding', 'saltLength']) __signInteger(key, name);
}
function __signCheckDigest(algorithm) {
  if (algorithm != null) __keyCheckDigest(algorithm, `Invalid digest: ${__shownText(algorithm)}`);
}
function __signCheckContext(record, context) {
  if (!context) return;
  if (record.algorithm === 'ed25519') __keyUnsupported('The context of an Ed25519 signature');
  throw __codecError(Error, 'ERR_CRYPTO_OPERATION_FAILED', 'Context parameter is unsupported');
}
const __signOneShot = function signOneShot(algorithm, data, key, callback) {
  const bytes = __signStart(algorithm, callback, data), context = __signContext(key);
  __signOptions(key);
  const record = __signKey(key);
  __signCheckDigest(algorithm);
  return __cryptoResult(callback, () => {
    __signCheckContext(record, context);
    return __signBytes(key, record, algorithm, bytes);
  });
};
const __verifyOneShot = function verifyOneShot(algorithm, data, key, signature, callback) {
  const bytes = __signStart(algorithm, callback, data), context = __signContext(key);
  __signOptions(key);
  const given = __signData('signature', signature), record = __publicRecord(__signKeyArgument(key));
  __signCheckDigest(algorithm);
  return __cryptoResult(callback, () => {
    __signCheckContext(record, context);
    return __verifyBytes(key, record, algorithm, bytes, given);
  });
};
function __keyEnd(accumulator, data, encoding) {
  if (typeof data === 'function' || typeof encoding === 'function') __keyUnsupported('Asynchronous signer completion');
  if (data !== undefined && data !== null) accumulator.update(data, encoding);
  return accumulator;
}
function __keyAccumulator(algorithm, verifying) {
  __keyCheckDigest(algorithm);
  __keyAlgorithm(algorithm);
  const chunks = [];
  let finalized = false;
  const check = () => { if (finalized) throw new Error('Sign or verify already called'); };
  const accumulator = {
    update(data, encoding) { check(); chunks.push(__hashBytes(data, encoding)); return this; },
    end(data, encoding) { return __keyEnd(this, data, encoding); },
  };
  const consume = () => { check(); finalized = true; const data = Buffer.concat(chunks); chunks.length = 0; return data; };
  if (verifying) accumulator.verify = (key, signature, encoding) => {
    __signOptions(key);
    const record = __publicRecord(key);
    __okpRejectAccumulated(record);
    return __verifyBytes(key, record, algorithm, consume(), __hashBytes(signature, encoding));
  };
  else accumulator.sign = (key, encoding) => {
    __signOptions(key);
    const record = __signKey(key);
    __okpRejectAccumulated(record);
    return __hashOutput(__signBytes(key, record, algorithm, consume()), encoding);
  };
  return accumulator;
}
const __nodeKeys = {
  KeyObject: __KeyObject, generateKeyPairSync: __generateKeyPairSync, generateKeyPair: __generateKeyPair,
  createPrivateKey: __createPrivateKey, createPublicKey: __createPublicKey,
  sign: __signOneShot, verify: __verifyOneShot, diffieHellman: __diffieHellman,
  createSign: (algorithm) => __keyAccumulator(algorithm, false),
  createVerify: (algorithm) => __keyAccumulator(algorithm, true),
};
