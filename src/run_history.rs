//! Per-test dependency fingerprints, captured while a test file executes.
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::cli::FileResult;

pub type Fingerprints = HashMap<String, String>;
pub type History = HashMap<String, Value>;
pub(crate) const MISSING: &str = "<turbo-test:missing>";
const UNREADABLE: &str = "<turbo-test:unreadable>";
pub(crate) const UNRESOLVED: &str = "<turbo-test:unresolved-import>";
pub(crate) const RESOLUTION: &str = "<turbo-test:resolution>:";
pub(crate) const CANDIDATE: &str = "<turbo-test:candidate>:";
const SCHEMA: u64 = 1;
thread_local! {
    static ACTIVE: RefCell<Option<Fingerprints>> = const { RefCell::new(None) };
    /// Inside [`static_imports`], whose text scan also finds words that are no imports.
    static SCANNING: Cell<bool> = const { Cell::new(false) };
    static RESOLUTION_INPUTS: RefCell<Vec<Fingerprints>> = const { RefCell::new(Vec::new()) };
}

fn cache_path(root: &Path) -> PathBuf {
    root.join("node_modules/.cache/turbo-test/last-run.json")
}

fn key(path: &Path) -> String {
    crate::canon::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

pub fn fingerprint(path: &Path) -> Option<String> {
    let contents = std::fs::read(path).ok()?;
    let modified = std::fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos();
    Some(format!("{modified}:{:x}", Sha256::digest(contents)))
}

fn fingerprint_state(path: &Path) -> Option<String> {
    if let Some(alias) = path.to_str().and_then(|path| path.strip_prefix(RESOLUTION)) {
        return resolution_state(Path::new(alias));
    }
    if let Some(candidate) = path.to_str().and_then(|path| path.strip_prefix(CANDIDATE)) {
        return candidate_state(Path::new(candidate));
    }
    if let Some(value) = fingerprint(path) {
        return Some(value);
    }
    match std::fs::metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(MISSING.into()),
        _ => None,
    }
}

pub fn load(root: &Path) -> History {
    let path = cache_path(root);
    // Create our own cache before resolver probes can observe an absent node_modules directory.
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::read(path)
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_default()
}

pub fn changed(history: &History, path: &Path) -> bool {
    let Some(record) = history.get(&key(path)) else {
        return true;
    };
    if record.get("schema").and_then(Value::as_u64) != Some(SCHEMA) {
        return true;
    }
    if record.get("failed").and_then(Value::as_bool) != Some(false) {
        return true;
    }
    let Some(deps) = record.get("dependencies").and_then(Value::as_object) else {
        return true;
    };
    deps.is_empty()
        || deps
            .iter()
            .any(|(file, hash)| fingerprint_state(Path::new(file)).as_deref() != hash.as_str())
}

pub fn begin(file: &Path) {
    if std::env::var_os("TURBO_RECORD_DEPENDENCIES").is_none() {
        return;
    }
    crate::deps_json::begin(file);
    ACTIVE.with(|active| *active.borrow_mut() = Some(HashMap::new()));
    capture(file);
}

/// Add an entry that is not a resolver input; the first state of `key` stays.
pub(crate) fn mark(key: String, state: impl FnOnce() -> String) {
    ACTIVE.with(|active| {
        if let Some(deps) = active.borrow_mut().as_mut() {
            deps.entry(key).or_insert_with(state);
        }
    });
}

/// Run `action` outside a test file; returns what it recorded.
pub(crate) fn recorded<T>(action: impl FnOnce() -> T) -> (T, Fingerprints) {
    let before = ACTIVE.replace(Some(HashMap::new()));
    let value = action();
    let inputs = ACTIVE.replace(before).unwrap_or_default();
    (value, inputs)
}

pub fn enabled() -> bool {
    ACTIVE.with(|active| active.borrow().is_some())
}

