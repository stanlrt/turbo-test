//! File names between JavaScript and the system. A name is bytes, and need not be UTF-8. In the
//! runtime a path is a string all the same: a byte that is no part of a character stands there as a
//! lone surrogate (U+DB80 for 0x80, up to U+DBFF for 0xFF), so that joining and cutting paths needs
//! no second kind of path. What a test file gets is made of it in src/runtime.js (`__fsNamed`).

use crate::reachable::{self, Reachable};
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

const FIRST: u16 = 0xDB80;
const LAST: u16 = 0xDBFF;

pub(crate) fn bind(scope: &mut v8::PinScope, global: v8::Local<v8::Object>) {
    reachable::reset();
    for (name, function) in [
        ("__ttPathOfBytes", v8::Function::new(scope, native_of_bytes)),
        ("__ttPathBytes", v8::Function::new(scope, native_bytes)),
        ("__ttChdir", v8::Function::new(scope, native_chdir)),
    ] {
        if let Some((key, function)) = v8::String::new(scope, name).zip(function) {
            global.set(scope, key.into(), function.into());
        }
    }
}

/// The path of a file call, as an argument of a native function.
pub(crate) fn path(scope: &mut v8::PinScope, value: v8::Local<v8::Value>) -> Reachable {
    Reachable::new(plain(scope, value))
}

/// A path that is only a name: no call is made with it as it is.
pub(crate) fn plain(scope: &mut v8::PinScope, value: v8::Local<v8::Value>) -> PathBuf {
    let Some(text) = value.to_string(scope) else {
        return PathBuf::new();
    };
    if text.is_onebyte() {
        return text.to_rust_string_lossy(scope).into();
    }
    let mut units = vec![0; text.length()];
    text.write_v2(scope, 0, &mut units, v8::WriteFlags::empty());
    decoded(&units).into()
}

/// The string of a name that the system gave.
pub(crate) fn string<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    name: &OsStr,
) -> v8::Local<'s, v8::String> {
    let text = string_of(scope, name.as_encoded_bytes());
    text.unwrap_or_else(|| v8::String::empty(scope))
}

fn string_of<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    name: &[u8],
) -> Option<v8::Local<'s, v8::String>> {
    match std::str::from_utf8(name) {
        Ok(text) => v8::String::new(scope, text),
        Err(_) => v8::String::new_from_two_byte(scope, &encoded(name), v8::NewStringType::Normal),
    }
}

fn encoded(name: &[u8]) -> Vec<u16> {
    let mut units = Vec::with_capacity(name.len());
    for chunk in name.utf8_chunks() {
        units.extend(chunk.valid().encode_utf16());
        let bytes = chunk.invalid().iter();
        units.extend(bytes.map(|byte| FIRST + u16::from(byte - 0x80)));
    }
    units
}

/// The path that `text` has a character for each byte of.
pub(crate) fn of_byte_text(text: &str) -> PathBuf {
    let bytes = text.chars().map(|c| u8::try_from(c).unwrap_or(b'?'));
    from_bytes(bytes.collect()).into()
}

#[cfg(unix)]
fn from_bytes(bytes: Vec<u8>) -> OsString {
    std::os::unix::ffi::OsStringExt::from_vec(bytes)
}

#[cfg(not(unix))]
fn from_bytes(bytes: Vec<u8>) -> OsString {
    String::from_utf8_lossy(&bytes).into_owned().into()
}

#[cfg(unix)]
fn decoded(units: &[u16]) -> OsString {
    std::os::unix::ffi::OsStringExt::from_vec(bytes_of(units))
}

#[cfg(not(unix))]
fn decoded(units: &[u16]) -> OsString {
    String::from_utf16_lossy(units).into()
}

fn bytes_of(units: &[u16]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(units.len());
    for unit in char::decode_utf16(units.iter().copied()) {
        let unpaired = unit.as_ref().err().map(|error| error.unpaired_surrogate());
        if let Some(unit @ FIRST..=LAST) = unpaired {
            bytes.push(0x80 + (unit - FIRST) as u8);
            continue;
        }
        let character = unit.unwrap_or(char::REPLACEMENT_CHARACTER);
        bytes.extend_from_slice(character.encode_utf8(&mut [0; 4]).as_bytes());
    }
    bytes
}

/// `__ttPathOfBytes(view)`: the path of a Buffer.
fn native_of_bytes(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(args.get(0)) else {
        return;
    };
    let mut bytes = vec![0; view.byte_length()];
    view.copy_contents(&mut bytes);
    if let Some(text) = string_of(scope, &bytes) {
        rv.set(text.into());
    }
}

/// `__ttPathBytes(path)`: the bytes of a path, as a Uint8Array.
fn native_bytes(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let bytes = plain(scope, args.get(0))
        .into_os_string()
        .into_encoded_bytes();
    let length = bytes.len();
    let store = v8::ArrayBuffer::new_backing_store_from_vec(bytes).make_shared();
    let buffer = v8::ArrayBuffer::with_backing_store(scope, &store);
    if let Some(view) = v8::Uint8Array::new(scope, buffer, 0, length) {
        rv.set(view.into());
    }
}

/// `__ttChdir(path)`: make the directory at this absolute path the working directory of the test. Returns
/// its real path.
fn native_chdir(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let path = plain(scope, args.get(0));
    match reachable::enter(&path) {
        Ok(real) => rv.set(string(scope, real.as_os_str()).into()),
        Err(error) => crate::runner::throw_fs_error(scope, &error, "chdir", &path),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_name_keeps_its_bytes() {
        for name in [
            b"plain".as_slice(),
            "\u{e9}\u{1f600}\u{fffd}".as_bytes(),
            b"\xff",
            b"a\xe2\x82b\xe9",
            b"\xf0\x9f\x98\xf0\x9f\x98\x80",
            "\u{f0000}\u{10ffff}".as_bytes(),
        ] {
            assert_eq!(bytes_of(&encoded(name)), name);
        }
    }

    #[test]
    fn any_other_lone_surrogate_is_a_replacement_character() {
        for unit in [0xD800, 0xDB7F, 0xDC80, 0xDFFF] {
            assert_eq!(bytes_of(&[unit]), "\u{fffd}".as_bytes());
        }
        assert_eq!(bytes_of(&[0xDBFF]), [0xFF]);
    }
}
