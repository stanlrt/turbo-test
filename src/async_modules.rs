//! `import()` of a module that has a top-level await at or below it.
//!
//! App modules load through the module runner, as CommonJS bodies that `require` their static
//! imports, and such a body cannot wait. So what the target imports is loaded before it, one module
//! after the other in the order of the imports, as Vitest does: a module with a top-level await as an
//! async body whose promise the import waits for, any other as usual. The ES module graph would wait
//! too, but its edges make new instances of modules the runner already has.
//!
//! runtime.js `__ttLoadAsync` drives the steps, because each one can end in a wait.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use oxc_ast::ast::{Declaration, ExportNamedDeclaration, ImportOrExportKind, Program, Statement};

use super::*;

/// A module that such a load has reached and that is not registered yet.
pub(super) enum Unfinished {
    /// It runs, or something it imports does. `stack` leads to it from the import that started the
    /// load, as Vitest's callstack: an import from one of these modules gets what is there of it.
    Running { load: u64, stack: Vec<PathBuf> },
    /// Its body rejected; a later import rejects with the same error, as the body does not run again.
    Failed(v8::Global<v8::Value>),
}

/// What a module's source says about its loading.
struct Facts {
    /// Of all static imports, also those that TypeScript elides.
    imports: Vec<String>,
    /// The names it exports itself.
    exports: Vec<String>,
    awaits: bool,
}

enum Step {
    Done,
    /// Another load has the module: the end of that one.
    Wait(u64),
    /// The body of this module.
    Body(PathBuf, v8::Global<v8::Value>),
}

struct Load {
    id: u64,
    /// The callstack of the module the import is in.
    above: Vec<PathBuf>,
}

/// The value of an `import()` of `abs` that has to wait for a top-level await, or that is in a ring
/// through one; `None` when the module loads as any other.
pub(super) fn import<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    referrer: &str,
    abs: &Path,
) -> Option<v8::Local<'s, v8::Value>> {
    if !is_candidate(abs) || is_registered(abs) || !runner_loads(abs) {
        return None;
    }
    let above = callstack(Path::new(referrer));
    if above.iter().any(|path| path == abs) {
        return exports_so_far(scope, abs);
    }
    if !waits_below(abs) {
        return None;
    }
    let wait = load_promise(scope, abs, referrer)?;
    import_after(scope, wait, referrer, abs, [false, true])
}

fn load_promise<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    abs: &Path,
    referrer: &str,
) -> Option<v8::Local<'s, v8::Promise>> {
    let call = format!(
        "globalThis.__ttLoadAsync({}, {})",
        js_string_literal(&abs.to_string_lossy()),
        js_string_literal(referrer)
    );
    let code = v8::String::new(scope, &call)?;
    let wait = v8::Script::compile(scope, code, None)?.run(scope)?;
    v8::Local::<v8::Promise>::try_from(wait).ok()
}

/// `__ttAsyncNeed(dir, spec)`: the file that a lowered `import()`, a `require`, needs loaded before,
/// as it cannot wait; undefined when there is none.
pub(super) fn native_need(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let dir = path_argument(scope, &args, 0);
    let spec = args.get(1).to_rust_string_lossy(scope);
    let target = targets(&dir.join("importer"), &[spec]).pop();
    let needed = target.filter(|abs| {
        is_candidate(abs) && !is_registered(abs) && runner_loads(abs) && waits_below(abs)
    });
    let name = needed.and_then(|abs| v8::String::new(scope, &abs.to_string_lossy()));
    if let Some(name) = name {
        rv.set(name.into());
    }
}

/// Whether the module runner takes this project's app modules on `import()` (`import_load_regular`).
fn runner_loads(abs: &Path) -> bool {
    let native =
        crate::vite_modules::enabled() && crate::esm_cjs::enabled() && !crate::coverage::enabled();
    mr_enabled()
        && !jest_esm_mocks::native_mode()
        && (native || project_root(abs).is_some_and(|root| esbuild_bin(&root).is_file()))
}

fn is_candidate(id: &Path) -> bool {
    let file = &*file_of(id);
    let script = file
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| matches!(ext, "js" | "jsx" | "mjs" | "ts" | "tsx" | "mts"));
    script && !is_node_module(id) && !in_node_modules(file) && file.is_file()
}

fn is_registered(file: &Path) -> bool {
    REGISTRY.with(|registry| {
        let registry = registry.borrow();
        registry.mocks.contains_key(file)
            || registry.cjs_synth_by_path.contains_key(file)
            || registry.esm_by_path.contains_key(file)
    })
}

fn callstack(referrer: &Path) -> Vec<PathBuf> {
    REGISTRY.with(
        |registry| match registry.borrow().unfinished.get(referrer) {
            Some(Unfinished::Running { stack, .. }) => stack.clone(),
            _ => Vec::new(),
        },
    )
}

