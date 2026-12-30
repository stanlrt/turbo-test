//! The `jos-test-run/2` run unit (J-OS E↔F interface): `TURBO_JOS_RUN=<dir>` makes the runner
//! write the run binding, test identities and outcomes, the Vite output for every app
//! module (with its source map and wrapper), V8-format coverage per test file, and a
//! completion marker. Counters run in a private copy. Both readers use the offsets of
//! the unmodified transform, including its original wrapper.
pub(crate) mod counters;
mod plan;
mod probes;
pub(crate) mod sites;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

pub const SCHEMA: &str = "jos-test-run/2";

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The run unit directory, when the run writes one.
pub fn dir() -> Option<&'static Path> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| std::env::var_os("TURBO_JOS_RUN").map(PathBuf::from))
        .as_deref()
}

pub fn enabled() -> bool {
    dir().is_some()
}

fn repo_root() -> &'static Path {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        std::env::var_os("TURBO_JOS_REPO_ROOT")
            .map(PathBuf::from)
            .or_else(|| {
                // the checkout: the nearest ancestor of the project root holding `.git`
                let root = crate::resolved_config::active().map(|r| r.root.clone())?;
                root.ancestors()
                    .find(|d| d.join(".git").exists())
                    .map(Path::to_path_buf)
            })
            .unwrap_or_default()
    })
    .as_path()
}

fn rel(path: &Path) -> String {
    let root = repo_root();
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn eligible(file: &str) -> bool {
    let abs = Path::new(file);
    let root = repo_root();
    (root.as_os_str().is_empty() || abs.starts_with(root)) && !file.contains('?') && abs.is_file()
}

pub(crate) struct Source {
    path: String,
    transformed_sha256: String,
}

pub(crate) struct SavedScripts(HashMap<i32, Arc<Source>>);

static SOURCES: OnceLock<Mutex<HashMap<String, Value>>> = OnceLock::new();
static EMPTY_SHAS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
static ARTEFACT_SHAS: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
static VITE_SOURCES: OnceLock<RwLock<HashMap<usize, Option<Arc<Source>>>>> = OnceLock::new();
static EVENTS: OnceLock<Mutex<Vec<Value>>> = OnceLock::new();
thread_local! {
    /// script id → source, for this worker's current isolate.
    static SCRIPTS: std::cell::RefCell<HashMap<i32, Arc<Source>>> = std::cell::RefCell::new(HashMap::new());
}

fn sources() -> &'static Mutex<HashMap<String, Value>> {
    SOURCES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn empty_shas() -> &'static Mutex<HashSet<String>> {
    EMPTY_SHAS.get_or_init(|| Mutex::new(HashSet::new()))
}

fn artefact_shas() -> &'static Mutex<HashMap<String, String>> {
    ARTEFACT_SHAS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn vite_sources() -> &'static RwLock<HashMap<usize, Option<Arc<Source>>>> {
    VITE_SOURCES.get_or_init(|| RwLock::new(HashMap::new()))
}

fn events() -> &'static Mutex<Vec<Value>> {
    EVENTS.get_or_init(|| Mutex::new(Vec::new()))
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

fn inline_map(code: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    let marker = "//# sourceMappingURL=data:application/json";
    let pos = code.rfind(marker)?;
    let data = code[pos + marker.len()..].lines().next()?;
    let (_, encoded) = data.split_once(";base64,")?;
    base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .ok()
}

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn write_file(path: &Path, bytes: &[u8]) {
    if path.exists() {
        return;
    }
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("tmp{}-{seq}", std::process::id()));
    std::fs::write(&tmp, bytes)
        .unwrap_or_else(|e| panic!("turbo-test: cannot write {}: {e}", path.display()));
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        if !path.exists() {
            panic!("turbo-test: cannot write {}: {e}", path.display());
        }
    }
}

fn write_artefact(dir: &Path, rel_name: &str, bytes: &[u8], sha: &str) {
    write_file(&dir.join(rel_name), bytes);
    artefact_shas()
        .lock()
        .unwrap()
        .insert(rel_name.to_string(), sha.to_string());
}

