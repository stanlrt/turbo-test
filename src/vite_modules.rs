//! Natives for the Vite module runner (`src/vite_runner.js`, `TURBO_VITE_MODULES=1`):
//! cached synchronous requests to the project's Vite transform service, and shared-bytecode
//! compilation of modules wrapped exactly as Vitest's evaluator wraps them.
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::jos_run::counters;
use crate::vite_host::{CachedFetch, CachedViteError, InlinedModule};

pub fn enabled() -> bool {
    std::env::var("TURBO_VITE_MODULES").as_deref() == Ok("1")
        && !crate::runner::worker_thread::inside()
}

fn code_cache_enabled() -> bool {
    std::env::var("TURBO_NO_CODE_CACHE").is_err() && !crate::coverage::enabled()
}

fn throw(scope: &mut v8::PinScope, message: &str) {
    let text = v8::String::new(scope, message).unwrap();
    let error = v8::Exception::error(scope, text);
    scope.throw_exception(error);
}

fn set_str_prop(scope: &mut v8::PinScope, obj: v8::Local<v8::Object>, key: &str, val: &str) {
    if let (Some(k), Some(v)) = (v8::String::new(scope, key), v8::String::new(scope, val)) {
        obj.set(scope, k.into(), v.into());
    }
}

fn throw_vite_error(scope: &mut v8::PinScope, err: &CachedViteError) {
    let text = v8::String::new(scope, &err.message)
        .unwrap_or_else(|| v8::String::new(scope, "Vite host error").unwrap());
    let error = v8::Exception::error(scope, text);
    if let Some(obj) = error.to_object(scope) {
        if let Some(name) = &err.name {
            set_str_prop(scope, obj, "name", name);
        }
        if let Some(stack) = &err.stack {
            set_str_prop(scope, obj, "stack", stack);
        }
        if let Some(code) = &err.code {
            set_str_prop(scope, obj, "code", code);
        }
        if let Some(frame) = &err.frame {
            set_str_prop(scope, obj, "frame", frame);
        }
    }
    scope.throw_exception(error);
}

/// `__ttViteRequest(json) -> json`: one request/reply with the Vite host.
fn vite_request(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let message = args.get(0).to_rust_string_lossy(scope);
    match crate::vite_host::request(&message) {
        Ok(reply) => {
            let Some(value) = v8::String::new(scope, &reply) else {
                return throw(scope, "turbo-test: Vite host reply too large");
            };
            rv.set(value.into());
        }
        Err(error) => throw(scope, &format!("turbo-test: Vite host: {error}")),
    }
}

/// `__ttViteFetch(project, env, url, importer) -> { id, file, url, handle } | { externalize, type }`:
/// cached cross-isolate Vite fetch returning metadata only (transformed source stays in Rust).
fn vite_fetch(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let project = args.get(0).to_rust_string_lossy(scope);
    let env = args.get(1).to_rust_string_lossy(scope);
    let url = args.get(2).to_rust_string_lossy(scope);
    let importer = args.get(3).to_rust_string_lossy(scope);
    match crate::vite_host::fetch_module_structured(&project, &env, &url, &importer) {
        Ok(CachedFetch::External {
            externalize,
            module_type,
        }) => {
            let obj = v8::Object::new(scope);
            set_str_prop(scope, obj, "externalize", &externalize);
            set_str_prop(scope, obj, "type", &module_type);
            rv.set(obj.into());
        }
        Ok(CachedFetch::Inlined {
            handle,
            id,
            file,
            url,
        }) => {
            let obj = v8::Object::new(scope);
            if let Some(k) = v8::String::new(scope, "handle") {
                let v = v8::Number::new(scope, handle as f64);
                obj.set(scope, k.into(), v.into());
            }
            set_str_prop(scope, obj, "id", &id);
            set_str_prop(scope, obj, "file", &file);
            set_str_prop(scope, obj, "url", &url);
            rv.set(obj.into());
        }
        Err(err) => throw_vite_error(scope, &err),
    }
}

/// `__ttViteResolve(project, env, raw, importer) -> { id, external }`: cached cross-isolate resolveId.
fn vite_resolve(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let project = args.get(0).to_rust_string_lossy(scope);
    let env = args.get(1).to_rust_string_lossy(scope);
    let raw = args.get(2).to_rust_string_lossy(scope);
    let importer = args.get(3).to_rust_string_lossy(scope);
    match crate::vite_host::resolve_id_structured(&project, &env, &raw, &importer) {
        Ok(res) => {
            let obj = v8::Object::new(scope);
            if let Some(id) = &res.id {
                set_str_prop(scope, obj, "id", id);
            } else if let Some(k) = v8::String::new(scope, "id") {
                let null = v8::null(scope);
                obj.set(scope, k.into(), null.into());
            }
            if let Some(k) = v8::String::new(scope, "external") {
                let v: v8::Local<v8::Value> = match &res.external {
                    Some(serde_json::Value::Bool(b)) => v8::Boolean::new(scope, *b).into(),
                    Some(serde_json::Value::String(s)) => v8::String::new(scope, s)
                        .map(Into::into)
                        .unwrap_or_else(|| v8::null(scope).into()),
                    _ => v8::null(scope).into(),
                };
                obj.set(scope, k.into(), v);
            }
            rv.set(obj.into());
        }
        Err(err) => throw_vite_error(scope, &err),
    }
}