fn exports_so_far<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    abs: &Path,
) -> Option<v8::Local<'s, v8::Value>> {
    let module = REGISTRY.with(|registry| registry.borrow().loading.get(abs).cloned())?;
    let key = v8::String::new(scope, "exports")?;
    v8::Local::new(scope, &module).get(scope, key.into())
}

/// Whether a module at or below `abs` awaits at its top level, or is unfinished.
fn waits_below(abs: &Path) -> bool {
    let mut seen = HashSet::new();
    let mut open = vec![abs.to_path_buf()];
    while let Some(file) = open.pop() {
        if !is_candidate(&file) || is_registered(&file) || !seen.insert(file.clone()) {
            continue;
        }
        let unfinished = REGISTRY.with(|registry| registry.borrow().unfinished.contains_key(&file));
        let Some(facts) = facts(&file) else {
            continue;
        };
        if unfinished || facts.awaits {
            return true;
        }
        open.extend(targets(&file, &facts.imports));
    }
    false
}

/// The files that imports of `specs` in `file` load; a mocked one loads none.
fn targets(file: &Path, specs: &[String]) -> Vec<PathBuf> {
    let dir = file.parent().unwrap_or(Path::new("."));
    let mocked = |spec: &&String| runtime_mock_key(spec, dir).is_some_and(|key| is_mocked(&key));
    let real = specs.iter().filter(|spec| !mocked(spec));
    real.filter_map(|spec| resolve_id(spec, dir)).collect()
}

fn is_mocked(key: &Path) -> bool {
    REGISTRY.with(|registry| registry.borrow().mocks.contains_key(key))
}

/// The facts of a file, read once for each version of it.
fn facts(id: &Path) -> Option<Arc<Facts>> {
    let file = &*file_of(id);
    type Known = HashMap<PathBuf, (SourceStamp, Arc<Facts>)>;
    static KNOWN: std::sync::OnceLock<Mutex<Known>> = std::sync::OnceLock::new();
    let known = || {
        let known = KNOWN.get_or_init(Mutex::default).lock();
        known.unwrap_or_else(PoisonError::into_inner)
    };
    let stamp = source_stamp(file)?;
    if let Some((of, facts)) = known().get(file) {
        if *of == stamp {
            return Some(Arc::clone(facts));
        }
    }
    let facts = Arc::new(read_facts(file)?);
    known().insert(file.to_path_buf(), (stamp, Arc::clone(&facts)));
    Some(facts)
}

fn read_facts(file: &Path) -> Option<Facts> {
    let source = read_app_source(file)?;
    let kind = oxc_span::SourceType::from_path(file)
        .ok()?
        .with_module(true);
    let allocator = oxc_allocator::Allocator::default();
    let parsed = oxc_parser::Parser::new(&allocator, &source, kind).parse();
    Some(Facts {
        imports: jest_esm_mocks::static_imports(&parsed.program),
        exports: export_names(&parsed.program),
        awaits: awaits_at_top_level(&parsed.program),
    })
}

fn export_names(program: &Program) -> Vec<String> {
    let names = |statement: &Statement| match statement {
        Statement::ExportNamedDeclaration(export) => named_exports(export),
        Statement::ExportDefaultDeclaration(_) => vec!["default".to_string()],
        Statement::ExportAllDeclaration(all) => {
            let name = all.exported.iter().map(|name| name.name().to_string());
            name.collect()
        }
        _ => Vec::new(),
    };
    program.body.iter().flat_map(names).collect()
}

fn named_exports(export: &ExportNamedDeclaration) -> Vec<String> {
    if export.export_kind == ImportOrExportKind::Type {
        return Vec::new();
    }
    let specifiers = export.specifiers.iter();
    let listed = specifiers.filter(|found| found.export_kind != ImportOrExportKind::Type);
    let mut names: Vec<_> = listed
        .map(|found| found.exported.name().to_string())
        .collect();
    match &export.declaration {
        Some(Declaration::VariableDeclaration(found)) => {
            let bound = found.declarations.iter();
            let bound = bound.flat_map(|one| one.id.get_binding_identifiers());
            names.extend(bound.map(|id| id.name.to_string()));
        }
        Some(other) => names.extend(other.id().map(|id| id.name.to_string())),
        None => {}
    }
    names
}

