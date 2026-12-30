//! Counter arrays live as long as their isolate, including calls through an old
//! closure after vi.resetModules(). A fresh retry has its own isolate and arrays.
use super::{Source, SCRIPTS};
use crate::coverage::Collector;
use crate::vite_host::InlinedModule;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

pub(crate) use super::plan::Plan;

pub(crate) fn enabled() -> bool {
    super::enabled() && crate::vite_modules::enabled() && !crate::coverage::enabled()
}

pub(crate) fn needs_inspector() -> bool {
    crate::coverage::enabled() || (super::enabled() && !enabled())
}

pub(crate) fn recordable(file: &str, filename: &str) -> bool {
    super::enabled()
        && !file.contains("/node_modules/")
        && !file.contains("\\node_modules\\")
        && !filename.contains('?')
        && !filename.starts_with('\0')
        && super::eligible(file)
}

pub(crate) fn prepare(record: bool, code: &str) -> Option<(String, Arc<Plan>)> {
    if !record || !enabled() {
        return None;
    }
    Plan::build(code).map(|(script, plan)| (script, Arc::new(plan)))
}

#[derive(Default)]
struct Scripts {
    modules: HashMap<usize, Instance>,
    by_id: HashMap<i32, usize>,
    by_name: HashMap<String, i32>,
}

impl Scripts {
    fn instance(&self, id: i32) -> Option<&Instance> {
        self.modules.get(self.by_id.get(&id)?)
    }
}

struct Instance {
    id: i32,
    plan: Arc<Plan>,
    store: v8::SharedRef<v8::BackingStore>,
    source: Arc<Source>,
    module: Arc<InlinedModule>,
}

pub(crate) fn bind<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    module: &Arc<InlinedModule>,
    script: v8::Local<'s, v8::Script>,
) -> Option<v8::Local<'s, v8::Value>> {
    let function = script.run(scope)?;
    let Some(plan) = &module.counters else {
        return Some(function);
    };
    let id = script.script_id();
    let source = SCRIPTS
        .with(|s| s.borrow_mut().remove(&id))
        .expect("recorded Vite source");
    let buffer = buffer_for(scope, module.handle, plan.slots);
    let array = v8::Float64Array::new(scope, buffer, 0, plan.slots)?;
    if scope
        .get_slot::<Scripts>()
        .is_some_and(|s| s.by_id.is_empty())
    {
        install_function_source(scope, function)?;
    }
    let Some(scripts) = scope.get_slot_mut::<Scripts>() else {
        return call_factory(scope, function, array);
    };
    scripts.by_name.insert(module.filename.clone(), id);
    scripts.by_id.insert(id, module.handle);
    scripts.modules.insert(
        module.handle,
        Instance {
            id,
            plan: Arc::clone(plan),
            store: buffer.get_backing_store(),
            source,
            module: Arc::clone(module),
        },
    );
    call_factory(scope, function, array)
}

fn call_factory<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    function: v8::Local<'s, v8::Value>,
    array: v8::Local<'s, v8::Float64Array>,
) -> Option<v8::Local<'s, v8::Value>> {
    let factory = v8::Local::<v8::Function>::try_from(function).ok()?;
    let receiver = v8::undefined(scope);
    factory.call(scope, receiver.into(), &[array.into()])
}

/// A serialized function can be snapshotted or evaluated outside its original
/// closure. Keep the private counter binding out of Function.prototype.toString.
fn install_function_source(scope: &mut v8::PinScope, factory: v8::Local<v8::Value>) -> Option<()> {
    let factory = factory.to_object(scope)?;
    let prototype = factory.get_prototype(scope)?.to_object(scope)?;
    let key = v8::String::new(scope, "toString")?;
    let original = prototype.get(scope, key.into())?;
    let function = v8::Function::builder(function_source)
        .constructor_behavior(v8::ConstructorBehavior::Throw)
        .data(original)
        .build(scope)?;
    function.set_name(key);
    prototype
        .set(scope, key.into(), function.into())
        .and_then(|set| set.then_some(()))
}

fn function_source(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Ok(original) = v8::Local::<v8::Function>::try_from(args.data()) else {
        return;
    };
    let receiver: v8::Local<v8::Value> = args.this().into();
    let Some(text) = original.call(scope, receiver, &[]) else {
        return;
    };
    rv.set(text);
    let Ok(function) = v8::Local::<v8::Function>::try_from(receiver) else {
        return;
    };
    let id = function.script_id();
    let Some(script) = scope.get_slot::<Scripts>().and_then(|s| s.instance(id)) else {
        return;
    };
    let module = Arc::clone(&script.module);
    let plan = Arc::clone(&script.plan);
    let text = text.to_rust_string_lossy(scope);
    if let Some(source) = plan.original_function(&module.wrapped, &text) {
        rv.set(v8::String::new(scope, source).unwrap().into());
    }
}