/// Fast path for cached Vite modules (`vite_modules::vite_compile_handle`): records global source
/// metadata + disk files only once across the whole process, and registers `script_id -> Source`
/// in this worker thread's `SCRIPTS` map.
pub(crate) fn record_vite_module(module: &crate::vite_host::InlinedModule, script_id: i32) {
    let Some(dir) = dir() else { return };
    if module.jos_recorded.load(Ordering::Acquire) {
        if let Some(Some(src)) = vite_sources().read().unwrap().get(&module.handle).cloned() {
            SCRIPTS.with(|s| {
                s.borrow_mut().insert(script_id, src);
            });
        }
        return;
    }

    let abs = Path::new(&module.file);
    if module.counters.is_none() && !eligible(&module.file) {
        vite_sources().write().unwrap().insert(module.handle, None);
        module.jos_recorded.store(true, Ordering::Release);
        return;
    }

    let path = rel(abs);
    let src = Arc::new(Source {
        path: path.clone(),
        transformed_sha256: module.transformed_sha256.clone(),
    });
    let key = format!("{path}\0{}", module.transformed_sha256);
    {
        let mut sources_map = sources().lock().unwrap();
        sources_map.entry(key).or_insert_with(|| {
            let code_str = match &module.counters {
                Some(plan) => &plan.source,
                None => &module.wrapped[module.prefix_len..module.wrapped.len() - 3],
            };
            let original = std::fs::read(abs).unwrap_or_default();
            if module.is_empty_code {
                empty_shas()
                    .lock()
                    .unwrap()
                    .insert(module.transformed_sha256.clone());
            }
            write_artefact(
                dir,
                &format!("sources/{}.js", module.transformed_sha256),
                code_str.as_bytes(),
                &module.transformed_sha256,
            );
            let map_sha256 = module.map_bytes.as_ref().map(|map| {
                let sha = hex(map);
                write_artefact(dir, &format!("sources/{sha}.map"), map, &sha);
                sha
            });
            let open = crate::vite_host::CODE_DEFINITION;
            let close = crate::vite_host::CODE_SUFFIX;
            json!({
                "t": "source",
                "path": path,
                "sha256": hex(&original),
                "transformed_sha256": module.transformed_sha256,
                "map_sha256": map_sha256,
                "wrapper": {
                    "prefix_utf16": utf16_len(open),
                    "prefix_lines": open.matches('\n').count(),
                    "suffix_utf16": utf16_len(close),
                },
                "kind": "module",
            })
        });
    }
    vite_sources()
        .write()
        .unwrap()
        .insert(module.handle, Some(Arc::clone(&src)));
    module.jos_recorded.store(true, Ordering::Release);
    SCRIPTS.with(|s| {
        s.borrow_mut().insert(script_id, src);
    });
}

/// A module V8 compiled: `compiled` is the exact script text, `open`/`close` the wrapper around
/// the transformed code (empty for unwrapped scripts).
pub fn record_script(abs: &Path, script_id: i32, compiled: &str, open: &str, close: &str) {
    record_script_mapped(abs, script_id, compiled, open, close, None);
}

/// [`record_script`] with the source map coverage reads for the module (`None`: the code's own
/// inline map, if any).
pub fn record_script_mapped(
    abs: &Path,
    script_id: i32,
    compiled: &str,
    open: &str,
    close: &str,
    map: Option<&[u8]>,
) {
    let Some(dir) = dir() else { return };
    let t_rec = crate::perf_profile::start();
    let root = repo_root();
    if !root.as_os_str().is_empty() && !abs.starts_with(root) {
        return;
    }
    if abs.to_string_lossy().contains('?') || !abs.is_file() {
        return;
    }
    let code = &compiled[open.len()..compiled.len() - close.len()];
    let transformed_sha256 = hex(code.as_bytes());
    let path = rel(abs);
    let src = Arc::new(Source {
        path: path.clone(),
        transformed_sha256: transformed_sha256.clone(),
    });
    SCRIPTS.with(|s| {
        s.borrow_mut().insert(script_id, Arc::clone(&src));
    });
    let key = format!("{path}\0{transformed_sha256}");
    let mut sources = sources().lock().unwrap();
    if sources.contains_key(&key) {
        crate::perf_profile::stop(t_rec, &crate::perf_profile::JOS_RECORD_SCRIPT, 0);
        crate::perf_profile::JOS_RECORD_SCRIPT_HIT.inc();
        return;
    }
    if code.trim().is_empty() {
        empty_shas()
            .lock()
            .unwrap()
            .insert(transformed_sha256.clone());
    }
    let original = std::fs::read(abs).unwrap_or_default();
    write_artefact(
        dir,
        &format!("sources/{transformed_sha256}.js"),
        code.as_bytes(),
        &transformed_sha256,
    );
    let map_sha256 = map
        .map(<[u8]>::to_vec)
        .or_else(|| inline_map(code))
        .map(|map| {
            let sha = hex(&map);
            write_artefact(dir, &format!("sources/{sha}.map"), &map, &sha);
            sha
        });
    sources.insert(
        key,
        json!({
            "t": "source",
            "path": path,
            "sha256": hex(&original),
            "transformed_sha256": transformed_sha256,
            "map_sha256": map_sha256,
            "wrapper": {
                "prefix_utf16": utf16_len(open),
                "prefix_lines": open.matches('\n').count(),
                "suffix_utf16": utf16_len(close),
            },
            "kind": "module",
        }),
    );
    crate::perf_profile::stop(
        t_rec,
        &crate::perf_profile::JOS_RECORD_SCRIPT,
        code.len() as u64,
    );
}

