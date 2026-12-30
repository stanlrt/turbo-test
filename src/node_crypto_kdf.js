function __cryptoPositiveInteger(value, maximum, name) {
  if (typeof value !== 'number') throw Object.assign(new TypeError(name + ' must be a number'), { code: 'ERR_INVALID_ARG_TYPE' });
  if (!Number.isInteger(value) || value < 1 || value > maximum) throw Object.assign(new RangeError(name + ' must be 1 through ' + maximum), { code: 'ERR_OUT_OF_RANGE' });
}
function __cryptoPbkdf2Options(iterations, keyLength, digest) {
  __cryptoPositiveInteger(iterations, 2147483647, 'iterations');
  __cryptoPositiveInteger(keyLength, 1048576, 'PBKDF2 keyLength');
  return __cryptoHashAlgorithm(digest);
}
function __cryptoPbkdf2(password, salt, iterations, keyLength, digest) {
  const algorithm = __cryptoPbkdf2Options(iterations, keyLength, digest);
  return Buffer.from(globalThis.__ttCryptoHashes('pbkdf2-' + algorithm, __cryptoHashBytes(password), __cryptoHashBytes(salt), iterations, keyLength));
}

const __cryptoPbkdf2Async = function pbkdf2(password, salt, iterations, keyLength, digest, callback) {
  __cryptoPbkdf2Options(iterations, keyLength, digest);
  __cryptoCheckCallback(callback);
  const derived = __cryptoPbkdf2(password, salt, iterations, keyLength, digest);
  __cryptoComplete(callback, [null, derived]);
};

function __cryptoHkdfError(Base, code, message) {
  return Object.assign(new Base(message), { code });
}
function __cryptoHkdfSource(name, value) {
  const usable = typeof value === 'string' || value instanceof ArrayBuffer || ArrayBuffer.isView(value);
  if (!usable) throw __cryptoHkdfError(TypeError, 'ERR_INVALID_ARG_TYPE', 'The "' + name + '" argument must be of type string or an instance of ArrayBuffer, Buffer, TypedArray, or DataView');
  return value;
}
function __cryptoHkdfBytes(name, value) {
  const bytes = __cryptoHashBytes(__cryptoHkdfSource(name, value));
  if (name === 'info' && bytes.length > 1024) throw __cryptoHkdfError(RangeError, 'ERR_OUT_OF_RANGE', 'The value of "info" is out of range. It must be must not contain more than 1024 bytes. Received ' + bytes.length);
  return bytes;
}
function __cryptoHkdfKeylen(keylen, maximum) {
  if (typeof keylen !== 'number') throw __cryptoHkdfError(TypeError, 'ERR_INVALID_ARG_TYPE', 'The "length" argument must be of type number. Received type ' + typeof keylen);
  if (!Number.isInteger(keylen)) throw __cryptoHkdfError(RangeError, 'ERR_OUT_OF_RANGE', 'The value of "length" is out of range. It must be an integer. Received ' + keylen);
  if (keylen < 0 || keylen > Number.MAX_SAFE_INTEGER) throw __cryptoHkdfError(RangeError, 'ERR_OUT_OF_RANGE', 'The value of "length" is out of range. It must be >= 0 && <= ' + Number.MAX_SAFE_INTEGER + '. Received ' + keylen);
  if (keylen > maximum) throw __cryptoHkdfError(RangeError, 'ERR_CRYPTO_INVALID_KEYLEN', 'Invalid key length');
  // OpenSSL refuses to derive zero bytes; Node surfaces that as a plain Error.
  if (keylen === 0) throw new Error('HKDF derivation failed');
}
// Digests Node knows that the runtime's native HMAC does not implement.
const __cryptoHkdfNodeOnlyDigests = /^(sha224|sha512-224|sha512-256|sha3-(224|256|384|512)|ripemd160|rmd160|blake2b512|blake2s256|sm3)$/;
function __cryptoHkdfDigest(digest) {
  if (typeof digest !== 'string') throw __cryptoHkdfError(TypeError, 'ERR_INVALID_ARG_TYPE', 'The "digest" argument must be of type string. Received type ' + typeof digest);
  const name = digest.toLowerCase();
  if (name in __cryptoHkdfHashLengths) return name;
  if (__cryptoHkdfNodeOnlyDigests.test(name)) throw __cryptoHkdfError(Error, 'ERR_FEATURE_UNAVAILABLE_ON_PLATFORM', 'hkdf digest ' + __shownText(digest) + ' is not supported by this runtime (md5, sha1, sha256, sha384 and sha512 only)');
  throw __cryptoHkdfError(TypeError, 'ERR_CRYPTO_INVALID_DIGEST', 'Invalid digest: ' + __shownText(digest));
}
function __cryptoHkdfSync(digest, ikm, salt, info, keylen) {
  const algorithm = __cryptoHkdfDigest(digest);
  const keyBytes = __cryptoHkdfBytes('ikm', ikm);
  const saltBytes = __cryptoHkdfBytes('salt', salt);
  const infoBytes = __cryptoHkdfBytes('info', info);
  __cryptoHkdfKeylen(keylen, 255 * __cryptoHkdfHashLengths[algorithm]);
  return __cryptoHkdfDerive(algorithm, keyBytes, saltBytes, infoBytes, keylen);
}

const __cryptoHkdfAsync = function hkdf(digest, ikm, salt, info, keylen, callback) {
  __cryptoCheckCallback(callback);
  const derived = __cryptoHkdfSync(digest, ikm, salt, info, keylen);
  __cryptoComplete(callback, [null, derived]);
};

function __cryptoScryptOption(opts, key, alias, fallback) {
  return opts[key] ?? opts[alias] ?? fallback;
}

function __cryptoScryptParams(keylen, options) {
  if (typeof keylen !== 'number' || !Number.isInteger(keylen) || keylen < 0) {
    throw Object.assign(new RangeError('keylen must be a non-negative integer'), { code: 'ERR_OUT_OF_RANGE' });
  }
  const opts = options && typeof options === 'object' ? options : {};
  const N = __cryptoScryptOption(opts, 'cost', 'N', 16384);
  const r = __cryptoScryptOption(opts, 'blockSize', 'r', 8);
  const p = __cryptoScryptOption(opts, 'parallelization', 'p', 1);
  const maxmem = opts.maxmem ?? 32 * 1024 * 1024;
  return { N, r, p, maxmem };
}

function __cryptoScryptSync(password, salt, keylen, options) {
  const { N, r, p, maxmem } = __cryptoScryptParams(keylen, options);
  const buf = globalThis.__ttCryptoHashes('scrypt', __cryptoHashBytes(password), __cryptoHashBytes(salt), keylen, N, r, p, maxmem);
  return Buffer.from(buf);
}

const __cryptoScryptAsync = function scrypt(password, salt, keylen, options, callback) {
  if (typeof options === 'function') {
    callback = options;
    options = undefined;
  }
  __cryptoCheckCallback(callback);
  try {
    const derived = __cryptoScryptSync(password, salt, keylen, options);
    __cryptoComplete(callback, [null, derived]);
  } catch (err) {
    __cryptoComplete(callback, [err]);
  }
};