fn resolution_state(path: &Path) -> Option<String> {
    match crate::canon::canonicalize(path) {
        Ok(target) => Some(target.to_string_lossy().into_owned()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(MISSING.into()),
        Err(_) => None,
    }
}

fn candidate_state(path: &Path) -> Option<String> {
    match std::fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => Some("file".into()),
        Ok(metadata) if metadata.is_dir() => Some("directory".into()),
        Ok(_) => Some("other".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(MISSING.into()),
        Err(_) => None,
    }
}

/// What a resolver finds at a path it only looks at: a file, a folder, or nothing.
pub(crate) fn candidate(path: &Path) -> String {
    candidate_state(path).unwrap_or_else(|| UNREADABLE.into())
}

struct ResolutionCapture;
impl Drop for ResolutionCapture {
    fn drop(&mut self) {
        RESOLUTION_INPUTS.with(|stack| {
            stack.borrow_mut().pop();
        });
    }
}

/// Resolve-time snapshots are replayed with memo hits, so every test retains its inputs.
pub fn collect_resolution_inputs<T>(action: impl FnOnce() -> T) -> (T, Option<Fingerprints>) {
    if !enabled() {
        return (action(), None);
    }
    RESOLUTION_INPUTS.with(|stack| stack.borrow_mut().push(Fingerprints::new()));
    let capture = ResolutionCapture;
    let value = action();
    let inputs = RESOLUTION_INPUTS.with(|stack| stack.borrow_mut().last_mut().map(std::mem::take));
    drop(capture);
    (value, inputs)
}

fn capture_resolution_value(path: String, read: impl FnOnce() -> String) {
    let value = ACTIVE.with(|active| {
        let mut active = active.borrow_mut();
        let dependencies = active.as_mut()?;
        Some(
            dependencies
                .entry(path.clone())
                .or_insert_with(read)
                .clone(),
        )
    });
    if let Some(value) = value {
        RESOLUTION_INPUTS.with(|stack| {
            for inputs in stack.borrow_mut().iter_mut() {
                inputs.entry(path.clone()).or_insert_with(|| value.clone());
            }
        });
    }
}

pub fn replay_resolution_inputs(inputs: &Fingerprints) {
    for (path, hash) in inputs {
        capture_resolution_value(path.clone(), || hash.clone());
    }
}

/// Negative resolver probes track kind, not directory contents or unreadable hashes.
pub fn capture_resolution_candidate(path: &Path) {
    if !enabled() {
        return;
    }
    let lexical = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let name = format!("{CANDIDATE}{}", lexical.to_string_lossy());
    capture_resolution_value(name, || candidate(&lexical));
}

/// Keep canonical content keys; add lexical identities only where resolution crossed links.
pub fn capture_resolution_input(path: &Path) {
    if !enabled() {
        return;
    }
    let canonical = key(path);
    capture_resolution_value(canonical.clone(), || {
        fingerprint_state(Path::new(&canonical)).unwrap_or_else(|| UNREADABLE.into())
    });
    let lexical = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    if lexical != Path::new(&canonical) {
        let name = format!("{RESOLUTION}{}", lexical.to_string_lossy());
        capture_resolution_value(name, || {
            resolution_state(&lexical).unwrap_or_else(|| UNREADABLE.into())
        });
    }
}

/// What the resolver read and what it looked for.
pub fn capture_resolution(inputs: &oxc_resolver::ResolveContext) {
    for path in &inputs.file_dependencies {
        capture_resolution_input(path);
    }
    for path in &inputs.missing_dependencies {
        capture_resolution_candidate(path);
    }
}

/// A config that is not there, or whose links cannot be read: then the test file always runs again.
pub fn capture_unknown_config(path: &Path) {
    if !path.exists() {
        return capture_resolution_input(path);
    }
    capture_resolution_value(key(path), || UNREADABLE.into());
}

pub fn capture(path: &Path) {
    ACTIVE.with(|active| {
        let mut active = active.borrow_mut();
        let Some(deps) = active.as_mut() else { return };
        let path = key(path);
        if let std::collections::hash_map::Entry::Vacant(entry) = deps.entry(path) {
            let hash =
                fingerprint_state(Path::new(entry.key())).unwrap_or_else(|| UNREADABLE.into());
            entry.insert(hash);
        }
    });
}

/// A missing module can become resolvable without changing the importer. Exact relative file
/// paths are tracked as missing; ambiguous relative paths and packages remain dirty until resolved.
pub fn capture_unresolved(spec: &str, from_dir: &Path) {
    let relative = spec.starts_with("./") || spec.starts_with("../");
    let path = from_dir.join(spec);
    if relative && path.extension().is_some() && !spec.contains(['?', '#']) {
        capture(&path);
    } else {
        if !SCANNING.get() {
            let spec = spec.split_whitespace().collect::<Vec<_>>().join(" ");
            crate::deps_json::incomplete(&format!("the import '{spec}' could not be resolved"));
        }
        ACTIVE.with(|active| {
            if let Some(deps) = active.borrow_mut().as_mut() {
                deps.insert(UNRESOLVED.into(), UNREADABLE.into());
            }
        });
    }
}

/// The running test file loads something on another thread, where nothing is recorded: it always
/// runs again.
pub(crate) fn capture_unseen() {
    mark(UNRESOLVED.into(), || UNREADABLE.into());
}

/// The files that configure a run, in any folder at or above a test.
pub(crate) fn config_names() -> impl Iterator<Item = &'static str> {
    const OTHERS: [&str; 14] = [
        "vitest.workspace.ts",
        "vitest.workspace.mts",
        "vitest.workspace.cts",
        "vitest.workspace.js",
        "vitest.workspace.mjs",
        "vitest.workspace.cjs",
        "vitest.workspace.json",
        "jest.config.js",
        "jest.config.cjs",
        "jest.config.mjs",
        "jest.config.ts",
        "jest.config.json",
        "package.json",
        "tsconfig.json",
    ];
    let vitest = crate::launcher::VITEST_CONFIG_FILES;
    vitest.into_iter().chain(OTHERS)
}