/// Forget this worker's script ids (its isolate is gone).
pub fn reset_scripts() {
    SCRIPTS.with(|s| s.borrow_mut().clear());
}

/// Swap out this worker's script map while a fresh retry runs in another isolate.
pub(crate) fn take_scripts() -> SavedScripts {
    SavedScripts(SCRIPTS.with(|s| std::mem::take(&mut *s.borrow_mut())))
}

pub(crate) fn restore_scripts(saved: SavedScripts) {
    SCRIPTS.with(|s| *s.borrow_mut() = saved.0);
}

static COVERAGE_SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

// Fast byte-level scanner for `Profiler.takePreciseCoverage` JSON: scans each `{...}` entry in
// `"result":{"result":[...]}` without allocating `Value` trees for `node_modules` / framework
// scripts whose `scriptId` is absent from `SCRIPTS`. Falls back to full `Value` parse if needed.
fn skip_json_string(bytes: &[u8], mut i: usize) -> Option<usize> {
    if bytes.get(i) != Some(&b'"') {
        return None;
    }
    i += 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return Some(i + 1),
            _ => i += 1,
        }
    }
    None
}

fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

fn skip_json_value(bytes: &[u8], mut i: usize) -> Option<usize> {
    i = skip_ws(bytes, i);
    match *bytes.get(i)? {
        b'"' => skip_json_string(bytes, i),
        b'{' | b'[' => {
            let mut depth = 0usize;
            while i < bytes.len() {
                match bytes[i] {
                    b'"' => i = skip_json_string(bytes, i)?,
                    b'{' | b'[' => {
                        depth += 1;
                        i += 1;
                    }
                    b'}' | b']' => {
                        depth -= 1;
                        i += 1;
                        if depth == 0 {
                            return Some(i);
                        }
                    }
                    _ => i += 1,
                }
            }
            None
        }
        _ => {
            while i < bytes.len()
                && !matches!(bytes[i], b',' | b'}' | b']' | b' ' | b'\t' | b'\n' | b'\r')
            {
                i += 1;
            }
            Some(i)
        }
    }
}

fn extract_top_level_script_id(obj: &str) -> Option<i32> {
    let bytes = obj.as_bytes();
    let mut i = skip_ws(bytes, 0);
    if bytes.get(i) != Some(&b'{') {
        return None;
    }
    i += 1;
    loop {
        i = skip_ws(bytes, i);
        if bytes.get(i) == Some(&b'}') {
            return None;
        }
        let key_end = skip_json_string(bytes, i)?;
        let key = &obj[i + 1..key_end - 1];
        i = skip_ws(bytes, key_end);
        if bytes.get(i) != Some(&b':') {
            return None;
        }
        i = skip_ws(bytes, i + 1);
        if key == "scriptId" && bytes.get(i) == Some(&b'"') {
            let val_end = skip_json_string(bytes, i)?;
            return obj[i + 1..val_end - 1].parse().ok();
        }
        i = skip_json_value(bytes, i)?;
        i = skip_ws(bytes, i);
        if bytes.get(i) == Some(&b',') {
            i += 1;
        }
    }
}

