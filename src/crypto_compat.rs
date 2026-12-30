//! Native digest and keyed hashes for the owned crypto compatibility APIs.
use sha2::{Digest, Sha224, Sha256, Sha384, Sha512, Sha512_224, Sha512_256};

/// `__ttSha256(view)`: hash precisely the bytes of the supplied view, returning a fresh buffer.
/// Input normalization and algorithm validation belong to the public JS APIs.
pub fn native_sha256<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    args: v8::FunctionCallbackArguments<'s>,
    mut rv: v8::ReturnValue,
) {
    let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(args.get(0)) else {
        let message = v8::String::new(scope, "SHA-256 input must be an ArrayBufferView").unwrap();
        let error = v8::Exception::type_error(scope, message);
        scope.throw_exception(error);
        return;
    };
    let mut bytes = vec![0; view.byte_length()];
    view.copy_contents(&mut bytes);
    let digest = Sha256::digest(&bytes).to_vec().into_boxed_slice();
    let store = v8::ArrayBuffer::new_backing_store_from_boxed_slice(digest).make_shared();
    rv.set(v8::ArrayBuffer::with_backing_store(scope, &store).into());
}

/// Native SHA-1 for Node createHash consumers such as HTTP etags.
pub fn native_sha1<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    args: v8::FunctionCallbackArguments<'s>,
    mut rv: v8::ReturnValue,
) {
    let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(args.get(0)) else {
        let message = v8::String::new(scope, "SHA-1 input must be an ArrayBufferView").unwrap();
        let error = v8::Exception::type_error(scope, message);
        scope.throw_exception(error);
        return;
    };
    let mut bytes = vec![0; view.byte_length()];
    view.copy_contents(&mut bytes);
    let digest = <sha1::Sha1 as sha1::Digest>::digest(&bytes)
        .to_vec()
        .into_boxed_slice();
    let store = v8::ArrayBuffer::new_backing_store_from_boxed_slice(digest).make_shared();
    rv.set(v8::ArrayBuffer::with_backing_store(scope, &store).into());
}

/// A digest of Node's `getHashes()`: its HMAC block length and function.
struct Algorithm {
    name: &'static str,
    block: usize,
    digest: fn(&[u8]) -> Vec<u8>,
}

fn md5_digest(data: &[u8]) -> Vec<u8> {
    md5::Md5::digest(data).to_vec()
}

fn sha1_digest(data: &[u8]) -> Vec<u8> {
    <sha1::Sha1 as sha1::Digest>::digest(data).to_vec()
}

fn sha2_digest<D: Digest>(data: &[u8]) -> Vec<u8> {
    D::digest(data).to_vec()
}

/// OpenSSL's MD5-SHA1: both digests, one after the other.
fn md5_sha1_digest(data: &[u8]) -> Vec<u8> {
    [md5_digest(data), sha1_digest(data)].concat()
}

const ALGORITHMS: [Algorithm; 9] = [
    Algorithm {
        name: "md5",
        block: 64,
        digest: md5_digest,
    },
    Algorithm {
        name: "sha1",
        block: 64,
        digest: sha1_digest,
    },
    Algorithm {
        name: "sha224",
        block: 64,
        digest: sha2_digest::<Sha224>,
    },
    Algorithm {
        name: "sha256",
        block: 64,
        digest: sha2_digest::<Sha256>,
    },
    Algorithm {
        name: "sha384",
        block: 128,
        digest: sha2_digest::<Sha384>,
    },
    Algorithm {
        name: "sha512",
        block: 128,
        digest: sha2_digest::<Sha512>,
    },
    Algorithm {
        name: "sha512-224",
        block: 128,
        digest: sha2_digest::<Sha512_224>,
    },
    Algorithm {
        name: "sha512-256",
        block: 128,
        digest: sha2_digest::<Sha512_256>,
    },
    Algorithm {
        name: "md5-sha1",
        block: 64,
        digest: md5_sha1_digest,
    },
];

fn find_algorithm(name: &str) -> Result<&'static Algorithm, String> {
    ALGORITHMS
        .iter()
        .find(|algorithm| algorithm.name == name)
        .ok_or_else(|| "Unsupported keyed hash algorithm".into())
}

