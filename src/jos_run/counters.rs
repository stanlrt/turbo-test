//! Counter arrays live as long as their isolate, including calls through an old
//! closure after vi.resetModules(). A fresh retry has its own isolate and arrays.
use super::{push_json_str, Source, SCRIPTS};
use crate::coverage::Collector;
use crate::vite_host::InlinedModule;
use std::collections::HashMap;
use std::io::Write;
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
}

pub(crate) fn prepare(file: &str, filename: &str, code: &str) -> Option<(String, Arc<Plan>)> {
    if !enabled() || !recordable(file, filename) || !super::eligible(file) {
        return None;
    }
    Plan::build(code).map(|(script, plan)| (script, Arc::new(plan)))
}

#[derive(Default)]
struct Scripts {
    by_id: HashMap<i32, Instance>,
    by_name: HashMap<String, i32>,
}

struct Instance {
    plan: Arc<Plan>,
    store: v8::SharedRef<v8::BackingStore>,
    source: Arc<Source>,
    url: String,
}

pub(crate) fn bind<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    module: &InlinedModule,
    script: v8::Local<'s, v8::Script>,
) -> Option<v8::Local<'s, v8::Value>> {
    let function = script.run(scope)?;
    let Some(plan) = &module.counters else {
        return Some(function);
    };
    let id = script.script_id();
    let source = SCRIPTS.with(|s| s.borrow_mut().remove(&id)).expect("recorded Vite source");
    if scope.get_slot::<Scripts>().is_none() {
        scope.set_slot(Scripts::default());
    }
    let buffer = buffer_for(scope, id, plan.slots);
    let array = v8::Float64Array::new(scope, buffer, 0, plan.slots)?;
    let scripts = scope.get_slot_mut::<Scripts>().unwrap();
    scripts.by_name.insert(module.filename.clone(), id);
    scripts.by_id.insert(id, Instance {
        plan: Arc::clone(plan),
        store: buffer.get_backing_store(),
        source,
        url: module.filename.clone(),
    });
    let factory = v8::Local::<v8::Function>::try_from(function).ok()?;
    let receiver = v8::undefined(scope);
    factory.call(scope, receiver.into(), &[array.into()])
}

/// Re-evaluating the same cached V8 script can give us its previous id. Keep
/// increments from both the original closure and the new one in that case.
fn buffer_for<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    id: i32,
    slots: usize,
) -> v8::Local<'s, v8::ArrayBuffer> {
    let existing = scope.get_slot::<Scripts>().and_then(|s| s.by_id.get(&id));
    match existing {
        Some(instance) => {
            let store = instance.store.clone();
            v8::ArrayBuffer::with_backing_store(scope, &store)
        }
        None => v8::ArrayBuffer::new(scope, slots * 8),
    }
}

impl Instance {
    fn write(&self, out: &mut Vec<u8>, id: i32, counts: &mut Vec<u32>) {
        if self.store.iter().all(|byte| byte.get() == 0) {
            return;
        }
        counts.clear();
        // No JS is running. Float64 avoids a 32-bit counter wrapping to zero.
        // The run-unit reader accepts u32, so saturate on conversion.
        for bytes in self.store.chunks_exact(8) {
            let value = f64::from_ne_bytes(std::array::from_fn(|i| bytes[i].replace(0)));
            counts.push(value as u32);
        }
        if out.last() != Some(&b'[') {
            out.push(b',');
        }
        write!(out, r#"{{"script_id":"{id}","url":"#).unwrap();
        push_json_str(out, &self.url);
        out.extend_from_slice(br#","path":"#);
        push_json_str(out, &self.source.path);
        out.extend_from_slice(br#","transformed_sha256":"#);
        push_json_str(out, &self.source.transformed_sha256);
        out.extend_from_slice(br#","functions":"#);
        self.plan.write_functions(out, counts);
        out.push(b'}');
    }
}

// A native require/import or a script outside the parser grammar still needs
// genuine V8 ranges. Start before that script compiles and only keep the ids
// left in SCRIPTS. Vite counters have already moved to the isolate's Scripts.
pub(crate) fn start_fallback(scope: &mut v8::PinScope) {
    if !enabled() || scope.get_slot::<Collector>().is_some() {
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
    let mut collector = scope.remove_slot::<Collector>();
    let raw = collector.as_mut().and_then(Collector::take);
    if let Some(collector) = collector {
        scope.set_slot(collector);
    }
    let scripts = scope.get_slot::<Scripts>();
    super::write_coverage(file, raw.as_deref(), |out| {
        if let Some(scripts) = scripts {
            let mut counts = Vec::new();
            for (&id, instance) in &scripts.by_id {
                instance.write(out, id, &mut counts);
            }
        }
    });
}

pub(crate) fn column(scope: &v8::PinScope, id: usize, line: usize, col: usize) -> usize {
    let instance = scope.get_slot::<Scripts>().and_then(|s| s.by_id.get(&(id as i32)));
    let Some(instance) = instance else { return col };
    col.saturating_sub(instance.plan.corrections(line as u32, col as u32).0 as usize)
}

pub(super) fn has_scripts(scope: &v8::PinScope) -> bool {
    scope.get_slot::<Scripts>().is_some()
}

pub(super) fn plan_for_id(scope: &v8::PinScope, id: i32) -> Option<Arc<Plan>> {
    let instance = scope.get_slot::<Scripts>()?.by_id.get(&id)?;
    Some(Arc::clone(&instance.plan))
}

pub(super) fn plan_for_name(scope: &v8::PinScope, name: &str) -> Option<Arc<Plan>> {
    let id = scope.get_slot::<Scripts>()?.by_name.get(name)?;
    plan_for_id(scope, *id)
}