fn extract_script_fields(obj: &str) -> Option<(i32, &str, &str)> {
    let bytes = obj.as_bytes();
    let mut i = skip_ws(bytes, 0);
    if bytes.get(i) != Some(&b'{') {
        return None;
    }
    i += 1;
    let mut script_id: Option<i32> = None;
    let mut url_raw: Option<&str> = None;
    let mut functions_raw: Option<&str> = None;
    loop {
        i = skip_ws(bytes, i);
        if bytes.get(i) == Some(&b'}') {
            return Some((script_id?, url_raw?, functions_raw?));
        }
        let key_end = skip_json_string(bytes, i)?;
        let key = &obj[i + 1..key_end - 1];
        i = skip_ws(bytes, key_end);
        if bytes.get(i) != Some(&b':') {
            return None;
        }
        i = skip_ws(bytes, i + 1);
        let val_end = skip_json_value(bytes, i)?;
        let val = &obj[i..val_end];
        match key {
            "scriptId" if bytes.get(i) == Some(&b'"') => {
                script_id = obj[i + 1..val_end - 1].parse().ok();
            }
            "url" => url_raw = Some(val),
            "functions" => functions_raw = Some(val),
            _ => {}
        }
        if let (Some(sid), Some(url), Some(fns)) = (script_id, url_raw, functions_raw) {
            return Some((sid, url, fns));
        }
        i = skip_ws(bytes, val_end);
        if bytes.get(i) == Some(&b',') {
            i += 1;
        }
    }
}

fn find_inner_result_array_start(json_text: &str) -> Option<usize> {
    let bytes = json_text.as_bytes();
    let mut i = skip_ws(bytes, 0);
    if bytes.get(i) != Some(&b'{') {
        return None;
    }
    i += 1;
    loop {
        i = skip_ws(bytes, i);
        if bytes.get(i) == Some(&b'}') {
            return None;
        }
        let key_end = skip_json_string(bytes, i)?;
        let key = &json_text[i + 1..key_end - 1];
        i = skip_ws(bytes, key_end);
        if bytes.get(i) != Some(&b':') {
            return None;
        }
        i = skip_ws(bytes, i + 1);
        if key == "result" && bytes.get(i) == Some(&b'{') {
            i += 1;
            loop {
                i = skip_ws(bytes, i);
                if bytes.get(i) == Some(&b'}') {
                    return None;
                }
                let ik_end = skip_json_string(bytes, i)?;
                let ik = &json_text[i + 1..ik_end - 1];
                i = skip_ws(bytes, ik_end);
                if bytes.get(i) != Some(&b':') {
                    return None;
                }
                i = skip_ws(bytes, i + 1);
                if ik == "result" && bytes.get(i) == Some(&b'[') {
                    return Some(i + 1);
                }
                i = skip_json_value(bytes, i)?;
                i = skip_ws(bytes, i);
                if bytes.get(i) == Some(&b',') {
                    i += 1;
                }
            }
        }
        i = skip_json_value(bytes, i)?;
        i = skip_ws(bytes, i);
        if bytes.get(i) == Some(&b',') {
            i += 1;
        }
    }
}

fn push_json_str(buf: &mut Vec<u8>, s: &str) {
    serde_json::to_writer(buf, s).unwrap();
}

fn coverage_start(seq: usize, file_rel: &str, project: &str, environment: &str) -> Vec<u8> {
    let mut buf = Vec::with_capacity(8192);
    buf.extend_from_slice(b"{\"seq\":");
    buf.extend_from_slice(seq.to_string().as_bytes());
    buf.extend_from_slice(b",\"file\":");
    push_json_str(&mut buf, file_rel);
    buf.extend_from_slice(b",\"project\":");
    push_json_str(&mut buf, project);
    buf.extend_from_slice(b",\"environment\":");
    push_json_str(&mut buf, environment);
    buf.extend_from_slice(b",\"scripts\":[");
    buf
}