fn keyed_digest(algorithm: &str, data: &[u8]) -> Result<Vec<u8>, String> {
    Ok((find_algorithm(algorithm)?.digest)(data))
}

fn normalized_hmac_key(algorithm: &str, key: &[u8]) -> Result<Vec<u8>, String> {
    if key.len() > find_algorithm(algorithm)?.block {
        keyed_digest(algorithm, key)
    } else {
        Ok(key.to_vec())
    }
}

fn hmac_digest(algorithm: &str, key: &[u8], data: &[u8]) -> Result<Vec<u8>, String> {
    let block = find_algorithm(algorithm)?.block;
    let key = normalized_hmac_key(algorithm, key)?;
    let mut inner = vec![0x36; block];
    let mut outer = vec![0x5c; block];
    for (index, byte) in key.iter().enumerate() {
        inner[index] ^= byte;
        outer[index] ^= byte;
    }
    inner.extend_from_slice(data);
    outer.extend_from_slice(&keyed_digest(algorithm, &inner)?);
    keyed_digest(algorithm, &outer)
}

fn validate_pbkdf2(iterations: u32, length: usize, block_length: usize) -> Result<(), String> {
    if iterations == 0 || length == 0 || length > 1_048_576 || block_length == 0 {
        return Err(
            "PBKDF2 requires positive iterations and output length of 1 through 1048576 bytes"
                .into(),
        );
    }
    // Each digest output block requires `iterations` HMACs. Division avoids
    // multiplying attacker-controlled counts before the synchronous native loop.
    let blocks = length.div_ceil(block_length);
    if u64::from(iterations) > 1_000_000 / blocks as u64 {
        return Err("PBKDF2 work limit exceeded (maximum 1000000 digest block-rounds)".into());
    }
    Ok(())
}

fn pbkdf2_digest(
    algorithm: &str,
    password: &[u8],
    salt: &[u8],
    iterations: u32,
    length: usize,
) -> Result<Vec<u8>, String> {
    let block_length = keyed_digest(algorithm, &[])?.len();
    validate_pbkdf2(iterations, length, block_length)?;
    // Normalize a long HMAC key once, not once per block-round.
    let key = normalized_hmac_key(algorithm, password)?;
    let mut output = Vec::with_capacity(length);
    for block in 1..=length.div_ceil(block_length) {
        output.extend_from_slice(&pbkdf2_block(
            algorithm,
            &key,
            salt,
            iterations,
            block as u32,
        )?);
    }
    output.truncate(length);
    Ok(output)
}

fn pbkdf2_block(
    algorithm: &str,
    key: &[u8],
    salt: &[u8],
    iterations: u32,
    block: u32,
) -> Result<Vec<u8>, String> {
    let mut input = salt.to_vec();
    input.extend_from_slice(&block.to_be_bytes());
    let mut current = hmac_digest(algorithm, key, &input)?;
    let mut accumulated = current.clone();
    for _ in 1..iterations {
        current = hmac_digest(algorithm, key, &current)?;
        for (target, value) in accumulated.iter_mut().zip(&current) {
            *target ^= value;
        }
    }
    Ok(accumulated)
}