type PendingViteCodeCache = (
    Arc<InlinedModule>,
    v8::Global<v8::UnboundScript>,
    Option<usize>,
);

thread_local! {
    static PENDING_CODE_CACHES: RefCell<Vec<PendingViteCodeCache>> = const { RefCell::new(Vec::new()) };
    static CODE_CACHE_HITS: RefCell<HashMap<usize, u32>> = RefCell::new(HashMap::new());
}

fn refresh_due(handle: usize) -> bool {
    CODE_CACHE_HITS.with(|h| {
        let mut h = h.borrow_mut();
        let n = h.entry(handle).or_insert(0);
        *n += 1;
        n.is_power_of_two()
    })
}

fn defer_code_cache(
    scope: &mut v8::PinScope,
    module: &Arc<InlinedModule>,
    script: v8::Local<v8::Script>,
    consumed: Option<usize>,
) {
    let unbound = v8::Global::new(scope, script.get_unbound_script(scope));
    PENDING_CODE_CACHES.with(|p| p.borrow_mut().push((Arc::clone(module), unbound, consumed)));
}

pub fn discard_stale_code_caches() {
    std::mem::forget(PENDING_CODE_CACHES.with(|p| std::mem::take(&mut *p.borrow_mut())));
}

pub fn drop_pending_code_caches() {
    drop(PENDING_CODE_CACHES.with(|p| std::mem::take(&mut *p.borrow_mut())));
}

pub fn flush_code_caches(scope: &mut v8::PinScope) {
    for (module, unbound, consumed) in
        PENDING_CODE_CACHES.with(|p| std::mem::take(&mut *p.borrow_mut()))
    {
        if let Some(cc) = v8::Local::new(scope, &unbound).create_code_cache() {
            module.store_code_cache(&cc, consumed);
        }
    }
}

fn compile_cached<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    code: v8::Local<'s, v8::String>,
    module: &Arc<InlinedModule>,
    origin: &v8::ScriptOrigin,
) -> Option<v8::Local<'s, v8::Script>> {
    use v8::script_compiler as sc;
    let cached_bytes = module.code_cache.read().unwrap().clone();
    if let Some(bytes) = cached_bytes {
        let cached = v8::CachedData::new(&bytes);
        let mut source = sc::Source::new_with_cached_data(code, Some(origin), cached);
        let compiled = sc::compile(
            scope,
            &mut source,
            sc::CompileOptions::ConsumeCodeCache,
            sc::NoCacheReason::NoReason,
        );
        let rejected = source.get_cached_data().is_none_or(|c| c.rejected());
        if let Some(s) = compiled {
            if rejected {
                crate::perf_profile::VITE_CODE_CACHE_REJECT.inc();
                module.reject_code_cache();
                defer_code_cache(scope, module, s, None);
            } else {
                crate::perf_profile::VITE_CODE_CACHE_HIT.inc();
                if refresh_due(module.handle) {
                    defer_code_cache(scope, module, s, Some(bytes.len()));
                }
            }
            return Some(s);
        }
    }
    crate::perf_profile::VITE_CODE_CACHE_MISS.inc();
    let mut source = sc::Source::new(code, Some(origin));
    let script = sc::compile(
        scope,
        &mut source,
        sc::CompileOptions::NoCompileOptions,
        sc::NoCacheReason::NoReason,
    )?;
    defer_code_cache(scope, module, script, None);
    Some(script)
}

/// `__ttViteCompileHandle(handle) -> function`: compile a cached InlinedModule using its external
/// string slice and shared in-memory V8 bytecode cache, then evaluate it to the wrapper's async
/// function.
fn vite_compile_handle(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(handle_num) = args.get(0).number_value(scope) else {
        return throw(scope, "turbo-test: invalid module handle");
    };
    let handle = handle_num as usize;
    let Some(module) = crate::vite_host::get_module(handle) else {
        return throw(
            scope,
            &format!("turbo-test: unknown module handle {handle}"),
        );
    };
    let Some(code) = (match module.one_byte {
        Some(bytes) => v8::String::new_external_onebyte_static(scope, bytes),
        None => v8::String::new(scope, &module.wrapped),
    }) else {
        return throw(scope, "turbo-test: module too large");
    };
    let name = v8::String::new(scope, &module.filename).unwrap();
    let origin = v8::ScriptOrigin::new(
        scope,
        name.into(),
        0,
        -(module.prefix_len as i32),
        false,
        123,
        None,
        false,
        false,
        false,
        None,
    );
    let record_jos = counters::recordable(&module.file, &module.filename);
    let precise = record_jos && module.counters.is_none();
    if precise {
        counters::start_fallback(scope);
    }
    // Source counters are ordinary JS instructions, so their cache is safe.
    // V8's ConsumeCodeCache deserializes bytecode without block-coverage counters
    // (`isBlockCoverage: false`), silently dropping branch counts for covered modules.
    // Keep bytecode caching for `node_modules/` (never recorded in jos-run coverage)
    // while compiling recorded app modules directly so every isolate records exact
    // block coverage.
    let use_code_cache = code_cache_enabled() && !precise;
    let t_compile = crate::perf_profile::start();
    let script = if use_code_cache {
        compile_cached(scope, code, &module, &origin)
    } else {
        v8::Script::compile(scope, code, Some(&origin))
    };
    let Some(script) = script else {
        return;
    };
    crate::perf_profile::stop(
        t_compile,
        &crate::perf_profile::VITE_COMPILE,
        module.wrapped.len() as u64,
    );
    if record_jos {
        crate::jos_run::record_vite_module(&module, script.script_id());
    }
    record_location_map(&module.filename, module.map_bytes.as_deref());
    note_for_frames(&module);
    if let Some(function) = counters::bind(scope, &module, script) {
        rv.set(function);
    }
}