/// Fast raw-slice serialization of `coverage/{seq}.json`: skips `node_modules`/internal scripts via
/// `SCRIPTS` lookup and splices matched `"url"` and `"functions"` JSON slices directly with zero
/// `serde_json::Value` allocations. Returns `None` only on unexpected outer JSON shape.
fn filter_coverage_bytes(
    json_text: &str,
    scripts_map: &HashMap<i32, Arc<Source>>,
    seq: usize,
    file_rel: &str,
    project: &str,
    environment: &str,
) -> Option<Vec<u8>> {
    let mut i = find_inner_result_array_start(json_text)?;
    let bytes = json_text.as_bytes();
    let mut buf = coverage_start(seq, file_rel, project, environment);
    let mut first = true;
    loop {
        i = skip_ws(bytes, i);
        if bytes.get(i) == Some(&b']') {
            buf.extend_from_slice(b"]}");
            return Some(buf);
        }
        let end = skip_json_value(bytes, i)?;
        let entry_str = &json_text[i..end];
        if let Some(id) = extract_top_level_script_id(entry_str) {
            if let Some(source) = scripts_map.get(&id) {
                if let Some((sid, url_raw, functions_raw)) = extract_script_fields(entry_str) {
                    if !first {
                        buf.push(b',');
                    }
                    first = false;
                    buf.extend_from_slice(b"{\"script_id\":");
                    push_json_str(&mut buf, &sid.to_string());
                    buf.extend_from_slice(b",\"url\":");
                    buf.extend_from_slice(url_raw.as_bytes());
                    buf.extend_from_slice(b",\"path\":");
                    push_json_str(&mut buf, &source.path);
                    buf.extend_from_slice(b",\"transformed_sha256\":");
                    push_json_str(&mut buf, &source.transformed_sha256);
                    buf.extend_from_slice(b",\"functions\":");
                    buf.extend_from_slice(functions_raw.as_bytes());
                    buf.push(b'}');
                } else {
                    return None;
                }
            }
        }
        i = skip_ws(bytes, end);
        if bytes.get(i) == Some(&b',') {
            i += 1;
        }
    }
}

/// Raw `Profiler.takePreciseCoverage` result for one test file: keep the app scripts this
/// worker compiled, with their path and transformed hash.
pub fn record_coverage(file: &Path, json_text: &str) {
    write_coverage(file, Some(json_text), |_| {});
}

fn write_coverage(file: &Path, raw: Option<&str>, append: impl FnOnce(&mut Vec<u8>)) {
    let Some(dir) = dir() else { return };
    let t_cov = crate::perf_profile::start();
    let seq = COVERAGE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let file_rel = rel(file);
    let (project, environment) = file_identity(file);
    let mut bytes = match raw {
        None => coverage_start(seq, &file_rel, &project, &environment),
        Some(json_text) => {
            let mut bytes = inspector_bytes(json_text, seq, &file_rel, &project, &environment);
            // Reopen the scripts array to add modules measured by source counters.
            bytes.truncate(bytes.len() - 2);
            bytes
        }
    };
    append(&mut bytes);
    bytes.extend_from_slice(b"]}");
    let cov_sha = hex(&bytes);
    let name = format!("coverage/{seq}.json");
    write_artefact(dir, &name, &bytes, &cov_sha);
    events().lock().unwrap().push(json!({
        "t": "coverage", "seq": seq, "path": name, "sha256": cov_sha,
    }));
    crate::perf_profile::stop(
        t_cov,
        &crate::perf_profile::JOS_RECORD_COV,
        (raw.map_or(0, str::len) + bytes.len()) as u64,
    );
}