/// `__ttAsyncStep(load, target, referrer)`: goes on with a load until it has to wait. Undefined when
/// the target is loaded, the number of another load to wait for, or
/// `[file, body, module]`.
pub(super) fn native_step(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let load = Load {
        id: args.get(0).number_value(scope).unwrap_or(0.0) as u64,
        above: callstack(&path_argument(scope, &args, 2)),
    };
    let target = path_argument(scope, &args, 1);
    REGISTRY.with(|registry| registry.borrow_mut().load_waits.remove(&load.id));
    let step = visit(scope, &load, &target, &mut Vec::new(), &mut HashSet::new());
    match step {
        None | Some(Step::Done) => {}
        Some(Step::Wait(other)) => {
            REGISTRY.with(|registry| registry.borrow_mut().load_waits.insert(load.id, other));
            rv.set_double(other as f64);
        }
        Some(Step::Body(file, body)) => {
            let Some(name) = v8::String::new(scope, &file.to_string_lossy()) else {
                return;
            };
            let body = v8::Local::new(scope, &body);
            let Some((_, module, _)) = begun_module(scope, &file) else {
                return;
            };
            let step = [name.into(), body, module.into()];
            rv.set(v8::Array::new_with_elements(scope, &step).into());
        }
    }
}

fn path_argument(
    scope: &mut v8::PinScope,
    args: &v8::FunctionCallbackArguments,
    index: i32,
) -> PathBuf {
    args.get(index).to_rust_string_lossy(scope).into()
}

fn should_visit(load: &Load, file: &Path, seen: &mut HashSet<PathBuf>) -> bool {
    !load.above.iter().any(|path| path == file)
        && seen.insert(file.to_path_buf())
        && is_candidate(file)
        && !is_registered(file)
}

/// Loads what `file` imports, then `file`. `None` when an exception is thrown.
fn visit(
    scope: &mut v8::PinScope,
    load: &Load,
    file: &Path,
    stack: &mut Vec<PathBuf>,
    seen: &mut HashSet<PathBuf>,
) -> Option<Step> {
    if !should_visit(load, file, seen) {
        return Some(Step::Done);
    }
    if let Some(other) = held_by(scope, load.id, file)? {
        return Some(wait_step(load.id, other));
    }
    stack.push(file.to_path_buf());
    for import in targets(file, &jest_esm_mocks::direct_dependencies(&file_of(file))) {
        match visit(scope, load, &import, stack, seen)? {
            Step::Done => {}
            step => return Some(step),
        }
    }
    let step = start(scope, load, stack);
    stack.pop();
    step
}

/// A cycle must not wait on itself. The load closing the cycle uses the
/// exports already declared by the other load.
fn wait_step(current: u64, other: u64) -> Step {
    if waits_for(other, current) {
        Step::Done
    } else {
        Step::Wait(other)
    }
}

/// The other load that has `file`; throws the error of one that failed.
fn held_by(scope: &mut v8::PinScope, load: u64, file: &Path) -> Option<Option<u64>> {
    let failure = REGISTRY.with(|registry| match registry.borrow().unfinished.get(file) {
        Some(Unfinished::Running { load: other, .. }) => Ok((*other != load).then_some(*other)),
        Some(Unfinished::Failed(error)) => Err(error.clone()),
        None => Ok(None),
    });
    match failure {
        Ok(other) => Some(other),
        Err(error) => {
            let error = v8::Local::new(scope, &error);
            scope.throw_exception(error);
            None
        }
    }
}

fn waits_for(load: u64, other: u64) -> bool {
    REGISTRY.with(|registry| {
        let waits = &registry.borrow().load_waits;
        std::iter::successors(Some(load), |load| waits.get(load).copied()).any(|load| load == other)
    })
}

/// Runs the last module of `stack`. The others are above it: a ring back to one gets its exports so
/// far, as in Vitest, where they have begun too.
fn start(scope: &mut v8::PinScope, load: &Load, stack: &[PathBuf]) -> Option<Step> {
    for length in 1..=stack.len() {
        begin(scope, load, &stack[..length])?;
    }
    let file = stack.last()?;
    if !facts(file).is_some_and(|facts| facts.awaits) {
        load_cjs(scope, file, true)?;
        REGISTRY.with(|registry| registry.borrow_mut().unfinished.remove(file));
        return Some(Step::Done);
    }
    let body = run_async_body(scope, file)?;
    Some(Step::Body(file.clone(), body))
}

fn begin(scope: &mut v8::PinScope, load: &Load, stack: &[PathBuf]) -> Option<()> {
    let file = stack.last()?;
    if REGISTRY.with(|registry| registry.borrow().unfinished.contains_key(file)) {
        return Some(());
    }
    let (_, module, _) = build_cjs_module_object(scope)?;
    declare_exports(scope, file, module)?;
    let module = v8::Global::new(scope, module);
    let running = Unfinished::Running {
        load: load.id,
        stack: [&load.above[..], stack].concat(),
    };
    REGISTRY.with(|registry| {
        let mut registry = registry.borrow_mut();
        registry.loading.insert(file.clone(), module);
        registry.unfinished.insert(file.clone(), running);
    });
    Some(())
}

