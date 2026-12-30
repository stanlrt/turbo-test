//! The messages of `fork({ serialization: 'advanced' })`, as Node writes them on the channel: V8's
//! own format, with every byte view as a host object of Node's (a tag, the index of its class, its
//! length and its bytes). Any other host object goes as a plain copy of its properties.
use crate::node_compat::{bytes, return_bytes, throw_error};
use std::cell::RefCell;
use std::rc::Rc;
use v8::{ValueDeserializerHelper, ValueSerializerHelper};

type Callback = v8::Global<v8::Function>;
/// Node's kArrayBufferViewTag and kNotArrayBufferViewTag.
const VIEW: u32 = 0;
const COPY: u32 = 1;
/// Node's index of Buffer.
const BUFFER: u32 = 10;
/// The wire version of the oldest Node a child may be. No later one changed what is written here.
const WIRE_VERSION: u8 = 15;

struct Writer(Callback);
impl v8::ValueSerializerImpl for Writer {
    fn throw_data_clone_error<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        message: v8::Local<'s, v8::String>,
    ) {
        let error = v8::Exception::error(scope, message);
        scope.throw_exception(error);
    }
    fn write_host_object<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        object: v8::Local<'s, v8::Object>,
        serializer: &dyn ValueSerializerHelper,
    ) -> Option<bool> {
        let describe = v8::Local::new(scope, &self.0);
        let this = v8::undefined(scope).into();
        let described = describe.call(scope, this, &[object.into()])?;
        let Some(data) = bytes(object.into()) else {
            serializer.write_uint32(COPY);
            let context = scope.get_current_context();
            return serializer.write_value(context, described);
        };
        serializer.write_uint32(VIEW);
        serializer.write_uint32(described.uint32_value(scope)?);
        serializer.write_uint32(u32::try_from(data.len()).ok()?);
        serializer.write_raw_bytes(&data);
        Some(true)
    }
}

/// The Buffers among the views that were read. They get their prototype once the whole message is
/// read: V8 allows no JavaScript before, and every reference to a view is to the same object.
type Buffers = Rc<RefCell<Vec<v8::Global<v8::Object>>>>;

fn copy_buffer<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    data: &[u8],
) -> Option<v8::Local<'s, v8::ArrayBuffer>> {
    let length = data.len();
    let mode = v8::BackingStoreOnFailureMode::ReturnNull;
    let store = v8::ArrayBuffer::new_backing_store_with_mode(scope, length, mode)?;
    for (cell, byte) in store.iter().zip(data) {
        cell.set(*byte);
    }
    Some(v8::ArrayBuffer::with_backing_store(
        scope,
        &store.make_shared(),
    ))
}

struct Reader(Buffers);
impl Reader {
    fn view<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        deserializer: &dyn ValueDeserializerHelper,
    ) -> Option<v8::Local<'s, v8::Object>> {
        let class = number(deserializer)?;
        let length = number(deserializer)? as usize;
        // No more than the message holds. V8's own memory is aligned for every class.
        let data = deserializer.read_raw_bytes(length)?;
        let buffer = copy_buffer(scope, data)?;
        let view = view(scope, class, buffer, length)?;
        if class == BUFFER {
            let view = v8::Global::new(scope, view);
            self.0.borrow_mut().push(view);
        }
        Some(view)
    }
}
impl v8::ValueDeserializerImpl for Reader {
    fn read_host_object<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        deserializer: &dyn ValueDeserializerHelper,
    ) -> Option<v8::Local<'s, v8::Object>> {
        match number(deserializer)? {
            VIEW => self.view(scope, deserializer),
            COPY => {
                let context = scope.get_current_context();
                deserializer.read_value(context)?.try_into().ok()
            }
            _ => None,
        }
    }
}

fn number(deserializer: &dyn ValueDeserializerHelper) -> Option<u32> {
    let mut value = 0;
    deserializer.read_uint32(&mut value).then_some(value)
}

type MakeView = for<'s> fn(
    &mut v8::PinScope<'s, '_>,
    v8::Local<'s, v8::ArrayBuffer>,
    usize,
) -> Option<v8::Local<'s, v8::Object>>;
macro_rules! typed {
    ($class:ident, $size:literal) => {
        |scope, buffer, length| {
            let view = v8::$class::new(scope, buffer, 0, length / $size)?;
            // SAFETY: a typed array is an object; the binding has no conversion of a Float16Array.
            Some(unsafe { v8::Local::<v8::Object>::cast_unchecked(view) })
        }
    };
}
/// The class of each index of Node's.
const VIEWS: [MakeView; 14] = [
    typed!(Int8Array, 1),
    typed!(Uint8Array, 1),
    typed!(Uint8ClampedArray, 1),
    typed!(Int16Array, 2),
    typed!(Uint16Array, 2),
    typed!(Int32Array, 4),
    typed!(Uint32Array, 4),
    typed!(Float32Array, 4),
    typed!(Float64Array, 8),
    |scope, buffer, length| Some(v8::DataView::new(scope, buffer, 0, length).into()),
    typed!(Uint8Array, 1),
    typed!(BigInt64Array, 8),
    typed!(BigUint64Array, 8),
    typed!(Float16Array, 2),
];

/// A view of all of `buffer`, but for a rest that is no whole element, as in Node.
fn view<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    class: u32,
    buffer: v8::Local<'s, v8::ArrayBuffer>,
    length: usize,
) -> Option<v8::Local<'s, v8::Object>> {
    VIEWS.get(class as usize)?(scope, buffer, length)
}

fn callback(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments) -> Option<Callback> {
    let callback = v8::Local::<v8::Function>::try_from(args.get(1)).ok()?;
    Some(v8::Global::new(scope, callback))
}

/// native __ttIpcSerialize(value, describe): the bytes; describe(object) is the index of a view's
/// class, or the copy to send for another host object.
fn native_serialize(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(describe) = callback(scope, &args) else {
        return;
    };
    let context = scope.get_current_context();
    let serializer = v8::ValueSerializer::new(scope, Box::new(Writer(describe)));
    serializer.set_treat_array_buffer_views_as_host_objects(true);
    serializer.write_header();
    if serializer.write_value(context, args.get(0)) != Some(true) {
        return;
    }
    let mut data = serializer.release();
    data[1] = data[1].min(WIRE_VERSION);
    return_bytes(scope, &mut rv, data);
}

/// native __ttIpcDeserialize(bytes, prototype): the value; `prototype` is Buffer's.
fn native_deserialize(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(data) = bytes(args.get(0)) else {
        return throw_error(scope, "Expected a byte view");
    };
    let tc = std::pin::pin!(v8::TryCatch::new(scope));
    let tc = &mut tc.init();
    let context = tc.get_current_context();
    let buffers = Buffers::default();
    let reader = Box::new(Reader(buffers.clone()));
    let deserializer = v8::ValueDeserializer::new(tc, reader, &data);
    let value = match deserializer.read_header(context) {
        Some(true) => deserializer.read_value(context),
        _ => None,
    };
    for buffer in buffers.take() {
        v8::Local::new(tc, buffer).set_prototype(tc, args.get(1));
    }
    match value {
        Some(value) => return rv.set(value),
        None if tc.has_caught() => {}
        None => throw_error(tc, "Unable to deserialize the IPC message"),
    }
    tc.rethrow();
}

pub fn install(scope: &mut v8::PinScope, global: v8::Local<v8::Object>) {
    crate::runner::bind_fn(scope, global, "__ttIpcSerialize", native_serialize);
    crate::runner::bind_fn(scope, global, "__ttIpcDeserialize", native_deserialize);
}