fn inspector_bytes(
    json_text: &str,
    seq: usize,
    file_rel: &str,
    project: &str,
    environment: &str,
) -> Vec<u8> {
    SCRIPTS
        .with(|s| {
            let s = s.borrow();
            filter_coverage_bytes(json_text, &s, seq, file_rel, project, environment)
        })
        .unwrap_or_else(|| {
            let scripts: Vec<Value> = SCRIPTS.with(|s| {
                let s = s.borrow();
                let parsed: Value = serde_json::from_str(json_text).unwrap_or(Value::Null);
                let result = parsed["result"]["result"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                result
                    .into_iter()
                    .filter_map(|mut script| {
                        let id: i32 = script["scriptId"].as_str()?.parse().ok()?;
                        let source = s.get(&id)?;
                        let functions = script["functions"].take();
                        Some(json!({
                            "script_id": id.to_string(),
                            "url": script["url"],
                            "path": source.path,
                            "transformed_sha256": source.transformed_sha256,
                            "functions": functions,
                        }))
                    })
                    .collect()
            });
            let mut bytes = coverage_start(seq, file_rel, project, environment);
            for (i, script) in scripts.iter().enumerate() {
                if i != 0 {
                    bytes.push(b',');
                }
                serde_json::to_writer(&mut bytes, script).unwrap();
            }
            bytes.extend_from_slice(b"]}");
            bytes
        })
}

fn file_identity(file: &Path) -> (String, String) {
    if let Some(resolved) = crate::resolved_config::active() {
        if let Some(project) = resolved.project_of(file) {
            let env = resolved
                .file_env_of(file)
                .unwrap_or_else(|| project.environment.clone());
            return (project.name.clone(), env);
        }
        return (String::new(), String::new());
    }
    match crate::resolved_config::project_for(file) {
        Some(project) => {
            let source = std::fs::read_to_string(file).unwrap_or_default();
            (
                project.name.clone(),
                crate::resolved_config::file_environment(project, &source),
            )
        }
        None => (String::new(), String::new()),
    }
}

/// Create the unit and write `run.json`. Called once, before any file runs.
pub fn begin(files: &[PathBuf], shard: Option<(usize, usize)>) {
    let Some(dir) = dir() else { return };
    for stale in [
        "DONE",
        "DONE.tmp",
        "events.jsonl",
        "events.jsonl.tmp",
        "run.json",
    ] {
        let _ = std::fs::remove_file(dir.join(stale));
    }
    for sub in ["sources", "coverage"] {
        let path = dir.join(sub);
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path)
            .unwrap_or_else(|e| panic!("turbo-test: cannot create {}: {e}", dir.display()));
    }
    let binary = std::env::current_exe()
        .ok()
        .and_then(|p| std::fs::read(p).ok())
        .map(|b| hex(&b))
        .unwrap_or_default();
    let resolved = std::env::var_os("TURBO_RESOLVED_CONFIG")
        .and_then(|p| std::fs::read(p).ok())
        .unwrap_or_default();
    let mut inputs: Vec<(String, String)> = files
        .iter()
        .map(|f| (rel(f), hex(&std::fs::read(f).unwrap_or_default())))
        .collect();
    inputs.sort();
    let mut digest = Sha256::new();
    digest.update(&resolved);
    for (path, sha) in &inputs {
        digest.update(format!("{path}\0{sha}\n"));
    }
    let inputs_digest: String = digest
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let config: Value = serde_json::from_slice(&resolved).unwrap_or(Value::Null);
    let (index, total) = shard.unwrap_or((1, 1));
    let run = json!({
        "schema": SCHEMA,
        "package": package_name(),
        "package_dir": rel(&std::env::current_dir().unwrap_or_default()),
        "runner": {
            "name": "turbo-test",
            "version": env!("CARGO_PKG_VERSION"),
            "build_id": env!("TT_BUILD_ID"),
            "binary_sha256": binary,
        },
        "runtime_digest": hex(format!("{}\0{binary}", env!("TT_BUILD_ID")).as_bytes()),
        "inputs_digest": inputs_digest,
        "config": config,
        "shard": { "index": index, "total": total },
        "attempt": std::env::var("TURBO_JOS_ATTEMPT").ok().and_then(|a| a.parse::<u64>().ok()).unwrap_or(1),
        "turbo_hash": std::env::var("TURBO_HASH").ok(),
        "git_sha": std::env::var("TURBO_JOS_GIT_SHA").ok(),
        "coverage": { "enabled": true, "provider": if counters::enabled() { "v8-counters" } else { "v8-raw" } },
    });
    write_file(
        &dir.join("run.json"),
        &serde_json::to_vec_pretty(&run).unwrap(),
    );
}

/// The package under test: `TURBO_JOS_PACKAGE`, else the `name` of the package.json in the
/// working directory (where turbo runs a package's test task).
fn package_name() -> String {
    if let Ok(name) = std::env::var("TURBO_JOS_PACKAGE") {
        return name;
    }
    std::fs::read_to_string("package.json")
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|json| json["name"].as_str().map(String::from))
        .unwrap_or_default()
}

