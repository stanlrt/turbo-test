//! V8 binding for `node_sqlite`: `globalThis.__ttSqlite(requestJson, owner?, ...blobs)` returns the
//! response JSON, or `[json, ...blobs]` when there are any.

use crate::node_sqlite::Blobs;

fn bytes_of(value: v8::Local<v8::Value>) -> Vec<u8> {
    let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(value) else {
        return Vec::new();
    };
    let mut bytes = vec![0; view.byte_length()];
    view.copy_contents(&mut bytes);
    bytes
}

fn byte_array<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    bytes: Vec<u8>,
) -> Option<v8::Local<'s, v8::Value>> {
    let length = bytes.len();
    let store = v8::ArrayBuffer::new_backing_store_from_vec(bytes).make_shared();
    let buffer = v8::ArrayBuffer::with_backing_store(scope, &store);
    Some(v8::Uint8Array::new(scope, buffer, 0, length)?.into())
}

fn response<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    json: &str,
    blobs: Blobs,
) -> Option<v8::Local<'s, v8::Value>> {
    let json = v8::String::new(scope, json)?.into();
    if blobs.is_empty() {
        return Some(json);
    }
    let mut parts = vec![json];
    for blob in blobs {
        parts.push(byte_array(scope, blob)?);
    }
    Some(v8::Array::new_with_elements(scope, &parts).into())
}

/// How many bytes of statements the isolate has been told of.
struct Told(i64);

/// Tell V8 how much memory the statements use, so that it collects dropped ones in time.
fn tell_memory(isolate: &mut v8::Isolate) {
    let live = crate::node_sqlite_statement::live_bytes();
    let told = isolate.get_slot::<Told>().map_or(0, |told| told.0);
    isolate.set_slot(Told(live));
    isolate.adjust_amount_of_external_allocated_memory(live - told);
}

/// Nothing is returned when V8 has no string for the response, which is too long.
pub fn native_sqlite(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let request = args.get(0).to_rust_string_lossy(scope);
    let owner = args.get(1);
    let owner = owner.is_object().then(|| v8::Weak::new(scope, owner));
    let has_owner = owner.is_some();
    let blobs = (2..args.length()).map(|index| bytes_of(args.get(index)));
    let (json, blobs) = crate::node_sqlite::call(&request, blobs.collect(), owner);
    if has_owner {
        tell_memory(scope);
    }
    if let Some(value) = response(scope, &json, blobs) {
        rv.set(value);
    }
}