pub fn capture_project_inputs(root: &Path) {
    if !enabled() {
        return;
    }
    for dir in root.ancestors() {
        for name in config_names() {
            capture_config(&dir.join(name), name);
        }
    }
    for name in [".env", ".env.local", ".env.test", ".env.test.local"] {
        capture(&root.join(name));
    }
    if let Some(scripts) = crate::runner::jest_global_scripts(root) {
        for path in scripts.setup.into_iter().chain(scripts.teardown) {
            capture_with_imports(&path);
        }
    }
}

fn capture_config(path: &Path, name: &str) {
    capture(path);
    if path.is_file()
        && [
            "vitest.config.",
            "vitest.workspace.",
            "vite.config.",
            "jest.config.",
        ]
        .iter()
        .any(|prefix| name.starts_with(prefix))
    {
        capture_with_imports(path);
    }
}

/// The imports a text scan of `file` finds, transitively. A name it cannot resolve is a gap
/// only if the run needs it, and then the run resolves it itself.
pub fn static_imports(
    file: &Path,
    memo: &mut HashMap<PathBuf, HashSet<PathBuf>>,
) -> HashSet<PathBuf> {
    SCANNING.set(true);
    let imports = crate::graph::transitive_imports(file, memo);
    SCANNING.set(false);
    imports
}

/// A config that Vitest has loaded, with its imports. A name in its text that cannot be resolved is
/// none that it needed.
pub(crate) fn capture_loaded_config(path: &Path) {
    if !enabled() {
        return;
    }
    let ((), inputs) = recorded(|| capture_with_imports(path));
    for (key, state) in inputs {
        if key != UNRESOLVED {
            mark(key, || state);
        }
    }
}

pub fn capture_with_imports(path: &Path) {
    if !enabled() {
        return;
    }
    capture(path);
    for dep in static_imports(path, &mut HashMap::new()) {
        capture(&dep);
    }
}

pub fn finish() -> Option<Fingerprints> {
    ACTIVE.with(|active| active.borrow_mut().take())
}

pub fn record(
    root: &Path,
    files: &[PathBuf],
    results: &[FileResult],
    partial: bool,
    graph_failed: bool,
) {
    if !results.iter().any(|result| result.dependencies.is_some()) {
        return;
    }
    let mut history = load(root);
    let mut seen = std::collections::HashSet::new();
    for result in results {
        // (a file of several projects: a later one does not replace the failure of another)
        let is_first = files.get(result.idx).is_some_and(|file| seen.insert(file));
        update_record(
            &mut history,
            files,
            result,
            partial || !is_first,
            graph_failed,
        );
    }
    write_history(root, &history);
}

pub(crate) fn mentions_only(source: &str) -> bool {
    source.contains(".only(") || source.contains(".only.")
}

/// The entries `--since-last-run` compares: without the ones only `--deps-json` reads.
fn compared(deps: &Fingerprints) -> Fingerprints {
    let entries = deps.iter();
    entries
        .filter(|(key, _)| !key.starts_with(crate::deps_json::MARK))
        .map(|(key, state)| (key.clone(), state.clone()))
        .collect()
}