/// V8 may assign a new id on each evaluation, even for identical bytecode.
/// Keep one store per immutable Vite module in this isolate. Old closures
/// still contribute, without retaining a full array for each reset.
fn buffer_for<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    handle: usize,
    slots: usize,
) -> v8::Local<'s, v8::ArrayBuffer> {
    let existing = scope
        .get_slot::<Scripts>()
        .and_then(|s| s.modules.get(&handle));
    match existing {
        Some(instance) => {
            let store = instance.store.clone();
            v8::ArrayBuffer::with_backing_store(scope, &store)
        }
        None => v8::ArrayBuffer::new(scope, slots * 8),
    }
}

impl Instance {
    fn write(&self, out: &mut Vec<u8>, counts: &mut Vec<u32>) {
        if self.store.iter().all(|byte| byte.get() == 0) {
            return;
        }
        counts.clear();
        // No JS is running. Float64 avoids a 32-bit counter wrapping to zero.
        // The run-unit reader accepts u32, so saturate on conversion.
        for bytes in self.store.as_chunks::<8>().0 {
            let value = f64::from_ne_bytes(std::array::from_fn(|i| bytes[i].replace(0)));
            counts.push(value as u32);
        }
        self.source
            .write_script(out, self.id, &self.module.filename, |out| {
                self.plan.write_functions(out, counts)
            });
    }
}

/// Only test isolates own coverage. In particular, the global setup realm never
/// starts an inspector that would outlive its context at process teardown.
pub(crate) fn begin(scope: &mut v8::PinScope) {
    if enabled() {
        scope.set_slot(Scripts::default());
    }
}

pub(crate) fn precise(scope: &v8::PinScope) -> bool {
    scope.get_slot::<Collector>().is_some()
}

// A native require/import or a script outside the parser grammar still needs
// genuine V8 ranges. Start before that script compiles and only keep the ids
// left in SCRIPTS. Vite counters have already moved to the isolate's Scripts.
pub(crate) fn start_fallback(scope: &mut v8::PinScope) {
    if !has_scripts(scope) || precise(scope) {
        return;
    }
    let mut collector = Collector::new(scope);
    collector.start(scope.get_current_context());
    scope.set_slot(collector);
}

pub(crate) fn stop_fallback(scope: &mut v8::PinScope) {
    if let Some(mut collector) = scope.remove_slot::<Collector>() {
        collector.stop(scope.get_current_context());
    }
}

pub(crate) fn flush(scope: &mut v8::PinScope, file: &Path) {
    if !enabled() {
        return;
    }
    let raw = scope.remove_slot::<Collector>().and_then(|mut collector| {
        let response = collector.take();
        scope.set_slot(collector);
        if response.is_none() {
            super::incomplete(file, "missing V8 coverage response");
        }
        response
    });
    let scripts = scope.get_slot::<Scripts>();
    super::write_coverage(file, raw.as_deref(), |out| {
        if let Some(scripts) = scripts {
            let mut counts = Vec::new();
            for instance in scripts.modules.values() {
                instance.write(out, &mut counts);
            }
        }
    });
}

pub(crate) fn column(scope: &v8::PinScope, id: usize, line: usize, col: usize) -> usize {
    let instance = scope
        .get_slot::<Scripts>()
        .and_then(|s| s.instance(id as i32));
    let Some(instance) = instance else { return col };
    col.saturating_sub(instance.plan.corrections(line as u32, col as u32).0 as usize)
}

pub(super) fn has_scripts(scope: &v8::PinScope) -> bool {
    scope.get_slot::<Scripts>().is_some()
}

pub(super) fn plan_for_id(scope: &v8::PinScope, id: i32) -> Option<Arc<Plan>> {
    let instance = scope.get_slot::<Scripts>()?.instance(id)?;
    Some(Arc::clone(&instance.plan))
}

pub(super) fn plan_for_name(scope: &v8::PinScope, name: &str) -> Option<Arc<Plan>> {
    let id = scope.get_slot::<Scripts>()?.by_name.get(name)?;
    plan_for_id(scope, *id)
}