/// `__ttViteCompile(wrapped, filename, file, prefixLength, coverageMap) -> function`: compile
/// Vitest's wrapper around the module code under the module's name (stack frames, V8 coverage
/// URL) and evaluate it to the wrapper's async function. The run unit records the code with
/// its wrapper offset and the source map coverage reads for it.
fn vite_compile(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let wrapped = args.get(0).to_rust_string_lossy(scope);
    let filename = args.get(1).to_rust_string_lossy(scope);
    let file = args.get(2).to_rust_string_lossy(scope);
    let prefix = args.get(3).integer_value(scope).unwrap_or(0) as usize;
    let map = args.get(4).to_rust_string_lossy(scope);
    let Some(code) = v8::String::new(scope, &wrapped) else {
        return throw(scope, "turbo-test: module too large");
    };
    let name = v8::String::new(scope, &filename).unwrap();
    let origin = v8::ScriptOrigin::new(
        scope,
        name.into(),
        0,
        -(prefix as i32),
        false,
        123,
        None,
        false,
        false,
        false,
        None,
    );
    let record_jos = counters::recordable(&file, &filename);
    if record_jos {
        counters::start_fallback(scope);
    }
    let t_compile = crate::perf_profile::start();
    let Some(script) = v8::Script::compile(scope, code, Some(&origin)) else {
        return;
    };
    crate::perf_profile::stop(
        t_compile,
        &crate::perf_profile::VITE_COMPILE,
        (wrapped.len() + map.len()) as u64,
    );
    if record_jos {
        let close = "\n}}";
        crate::jos_run::record_script_mapped(
            Path::new(&file),
            script.script_id(),
            &wrapped,
            &wrapped[..prefix],
            close,
            (!map.is_empty()).then_some(map.as_bytes()),
        );
    }
    record_location_map(&filename, (!map.is_empty()).then_some(map.as_bytes()));
    if let Some(function) = script.run(scope) {
        rv.set(function);
    }
}

/// The test file's map back to its source, for the call sites its tests are registered from
/// (location.rs). Vite's code carries no inline map; `map` is the transform's.
fn record_location_map(filename: &str, map: Option<&[u8]>) {
    let path = Path::new(filename);
    if !crate::location::is_entry(path) {
        return;
    }
    let Some(segments) = map.and_then(map_segments) else {
        return;
    };
    if let Ok(original) = std::fs::read_to_string(path) {
        crate::location::set_map(path, segments, &original);
    }
}

thread_local! {
    /// The modules this thread ran, by the name their stack frames have.
    static RAN: RefCell<HashMap<PathBuf, Arc<InlinedModule>>> = RefCell::new(HashMap::new());
}

/// A failure's frames in `module` map back to its source. Only a frame asks for the map: a run
/// that passes neither sends nor parses one.
fn note_for_frames(module: &Arc<InlinedModule>) {
    if !crate::location::frames_enabled() {
        return;
    }
    let path = PathBuf::from(&module.filename);
    crate::location::set_module_map_lazy(&path, ran_module_segments, 0);
    RAN.with(|ran| ran.borrow_mut().insert(path, Arc::clone(module)));
}

fn ran_module_segments(path: &Path) -> Option<crate::location::Segments> {
    let module = RAN.with(|ran| ran.borrow().get(path).cloned())?;
    match &module.map_bytes {
        Some(map) => map_segments(map),
        None => map_segments(&crate::vite_host::module_map(&module)?),
    }
}

fn map_segments(map: &[u8]) -> Option<crate::location::Segments> {
    let map: serde_json::Value = serde_json::from_slice(map).ok()?;
    map["mappings"]
        .as_str()
        .map(crate::coverage::mappings_segments)
}

pub(crate) fn install(scope: &mut v8::PinScope, global: v8::Local<v8::Object>) {
    crate::runner::bind_fn(scope, global, "__ttViteRequest", vite_request);
    crate::runner::bind_fn(scope, global, "__ttViteFetch", vite_fetch);
    crate::runner::bind_fn(scope, global, "__ttViteResolve", vite_resolve);
    crate::runner::bind_fn(scope, global, "__ttViteCompileHandle", vite_compile_handle);
    crate::runner::bind_fn(scope, global, "__ttViteCompile", vite_compile);
}