/// Gives the exports of a module that has not run their names, as Vitest does: a namespace that a
/// ring takes of them now has the values later.
fn declare_exports(
    scope: &mut v8::PinScope,
    file: &Path,
    module: v8::Local<v8::Object>,
) -> Option<()> {
    let names = v8::Array::new(scope, 0);
    for (index, name) in (0..).zip(&facts(file)?.exports) {
        let name = v8::String::new(scope, name)?;
        names.set_index(scope, index, name.into());
    }
    let global = scope.get_current_context().global(scope);
    let declare = runtime_function(scope, global, "__ttDeclareExports")?;
    declare.call(scope, global.into(), &[module.into(), names.into()])?;
    Some(())
}

/// The module object that `begin` made for `abs`, for the body to fill.
pub(super) fn begun_module<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    abs: &Path,
) -> Option<CjsModuleObject<'s>> {
    let module = REGISTRY.with(|registry| {
        let registry = registry.borrow();
        let begun = registry.unfinished.contains_key(abs);
        registry.loading.get(abs).filter(|_| begun).cloned()
    })?;
    let module = v8::Local::new(scope, &module);
    let key = v8::String::new(scope, "exports")?;
    let exports = module.get(scope, key.into())?.to_object(scope)?;
    Some((exports, module, key))
}

/// Calls the body of a module with a top-level await: its promise. The module stays `loading`.
fn run_async_body(scope: &mut v8::PinScope, abs: &Path) -> Option<v8::Global<v8::Value>> {
    let wrapper = compile_cjs_wrapper(scope, abs, false)?;
    let (exports, module, _) = begun_module(scope, abs)?;
    let ctx = build_cjs_call_ctx(scope, abs)?;
    let args = [
        exports.into(),
        module.into(),
        ctx.require,
        ctx.filename.into(),
        ctx.dir_str.into(),
    ];
    let previous = swap_in_tt_dir(scope, ctx.global, ctx.dir_str);
    REQUIRE_STACK.with(|stack| stack.borrow_mut().push(abs.to_path_buf()));
    let frame = enter_body(scope);
    let receiver = v8::undefined(scope).into();
    let body = wrapper.call(scope, receiver, &args);
    leave_body(scope, frame);
    REQUIRE_STACK.with(|stack| stack.borrow_mut().pop());
    restore_tt_dir(scope, ctx.global, previous);
    body.map(|body| v8::Global::new(scope, body))
}

/// `__ttAsyncDone(load, file)` once the body of `file` has ended, `(load, file, error)` when it
/// rejected. False for a module that `vi.resetModules` has dropped in the meantime: it is not
/// registered.
pub(super) fn native_done(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let load = args.get(0).number_value(scope).unwrap_or(0.0) as u64;
    let file = path_argument(scope, &args, 1);
    let kept = is_of(load, &file);
    rv.set_bool(kept);
    if !kept {
        return;
    }
    if args.length() > 2 {
        let error = v8::Global::new(scope, args.get(2));
        REGISTRY.with(|registry| {
            let mut registry = registry.borrow_mut();
            registry.loading.remove(&file);
            registry.unfinished.insert(file, Unfinished::Failed(error));
        });
        return;
    }
    settle_module_mocks(scope, &file, true);
    let exports = exports_so_far(scope, &file);
    let global = scope.get_current_context().global(scope);
    REGISTRY.with(|registry| forget(&mut registry.borrow_mut(), &file));
    if let Some(exports) = exports {
        register_cjs_exports(scope, global, &file, exports);
    }
}

fn is_of(load: u64, file: &Path) -> bool {
    REGISTRY.with(|registry| {
        let registry = registry.borrow();
        let state = registry.unfinished.get(file);
        matches!(state, Some(Unfinished::Running { load: of, .. }) if *of == load)
    })
}

/// `__ttAsyncEnd(load)`: what the load has begun and not run is free again.
pub(super) fn native_end(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let load = args.get(0).number_value(scope).unwrap_or(0.0) as u64;
    REGISTRY.with(|registry| {
        let mut registry = registry.borrow_mut();
        registry.load_waits.remove(&load);
        let of_load = |(file, state): (&PathBuf, &Unfinished)| match state {
            Unfinished::Running { load: of, .. } if *of == load => Some(file.clone()),
            _ => None,
        };
        let left: Vec<PathBuf> = registry.unfinished.iter().filter_map(of_load).collect();
        for file in left {
            forget(&mut registry, &file);
        }
    });
}

/// Drops the module's unfinished run: the next import starts it anew.
pub(super) fn forget(registry: &mut Registry, file: &Path) {
    if let Some(Unfinished::Running { .. }) = registry.unfinished.remove(file) {
        registry.loading.remove(file);
    }
}