fn salsa20_8(b: &mut [u32; 16]) {
    let mut x = *b;
    for _ in 0..4 {
        x[4] ^= x[0].wrapping_add(x[12]).rotate_left(7);
        x[8] ^= x[4].wrapping_add(x[0]).rotate_left(9);
        x[12] ^= x[8].wrapping_add(x[4]).rotate_left(13);
        x[0] ^= x[12].wrapping_add(x[8]).rotate_left(18);
        x[9] ^= x[5].wrapping_add(x[1]).rotate_left(7);
        x[13] ^= x[9].wrapping_add(x[5]).rotate_left(9);
        x[1] ^= x[13].wrapping_add(x[9]).rotate_left(13);
        x[5] ^= x[1].wrapping_add(x[13]).rotate_left(18);
        x[14] ^= x[10].wrapping_add(x[6]).rotate_left(7);
        x[2] ^= x[14].wrapping_add(x[10]).rotate_left(9);
        x[6] ^= x[2].wrapping_add(x[14]).rotate_left(13);
        x[10] ^= x[6].wrapping_add(x[2]).rotate_left(18);
        x[3] ^= x[15].wrapping_add(x[11]).rotate_left(7);
        x[7] ^= x[3].wrapping_add(x[15]).rotate_left(9);
        x[11] ^= x[7].wrapping_add(x[3]).rotate_left(13);
        x[15] ^= x[11].wrapping_add(x[7]).rotate_left(18);

        x[1] ^= x[0].wrapping_add(x[3]).rotate_left(7);
        x[2] ^= x[1].wrapping_add(x[0]).rotate_left(9);
        x[3] ^= x[2].wrapping_add(x[1]).rotate_left(13);
        x[0] ^= x[3].wrapping_add(x[2]).rotate_left(18);
        x[6] ^= x[5].wrapping_add(x[4]).rotate_left(7);
        x[7] ^= x[6].wrapping_add(x[5]).rotate_left(9);
        x[4] ^= x[7].wrapping_add(x[6]).rotate_left(13);
        x[5] ^= x[4].wrapping_add(x[7]).rotate_left(18);
        x[11] ^= x[10].wrapping_add(x[9]).rotate_left(7);
        x[8] ^= x[11].wrapping_add(x[10]).rotate_left(9);
        x[9] ^= x[8].wrapping_add(x[11]).rotate_left(13);
        x[10] ^= x[9].wrapping_add(x[8]).rotate_left(18);
        x[12] ^= x[15].wrapping_add(x[14]).rotate_left(7);
        x[13] ^= x[12].wrapping_add(x[15]).rotate_left(9);
        x[14] ^= x[13].wrapping_add(x[12]).rotate_left(13);
        x[15] ^= x[14].wrapping_add(x[13]).rotate_left(18);
    }
    for (dst, val) in b.iter_mut().zip(x.iter()) {
        *dst = dst.wrapping_add(*val);
    }
}

fn scrypt_block_mix(b: &[u32], y: &mut [u32], r: usize) {
    let mut x = [0u32; 16];
    let last = (2 * r - 1) * 16;
    x.copy_from_slice(&b[last..last + 16]);
    for i in 0..(2 * r) {
        let src = &b[i * 16..(i + 1) * 16];
        for (dst, s) in x.iter_mut().zip(src.iter()) {
            *dst ^= *s;
        }
        salsa20_8(&mut x);
        let out_idx = if i % 2 == 0 {
            (i / 2) * 16
        } else {
            (r + i / 2) * 16
        };
        y[out_idx..out_idx + 16].copy_from_slice(&x);
    }
}

fn scrypt_ro_mix(block: &mut [u8], r: usize, n: usize) {
    let words = 32 * r;
    let mut x: Vec<u32> = block
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect();
    let mut y = vec![0u32; words];
    let mut v = vec![0u32; n * words];
    for i in 0..n {
        v[i * words..(i + 1) * words].copy_from_slice(&x);
        scrypt_block_mix(&x, &mut y, r);
        std::mem::swap(&mut x, &mut y);
    }
    let mask = (n - 1) as u64;
    let last_word = (2 * r - 1) * 16;
    for _ in 0..n {
        let lo = u64::from(x[last_word]);
        let hi = u64::from(x[last_word + 1]);
        let j = ((lo | (hi << 32)) & mask) as usize;
        let vj = &v[j * words..(j + 1) * words];
        for (dst, s) in x.iter_mut().zip(vj.iter()) {
            *dst ^= *s;
        }
        scrypt_block_mix(&x, &mut y, r);
        std::mem::swap(&mut x, &mut y);
    }
    for (chunk, word) in block.as_chunks_mut::<4>().0.iter_mut().zip(x.iter()) {
        *chunk = word.to_le_bytes();
    }
}

fn validate_scrypt_params(keylen: usize, n: usize, r: usize, p: usize) -> Result<(), String> {
    if n < 2 || !n.is_power_of_two() || r == 0 || p == 0 {
        return Err("Invalid scrypt params".into());
    }
    if keylen > 1_048_576 {
        return Err("scrypt keylen exceeds maximum (1048576 bytes)".into());
    }
    Ok(())
}