fn update_record(
    history: &mut History,
    files: &[PathBuf],
    result: &FileResult,
    partial: bool,
    graph_failed: bool,
) {
    let (Some(file), Some(deps)) = (files.get(result.idx), &result.dependencies) else {
        return;
    };
    let deps = &compared(deps);
    let key = key(file);
    if graph_failed {
        history.insert(
            key,
            json!({"schema": SCHEMA, "failed": true, "dependencies": deps}),
        );
        return;
    }
    let only = std::fs::read_to_string(file).is_ok_and(|source| mentions_only(&source));
    let failed = result.failed_file || !result.unhandled_errors.is_empty();
    if partial || only {
        if let Some(previous) = history.get_mut(&key) {
            merge_partial(previous, deps, failed);
        }
    } else {
        history.insert(
            key,
            json!({"schema": SCHEMA, "failed": failed, "dependencies": deps}),
        );
    }
}

fn merge_partial(previous: &mut Value, deps: &Fingerprints, failed: bool) {
    if let Some(old) = previous
        .get_mut("dependencies")
        .and_then(Value::as_object_mut)
    {
        for (path, hash) in deps {
            old.entry(path).or_insert_with(|| json!(hash));
        }
    }
    if failed {
        previous["failed"] = json!(true);
    }
}

fn write_history(root: &Path, history: &History) {
    let path = cache_path(root);
    if let Some(parent) = path.parent() {
        if std::fs::create_dir_all(parent).is_err() {
            return;
        }
    }
    if let Ok(data) = serde_json::to_vec(&history) {
        let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
        if std::fs::write(&temporary, data).is_ok() {
            let _ = std::fs::rename(&temporary, &path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_failed_unrecorded_and_changed_dependencies() {
        let root = std::env::temp_dir().join(format!("turbo-test-history-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("a.test.js");
        let dep = root.join("dep.js");
        std::fs::write(&file, "test").unwrap();
        std::fs::write(&dep, "original").unwrap();
        let mut history = History::new();
        assert!(changed(&history, &file));
        let deps = json!({key(&file): fingerprint(&file), key(&dep): fingerprint(&dep)});
        history.insert(
            key(&file),
            json!({"schema": SCHEMA, "failed": false, "dependencies": deps}),
        );
        assert!(!changed(&history, &file));
        history.get_mut(&key(&file)).unwrap()["schema"] = Value::Null;
        assert!(changed(&history, &file));
        history.get_mut(&key(&file)).unwrap()["schema"] = json!(SCHEMA);
        history.get_mut(&key(&file)).unwrap()["failed"] = json!(true);
        assert!(changed(&history, &file));
        history.get_mut(&key(&file)).unwrap()["failed"] = json!(false);
        std::fs::remove_file(&dep).unwrap();
        assert!(changed(&history, &file));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn resolution_input_snapshots_replay_nested_and_keep_earliest_values() {
        ACTIVE.with(|active| *active.borrow_mut() = Some(Fingerprints::new()));
        let (_, outer) = collect_resolution_inputs(|| {
            capture_resolution_value("first".into(), || "original".into());
            let (_, inner) = collect_resolution_inputs(|| {
                capture_resolution_value("second".into(), || "nested".into());
            });
            let inner = inner.unwrap();
            assert_eq!(inner["second"], "nested");
            replay_resolution_inputs(&inner);
            capture_resolution_value("first".into(), || "later".into());
        });
        let recorded = finish().unwrap();
        assert_eq!(recorded["first"], "original");
        assert_eq!(recorded["second"], "nested");
        let outer = outer.unwrap();
        ACTIVE.with(|active| *active.borrow_mut() = Some(Fingerprints::new()));
        replay_resolution_inputs(&outer);
        assert_eq!(finish().unwrap(), recorded);
    }

    #[test]
    fn resolution_recording_is_inert_when_disabled() {
        finish();
        let (value, inputs) = collect_resolution_inputs(|| 42);
        assert_eq!(value, 42);
        assert!(inputs.is_none());
        capture_resolution_input(Path::new("missing-resolution-input"));
        assert!(finish().is_none());
    }

    #[test]
    fn negative_resolution_probes_distinguish_directories_files_and_missing_paths() {
        let root =
            std::env::temp_dir().join(format!("turbo-history-candidate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let candidate = format!("{CANDIDATE}{}", root.to_string_lossy());
        assert_eq!(
            fingerprint_state(Path::new(&candidate)).as_deref(),
            Some("directory")
        );
        std::fs::remove_dir(&root).unwrap();
        std::fs::write(&root, "content").unwrap();
        assert_eq!(
            fingerprint_state(Path::new(&candidate)).as_deref(),
            Some("file")
        );
        std::fs::remove_file(root).unwrap();
        assert_eq!(
            fingerprint_state(Path::new(&candidate)).as_deref(),
            Some(MISSING)
        );
    }

    #[test]
    fn resolution_capture_unwinds_without_retaining_a_collector() {
        ACTIVE.with(|active| *active.borrow_mut() = Some(Fingerprints::new()));
        let result = std::panic::catch_unwind(|| {
            collect_resolution_inputs(|| {
                panic!("resolver failed");
            });
        });
        assert!(result.is_err());
        assert!(RESOLUTION_INPUTS.with(|stack| stack.borrow().is_empty()));
        finish();
    }
    #[test]
    fn unhandled_run_errors_are_not_successful_history_for_full_or_partial_runs() {
        let file = PathBuf::from("/project/unhandled.test.js");
        let files = vec![file.clone()];
        let mut result = crate::cli::file_result(
            0,
            &file,
            Ok(crate::runner::TestReport {
                passed: 1,
                unhandled_errors: vec!["detached rejection".into()],
                ..Default::default()
            }),
            0.0,
        );
        result.dependencies = Some(Fingerprints::new());
        assert!(!result.failed_file);
        for partial in [false, true] {
            let mut history = History::new();
            history.insert(
                key(&file),
                json!({"schema":SCHEMA,"failed":false,"dependencies":{}}),
            );
            update_record(&mut history, &files, &result, partial, false);
            assert_eq!(history[&key(&file)]["failed"], true);
        }
    }

    #[test]
    fn absent_or_unusable_dependencies_always_select_the_test() {
        let root =
            std::env::temp_dir().join(format!("turbo-history-unusable-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("a.test.js");
        std::fs::write(&file, "test").unwrap();
        let mut history = History::new();
        history.insert(key(&file), json!({"schema":SCHEMA,"failed":false}));
        assert!(changed(&history, &file));
        assert_eq!(fingerprint_state(&root), None);
        // ENOTDIR can be NotFound on Windows; NUL is invalid on every target.
        let blocked = file.join("child\0");
        assert_eq!(resolution_state(&blocked), None);
        assert_eq!(candidate_state(&blocked), None);
        assert_eq!(
            resolution_state(&root.join("missing")).as_deref(),
            Some(MISSING)
        );
        let resolution = format!("{RESOLUTION}{}", root.join("missing").display());
        assert_eq!(
            fingerprint_state(Path::new(&resolution)).as_deref(),
            Some(MISSING)
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn resolution_candidate_kind_tracks_non_file_inputs() {
        let root =
            std::env::temp_dir().join(format!("turbo-history-socket-{}", std::process::id()));
        let _ = std::fs::remove_file(&root);
        let socket = std::os::unix::net::UnixListener::bind(&root).unwrap();
        assert_eq!(candidate_state(&root).as_deref(), Some("other"));
        drop(socket);
        std::fs::remove_file(root).unwrap();
    }

    #[test]
    fn disabled_recording_does_not_collect_project_or_resolver_inputs() {
        finish();
        capture_resolution_candidate(Path::new("missing-candidate"));
        capture_project_inputs(Path::new("/project"));
        capture_with_imports(Path::new("missing.test.js"));
        assert!(finish().is_none());
    }

    #[test]
    fn partial_history_keeps_old_hashes_and_adds_new_dependencies() {
        let mut record = json!({"schema":SCHEMA,"failed":false,"dependencies":{"old":"first"}});
        let deps = Fingerprints::from([
            ("old".into(), "later".into()),
            ("new".into(), "value".into()),
        ]);
        merge_partial(&mut record, &deps, false);
        assert_eq!(record["dependencies"], json!({"old":"first","new":"value"}));
        assert_eq!(record["failed"], false);
    }

    #[test]
    fn invalid_result_index_cannot_replace_existing_history() {
        let path = PathBuf::from("/project/invalid.test.js");
        let mut result = crate::cli::file_result(1, &path, Ok(Default::default()), 0.0);
        result.dependencies = Some(Fingerprints::new());
        let mut history = History::new();
        update_record(&mut history, &[path], &result, false, false);
        assert!(history.is_empty());
    }

    #[test]
    fn history_write_failure_preserves_a_non_directory_root() {
        let root =
            std::env::temp_dir().join(format!("turbo-history-blocked-{}", std::process::id()));
        std::fs::write(&root, "do not replace").unwrap();
        write_history(&root, &History::new());
        assert_eq!(std::fs::read_to_string(&root).unwrap(), "do not replace");
        std::fs::remove_file(root).unwrap();
    }
}