/// `source` records with `kind: "uncovered"`: every coverage.include file not already loaded by
/// tests, as the Vite host transforms it for Vitest's uncovered-file pass.
fn uncovered_records(dir: &Path, loaded_paths: &[String]) -> Vec<Value> {
    if !crate::vite_modules::enabled() {
        return Vec::new();
    }
    let req = json!({ "op": "uncovered", "loaded": loaded_paths }).to_string();
    let reply = crate::vite_host::request(&req)
        .unwrap_or_else(|e| panic!("turbo-test: uncovered files: {e}"));
    let reply: Value = serde_json::from_str(&reply).expect("uncovered reply");
    if let Some(error) = reply.get("error") {
        panic!("turbo-test: uncovered files: {error}");
    }
    let mut records = Vec::new();
    for file in reply["files"].as_array().into_iter().flatten() {
        let abs = PathBuf::from(file["file"].as_str().unwrap_or_default());
        if let Some(error) = file.get("error") {
            panic!(
                "turbo-test: cannot transform uncovered file {}: {error}",
                abs.display()
            );
        }
        let code = file["code"].as_str().unwrap_or_default();
        let transformed_sha256 = hex(code.as_bytes());
        write_artefact(
            dir,
            &format!("sources/{transformed_sha256}.js"),
            code.as_bytes(),
            &transformed_sha256,
        );
        let map_sha256 = file["map"].as_object().map(|_| {
            let bytes = serde_json::to_vec(&file["map"]).unwrap();
            let sha = hex(&bytes);
            write_artefact(dir, &format!("sources/{sha}.map"), &bytes, &sha);
            sha
        });
        records.push(json!({
            "t": "source",
            "path": rel(&abs),
            "sha256": hex(&std::fs::read(&abs).unwrap_or_default()),
            "transformed_sha256": transformed_sha256,
            "map_sha256": map_sha256,
            "wrapper": { "prefix_utf16": 0, "prefix_lines": 0, "suffix_utf16": 0 },
            "kind": "uncovered",
            "project": file["project"],
            "environment": file["environment"],
        }));
    }
    records
}

fn outcome(status: &str, fails: bool) -> &'static str {
    match status {
        "passed" if fails => "expected_fail",
        "passed" => "passed",
        "failed" => "failed",
        "todo" => "todo",
        _ => "skipped",
    }
}