fn scrypt_buffer_sizes(
    n: usize,
    r: usize,
    p: usize,
    maxmem: usize,
) -> Result<(usize, usize), String> {
    let block_bytes = r
        .checked_mul(128)
        .ok_or_else(|| "Invalid scrypt params".to_owned())?;
    let mem_bytes = n
        .checked_mul(block_bytes)
        .ok_or_else(|| "Invalid scrypt params".to_owned())?;
    if mem_bytes > maxmem {
        return Err("Invalid scrypt params: memory limit exceeded".into());
    }
    let total_bytes = p
        .checked_mul(block_bytes)
        .ok_or_else(|| "Invalid scrypt params".to_owned())?;
    if total_bytes > 1_048_576 {
        return Err("Invalid scrypt params: block buffer exceeds limit".into());
    }
    Ok((block_bytes, total_bytes))
}

pub(crate) fn scrypt_digest(
    password: &[u8],
    salt: &[u8],
    keylen: usize,
    n: usize,
    r: usize,
    p: usize,
    maxmem: usize,
) -> Result<Vec<u8>, String> {
    validate_scrypt_params(keylen, n, r, p)?;
    let (block_bytes, total_bytes) = scrypt_buffer_sizes(n, r, p, maxmem)?;
    if keylen == 0 {
        return Ok(Vec::new());
    }
    let mut b = pbkdf2_digest("sha256", password, salt, 1, total_bytes)?;
    for chunk in b.chunks_exact_mut(block_bytes) {
        scrypt_ro_mix(chunk, r, n);
    }
    pbkdf2_digest("sha256", password, &b, 1, keylen)
}

fn keyed_input(args: &v8::FunctionCallbackArguments, index: i32) -> Result<Vec<u8>, String> {
    let view = v8::Local::<v8::ArrayBufferView>::try_from(args.get(index))
        .map_err(|_| "Keyed hash inputs must be byte views".to_owned())?;
    let mut bytes = vec![0; view.byte_length()];
    view.copy_contents(&mut bytes);
    Ok(bytes)
}

fn keyed_operation(
    scope: &mut v8::PinScope,
    args: &v8::FunctionCallbackArguments,
) -> Result<Vec<u8>, String> {
    let name = args.get(0).to_rust_string_lossy(scope);
    let key = keyed_input(args, 1)?;
    let data = keyed_input(args, 2)?;
    // an operation on a digest is `<operation>-<digest>`; a name without a dash is its own kind
    let (kind, algorithm) = name.split_once('-').unwrap_or((&name, ""));
    match kind {
        "hash" => keyed_digest(algorithm, &data),
        "hmac" => hmac_digest(algorithm, &key, &data),
        "pbkdf2" => pbkdf2_digest(
            algorithm,
            &key,
            &data,
            args.get(3).uint32_value(scope).unwrap_or(0),
            args.get(4).uint32_value(scope).unwrap_or(0) as usize,
        ),
        "scrypt" => scrypt_digest(
            &key,
            &data,
            args.get(3).uint32_value(scope).unwrap_or(0) as usize,
            args.get(4).uint32_value(scope).unwrap_or(16384) as usize,
            args.get(5).uint32_value(scope).unwrap_or(8) as usize,
            args.get(6).uint32_value(scope).unwrap_or(1) as usize,
            args.get(7)
                .number_value(scope)
                .filter(|v| v.is_finite() && *v >= 0.0)
                .map(|v| v as usize)
                .unwrap_or(32 * 1024 * 1024),
        ),
        _ => Err("Unsupported keyed hash operation".into()),
    }
}

/// Native keyed hashes; public JS normalizes and copies supplied byte views.
pub fn native_crypto_hashes(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    match keyed_operation(scope, &args) {
        Ok(bytes) => {
            let store = v8::ArrayBuffer::new_backing_store_from_vec(bytes).make_shared();
            rv.set(v8::ArrayBuffer::with_backing_store(scope, &store).into());
        }
        Err(message) => {
            let message = v8::String::new(scope, &message).unwrap();
            let error = v8::Exception::error(scope, message);
            scope.throw_exception(error);
        }
    }
}

#[cfg(test)]
#[path = "crypto_compat_tests.rs"]
mod tests;
