//! Which mocks still in the making an original module reaches by its static imports.
//!
//! Vitest evaluates a module after what it imports, and an import of a mocked module waits for the
//! mock's factory. Here a module and its static imports load in one go, so a factory that asks for
//! an original waits for those mocks first (runtime.js `__ttOriginal`), and so does an `import()`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::{
    file_of, in_node_modules, jest_esm_mocks, resolve_id, runtime_mock_key, MOCKS_IN_MAKING,
    REGISTRY,
};

/// `__ttMocksBelow(dir, spec)`: the keys of those mocks, in the order of the imports.
pub(super) fn native_mocks_below(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let dir = args.get(0).to_rust_string_lossy(scope);
    let spec = args.get(1).to_rust_string_lossy(scope);
    let keys: Vec<v8::Local<v8::Value>> = mocks_below(&spec, Path::new(&dir))
        .iter()
        .filter_map(|key| v8::String::new(scope, &key.to_string_lossy()).map(Into::into))
        .collect();
    rv.set(v8::Array::new_with_elements(scope, &keys).into());
}

pub(super) fn mocks_below(spec: &str, dir: &Path) -> Vec<PathBuf> {
    let making = MOCKS_IN_MAKING.with(|making| making.borrow().clone());
    let mut found = Vec::new();
    if making.is_empty() {
        return found;
    }
    let mut seen = HashSet::new();
    let mut open: Vec<PathBuf> = resolve_id(spec, dir).into_iter().collect();
    while let Some(file) = open.pop() {
        if !visit_imports(&mut seen, &file) {
            continue;
        }
        let dir = file.parent().unwrap_or(Path::new("."));
        for spec in jest_esm_mocks::direct_dependencies(&file_of(&file)) {
            match runtime_mock_key(&spec, dir) {
                Some(key) if making.contains(&key) => {
                    if !found.contains(&key) {
                        found.push(key);
                    }
                }
                Some(key) if is_mocked(&key) => {}
                _ => open.extend(resolve_id(&spec, dir)),
            }
        }
    }
    found
}

/// A loaded module's imports are already loaded, so it waits for nothing more.
fn visit_imports(seen: &mut HashSet<PathBuf>, file: &Path) -> bool {
    seen.insert(file.to_path_buf()) && is_followed(file) && !is_loaded(file)
}

/// Whether an `import()` of `abs` can have mocks to wait for: some are being made, and the module is
/// not there yet.
pub(super) fn may_wait(abs: &Path) -> bool {
    let making = MOCKS_IN_MAKING.with(|making| !making.borrow().is_empty());
    making && is_followed(abs) && !is_mocked(abs) && !is_loaded(abs)
}

fn is_loaded(abs: &Path) -> bool {
    REGISTRY.with(|registry| {
        let registry = registry.borrow();
        if registry.mocks.contains_key(abs) {
            return registry.real_exports.contains_key(abs); // the original's
        }
        registry.esm_by_path.contains_key(abs) || registry.cjs_exports.contains_key(abs)
    })
}

/// A package's own imports are Node's: no mock applies to them.
fn is_followed(file: &Path) -> bool {
    file_of(file).is_file() && !in_node_modules(file)
}

fn is_mocked(key: &Path) -> bool {
    REGISTRY.with(|registry| registry.borrow().mocks.contains_key(key))
}