/// Write `events.jsonl` from the run's JSON report and the recorded sources/coverage, then `DONE`.
pub fn finish(json_report: &str, exit_code: i32, wall_ns: u128) {
    let Some(dir) = dir() else { return };
    let t_fin = crate::perf_profile::start();
    let report: Value = serde_json::from_str(json_report).unwrap_or(Value::Null);
    let package = package_name();
    let root = repo_root();
    let mut lines: Vec<Value> = sources().lock().unwrap().values().cloned().collect();
    lines.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    let empty_set = empty_shas().lock().unwrap();
    let loaded_paths: Vec<String> = lines
        .iter()
        .filter(|v| {
            // Keep type-only / whitespace-only modules out of `loaded` so the uncovered pass
            // emits a zero-wrapper record for `jos-coverage` completeness.
            v["transformed_sha256"]
                .as_str()
                .is_some_and(|sha| !empty_set.contains(sha))
        })
        .filter_map(|v| v["path"].as_str())
        .map(|p| root.join(p).to_string_lossy().replace('\\', "/"))
        .collect();
    drop(empty_set);
    lines.extend(uncovered_records(dir, &loaded_paths));
    let mut counts: HashMap<&str, u64> = HashMap::new();
    let files = report["testResults"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for file in &files {
        let abs = PathBuf::from(file["name"].as_str().unwrap_or_default());
        let (project, environment) = file_identity(&abs);
        let path = rel(&abs);
        lines.push(json!({ "t": "file_start", "file": path, "project": project, "environment": environment }));
        let mut seen: HashMap<String, u64> = HashMap::new();
        for test in file["assertionResults"].as_array().into_iter().flatten() {
            let mut name_path: Vec<Value> = test["ancestorTitles"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            name_path.push(test["title"].clone());
            let key = serde_json::to_string(&name_path).unwrap();
            let occurrence = *seen.get(&key).unwrap_or(&0);
            seen.insert(key, occurrence + 1);
            let fails = test["meta"]["fails"].as_bool() == Some(true);
            let outcome = outcome(test["status"].as_str().unwrap_or_default(), fails);
            *counts.entry(outcome).or_default() += 1;
            let id = hex(format!(
                "{package}\0{project}\0{path}\0{}\0{occurrence}",
                name_path
                    .iter()
                    .map(|v| v.as_str().unwrap_or_default())
                    .collect::<Vec<_>>()
                    .join("\0")
            )
            .as_bytes());
            let failures: Vec<Value> = test["failureMessages"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|m| json!({ "kind": "error", "message": m, "stack_raw": m }))
                .collect();
            lines.push(json!({
                "t": "test", "id": id, "package": package, "file": path, "project": project,
                "name_path": name_path, "occurrence": occurrence, "outcome": outcome,
                "duration_ns": (test["duration"].as_f64().unwrap_or(0.0) * 1e6) as u64,
                "failures": failures, "location": test.get("location").cloned().unwrap_or(Value::Null),
            }));
        }
        let message = file["message"].as_str().unwrap_or_default();
        let file_failures: Vec<Value> = if message.is_empty() {
            Vec::new()
        } else {
            vec![json!({ "kind": "import", "message": message, "stack_raw": message })]
        };
        lines.push(json!({
            "t": "file_end", "file": path, "project": project,
            "outcome": file["status"], "failures": file_failures,
            "duration_ns": ((file["endTime"].as_f64().unwrap_or(0.0) - file["startTime"].as_f64().unwrap_or(0.0)) * 1e6) as u64,
        }));
    }
    lines.extend(events().lock().unwrap().iter().cloned());
    let mut text = String::new();
    for line in &lines {
        text.push_str(&serde_json::to_string(line).unwrap());
        text.push('\n');
    }
    let events_tmp = dir.join("events.jsonl.tmp");
    std::fs::write(&events_tmp, &text)
        .and_then(|()| std::fs::rename(&events_tmp, dir.join("events.jsonl")))
        .unwrap_or_else(|e| panic!("turbo-test: cannot write events.jsonl: {e}"));
    let mut artefacts: Vec<String> = Vec::new();
    let known_shas = artefact_shas().lock().unwrap();
    for sub in ["coverage", "sources"] {
        for entry in std::fs::read_dir(dir.join(sub))
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = format!("{sub}/{}", entry.file_name().to_string_lossy());
            let sha = known_shas
                .get(&name)
                .cloned()
                .unwrap_or_else(|| hex(&std::fs::read(entry.path()).unwrap_or_default()));
            artefacts.push(format!("{name}\0{sha}"));
        }
    }
    drop(known_shas);
    artefacts.sort();
    let done = json!({
        "schema": SCHEMA,
        "events_sha256": hex(text.as_bytes()),
        "events": lines.len(),
        "files": files.len(),
        "tests": {
            "passed": counts.get("passed").copied().unwrap_or(0),
            "failed": counts.get("failed").copied().unwrap_or(0),
            "skipped": counts.get("skipped").copied().unwrap_or(0),
            "todo": counts.get("todo").copied().unwrap_or(0),
            "expected_fail": counts.get("expected_fail").copied().unwrap_or(0),
        },
        "coverage_sha256": hex(artefacts.join("\n").as_bytes()),
        "exit_code": exit_code,
        "wall_ns": wall_ns as u64,
    });
    let tmp = dir.join("DONE.tmp");
    let mut f = std::fs::File::create(&tmp).expect("DONE.tmp");
    f.write_all(&serde_json::to_vec_pretty(&done).unwrap())
        .expect("DONE");
    drop(f);
    std::fs::rename(tmp, dir.join("DONE")).expect("DONE rename");
    crate::perf_profile::stop(t_fin, &crate::perf_profile::JOS_FINISH, text.len() as u64);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_coverage_bytes_splices_only_recorded_scripts_without_value_tree() {
        let mut scripts = HashMap::new();
        scripts.insert(
            42,
            Arc::new(Source {
                path: "src/app.ts".into(),
                transformed_sha256: "deadbeef".into(),
            }),
        );
        let raw = r#"{"id":2,"result":{"result":[{"scriptId":"10","url":"file:///repo/node_modules/x.js","functions":[{"functionName":"ignored","ranges":[{"startOffset":0,"endOffset":10,"count":1}],"isBlockCoverage":true}]},{"scriptId":"42","url":"file:///repo/src/app.ts","functions":[{"functionName":"f","ranges":[{"startOffset":0,"endOffset":5,"count":3}],"isBlockCoverage":true}]}]}}"#;
        let bytes =
            filter_coverage_bytes(raw, &scripts, 7, "src/app.test.ts", "proj", "node").unwrap();
        let parsed: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(parsed["seq"], 7);
        assert_eq!(parsed["file"], "src/app.test.ts");
        assert_eq!(parsed["project"], "proj");
        assert_eq!(parsed["environment"], "node");
        let list = parsed["scripts"].as_array().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["script_id"], "42");
        assert_eq!(list[0]["url"], "file:///repo/src/app.ts");
        assert_eq!(list[0]["path"], "src/app.ts");
        assert_eq!(list[0]["transformed_sha256"], "deadbeef");
        assert_eq!(list[0]["functions"][0]["functionName"], "f");
        assert!(filter_coverage_bytes("not json", &scripts, 0, "a", "p", "node").is_none());
    }
}
