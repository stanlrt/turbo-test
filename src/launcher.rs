//! CLI launcher — the front-end work that used to live in `cli.js` (the npm Node launcher),
//! ported to Rust so the binary is self-contained (no Node process needed to launch a run).
//!
//! Responsibilities (all formerly in cli.js):
//!   - strip a leading `run`/`watch`/`dev` subcommand (vitest dispatch token);
//!   - consume launcher-only flags (`-c/--config`, `--root/--dir`, `--environment`,
//!     `--changed [since]`, `--isolate/--no-isolate`, `--globals/--no-globals`,
//!     `--passWithNoTests`) and turn them into env vars / discovery options;
//!   - default test-file discovery (vitest-style) honoring a vitest/vite config's
//!     test-level `include`/`exclude` globs;
//!   - inject the vitest `coverage` block's thresholds/include/exclude when `--coverage*` is on
//!     and the user didn't pass them explicitly (flags win);
//!   - `--changed [since]` git filter;
//!   - prune file args that no longer exist.
//!
//! `prepare()` returns the effective argument vector — the runner-side flags it did NOT consume,
//! followed by the resolved absolute test-file paths — which `cli::parse_args`' flag loop
//! then parses unchanged. It may `std::process::exit` directly for the terminal cases
//! (`--passWithNoTests`, no files found, `--changed` with nothing changed), exactly as cli.js did.

#[path = "ask_vitest.rs"]
mod ask_vitest;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::config_text::{texts, DEFAULT_EXCLUDE, DEFAULT_INCLUDE};
use crate::glob_pattern::matches as glob_matches;

/// The config files vitest 4 resolves, in its order (`configFiles` in vitest's constants:
/// `vitest.config` then `vite.config`, each with `.ts .mts .cts .js .mjs .cjs`). Every config
/// lookup (discovery, setupFiles, isolate, the project kind) uses this list.
pub const VITEST_CONFIG_FILES: [&str; 12] = [
    "vitest.config.ts",
    "vitest.config.mts",
    "vitest.config.cts",
    "vitest.config.js",
    "vitest.config.mjs",
    "vitest.config.cjs",
    "vite.config.ts",
    "vite.config.mts",
    "vite.config.cts",
    "vite.config.js",
    "vite.config.mjs",
    "vite.config.cjs",
];

/// Runner flags that take a following value (so a file arg isn't mistaken for the value, and the
/// value isn't mistaken for a file). Mirrors the value-flag set cli.js forwarded with their arg.
/// `cli::parse_args` also accepts each `--` one in its inline `--flag=value` form.
pub(crate) const VALUE_FLAGS: [&str; 27] = [
    "-j",
    "--compat",
    "--node-features",
    "--jobs",
    "--shard",
    "--reporter",
    "--reporters",
    "--outputFile",
    "--output-file",
    "-t",
    "--testNamePattern",
    "--tagsFilter",
    "--tags-filter",
    "--testTimeout",
    "--hookTimeout",
    "--maxConcurrency",
    "--retry",
    "--bail",
    "--maxWorkers",
    "--minWorkers",
    "--coverage-dir",
    "--coverage-thresholds",
    "--coverage-threshold",
    "--coverage-reporter",
    "--coverage-reporters",
    "--coverage-include",
    "--coverage-exclude",
];

/// `name` is a test file by vitest's default include: `*.{test,spec}.?(c|m)[jt]s?(x)`.
fn is_test_file(name: &str) -> bool {
    // strip the final extension, require it to be one of the known ones, then require the
    // remaining stem to end with `.test` or `.spec`.
    let exts = [
        "js", "ts", "jsx", "tsx", "cjs", "cts", "mjs", "mts", "cjsx", "ctsx", "mjsx", "mtsx",
    ];
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return false;
    };
    if !exts.contains(&ext) {
        return false;
    }
    stem.ends_with(".test") || stem.ends_with(".spec")
}

/// Recursive discovery walk: collect the files whose name `keep` accepts, not descending into the
/// directories `prune` accepts (symbolic links are not followed).
fn walk(
    dir: &Path,
    out: &mut Vec<PathBuf>,
    keep: &dyn Fn(&str) -> bool,
    prune: &dyn Fn(&Path) -> bool,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let full = entry.path();
        match entry.file_type() {
            Ok(ft) if ft.is_dir() && !prune(&full) => walk(&full, out, keep, prune),
            Ok(ft) if ft.is_file() && keep(&name) => out.push(full),
            _ => {}
        }
    }
}

/// Skip ASCII whitespace forward from `i`. Returns the new index.
pub(crate) fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

/// Find the array literal for `key` — `key` followed by optional ws, `:`, optional ws, `[ ... ]` —
/// and return the quoted string items inside it. Mirrors cli.js `arr(key)` (a loose string-scan,
/// not a real parse): `key` is matched as a substring, the FIRST such occurrence whose punctuation
/// lines up wins. Returns `None` when no such `key:[...]` exists.
fn scan_string_array(text: &str, key: &str) -> Option<Vec<String>> {
    let b = text.as_bytes();
    let mut from = 0usize;
    while let Some(rel) = text[from..].find(key) {
        let after = from + rel + key.len();
        let i = skip_ws(b, after);
        if i < b.len() && b[i] == b':' {
            let i = skip_ws(b, i + 1);
            if i < b.len() && b[i] == b'[' {
                // read to the closing ']' ( [^\]]* — no nested brackets, like the JS regex)
                if let Some(close_rel) = text[i + 1..].find(']') {
                    let inner = &text[i + 1..i + 1 + close_rel];
                    return Some(extract_quoted(inner));
                }
            }
        }
        from = after;
    }
    None
}

/// Pull every quoted (`'` `"` or `` ` ``) string out of `s`, in order. Mirrors cli.js
/// `m[1].match(/['"`]([^'"`]+)['"`]/g)`.
pub(crate) fn extract_quoted(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'\'' || c == b'"' || c == b'`' {
            if let Some(end_rel) = s[i + 1..].find(['\'', '"', '`']) {
                let val = &s[i + 1..i + 1 + end_rel];
                if !val.is_empty() {
                    out.push(val.to_string());
                }
                i = i + 1 + end_rel + 1;
                continue;
            } else {
                break;
            }
        }
        i += 1;
    }
    out
}

/// A discovered vitest config and its directory (the discovery/project root).
struct Config {
    dir: PathBuf,
    text: String,
    // Virtual Jest discovery configs have no source file; find_config always has one.
    source: Option<PathBuf>,
}

impl Config {
    /// The text for the readers that look for an option of `test` by its name.
    fn settings(&self) -> std::sync::Arc<str> {
        let source = self.source.as_deref();
        let vitest = source.filter(|path| forced_jest_default(path, &self.text).is_none());
        vitest.map_or_else(
            || self.text.as_str().into(),
            |path| crate::config_text::settings(&self.text, path),
        )
    }

    /// `test` of a Vitest config, as JSON.
    fn test(&self) -> std::sync::Arc<serde_json::Value> {
        let source = self.source.as_deref();
        let vitest = source.filter(|path| forced_jest_default(path, &self.text).is_none());
        let test = vitest.map(|path| crate::config_text::test(&self.text, path));
        test.unwrap_or_default()
    }
}

/// Locate a vitest/vite config: with `forced` (a `-c/--config` path) use that exact file (its dir
/// is the root); otherwise walk up from `start_dir`. Mirrors cli.js `findConfig`.
fn find_config(start_dir: &Path, forced: Option<&Path>) -> Option<Config> {
    if let Some(f) = forced {
        let p = std::path::absolute(f).unwrap_or_else(|_| f.to_path_buf());
        let text = std::fs::read_to_string(&p).ok()?;
        let dir = p.parent().unwrap_or(Path::new(".")).to_path_buf();
        return Some(Config {
            dir,
            text,
            source: Some(p),
        });
    }
    match config_in_dir(start_dir) {
        ConfigScan::Found(config) => Some(config),
        ConfigScan::Unreadable | ConfigScan::Missing => None,
    }
}

enum ConfigScan {
    Found(Config),
    Unreadable,
    Missing,
}

/// Look for a vitest/vite config in `dir` only (no ancestor walk).
fn config_in_dir(dir: &Path) -> ConfigScan {
    for n in VITEST_CONFIG_FILES {
        let p = dir.join(n);
        if p.is_file() {
            return match std::fs::read_to_string(&p) {
                Ok(text) => ConfigScan::Found(Config {
                    dir: dir.to_path_buf(),
                    text,
                    source: Some(p),
                }),
                Err(_) => ConfigScan::Unreadable,
            };
        }
    }
    ConfigScan::Missing
}

/// Test-level include/exclude globs + their root, from a discovered config (`None` without a
/// config). Either list is `None` when the config does not set it: vitest's default applies
/// ([`DEFAULT_INCLUDE`] / [`DEFAULT_EXCLUDE`]).
struct Patterns {
    root: PathBuf,
    include: Option<Vec<String>>,
    exclude: Option<Vec<String>>,
}

fn vitest_patterns(start_dir: &Path, forced: Option<&Path>) -> Option<Patterns> {
    let config = find_config(start_dir, forced)?;
    let test = config.test();
    Some(Patterns {
        root: config.dir,
        include: texts(&test["include"]),
        exclude: texts(&test["exclude"]),
    })
}

/// Whether config text sets `key: true` (`key\s*:\s*true`, the first `key:` wins).
fn config_true(text: &str, key: &str) -> bool {
    let b = text.as_bytes();
    let mut from = 0usize;
    while let Some(rel) = text[from..].find(key) {
        let after = from + rel + key.len();
        let i = skip_ws(b, after);
        if i < b.len() && b[i] == b':' {
            return text[skip_ws(b, i + 1)..].starts_with("true");
        }
        from = after;
    }
    false
}

/// `server.deps.inline` (or the older `deps.inline`) from config text: its package names, or `*`
/// for `inline: true` (turbo-test#216). RegExp entries are not read.
fn config_deps_inline(text: &str) -> Vec<String> {
    let Some(d) = text.find("deps") else {
        return vec![];
    };
    let deps = &text[d..];
    if config_true(deps, "inline") {
        return vec!["*".to_string()];
    }
    scan_string_array(deps, "inline").unwrap_or_default()
}

/// Read `test.environment` (node|jsdom|happy-dom) from config text. Mirrors cli.js
/// `configEnvironment`: `environment\s*:\s*['"`]([a-z-]+)['"`]`, lowercased.
fn config_environment(text: &str) -> Option<String> {
    let b = text.as_bytes();
    let mut from = 0usize;
    while let Some(rel) = text[from..].find("environment") {
        let after = from + rel + "environment".len();
        if let Some(val) = environment_value_at(b, text, after) {
            return Some(val);
        }
        from = after;
    }
    None
}

// Explicit run config wins over project discovery. A Jest project defaults to
// Node; words such as `document` in backend business data must not install DOM.
fn project_environment(cwd: &Path, forced: Option<&Path>) -> Option<String> {
    if let Some(path) = forced {
        let config = find_config(cwd, Some(path))?;
        return config_environment(&config.settings())
            .or_else(|| jest_environment_value(&config.text))
            .or_else(|| forced_jest_default(path, &config.text));
    }
    cwd.ancestors().find_map(directory_environment).flatten()
}
fn directory_environment(directory: &Path) -> Option<Option<String>> {
    match config_in_dir(directory) {
        ConfigScan::Found(config) => Some(config_environment(&config.settings())),
        ConfigScan::Unreadable => Some(None),
        ConfigScan::Missing => jest_config_text_in(directory)
            .map(|text| Some(jest_environment_value(&text).unwrap_or_else(|| "node".into()))),
    }
}
fn forced_jest_default(path: &Path, text: &str) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    if VITEST_CONFIG_FILES.contains(&name) {
        return None;
    }
    let clean = strip_comments(text);
    let is_jest = [
        "testEnvironment",
        "testRegex",
        "testMatch",
        "setupFilesAfterEnv",
        "moduleNameMapper",
        "injectGlobals",
    ]
    .iter()
    .any(|key| crate::runner::find_config_key(&clean, key).is_some())
        || JEST_CONFIG_NAMES.contains(&name)
        || (name == "package.json" && package_json_jest_block(text).is_some());
    is_jest.then(|| "node".into())
}

pub(crate) fn jest_environment_value(text: &str) -> Option<String> {
    crate::runner::config_string_value(text, "testEnvironment").map(|name| {
        match name.to_ascii_lowercase().as_str() {
            "jest-environment-node" => "node".into(),
            "jest-environment-jsdom" => "jsdom".into(),
            _ => name.to_ascii_lowercase(),
        }
    })
}

/// After a match of `environment`, try to parse the `: '<name>'` value.
fn environment_value_at(b: &[u8], text: &str, after: usize) -> Option<String> {
    let i = skip_ws(b, after);
    if i >= b.len() || b[i] != b':' {
        return None;
    }
    let i = skip_ws(b, i + 1);
    if i >= b.len() || !matches!(b[i], b'\'' | b'"' | b'`') {
        return None;
    }
    let val: String = text[i + 1..]
        .chars()
        .take_while(|c| c.is_ascii_alphabetic() || *c == '-')
        .collect();
    (!val.is_empty()).then(|| val.to_ascii_lowercase())
}

/// The vitest `coverage` block's include/exclude globs + thresholds string. Mirrors cli.js
/// `vitestCoverage`. Returns `None` only when there's no config at all.
struct CoverageCfg {
    include: Vec<String>,
    exclude: Vec<String>,
    thresholds: Option<String>,
    all: bool,
}

fn vitest_coverage(start_dir: &Path, forced: Option<&Path>) -> Option<CoverageCfg> {
    let cfg = find_config(start_dir, forced)?;
    let text = &cfg.text;
    // slice from the `coverage:` key so include/exclude/thresholds resolve to the coverage block,
    // not the test-level ones (test.* precedes coverage.* in the config object).
    let Some(ci) = find_coverage_block(text) else {
        return Some(CoverageCfg {
            include: vec![],
            exclude: vec![],
            thresholds: None,
            all: false,
        });
    };
    let slice = &text[ci..];
    let include = scan_string_array(slice, "include").unwrap_or_default();
    let exclude = scan_string_array(slice, "exclude").unwrap_or_default();
    // thresholds can be `coverage.thresholds: { lines: 90, ... }` or the flat legacy form
    // (numbers directly under coverage). Prefer the nested block when present.
    let thr_text = scan_braced(slice, "thresholds").unwrap_or_else(|| slice.to_string());
    let mut parts = Vec::new();
    for k in ["lines", "functions", "branches", "statements"] {
        if let Some(v) = scan_number(&thr_text, k) {
            parts.push(format!("{k}={v}"));
        }
    }
    let thresholds = if parts.is_empty() {
        None
    } else {
        Some(parts.join(","))
    };
    // `all` of the coverage object itself, not a later option block's
    let all = coverage_object(slice).is_some_and(|block| scan_bool_true(&block, "all"));
    Some(CoverageCfg {
        include,
        exclude,
        thresholds,
        all,
    })
}

/// Byte offset of the `coverage` key whose value is an object (`coverage\s*:\s*\{`).
fn find_coverage_block(text: &str) -> Option<usize> {
    find_block(text, "coverage")
}

/// Byte offset of `key` where its value is an object.
fn find_block(text: &str, key: &str) -> Option<usize> {
    let b = text.as_bytes();
    let mut from = 0usize;
    while let Some(rel) = text[from..].find(key) {
        let at = from + rel;
        let after = at + key.len();
        let i = skip_ws(b, after);
        if i < b.len() && b[i] == b':' {
            let i = skip_ws(b, i + 1);
            if i < b.len() && b[i] == b'{' {
                return Some(at);
            }
        }
        from = after;
    }
    None
}

/// Contents between the braces of `key\s*:\s*\{ ... \}` (first match, no nesting — like the JS
/// `thresholds\s*:\s*\{([^}]*)\}`).
fn scan_braced(text: &str, key: &str) -> Option<String> {
    let b = text.as_bytes();
    let mut from = 0usize;
    while let Some(rel) = text[from..].find(key) {
        let after = from + rel + key.len();
        let i = skip_ws(b, after);
        if i < b.len() && b[i] == b':' {
            let i = skip_ws(b, i + 1);
            if i < b.len() && b[i] == b'{' {
                if let Some(close_rel) = text[i + 1..].find('}') {
                    return Some(text[i + 1..i + 1 + close_rel].to_string());
                }
            }
        }
        from = after;
    }
    None
}

/// Numeric or `Infinity` value for `key` (the leading guard prevents matching `key` as the
/// tail of another identifier so `branches` doesn't match `subBranches`). vitest's withTimeout
/// treats `<= 0 || Infinity` as "no timeout" (turbo-test#273), so `test.hookTimeout: Infinity`
/// in a config must forward too.
/// The `{ ... }` body of the `coverage: { ... }` object `slice` starts with (balanced braces).
fn coverage_object(slice: &str) -> Option<String> {
    let open = slice.find('{')?;
    Some(balanced_block_end(slice, open)?.0)
}

fn scan_bool_true(text: &str, key: &str) -> bool {
    let b = text.as_bytes();
    let mut from = 0usize;
    while let Some(rel) = text[from..].find(key) {
        let at = from + rel;
        let after = at + key.len();
        if is_key_boundary_prev(b, at) {
            let i = skip_ws(b, after);
            if i < b.len() && b[i] == b':' {
                let j = skip_ws(b, i + 1);
                if text[j..].starts_with("true") {
                    return true;
                }
            }
        }
        from = after;
    }
    false
}

pub(crate) fn scan_number(text: &str, key: &str) -> Option<String> {
    let b = text.as_bytes();
    let mut from = 0usize;
    while let Some(rel) = text[from..].find(key) {
        let at = from + rel;
        let after = at + key.len();
        if is_key_boundary_prev(b, at) {
            if let Some(v) = number_value_after_colon(text, b, after) {
                return Some(v);
            }
        }
        from = after;
    }
    None
}

/// `key` matched at `at` is a real key, not the tail of another identifier: its preceding char
/// (if any) is not `.`, `_` or alphanumeric.
pub(crate) fn is_key_boundary_prev(b: &[u8], at: usize) -> bool {
    if at == 0 {
        return true;
    }
    let p = b[at - 1];
    p != b'.' && p != b'_' && !p.is_ascii_alphanumeric()
}

/// From `after` (just past a matched key), look for `: <digits+dot-run or "Infinity">` and
/// return the value as a string. `None` when there is no `:` or no value after it.
fn number_value_after_colon(text: &str, b: &[u8], after: usize) -> Option<String> {
    let i = skip_ws(b, after);
    if i >= b.len() || b[i] != b':' {
        return None;
    }
    let start = skip_ws(b, i + 1);
    read_number_or_infinity(text, b, start)
}

/// A digits+dot run at `start`, or `Infinity` (turbo-test#273: accept it as a no-timeout value).
fn read_number_or_infinity(text: &str, b: &[u8], start: usize) -> Option<String> {
    let mut j = start;
    while j < b.len() && (b[j].is_ascii_digit() || b[j] == b'.') {
        j += 1;
    }
    if j > start {
        return Some(text[start..j].to_string());
    }
    text[start..]
        .starts_with("Infinity")
        .then(|| "Infinity".to_string())
}

/// The balanced `{...}`/`[...]` (or `(...)`) that OPENS at byte `open_at` — respecting nested
/// `{}[]()` and quoted strings — returned as `(inner_text, close_index)`. `None` if unterminated.
/// The close index lets a caller resume scanning PAST the block (so it can't re-match / loop).
pub(crate) fn balanced_block_end(text: &str, open_at: usize) -> Option<(String, usize)> {
    let b = text.as_bytes();
    let open = b[open_at];
    let close = match open {
        b'{' => b'}',
        b'[' => b']',
        b'(' => b')',
        _ => return None,
    };
    let mut depth = 0i32;
    let mut i = open_at;
    let mut quote: Option<u8> = None;
    while i < b.len() {
        if let Some(next) = skip_non_code(b, i, &mut quote) {
            i = next;
            continue;
        }
        let c = b[i];
        match c {
            b'\'' | b'"' | b'`' => quote = Some(c),
            b'{' | b'[' | b'(' => depth += 1,
            b'}' | b']' | b')' => {
                depth -= 1;
                if depth == 0 && c == close {
                    return Some((text[open_at + 1..i].to_string(), i));
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Where scanning resumes when byte `i` is inside a string (`quote`) or starts a comment — a
/// comment's quotes and braces are not code (`// don't …`). `None` at code.
fn skip_non_code(b: &[u8], i: usize, quote: &mut Option<u8>) -> Option<usize> {
    match *quote {
        Some(q) => Some(i + advance_in_quote(b[i], q, quote)),
        None => comment_end(b, i),
    }
}

/// The index past the `//` line / `/* */` comment that starts at `i`, if one does.
fn comment_end(b: &[u8], i: usize) -> Option<usize> {
    let rest = b.get(i..)?;
    let (close, skip): (&[u8], usize) = match rest.get(..2)? {
        b"//" => (b"\n", 0),
        b"/*" => (b"*/", 2),
        _ => return None,
    };
    let at = rest.windows(close.len()).position(|w| w == close);
    Some(i + at.map_or(rest.len(), |a| a + skip))
}

/// Inside a quoted run: consume the next byte(s), close the quote on `q`, return advance.
fn advance_in_quote(c: u8, q: u8, quote: &mut Option<u8>) -> usize {
    if c == b'\\' {
        return 2;
    }
    if c == q {
        *quote = None;
    }
    1
}

/// Lexically resolve `target` against `dir`: absolute stays, `.`/`..`-relative joins+normalizes,
/// a bare specifier (`react`, `@scope/x`) is returned unchanged (module-name alias).
fn resolve_alias_target(dir: &Path, target: &str) -> String {
    if target.starts_with('/') {
        return target.to_string();
    }
    if is_dot_relative(target) {
        return join_segments(dir, target);
    }
    target.to_string()
}

fn is_dot_relative(target: &str) -> bool {
    target.starts_with("./") || target.starts_with("../") || target == "." || target == ".."
}

fn join_segments(dir: &Path, target: &str) -> String {
    let mut out = dir.to_path_buf();
    for seg in target.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            s => out.push(s),
        }
    }
    out.to_string_lossy().into_owned()
}

/// Split a top-level object/array's inner text into entries on TOP-LEVEL commas (respecting nested
/// brackets and quotes), so `{ a: f(x, y), b: 1 }` yields `a: f(x, y)` and `b: 1`, not four pieces.
fn split_top_level(inner: &str) -> Vec<String> {
    let b = inner.as_bytes();
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    let mut start = 0usize;
    let mut i = 0usize;
    while i < b.len() {
        let c = b[i];
        if let Some(q) = quote {
            if c == b'\\' {
                i += 2;
                continue;
            }
            if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match c {
            b'\'' | b'"' | b'`' => quote = Some(c),
            b'{' | b'[' | b'(' => depth += 1,
            b'}' | b']' | b')' => depth -= 1,
            b',' if depth == 0 => {
                out.push(inner[start..i].trim().to_string());
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    let tail = inner[start..].trim();
    if !tail.is_empty() {
        out.push(tail.to_string());
    }
    out
}

/// Strip `//` line and `/* */` block comments from JS/TS config text WITHOUT touching comment-like
/// sequences inside string/template literals OR regex literals — so a commented-out `alias` block (a
/// `}`/`]` inside a comment) can't corrupt the brace scanners, and a config regex like
/// `p.replace(/^\/api\//, '/')` isn't mangled (its `\/` `/` must NOT read as a `//` comment).
/// Newlines are preserved. Regex-vs-division is disambiguated by the previous significant char.
pub(crate) fn strip_comments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    let mut quote: Option<char> = None;
    let mut w = Words::default();
    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            step_in_quote(c, q, &mut chars, &mut out, &mut quote);
            continue;
        }
        step_outside_quote(c, &mut chars, &mut out, &mut quote, &mut w);
    }
    out
}

/// One `strip_comments` iteration while inside a quoted string/template literal.
fn step_in_quote(
    c: char,
    q: char,
    chars: &mut std::iter::Peekable<std::str::Chars>,
    out: &mut String,
    quote: &mut Option<char>,
) {
    out.push(c);
    if c == '\\' {
        if let Some(n) = chars.next() {
            out.push(n);
        }
    } else if c == q {
        *quote = None;
    }
}

/// One `strip_comments` iteration while outside any quote.
fn step_outside_quote(
    c: char,
    chars: &mut std::iter::Peekable<std::str::Chars>,
    out: &mut String,
    quote: &mut Option<char>,
    w: &mut Words,
) {
    match c {
        '\'' | '"' | '`' => {
            *quote = Some(c);
            out.push(c);
            w.reset(c);
        }
        '/' if chars.peek() == Some(&'/') => skip_line_comment(chars, out),
        '/' if chars.peek() == Some(&'*') => skip_block_comment(chars, out),
        // Regex literal (only in expression position): BLANK it (emit spaces). It must not be
        // copied verbatim — a regex body can contain `'`/`"`/`` ` `` (e.g. `/"/g`, `/'/g`), and
        // the downstream block scanners are quote-aware but NOT regex-aware, so a surviving quote
        // char would flip their string state and swallow the real `alias` block. Blanking keeps
        // the regex out of their way entirely.
        '/' if w.regex_starts() => {
            out.push(' ');
            blank_regex(chars, out);
            w.reset('/');
        }
        _ => {
            out.push(c);
            w.push(c);
        }
    }
}

/// Consume a `//` line comment; emit a single `\n` if we reach one.
fn skip_line_comment(chars: &mut std::iter::Peekable<std::str::Chars>, out: &mut String) {
    for n in chars.by_ref() {
        if n == '\n' {
            out.push('\n');
            break;
        }
    }
}

/// Consume a `/* … */` block comment (the leading `/` is already consumed); emit one space.
fn skip_block_comment(chars: &mut std::iter::Peekable<std::str::Chars>, out: &mut String) {
    chars.next();
    let mut prev = ' ';
    for n in chars.by_ref() {
        if prev == '*' && n == '/' {
            break;
        }
        prev = n;
    }
    out.push(' ');
}

/// The tokens before a `/` in [`strip_comments`], to tell a regex from division.
#[derive(Default)]
struct Words {
    // Previous significant (non-whitespace) char — updated for EVERY non-ws char, identifiers and
    // `)`/`]` included, so a `/` after a value token reads as DIVISION (not a regex). `cur_word` is
    // the identifier currently being read and `last_word` the one just completed (kept across a
    // following space) so a keyword-led regex (`return /re/`) is still recognized.
    prev_sig: char,
    cur_word: String,
    last_word: String,
    // Whether `cur_word` / `last_word` was reached by `.` property access (`obj.in`): a member NAME
    // is never a keyword, so a `/` after it is division.
    cur_member: bool,
    last_member: bool,
}

impl Words {
    /// After a string opener or a regex: `prev_sig` is `c`, no word pending.
    fn reset(&mut self, c: char) {
        self.prev_sig = c;
        self.cur_word.clear();
        self.last_word.clear();
    }

    fn regex_starts(&self) -> bool {
        is_regex_context(self.prev_sig)
            || keyword_before_slash(
                &self.cur_word,
                self.cur_member,
                &self.last_word,
                self.last_member,
            )
    }

    /// Any other char `c` copied through.
    fn push(&mut self, c: char) {
        if c.is_alphanumeric() || c == '_' || c == '$' {
            self.push_word_char(c);
        } else if c.is_whitespace() {
            // Finalize the current word but keep it as `last_word` across the space, so
            // `return /re/` still sees the keyword. prev_sig (last non-ws char) is unchanged.
            self.flush_word_keeping_last();
        } else {
            // Punctuation: significant, and it ends any pending word.
            if self.cur_word.is_empty() {
                self.last_word.clear();
            } else {
                self.flush_word_keeping_last();
            }
            self.prev_sig = c;
        }
    }

    /// Identifier/number char: significant (a `/` after it is division), extends the current word.
    fn push_word_char(&mut self, c: char) {
        if self.cur_word.is_empty() {
            self.cur_member = self.prev_sig == '.';
        }
        self.cur_word.push(c);
        self.prev_sig = c;
    }

    fn flush_word_keeping_last(&mut self) {
        if !self.cur_word.is_empty() {
            self.last_word = std::mem::take(&mut self.cur_word);
            self.last_member = self.cur_member;
        }
    }
}

/// Blank a regex literal's body and flags-free close (after its opening `/`) into spaces.
/// Character classes `[...]` may hold an unescaped `/`, so track them to find the true close.
fn blank_regex(chars: &mut std::iter::Peekable<std::str::Chars>, out: &mut String) {
    let mut in_class = false;
    while let Some(n) = chars.next() {
        match n {
            // A regex literal cannot contain a raw newline. Hitting one means this `/`
            // was actually division misjudged as a regex — stop blanking at the line end
            // so a stray `/` can't consume (and drop) the rest of the config.
            '\n' => {
                out.push('\n');
                break;
            }
            '\\' => {
                if chars.next().is_some() {
                    out.push_str("  ");
                } else {
                    out.push(' ');
                }
            }
            '[' => {
                in_class = true;
                out.push(' ');
            }
            ']' => {
                in_class = false;
                out.push(' ');
            }
            '/' if !in_class => {
                out.push(' ');
                break;
            }
            _ => out.push(' '),
        }
    }
}

/// Keywords after which a `/` opens a regex literal, not division (`return /re/`, `typeof x || /re/`).
const REGEX_KEYWORDS: [&str; 12] = [
    "return",
    "typeof",
    "instanceof",
    "in",
    "of",
    "new",
    "delete",
    "void",
    "do",
    "else",
    "yield",
    "await",
];

/// Whether the word right before a `/` is a keyword after which it opens a regex (`return /re/`):
/// the word being read wins over the one completed before the last space, and a word reached by
/// `.` property access (`obj.in / 2`) is a member name, never a keyword.
fn keyword_before_slash(cur: &str, cur_member: bool, last: &str, last_member: bool) -> bool {
    let (word, member) = if cur.is_empty() {
        (last, last_member)
    } else {
        (cur, cur_member)
    };
    !member && REGEX_KEYWORDS.contains(&word)
}

/// A `/` following one of these (or the start of input) opens a regex literal, not division.
fn is_regex_context(prev: char) -> bool {
    matches!(
        prev,
        '\0' | '('
            | '{'
            | '['
            | ','
            | ';'
            | ':'
            | '='
            | '!'
            | '&'
            | '|'
            | '?'
            | '+'
            | '-'
            | '*'
            | '/'
            | '%'
            | '^'
            | '<'
            | '>'
            | '~'
    )
}

/// Every `key: {..}|[..]` block in `text`, string-aware (run this on comment-stripped text). Unlike
/// scoping to a single `resolve`/`test` block, this finds ALL `alias` blocks wherever they appear —
/// a decoy `resolve: { conditions }` (no alias) before the real `resolve: { alias }` can't suppress
/// it — and skips `alias`-looking text inside string literals. Advances past each block's close, so
/// it can't loop (including on an empty `{}` / `[]`). Blocks come back in source order.
pub(crate) fn find_key_blocks(text: &str, key: &str) -> Vec<String> {
    let b = text.as_bytes();
    let kb = key.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut quote: Option<u8> = None;
    while i < b.len() {
        let c = b[i];
        if let Some(q) = quote {
            if c == b'\\' {
                i += 2;
                continue;
            }
            if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match c {
            b'\'' | b'"' | b'`' => {
                quote = Some(c);
                i += 1;
            }
            _ if b[i..].starts_with(kb) => match key_block_at(text, i, kb.len()) {
                Some((inner, end)) => {
                    out.push(inner);
                    i = end + 1;
                }
                None => i += 1,
            },
            _ => i += 1,
        }
    }
    out
}

/// The block of the key (`len` bytes) at `i` when it is a whole name followed by `: {`/`: [`:
/// (its inner text, the offset of its close).
fn key_block_at(text: &str, i: usize, len: usize) -> Option<(String, usize)> {
    let b = text.as_bytes();
    if !is_word_boundary_before(b, i) {
        return None;
    }
    let j = skip_ws(b, i + len);
    if j >= b.len() || b[j] != b':' {
        return None;
    }
    let k = skip_ws(b, j + 1);
    if k < b.len() && (b[k] == b'{' || b[k] == b'[') {
        balanced_block_end(text, k)
    } else {
        None
    }
}

/// Whether the byte before offset `i` is not part of an identifier (so `i` starts a fresh word).
fn is_word_boundary_before(b: &[u8], i: usize) -> bool {
    if i == 0 {
        return true;
    }
    let p = b[i - 1];
    p != b'.' && p != b'_' && p != b'$' && !p.is_ascii_alphanumeric()
}

/// Parse `resolve.alias` and `test.alias` into `(find, resolved-target)` pairs. Supports the object
/// form (`{ '@': path.resolve(__dirname, './src') }`) and the array form
/// (`[{ find: '@', replacement: '/abs/src' }]`). Comments are stripped first, then EVERY `alias:`
/// block is parsed (string-aware, so `alias`-looking text inside a string/comment is ignored, and a
/// decoy `resolve: { conditions }` before the real `resolve: { alias }` can't suppress it). Blocks
/// are applied in source order with later-wins, so a `test.alias` placed after `resolve.alias`
/// (the conventional order) overrides it on a key collision. Values are arbitrary JS, so the target
/// is derived heuristically (see `alias_target`); a regex-literal `find` is skipped, a quoted one is
/// a prefix string whatever its first char (`'/@z'`).
fn config_aliases(start_dir: &Path, forced: Option<&Path>) -> Vec<(String, String)> {
    let Some(cfg) = find_config(start_dir, forced) else {
        return vec![];
    };
    let dir = &cfg.dir;
    let text = strip_comments(&cfg.text);
    let mut map: Vec<(String, String)> = Vec::new();
    let mut put = |k: String, v: String| {
        if let Some(e) = map.iter_mut().find(|(ek, _)| *ek == k) {
            e.1 = v;
        } else {
            map.push((k, v));
        }
    };
    for inner in find_key_blocks(&text, "alias") {
        for (k, v) in parse_alias_inner(&inner, dir) {
            put(k, v);
        }
    }
    map
}

fn parse_alias_inner(inner: &str, dir: &Path) -> Vec<(String, String)> {
    // Array form (`alias: [ { find, replacement }, … ]`): the inner text begins with an object `{`.
    // The object form's inner begins with a quoted/identifier key instead — so the first char
    // distinguishes them without a fragile substring test.
    if inner.trim().starts_with('{') {
        return parse_alias_array(inner, dir);
    }
    parse_alias_object(inner, dir)
}

/// Array form: `alias: [ { find, replacement }, … ]`.
fn parse_alias_array(inner: &str, dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for entry in split_top_level(inner) {
        let e = entry.trim();
        let e = e.strip_prefix('{').unwrap_or(e);
        let e = e.strip_suffix('}').unwrap_or(e);
        // Only a quoted string `find` is a (prefix) alias, whatever its first char (`'/@z'`);
        // a regex literal `find` (unquoted — already blanked by strip_comments) is skipped.
        let find = value_after_key(e, "find")
            .filter(|v| v.starts_with(['\'', '"', '`']))
            .and_then(|v| first_quoted(&v));
        let repl = value_after_key(e, "replacement").and_then(|v| alias_target(dir, &v));
        if let (Some(f), Some(r)) = (find, repl) {
            out.push((f, r));
        }
    }
    out
}

/// Object form: `alias: { key: value, … }`.
fn parse_alias_object(inner: &str, dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for entry in split_top_level(inner) {
        let Some(colon) = top_level_colon(&entry) else {
            continue;
        };
        let key_raw = entry[..colon].trim();
        let val = &entry[colon + 1..];
        let Some(key) = alias_object_key(key_raw) else {
            continue;
        };
        if let Some(target) = alias_target(dir, val) {
            out.push((key, target));
        }
    }
    out
}

/// A plain identifier or quoted alias key; `None` for a `[computed]` or regex-literal key.
fn alias_object_key(key_raw: &str) -> Option<String> {
    if let Some(q) = first_quoted(key_raw) {
        return Some(q);
    }
    (!key_raw.is_empty() && !key_raw.starts_with('[') && !key_raw.starts_with('/'))
        .then(|| key_raw.to_string())
}

/// Derive the alias target path/specifier from a JS value expression. When the value looks like a
/// filesystem-path expression (`path.resolve`/`path.join`/`fileURLToPath`/`new URL`/`__dirname`/
/// `import.meta.url`/`import.meta.dirname`), ALL its quoted segments are joined against the config
/// dir with path.resolve semantics (so `path.resolve(__dirname, '../..', 'pkg/src')` resolves
/// correctly, not just its last segment). Otherwise the value is a plain literal (`'/abs'`, `'./rel'`, or a bare module specifier
/// like `'preact/compat'`) and its last string is resolved by its own prefix. A bare `__dirname` /
/// `import.meta.dirname` base is the config dir itself. `None` if there is no literal otherwise.
fn alias_target(dir: &Path, val: &str) -> Option<String> {
    const PATH_MARKERS: [&str; 7] = [
        "path.resolve",
        "path.join",
        "fileURLToPath",
        "new URL",
        "__dirname",
        "import.meta.url",
        "import.meta.dirname",
    ];
    // A value can be a string CONCATENATION (`path.resolve(__dirname,'src') + '/sub'`). Split on the
    // top-level `+`: the FIRST operand is the base (path.resolve-joined when it's a path expression,
    // else its plain literal), and each later operand is a plain string appended LITERALLY — so
    // `+ '/sub'` extends the path and a trailing `+ '/'` is a separator, NOT a reset-to-root (which
    // is what path.resolve semantics on a `'/'` argument would wrongly do).
    let mut parts = split_top_level_plus(val).into_iter();
    let first = parts.next()?;
    let mut base = alias_base(dir, &first, &PATH_MARKERS)?;
    for p in parts {
        for s in extract_quoted(&p) {
            base.push_str(&s);
        }
    }
    Some(base)
}

/// The base path for the first `+`-operand of an alias value (path expression or plain literal).
fn alias_base(dir: &Path, first: &str, markers: &[&str]) -> Option<String> {
    // Test markers against CODE (strings blanked) so a literal merely CONTAINING `__dirname` etc.
    // isn't mistaken for a path expression.
    if markers.iter().any(|m| blank_quoted(first).contains(m)) {
        let quoted = extract_quoted(first);
        // a bare config-dir base (`__dirname + '/z'`) is the dir itself: joining no segments
        let bare_dir = matches!(first, "__dirname" | "import.meta.dirname");
        if quoted.is_empty() && !bare_dir {
            return None;
        }
        return Some(resolve_alias_join(dir, &quoted));
    }
    Some(resolve_alias_target(dir, extract_quoted(first).last()?))
}

/// Split `s` on TOP-LEVEL `+` (string concatenation), not inside quotes/brackets. Operands trimmed.
fn split_top_level_plus(s: &str) -> Vec<String> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    let mut start = 0usize;
    let mut i = 0usize;
    while i < b.len() {
        let c = b[i];
        if let Some(q) = quote {
            if c == b'\\' {
                i += 2;
                continue;
            }
            if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match c {
            b'\'' | b'"' | b'`' => quote = Some(c),
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'+' if depth == 0 => {
                out.push(s[start..i].trim().to_string());
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    out.push(s[start..].trim().to_string());
    out
}

/// Replace every quoted-string span in `s` with spaces (keeping length/positions) so a marker/token
/// search sees only the surrounding CODE, never string contents.
fn blank_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    let mut quote: Option<char> = None;
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => blank_quoted_in_string(c, q, &mut chars, &mut quote, &mut out),
            None => blank_quoted_in_code(c, &mut quote, &mut out),
        }
    }
    out
}

fn blank_quoted_in_string(
    c: char,
    q: char,
    chars: &mut std::str::Chars,
    quote: &mut Option<char>,
    out: &mut String,
) {
    out.push(' ');
    if c == '\\' {
        if chars.next().is_some() {
            out.push(' ');
        }
    } else if c == q {
        *quote = None;
    }
}

fn blank_quoted_in_code(c: char, quote: &mut Option<char>, out: &mut String) {
    if c == '\'' || c == '"' || c == '`' {
        *quote = Some(c);
        out.push(' ');
    } else {
        out.push(c);
    }
}

/// Join path segments against `dir` with Node `path.resolve` semantics: an absolute segment resets
/// the accumulator, a relative one is appended lexically (`.`/`..` collapsed).
fn resolve_alias_join(dir: &Path, segs: &[String]) -> String {
    let mut cur = dir.to_path_buf();
    for seg in segs {
        if seg.starts_with('/') {
            cur = PathBuf::from(seg);
            continue;
        }
        for part in seg.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    cur.pop();
                }
                p => cur.push(p),
            }
        }
    }
    cur.to_string_lossy().into_owned()
}

/// The FIRST quoted string in `s` (used for an alias key / a `find:` value).
fn first_quoted(s: &str) -> Option<String> {
    extract_quoted(s).into_iter().next()
}

/// Byte offset of the first TOP-LEVEL `:` in `entry` (not inside quotes/brackets).
fn top_level_colon(entry: &str) -> Option<usize> {
    let b = entry.as_bytes();
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    let mut i = 0usize;
    while i < b.len() {
        let c = b[i];
        if let Some(q) = quote {
            if c == b'\\' {
                i += 2;
                continue;
            }
            if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match c {
            b'\'' | b'"' | b'`' => quote = Some(c),
            b'{' | b'[' | b'(' => depth += 1,
            b'}' | b']' | b')' => depth -= 1,
            b':' if depth == 0 => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

/// The value expression for `key:` within an object entry `e`, bounded at the entry's NEXT top-level
/// comma. Scans all occurrences of `key` and accepts the first that is a real object key (word
/// boundary before, `:` after optional whitespace) — so a VALUE containing the substring
/// `find`/`replacement` doesn't hijack the match. The comma bound matters for the ARRAY form, where a
/// whole `{ find: X, replacement: Y }` object is one entry: without it, `value_after_key(e,"find")`
/// would read across the comma into `replacement` (grabbing its string, or — when `find` is a regex
/// blanked to spaces — mis-picking `replacement`'s string as the find key).
fn value_after_key(e: &str, key: &str) -> Option<String> {
    let b = e.as_bytes();
    let mut from = 0usize;
    while let Some(rel) = e[from..].find(key) {
        let at = from + rel;
        let after = at + key.len();
        if value_key_prev_ok(b, at) {
            if let Some(v) = value_after_key_at(e, b, after) {
                return Some(v);
            }
        }
        from = after;
    }
    None
}

/// Word-boundary check: the byte before an object-key match is not an identifier character.
fn value_key_prev_ok(b: &[u8], at: usize) -> bool {
    if at == 0 {
        return true;
    }
    let p = b[at - 1];
    p != b'.' && p != b'_' && p != b'$' && !p.is_ascii_alphanumeric()
}

/// After a potential key match at `after`: the trimmed value if the next non-ws byte is `:`.
fn value_after_key_at(e: &str, b: &[u8], after: usize) -> Option<String> {
    let ws = skip_ws(b, after);
    if ws >= b.len() || b[ws] != b':' {
        return None;
    }
    let val_start = ws + 1;
    let rel_end = top_level_comma(&e[val_start..]).unwrap_or(e.len() - val_start);
    Some(e[val_start..val_start + rel_end].trim().to_string())
}

/// Byte offset of the first TOP-LEVEL `,` in `s` (not inside quotes/brackets). `None` if none.
fn top_level_comma(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    let mut i = 0usize;
    while i < b.len() {
        let c = b[i];
        if let Some(q) = quote {
            if c == b'\\' {
                i += 2;
                continue;
            }
            if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match c {
            b'\'' | b'"' | b'`' => quote = Some(c),
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

/// Whether test file `t` (absolute) passes the positional filter `f`, as vitest's filterFiles:
/// an absolute filter that is a prefix of the path, or the root-relative path containing the
/// filter, or the filter made root-relative (from the process's cwd; a trailing slash kept),
/// case-insensitively.
fn filter_matches(root: &Path, proc_cwd: &Path, f: &str, t: &Path) -> bool {
    let rel = |p: &Path| -> String {
        let r = p.strip_prefix(root).unwrap_or(p);
        r.components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/")
    };
    let test_file = rel(t).to_lowercase();
    if Path::new(f).is_absolute() && t.to_string_lossy().starts_with(f) {
        return true;
    }
    let mut relative = rel(&absolute_in(proc_cwd, Path::new(f)));
    if f.ends_with('/') {
        relative.push('/');
    }
    test_file.contains(&f.to_lowercase()) || test_file.contains(&relative.to_lowercase())
}

/// Whether an exclude glob matches the directory `rel` (`<name>/**` matches `<name>` too), so
/// discovery need not descend into it.
fn excludes_dir(exclude: &[String], rel: &str) -> bool {
    exclude.iter().any(|glob| glob_matches(glob, rel))
}

/// Default discovery: all test files under `cwd` matching the config's `test.include` (else vitest's
/// default include) and not its `test.exclude` (else vitest's default exclude, which is what skips
/// `node_modules` and `.git`: a config exclude replaces it, turbo-test#63). Globs match the path
/// relative to the config's directory (else `cwd`). Mirrors cli.js `discover`.
#[cfg(test)]
fn discover(cwd: &Path, forced_config: Option<&Path>) -> Vec<PathBuf> {
    discover_checked(cwd, forced_config).expect("valid discovery config")
}

#[cfg(test)]
fn discover_checked(cwd: &Path, forced_config: Option<&Path>) -> Result<Vec<PathBuf>, String> {
    let found = discover_checked_mode(cwd, forced_config, false, false)?;
    Ok(found.files)
}

/// The files that a config selects.
#[derive(Default)]
struct Found {
    files: Vec<PathBuf>,
    /// Those whose types Vitest checks.
    type_tests: Vec<PathBuf>,
}

/// Whether the file has tests inside its source, as Vitest looks for them.
fn has_source_tests(file: &Path) -> bool {
    std::fs::read_to_string(file).is_ok_and(|text| text.contains("import.meta.vitest"))
}

fn discover_checked_mode(
    cwd: &Path,
    forced_config: Option<&Path>,
    benchmark: bool,
    dir_given: bool,
) -> Result<Found, String> {
    let (jest, pats) = discovery_configs(cwd, forced_config, benchmark)?;
    let more = match pats {
        Some(_) if !benchmark => find_config(cwd, forced_config),
        _ => None,
    };
    let more = more.map(|config| crate::test_settings::discovery(&config.test()));
    let more = more.unwrap_or_default();
    let base = pats.as_ref().map_or(cwd, |p| p.root.as_path());
    let dir = more.dir.as_ref().filter(|_| !dir_given);
    let dir = dir.map(|dir| crate::runner::normalize_path(&base.join(dir)));
    let base = dir.as_deref().unwrap_or(base);
    let start = if cwd.starts_with(base) { cwd } else { base };
    let (include, exclude) = walk_globs(pats.as_ref(), base)?;
    let selection = Selection {
        base,
        include,
        exclude,
        jest: jest.as_ref(),
        more: &more,
    };
    selection.find(start)
}

/// The config that decides which files run: Jest's, or the patterns of Vitest's.
fn discovery_configs(
    cwd: &Path,
    forced: Option<&Path>,
    benchmark: bool,
) -> Result<(Option<JestDiscovery>, Option<Patterns>), String> {
    let jest = discovery_jest_config(cwd, forced).filter(|_| !benchmark);
    match jest {
        Some(config) => Ok((Some(JestDiscovery::new(&config)?), None)),
        None => Ok((None, run_patterns(cwd, forced, benchmark))),
    }
}

/// The patterns of a run of tests, or of one of benchmarks: `test.include` has no part in that.
fn run_patterns(cwd: &Path, forced: Option<&Path>, benchmark: bool) -> Option<Patterns> {
    let patterns = vitest_patterns(cwd, forced);
    if !benchmark {
        return patterns;
    }
    let root = find_config(cwd, forced).map_or_else(|| cwd.to_path_buf(), |config| config.dir);
    Some(Patterns {
        root,
        include: Some(benchmark_globs(cwd, forced)),
        exclude: patterns.and_then(|it| it.exclude),
    })
}

/// `include` and `exclude` as the walk from the folder `base` matches them.
fn walk_globs(
    patterns: Option<&Patterns>,
    base: &Path,
) -> Result<(Option<Vec<String>>, Vec<String>), String> {
    let include = patterns.and_then(|it| it.include.clone());
    let exclude = patterns.and_then(|it| it.exclude.clone());
    let exclude = exclude.unwrap_or_else(default_exclude_globs);
    crate::glob_pattern::of_walk(include, exclude, base)
}

fn benchmark_globs(cwd: &Path, forced: Option<&Path>) -> Vec<String> {
    let config = find_config(cwd, forced);
    let block = config.and_then(|config| scan_braced(&config.settings(), "benchmark"));
    let include = block.and_then(|block| scan_string_array(&block, "include"));
    include.unwrap_or_else(|| {
        vec!["**/*.{bench,benchmark}.{js,ts,jsx,tsx,mjs,cjs,mts,cts}".to_string()]
    })
}

/// Which files of a folder are tests.
struct Selection<'s> {
    /// The globs match a path relative to this folder.
    base: &'s Path,
    include: Option<Vec<String>>,
    exclude: Vec<String>,
    jest: Option<&'s JestDiscovery>,
    more: &'s crate::test_settings::Discovery,
}

impl Selection<'_> {
    fn rel(&self, file: &Path) -> String {
        let rel = file.strip_prefix(self.base).unwrap_or(file);
        rel.to_string_lossy().replace('\\', "/")
    }

    /// Whether a file of this name can be selected.
    fn may_have(&self, name: &str) -> bool {
        let any = !self.more.in_source.is_empty() || !self.more.type_tests.is_empty();
        any || discovery_candidate(name, self.include.as_deref(), self.jest)
    }

    fn accepts(&self, file: &Path, rel: &str) -> Result<bool, String> {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let include = self.include.as_deref();
        if !discovery_candidate(&name, include, self.jest) {
            return Ok(false);
        }
        discovery_accepts(file, rel, include, &self.exclude, self.jest)
    }

    fn listed(&self, rel: &str, globs: &[String]) -> bool {
        let matches = |globs: &[String]| globs.iter().any(|glob| glob_matches(glob, rel));
        matches(globs) && !matches(&self.exclude)
    }

    /// The files in the folder `start`, or in the `roots` of a Jest config.
    fn find(&self, start: &Path) -> Result<Found, String> {
        let roots = self.jest.map(|jest| jest.roots.as_slice());
        let mut all = Vec::new();
        for root in walk_roots(start, roots) {
            let prune = |dir: &Path| excludes_dir(&self.exclude, &self.rel(dir));
            walk(root, &mut all, &|name| self.may_have(name), &prune);
        }
        self.select(all)
    }

    fn select(&self, all: Vec<PathBuf>) -> Result<Found, String> {
        let mut found = Found::default();
        for file in all {
            let rel = self.rel(&file);
            if self.listed(&rel, &self.more.type_tests) {
                found.type_tests.push(file.clone());
            }
            let in_source = || self.listed(&rel, &self.more.in_source) && has_source_tests(&file);
            if self.accepts(&file, &rel)? || in_source() {
                found.files.push(file);
            }
        }
        found.files.sort();
        found.files.dedup();
        found.type_tests.sort();
        Ok(found)
    }
}

fn discovery_candidate(
    name: &str,
    include: Option<&[String]>,
    jest: Option<&JestDiscovery>,
) -> bool {
    include.is_some() || jest.is_some_and(|j| j.has_pattern()) || is_test_file(name)
}

fn discovery_accepts(
    file: &Path,
    rel: &str,
    include: Option<&[String]>,
    exclude: &[String],
    jest: Option<&JestDiscovery>,
) -> Result<bool, String> {
    if exclude.iter().any(|g| glob_matches(g, rel)) {
        return Ok(false);
    }
    if let Some(jest) = jest {
        return jest.matches(file);
    }
    Ok(include.is_none_or(|patterns| patterns.iter().any(|g| glob_matches(g, rel))))
}

fn discovery_jest_config(cwd: &Path, forced: Option<&Path>) -> Option<Config> {
    if let Some(path) = forced {
        return forced_jest_discovery(cwd, path);
    }
    if find_config(cwd, None).is_some() {
        return None;
    }
    Some(Config {
        dir: cwd.to_path_buf(),
        text: jest_config_text_in(cwd)?,
        source: None,
    })
}

fn forced_jest_discovery(cwd: &Path, path: &Path) -> Option<Config> {
    let mut config = find_config(cwd, Some(path))?;
    forced_jest_default(path, &config.text)?;
    if path.file_name().is_some_and(|name| name == "package.json") {
        config.text = package_json_jest_block(&config.text)?;
    }
    Some(config)
}

struct JestDiscovery {
    root: PathBuf,
    roots: Vec<PathBuf>,
    globs: Vec<String>,
    regex: Vec<fancy_regex::Regex>,
    ignore: Vec<fancy_regex::Regex>,
}

impl JestDiscovery {
    fn new(config: &Config) -> Result<Self, String> {
        let root = crate::runner::normalize_path(&resolve_jest_root_dir(&config.dir, &config.text));
        let roots = discovery_strings(&config.text, "roots")?.map_or_else(
            || vec![root.clone()],
            |roots| {
                roots
                    .iter()
                    .map(|r| crate::runner::normalize_path(&expand_jest_root_dir(r, &root)))
                    .collect()
            },
        );
        let globs = discovery_strings(&config.text, "testMatch")?.unwrap_or_default();
        let regex = discovery_regexes(&config.text, "testRegex", &root)?;
        if !globs.is_empty() && !regex.is_empty() {
            return Err("Jest testMatch and testRegex cannot both be set".into());
        }
        let ignore = discovery_regexes(&config.text, "testPathIgnorePatterns", &root)?;
        Ok(Self {
            root,
            roots,
            globs,
            regex,
            ignore,
        })
    }

    fn has_pattern(&self) -> bool {
        !self.globs.is_empty() || !self.regex.is_empty()
    }

    fn matches(&self, file: &Path) -> Result<bool, String> {
        let full = file.to_string_lossy().replace('\\', "/");
        if discovery_regex_matches(&self.ignore, &full)? {
            return Ok(false);
        }
        if !self.regex.is_empty() {
            return discovery_regex_matches(&self.regex, &full);
        }
        let rel = file
            .strip_prefix(&self.root)
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        Ok(self.globs.is_empty()
            || self.globs.iter().any(|g| {
                let glob = g.replace("<rootDir>", &self.root.to_string_lossy().replace('\\', "/"));
                glob_matches(&glob, &rel) || glob_matches(&glob, &full)
            }))
    }
}

// Parse literal strings with the JS parser so escaped regexes keep their actual value.
fn discovery_strings(text: &str, key: &str) -> Result<Option<Vec<String>>, String> {
    use oxc_ast::ast::{ArrayExpressionElement, Expression};
    let clean = strip_comments(text);
    let Some(value) = discovery_value(&clean, key) else {
        return Ok(None);
    };
    let alloc = oxc_allocator::Allocator::default();
    let expression = oxc_parser::Parser::new(&alloc, value, oxc_span::SourceType::mjs())
        .parse_expression()
        .map_err(|_| format!("Jest {key} must contain literal strings"))?;
    let values = match expression {
        Expression::StringLiteral(s) => vec![s.value.to_string()],
        Expression::ArrayExpression(array) => array
            .elements
            .iter()
            .map(|item| match item {
                ArrayExpressionElement::StringLiteral(s) => Ok(s.value.to_string()),
                _ => Err(format!("Jest {key} must contain literal strings")),
            })
            .collect::<Result<Vec<_>, _>>()?,
        _ => return Err(format!("Jest {key} must contain literal strings")),
    };
    Ok(Some(values))
}

fn discovery_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let at = crate::runner::find_config_key(text, key)?;
    let (_, value) = text[at..].split_once(':')?;
    Some(&value[..top_level_comma(value).unwrap_or(value.len())])
}

fn discovery_regexes(
    text: &str,
    key: &str,
    root: &Path,
) -> Result<Vec<fancy_regex::Regex>, String> {
    discovery_strings(text, key)?
        .unwrap_or_default()
        .into_iter()
        .map(|pattern| {
            let pattern = pattern.replace("<rootDir>", &root.to_string_lossy().replace('\\', "/"));
            fancy_regex::Regex::new(&pattern)
                .map_err(|error| format!("Invalid Jest {key}: {error}"))
        })
        .collect()
}

fn discovery_regex_matches(patterns: &[fancy_regex::Regex], path: &str) -> Result<bool, String> {
    for pattern in patterns {
        if pattern
            .is_match(path)
            .map_err(|error| format!("Jest discovery regex failed: {error}"))?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

const JEST_CONFIG_NAMES: [&str; 5] = [
    "jest.config.js",
    "jest.config.cjs",
    "jest.config.mjs",
    "jest.config.ts",
    "jest.config.json",
];

/// `exclude` globs when no vitest config exclude applies — vitest's own default-exclude set.
fn default_exclude_globs() -> Vec<String> {
    DEFAULT_EXCLUDE.iter().map(|g| g.to_string()).collect()
}

/// Roots `discover` walks: jest's `roots` when set, else `cwd`.
fn walk_roots<'a>(cwd: &'a Path, jest_root_dirs: Option<&'a [PathBuf]>) -> Vec<&'a Path> {
    match jest_root_dirs {
        Some(roots) => roots.iter().map(|r| r.as_path()).collect(),
        _ => vec![cwd],
    }
}

/// `<rootDir>` resolved to an absolute path: the jest config's `rootDir` if set (relative to
/// the config's dir), else the config's dir itself. Jest's own default behavior.
fn resolve_jest_root_dir(cwd: &Path, text: &str) -> PathBuf {
    match crate::runner::config_string_value(text, "rootDir") {
        Some(r) => {
            let r = expand_jest_root_dir(&r, cwd);
            if r.is_absolute() {
                r
            } else {
                cwd.join(r)
            }
        }
        None => cwd.to_path_buf(),
    }
}

/// Replace `<rootDir>` in a jest path value with `root_dir`. Everything after the marker is
/// joined as a child path — jest's own `<rootDir>/subdir` substitution.
fn expand_jest_root_dir(value: &str, root_dir: &Path) -> PathBuf {
    let marker = "<rootDir>";
    match value.find(marker) {
        Some(0) => {
            let rest = value[marker.len()..].trim_start_matches('/');
            if rest.is_empty() {
                root_dir.to_path_buf()
            } else {
                root_dir.join(rest)
            }
        }
        _ => PathBuf::from(value),
    }
}

fn jest_config_text_in(dir: &Path) -> Option<String> {
    for n in &JEST_CONFIG_NAMES {
        if let Ok(s) = std::fs::read_to_string(dir.join(n)) {
            return Some(s);
        }
    }
    std::fs::read_to_string(dir.join("package.json"))
        .ok()
        .and_then(|pkg| package_json_jest_block(&pkg))
}

fn package_json_jest_block(pkg: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(pkg).ok()?;
    let jest = v.get("jest")?;
    jest.is_object().then(|| jest.to_string())
}

/// `--changed [since]`: absolute paths git reports changed vs `since` (default working-tree vs
/// HEAD/index) — staged + unstaged + untracked. A ref uses its merge base with HEAD.
/// `None` indicates an unavailable repository or a failed Git command.
fn git_changed(since: &str, cwd: &Path) -> Option<HashSet<PathBuf>> {
    let root = run_git_lines(&["rev-parse", "--show-toplevel"], cwd)?;
    let repo_root = PathBuf::from(root.first()?);
    let range = format!("{since}...HEAD");
    let mut commands = vec![
        vec!["diff", "--name-only", "--no-renames", "-z", "--"],
        vec![
            "diff",
            "--name-only",
            "--no-renames",
            "-z",
            "--cached",
            "--",
        ],
        vec!["ls-files", "--others", "--exclude-standard", "-z"],
    ];
    if !since.is_empty() && since != "true" {
        commands.push(vec![
            "diff",
            "--name-only",
            "--no-renames",
            "-z",
            &range,
            "--",
        ]);
    }
    let mut set = HashSet::new();
    for args in commands {
        // `ls-files` prints paths relative to its working directory, unlike `git diff`.
        // Run both from the repository root so every returned path has the same base.
        collect_git_paths(&args, &repo_root, &repo_root, &mut set)?;
    }
    Some(set)
}

fn collect_git_paths(
    args: &[&str],
    cwd: &Path,
    root: &Path,
    set: &mut HashSet<PathBuf>,
) -> Option<()> {
    let output = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    for name in output
        .stdout
        .split(|b| *b == 0)
        .filter(|name| !name.is_empty())
    {
        #[cfg(unix)]
        let name = {
            use std::os::unix::ffi::OsStrExt;
            std::ffi::OsStr::from_bytes(name).to_os_string()
        };
        #[cfg(not(unix))]
        let name = std::ffi::OsString::from(String::from_utf8_lossy(name).as_ref());
        set.insert(root.join(name));
    }
    Some(())
}

/// `git <args>` in `cwd`: each stdout line (dropping blanks). `None` on non-zero exit or spawn error.
fn run_git_lines(args: &[&str], cwd: &Path) -> Option<Vec<String>> {
    let out = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|l| !l.is_empty())
            .map(|s| s.to_string())
            .collect(),
    )
}

/// Launcher-consumed options.
struct Opts {
    config: Option<String>,
    root: Option<String>,
    /// `--root` (not `--dir`): the files are named relative to it.
    name_root: Option<String>,
    environment: Option<String>,
    /// `Some("true")` for bare `--changed`, `Some(<ref>)` for `--changed <ref>`, `None` if absent.
    changed: Option<String>,
    since_last_run: bool,
    /// `--deps-json <file>`; empty when the file name is missing.
    deps_json: Option<String>,
    isolate: Option<bool>,
    /// `--globals` wins over an explicit `globals: false`.
    globals: bool,
    pass_with_no_tests: bool,
}

/// Whether `a` is a `--key` / `-k` whose VALUE is the following token (so we don't split a file off
/// as its value when forwarding).
fn flag_takes_value(a: &str) -> bool {
    VALUE_FLAGS.contains(&a)
}

/// Whether the forwarded-flag list already carries `needle` (bare or `needle=…` inline form) — so
/// a user-passed coverage flag wins over the config-injected default.
fn has_flag(forward: &[String], needle: &str) -> bool {
    forward
        .iter()
        .any(|f| f == needle || f.starts_with(&format!("{needle}=")))
}

/// `p` made absolute against `cwd` (the process cwd) — what `std::path::absolute(p)` yields when
/// `cwd` is the current directory, falling back to `p` itself when that fails (an empty path).
fn absolute_in(cwd: &Path, p: &Path) -> PathBuf {
    let joined = if p.as_os_str().is_empty() || p.is_absolute() {
        p.to_path_buf()
    } else {
        cwd.join(p)
    };
    std::path::absolute(&joined).unwrap_or_else(|_| p.to_path_buf())
}

/// vitest commands turbo-test does not implement: running the suite for them would do something
/// the user did not ask for (turbo-test#427).
const UNSUPPORTED_COMMANDS: [&str; 5] = ["related", "init", "doctor", "list", "complete"];

/// The `--help` text, shaped like vitest's (`vitest/<version>`, `Usage:`, `Commands:`,
/// `Options:`), listing the flags turbo-test acts on.
const HELP: &str = "
Usage:
  $ turbo-test [...filters]

Commands:
  run [...filters]      Run the test files once (turbo-test always runs once)
  bench [...filters]    Run benchmark files with the test-context bench API
  watch [...filters]    Same as run: turbo-test has no watch mode
  dev [...filters]      Same as run
  [...filters]          Run the test files whose path contains a filter

Options:
  -v, --version                       Display version number
  -h, --help                          Display this message
  -c, --config <path>                 Path to the vitest config file
  -r, --root <path>                   Root path (test files are named relative to it)
  --dir <path>                        Base directory to scan for the test files
  -t, --testNamePattern <pattern>     Run tests with full names matching the specified regexp pattern
  --tagsFilter <expression>           Run only tests with the specified tags (&&, ||, !, and, or,
                                      not, * wildcards); repeat the flag to require every one
  --strictTags / --no-strictTags      Whether a test tag missing from the config is an error
                                      (default: true)
  -u, --update                        Update snapshots
  --reporter <name>                   Reporter: default, verbose, dot, json, junit, tap, tap-flat
  --outputFile <path>                 Write the reporter's output to a file
  --environment <name>                Test environment (node, jsdom, happy-dom)
  --coverage                          Enable coverage (also --coverage-dir, --coverage-reporter,
                                      --coverage-thresholds, --coverage-include, --coverage-exclude,
                                      --coverage-per-file, --coverage-all)
  --changed [since]                   Run tests affected by changes since a git ref
  --since-last-run                    Run test files changed since their last run
  --deps-json <file>                  Write what each test file that ran depends on, as JSON
  --dangerouslyIgnoreUnhandledErrors  Keep run error diagnostics without failing the exit code
  --passWithNoTests                   Pass when no tests are found
  --isolate / --no-isolate            Run every file on a fresh isolate (default) or reuse isolates
  --allowOnly / --no-allowOnly        Allow tests and suites marked as only (default: !CI)
  --testTimeout <ms>                  Default timeout of a test in milliseconds (default: 5000)
  --hookTimeout <ms>                  Default timeout of a hook in milliseconds (default: 10000)
  --retry <times>                     Retry a failed test this many times
  --bail <number>                     Stop after this many failed tests
  --maxConcurrency <number>           Maximum number of concurrent tests in a file
  --sequence.concurrent               Run every test concurrently
  -j, --jobs, --maxWorkers <n>        Number of worker threads
  --no-file-parallelism               Run test files one at a time
  --shard <index>/<count>             Run one shard of the test files
  --silent                            Silence the tests' console output
  --includeTaskLocation               Record each test's location in the JSON report
";

/// Flags that take no value (their `--no-` forms included): the runner's own, the vitest ones with
/// no effect on a native single run, and the launcher's.
const BOOLEAN_FLAGS: &[&str] = &[
    "--clearCache",
    "-h",
    "--help",
    "-v",
    "--version",
    "-u",
    "--update",
    "-w",
    "--watch",
    "--no-watch",
    "--run",
    "--coverage",
    "--no-coverage",
    "--coverage-per-file",
    "--coverage-all",
    "--silent",
    "--chrome-media",
    "--no-chrome-media",
    "--css-transitions",
    "--no-css-transitions",
    "--zero-delay-timers",
    "--no-zero-delay-timers",
    "--allowOnly",
    "--no-allowOnly",
    "--includeTaskLocation",
    "--strictTags",
    "--strict-tags",
    "--no-strictTags",
    "--no-strict-tags",
    "--no-file-parallelism",
    "--fileParallelism",
    "--sequence.concurrent",
    "--dangerouslyIgnoreUnhandledErrors",
    "--no-dangerouslyIgnoreUnhandledErrors",
    "--passWithNoTests",
    "--no-changed",
    "--since-last-run",
    "--sinceLastRun",
    "--no-since-last-run",
    "--no-sinceLastRun",
    "--isolate",
    "--no-isolate",
    "--globals",
    "--no-globals",
    "--logHeapUsage",
    "--hideSkippedTests",
    "--disableConsoleIntercept",
    "--segfaultRetry",
    "--printConsoleTrace",
    "--color",
    "--no-color",
];

/// Flags that need a value: the runner's `VALUE_FLAGS` except `--bail`, and the launcher's.
const LAUNCHER_VALUE_FLAGS: &[&str] = &[
    "-c",
    "--config",
    "-r",
    "--root",
    "--dir",
    "--environment",
    "--deps-json",
];

/// Flags whose value is optional (a following non-flag token is taken as it).
const OPTIONAL_VALUE_FLAGS: &[&str] = &["--bail", "--changed"];

/// Value-taking vitest flags with no effect on a native single run (their value is dropped).
const IGNORED_VALUE_OPTIONS: &[&str] = &["--pool", "--mode"];

/// Options vitest 5.1.2 has (`vitest --help`, in camelCase, without their dotted sub-options)
/// that turbo-test does not support.
const VITEST_ONLY_OPTIONS: &[&str] = &[
    "ui",
    "open",
    "api",
    "injectCjsGlobals",
    "browser",
    "execArgv",
    "vmMemoryLimit",
    "detectAsyncLeaks",
    "lastFailed",
    "sequence",
    "inspect",
    "inspectBrk",
    "repeats",
    "diff",
    "expandSnapshotDiff",
    "typecheck",
    "slowTestThreshold",
    "teardownTimeout",
    "cache",
    "fsModuleCache",
    "fsModuleCachePath",
    "expect",
    "attachmentsDir",
    "clearScreen",
    "configLoader",
    "standalone",
    "mergeReports",
    "listTags",
    "clearCache",
    "sharedViteServer",
    "experimental",
    "dom",
    "project",
    "p",
    "exclude",
    "coverage",
];

/// How a recognised flag takes its value.
#[derive(Clone, Copy, PartialEq)]
enum Arity {
    None,
    Required,
    Optional,
}

/// The arity of a flag turbo-test acts on (or drops on purpose); `None` when it is not one.
fn flag_arity(key: &str) -> Option<Arity> {
    if BOOLEAN_FLAGS.contains(&key) {
        return Some(Arity::None);
    }
    if OPTIONAL_VALUE_FLAGS.contains(&key) {
        return Some(Arity::Optional);
    }
    let required = (VALUE_FLAGS.contains(&key) && key != "--bail")
        || LAUNCHER_VALUE_FLAGS.contains(&key)
        || IGNORED_VALUE_OPTIONS.contains(&key);
    required.then_some(Arity::Required)
}

/// `key` in the camelCase vitest's CLI parser (cac) compares option names in: `-x` between two
/// lowercase letters of the part before the first `.` becomes `X`.
fn camel_case(key: &str) -> String {
    let (head, tail) = key.split_at(key.find('.').unwrap_or(key.len()));
    let mut out = String::new();
    let mut chars = head.chars().peekable();
    while let Some(c) = chars.next() {
        let hump = c == '-'
            && out.ends_with(|p: char| p.is_ascii_lowercase())
            && chars.peek().is_some_and(char::is_ascii_lowercase);
        match hump {
            true => out.extend(chars.next().map(|n| n.to_ascii_uppercase())),
            false => out.push(c),
        }
    }
    out + tail
}

/// The spelling turbo-test lists the long option `key` under, whichever of kebab-case and
/// camelCase was typed.
fn known_spelling(key: &str) -> Option<&'static str> {
    let all = || {
        [
            BOOLEAN_FLAGS,
            OPTIONAL_VALUE_FLAGS,
            LAUNCHER_VALUE_FLAGS,
            IGNORED_VALUE_OPTIONS,
            &VALUE_FLAGS,
        ]
        .into_iter()
        .flatten()
        .copied()
    };
    let camel = camel_case(key);
    all()
        .find(|f| *f == key)
        .or_else(|| all().find(|f| f.starts_with("--") && camel_case(f) == camel))
}

/// Switches a config can turn on and no flag turns off: an "off" value for them stays an error.
const NO_OFF_FORM: &[&str] = &["--sequence.concurrent", "--includeTaskLocation"];

/// The short forms of switches, which take a value like their long forms.
const SHORT_SWITCHES: &[(&str, &str)] = &[("-u", "--update"), ("-w", "--watch")];

/// Whether the listed flag `key` is an "on" switch (no value of its own, not a `--no-` form).
fn is_switch(key: &str) -> bool {
    key.starts_with("--") && !key.starts_with("--no-") && BOOLEAN_FLAGS.contains(&key)
}

/// Turn the switch `key` off: its `--no-` form where the runner has one, else (the default is off)
/// drop the earlier mentions of it.
fn switch_off(key: &str, out: &mut Vec<String>) {
    match known_spelling(&format!("--no-{}", &key[2..])) {
        Some(no) => out.push(no.to_string()),
        None => out.retain(|t| t != key),
    }
}

/// The switch an unlisted `--no-x` turns off (`--no-coverage`, `--no-silent`).
fn negated_switch(token: &str) -> Option<&'static str> {
    let name = token.strip_prefix("--no-")?;
    if known_spelling(token).is_some() {
        return None;
    }
    known_spelling(&format!("--{name}")).filter(|k| is_switch(k) && !NO_OFF_FORM.contains(k))
}

type Tokens = std::iter::Peekable<std::vec::IntoIter<String>>;

/// The value of the switch `key`: its inline one, else a following value word.
fn switch_value(key: &str, inline: Option<&str>, rest: &mut Tokens) -> Option<String> {
    match inline {
        Some(v) => Some(v.to_string()),
        None => rest.next_if(|n| value_words(key).contains(&n.as_str())),
    }
}

/// The switch values that have words of their own: `--silent`'s for on and off, and `--update all`
/// (vitest's `--update`).
fn switch_word<'a>(key: &str, value: Option<&'a str>) -> Option<&'a str> {
    match (key, value) {
        ("--silent", Some("yes")) | ("--update", Some("all")) => Some("true"),
        ("--silent", Some("no")) => Some("false"),
        (_, v) => v,
    }
}

/// The words that are the value of the switch `key` when they follow it, as vitest reads them
/// (the ones turbo-test cannot act on included, so they are refused instead of read as a file).
fn value_words(key: &str) -> &'static [&'static str] {
    match key {
        "--silent" => &["true", "false", "yes", "no", "passed-only"],
        "--update" => &["true", "false", "all", "new", "none"],
        _ => &["true", "false"],
    }
}

/// The values turbo-test can act on for the switch `key`, for the error message.
fn supported_values(key: &str) -> &'static str {
    if NO_OFF_FORM.contains(&key) {
        return "true";
    }
    match key {
        "--update" => "true, false, all",
        _ => "true, false",
    }
}

/// The error for the value `value` on the flag `key`, which takes none or not this one.
fn refused_value_message(key: &str, value: &str) -> String {
    if !is_switch(key) {
        return format!("turbo-test: option `{key}` does not take a value\n");
    }
    let supported = supported_values(key);
    format!("turbo-test: option `{key}` does not support the value `{value}` (supported: {supported})\n")
}

/// The switch `key` with its value applied to `out`; a value that is neither on nor off stays
/// inline, for the option check to refuse.
fn push_switch(key: &str, value: Option<String>, out: &mut Vec<String>) {
    match switch_word(key, value.as_deref()) {
        None | Some("true") => out.push(key.to_string()),
        Some("false") if !NO_OFF_FORM.contains(&key) => switch_off(key, out),
        Some(v) => out.push(format!("{key}={v}")),
    }
}

/// One `--long[=value]` token in its canonical form. A switch's empty inline value reads as none.
fn push_long(token: &str, rest: &mut Tokens, out: &mut Vec<String>) {
    let (typed, inline) = match token.split_once('=') {
        Some((k, v)) => (k, Some(v)),
        None => (token, None),
    };
    if let Some(key) = negated_switch(typed).filter(|_| inline.is_none()) {
        return switch_off(key, out);
    }
    let typed = match camel_case(typed).as_str() {
        "--coverage.enabled" => "--coverage",
        _ => typed,
    };
    let key = known_spelling(typed).unwrap_or(typed);
    if is_switch(key) {
        let inline = inline.filter(|v| !v.is_empty());
        return push_switch(key, switch_value(key, inline, rest), out);
    }
    out.push(match inline {
        Some(v) => format!("{key}={v}"),
        None => key.to_string(),
    });
}

/// The long forms of the short flags that take a value.
const SHORT_VALUE_FLAGS: &[(&str, &str)] = &[
    ("-t", "--testNamePattern"),
    ("-c", "--config"),
    ("-r", "--root"),
    ("-j", "--jobs"),
];

/// A short flag that is not a switch, with its inline value: two tokens, or the long inline form
/// for a value that would read as an option on its own (`-t=--foo`).
fn push_value_flag(short: String, value: Option<&str>, out: &mut Vec<String>) {
    let long = SHORT_VALUE_FLAGS.iter().find(|(s, _)| *s == short);
    match (long, value) {
        (Some((_, long)), Some(v)) if v.starts_with('-') => out.push(format!("{long}={v}")),
        _ => {
            out.push(short);
            out.extend(value.map(String::from));
        }
    }
}

/// One letter of a short token; `value` is the inline one, `last` marks the group's last letter
/// (the only one that takes a value).
fn push_letter(
    letter: char,
    value: Option<&str>,
    last: bool,
    rest: &mut Tokens,
    out: &mut Vec<String>,
) {
    let short = format!("-{letter}");
    let value = value.filter(|_| last);
    match SHORT_SWITCHES.iter().find(|(s, _)| *s == short) {
        Some((_, long)) if !last => out.push(long.to_string()),
        Some((_, long)) => {
            let long = value.map_or(long.to_string(), |v| format!("{long}={v}"));
            push_long(&long, rest, out);
        }
        None => push_value_flag(short, value, out),
    }
}

/// A `-x`, `-x=value` or grouped `-xy` token: one token per letter.
fn push_short(token: &str, rest: &mut Tokens, out: &mut Vec<String>) {
    // `-c=` names no config: the default one, as in vitest
    if token == "-c=" {
        return;
    }
    let (letters, value) = match token[1..].split_once('=') {
        Some((k, v)) => (k, Some(v)),
        None => (&token[1..], None),
    };
    let mut letters = letters.chars().peekable();
    while let Some(letter) = letters.next() {
        let last = letters.peek().is_none();
        push_letter(letter, value, last, rest, out);
    }
}

/// The argv the rest of the CLI reads, each option in the one spelling turbo-test matches, as
/// vitest's parser reads it: kebab-case or camelCase, `--flag=true` / `false`, `--no-flag`,
/// `-x=value` and grouped short flags. What follows `--` is dropped (vitest ignores it). An unknown
/// option stays as typed, for [`option_error`] to name.
pub(crate) fn canonical_argv(raw: &[String]) -> Vec<String> {
    let mut rest: Tokens = raw
        .iter()
        .take_while(|a| *a != "--")
        .cloned()
        .collect::<Vec<_>>()
        .into_iter()
        .peekable();
    let mut out = Vec::new();
    while let Some(token) = rest.next() {
        if token.starts_with("--") {
            push_long(&token, &mut rest, &mut out);
        } else if token.starts_with('-') && token.len() > 1 {
            push_short(&token, &mut rest, &mut out);
        } else {
            out.push(token);
        }
    }
    out
}

/// `key` (`--no-cache`, `--tags-filter`, `--sequence.seed`, `--retry.count`) names a vitest option
/// turbo-test does not support, or a sub-option of one it does.
fn is_vitest_only(key: &str) -> bool {
    let name = key.trim_start_matches('-');
    let name = name.strip_prefix("no-").unwrap_or(name);
    let (head, sub) = match name.split_once('.') {
        Some((head, _)) => (head, true),
        None => (name, false),
    };
    let head = camel_case(head);
    VITEST_ONLY_OPTIONS.contains(&head.as_str())
        || (sub && known_spelling(&format!("--{head}")).is_some())
}

/// The error for a flag no part of turbo-test recognises: vitest's wording for an unknown one, and
/// a plain statement for a vitest option that exists but is not supported.
fn unknown_option_message(key: &str) -> String {
    if is_vitest_only(key) {
        format!("turbo-test: option `{key}` is a Vitest option that turbo-test does not support\n")
    } else {
        format!("turbo-test: Unknown option `{key}`\n")
    }
}

/// Check the option at `args[*i]` (and move `*i` past a value it takes): the error message of an
/// unknown option, an unsupported vitest option, or a missing value.
fn check_option(args: &[&str], i: &mut usize) -> Result<(), String> {
    let a = args[*i];
    let (key, inline) = match a.split_once('=') {
        Some((k, v)) if a.starts_with("--") => (k, Some(v)),
        _ => (a, None),
    };
    let next_is_value = args.get(*i + 1).is_some_and(|n| !n.starts_with('-'));
    match flag_arity(key) {
        // (only this mode keeps modules)
        Some(_) if key == "--clearCache" && !crate::vite_modules::enabled() => {
            Err(unknown_option_message(key))
        }
        None => Err(unknown_option_message(key)),
        Some(Arity::None) if inline.is_some() => {
            Err(refused_value_message(key, inline.unwrap_or_default()))
        }
        Some(Arity::Required) if inline.is_none() && !next_is_value => {
            Err(format!("turbo-test: option `{key}` value is missing\n"))
        }
        Some(Arity::None) => Ok(()),
        Some(_) => {
            *i += usize::from(inline.is_none() && next_is_value);
            Ok(())
        }
    }
}

/// The first option error among `raw` (the argv without the program name), as vitest's CLI throws
/// on an option it does not know: nothing is run for it, the exit code is 1 (turbo-test used to
/// warn and ignore it, running tests the user meant to leave out).
pub fn option_error(raw: &[String]) -> Option<String> {
    let args = canonical_argv(raw);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut i = usize::from(
        args.first()
            .is_some_and(|c| matches!(*c, "run" | "watch" | "dev" | "bench")),
    );
    while i < args.len() {
        if args[i].starts_with('-') && args[i].len() > 1 {
            if let Err(message) = check_option(&args, &mut i) {
                return Some(message);
            }
        }
        i += 1;
    }
    None
}

/// What the CLI does instead of a run, as (text, exit code): `--help` / `-h` print the usage and
/// `--version` / `-v` the version (stdout, 0), like vitest's; a vitest command turbo-test does not
/// implement is an error (stderr, 1) instead of a run (turbo-test#427). Tokens after `--` are
/// ignored.
pub fn meta_command(raw: &[String]) -> Option<(String, i32)> {
    let args = canonical_argv(raw);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let version = format!("turbo-test/{}\n", env!("CARGO_PKG_VERSION"));
    if args.iter().any(|a| matches!(*a, "-h" | "--help")) {
        return Some((format!("{version}{HELP}"), 0));
    }
    if args.iter().any(|a| matches!(*a, "-v" | "--version")) {
        return Some((version, 0));
    }
    if let Some(message) = option_error(raw) {
        return Some((message, 1));
    }
    let cmd = args.first().filter(|c| UNSUPPORTED_COMMANDS.contains(c))?;
    Some((
        format!("turbo-test: `{cmd}` is not supported (turbo-test runs the test files once: `turbo-test run [...filters]`)\n"),
        1,
    ))
}

/// What `prepare` does, computed by `plan` without side effects.
#[derive(Debug, PartialEq)]
pub struct Plan {
    /// Env vars to set (in order) for the runner.
    pub env: Vec<(&'static str, String)>,
    /// Lines to print to stderr (in order).
    pub messages: Vec<String>,
    /// `Ok(argv)` — the effective argv to run with — or `Err(code)` to exit with.
    pub outcome: Result<Vec<String>, i32>,
}

/// Port of cli.js `main()` up to the point of spawning the native binary. Returns the effective
/// argv (forwarded runner flags + resolved absolute test files) for `cli::parse_args` to parse, or
/// exits the process for the terminal cases. `raw` is argv WITHOUT the program name.
pub fn prepare(raw: Vec<String>) -> Vec<String> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    if let Some(list) = named_value(&canonical_argv(&raw), &["--deps-json"]) {
        // (before the config is read, which can end the run)
        let target = cwd.join(list);
        if let Some(error) = crate::deps_json::refusal(&target) {
            eprintln!("{error}");
            std::process::exit(1);
        }
        crate::deps_json::forget(&target);
    }
    let t_host = crate::perf_profile::start();
    ask_vitest::read_config(&raw, &cwd);
    crate::perf_profile::stop(t_host, &crate::perf_profile::HOST_START, 0);
    let t_plan = crate::perf_profile::start();
    let plan = plan(raw, &cwd);
    crate::perf_profile::stop(t_plan, &crate::perf_profile::LAUNCHER_PLAN, 0);
    if let Err(error) = crate::runner::configure_run_config(&plan.env) {
        eprintln!("turbo-test: {error}");
        exit_without_run(&plan.env, 1);
    }
    for (k, v) in &plan.env {
        std::env::set_var(k, v);
    }
    for m in &plan.messages {
        eprintln!("{m}");
    }
    match plan.outcome {
        Ok(argv) => argv,
        Err(code) => exit_without_run(&plan.env, code),
    }
}

/// The folder of the project that a command line runs: `--root` or `--dir` (the last one wins),
/// else the working directory.
pub(crate) fn project_folder(raw: &[String]) -> PathBuf {
    let cwd = std::env::current_dir().unwrap_or_default();
    let args = canonical_argv(raw);
    let named = args.iter().enumerate().rev().find_map(|(i, a)| {
        let (key, value) = a
            .split_once('=')
            .map_or((a.as_str(), None), |(k, v)| (k, Some(v)));
        let next = args.get(i + 1).map(String::as_str);
        matches!(key, "--root" | "-r" | "--dir")
            .then(|| value.or(next.filter(|v| !v.starts_with('-'))))
            .flatten()
    });
    named.map_or_else(|| cwd.clone(), |folder| cwd.join(folder))
}

/// The value a canonical argv gives an option under one of its `names` (the last one wins, as in the
/// plan).
fn named_value(args: &[String], names: &[&str]) -> Option<String> {
    args.iter().enumerate().rev().find_map(|(i, a)| {
        if names.contains(&a.as_str()) {
            return args.get(i + 1).filter(|v| !v.starts_with('-')).cloned();
        }
        let (name, value) = a.split_once('=')?;
        names.contains(&name).then(|| value.to_string())
    })
}

/// Whether the command line sets the number of workers, in any spelling the CLI accepts.
pub(crate) fn names_jobs(raw: &[String]) -> bool {
    canonical_argv(raw).iter().any(|a| {
        let key = a.split_once('=').map_or(a.as_str(), |(key, _)| key);
        matches!(key, "--jobs" | "-j" | "--maxWorkers")
    })
}

/// `--mode` of a run without a Vite host. Not a variable of the environment: tests, and what they
/// start, would see it.
pub(crate) static MODE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// The `retry` of a project that would do something else than in Vitest: `delay` or `condition`.
fn unlike_vitest(
    resolved: &crate::resolved_config::Resolved,
    forward: &[String],
) -> Option<&'static str> {
    let retries = resolved
        .projects
        .iter()
        .map(|project| &project.raw["retry"]);
    let mut retries = retries.filter(|_| !has_flag(forward, "--retry"));
    if retries.clone().any(|retry| retry["condition"] == true) {
        return Some("condition");
    }
    let is_later =
        |retry: &serde_json::Value| retry["delay"].as_f64().is_some_and(|delay| delay > 0.0);
    retries.any(is_later).then_some("delay")
}

/// The regular expression of an alias of the project. Vite's own client aliases (`/@vite/env`,
/// `/@vite/client`) never apply to tests.
fn regex_alias(project: &serde_json::Value) -> Option<&serde_json::Value> {
    let is_of_vite = |alias: &&serde_json::Value| {
        let replacement = alias["replacement"].as_str().unwrap_or_default();
        replacement.starts_with("/@fs/") && replacement.contains("/vite/dist/client/")
    };
    let mut aliases = project["resolve"]["alias"].as_array()?.iter();
    let alias = aliases.find(|alias| !alias["find"].is_string() && !is_of_vite(alias))?;
    Some(&alias["find"])
}

fn forward_bail(resolved: &crate::resolved_config::Resolved, forward: &mut Vec<String>) {
    if !has_flag(forward, "--bail") {
        let bails: std::collections::BTreeSet<usize> = resolved
            .projects
            .iter()
            .filter_map(|p| match p.raw.get("bail") {
                Some(serde_json::Value::Bool(true)) => Some(1),
                Some(serde_json::Value::Number(n)) => {
                    n.as_u64().map(|v| v as usize).filter(|&v| v > 0)
                }
                _ => None,
            })
            .collect();
        if let Some(&bail) = bails.iter().next().filter(|_| bails.len() == 1) {
            forward.push("--bail".into());
            forward.push(bail.to_string());
        }
    }
}

fn inline_dependencies(value: &serde_json::Value, inline: &mut std::collections::BTreeSet<String>) {
    if value.as_bool() == Some(true) {
        inline.insert("*".to_string());
    } else if let Some(entries) = value.as_array() {
        inline.extend(
            entries
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(String::from),
        );
    }
}

/// Plan env and runner flags from a resolved configuration (no static config reading).
fn resolved_config_env(
    resolved: &crate::resolved_config::Resolved,
    env: &mut Vec<(&'static str, String)>,
    forward: &mut Vec<String>,
) -> Result<(), String> {
    forward_bail(resolved, forward);
    let mut aliases = std::collections::BTreeSet::new();
    let mut inline = std::collections::BTreeSet::new();
    for project in &resolved.projects {
        // (this runner leaves them out; only who asked for Vite's config is told)
        if let Some(find) = regex_alias(&project.raw).filter(|_| !resolved.is_automatic) {
            return Err(format!("unsupported regular-expression alias {find}"));
        }
        aliases.extend(crate::resolved_config::alias_records(&project.raw));
        inline_dependencies(&project.raw["deps"]["inline"], &mut inline);
    }
    if !aliases.is_empty() {
        env.push((
            "TURBO_ALIAS",
            aliases.into_iter().collect::<Vec<_>>().join("\u{1e}"),
        ));
    }
    if !inline.is_empty() {
        env.push((
            "TURBO_DEPS_INLINE",
            inline.into_iter().collect::<Vec<_>>().join("\u{1f}"),
        ));
    }
    env.push((
        "TURBO_RUN_CONFIG_EMPTY",
        resolved.root.to_string_lossy().into_owned(),
    ));
    Ok(())
}

/// Every selected file's environment (pragma, else its project's) must be one the runner has.
fn check_resolved_environments(
    resolved: &crate::resolved_config::Resolved,
    files: &[PathBuf],
) -> Result<(), String> {
    for file in files {
        let project = resolved
            .project_of(file)
            .ok_or_else(|| format!("{} is in no resolved project", file.display()))?;
        let source = std::fs::read_to_string(file)
            .map_err(|e| format!("cannot read {}: {e}", file.display()))?;
        crate::resolved_config::check_environment(&crate::resolved_config::file_environment(
            project, &source,
        ))
        .map_err(|e| format!("{}: {e}", file.display()))?;
    }
    Ok(())
}

/// End a run that has no test file to run; `--deps-json` then writes an empty list.
fn exit_without_run(env: &[(&'static str, String)], code: i32) -> ! {
    let value = |name: &str| env.iter().find(|(k, _)| *k == name).map(|(_, v)| v);
    let root = value("TURBO_RUN_HISTORY_ROOT").map_or("", String::as_str);
    let written = value(crate::deps_json::TARGET).map_or(0, |target| {
        crate::deps_json::write_empty(Path::new(target), Path::new(root))
    });
    crate::vite_host::shutdown();
    std::process::exit(code.max(written))
}

fn forced_config_error(path: Option<&Path>) -> Option<String> {
    let path = path?;
    std::fs::read_to_string(path)
        .err()
        .map(|error| format!("Cannot load config {}: {error}", path.display()))
}

fn strip_run_subcommand(raw: &mut Vec<String>) {
    if raw
        .first()
        .is_some_and(|s| matches!(s.as_str(), "run" | "watch" | "dev"))
    {
        raw.remove(0);
    }
}

/// The side-effect-free body of `prepare`: `proc_cwd` is the process cwd (relative file args,
/// `-c` and `--root` resolve against it). Env vars / stderr lines / the exit decision are returned.
pub fn plan(raw: Vec<String>, proc_cwd: &Path) -> Plan {
    let mut raw = canonical_argv(&raw);
    let mut env: Vec<(&'static str, String)> = Vec::new();
    let mut messages: Vec<String> = Vec::new();
    // Accept-and-strip a leading vitest subcommand (`run`/`watch`/`dev`) — turbo-test is always a
    // single run; letting it reach the runner would look like a phantom test-file path.
    let benchmark = raw.first().is_some_and(|arg| arg == "bench");
    if benchmark {
        raw.remove(0);
        env.push(("TURBO_BENCH", "1".into()));
    }
    strip_run_subcommand(&mut raw);

    let mut opts = Opts {
        config: None,
        root: None,
        name_root: None,
        environment: None,
        changed: None,
        since_last_run: false,
        deps_json: None,
        isolate: None,
        globals: false,
        pass_with_no_tests: false,
    };
    let mut forward: Vec<String> = Vec::new(); // runner-side flags, forwarded verbatim
    let mut files: Vec<String> = Vec::new();

    let mut i = 0;
    while i < raw.len() {
        i = plan_arg(&raw, i, &mut opts, &mut forward, &mut files, &mut messages) + 1;
    }

    // Discovery root: --root/--dir override cwd.
    let cwd: PathBuf = match &opts.root {
        Some(r) => absolute_in(proc_cwd, Path::new(r)),
        None => resolved_root().unwrap_or(proc_cwd).to_path_buf(),
    };
    let forced = opts
        .config
        .as_ref()
        .map(|f| absolute_in(proc_cwd, Path::new(f)));

    plan_files(
        opts, proc_cwd, cwd, forced, forward, files, env, messages, benchmark,
    )
}

/// What must hold before the config is read and any test file is looked for. An error (an option
/// without its value, a config that cannot be read) ends the run.
fn plan_env(
    opts: &Opts,
    proc_cwd: &Path,
    cwd: &Path,
    forced: Option<&Path>,
    env: &mut Vec<(&'static str, String)>,
) -> Result<(), String> {
    request_deps_json(opts, proc_cwd, cwd, forced, env)?;
    if let Some(error) = forced_config_error(forced) {
        return Err(error);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn plan_files(
    opts: Opts,
    proc_cwd: &Path,
    cwd: PathBuf,
    forced: Option<PathBuf>,
    mut forward: Vec<String>,
    files: Vec<String>,
    mut env: Vec<(&'static str, String)>,
    mut messages: Vec<String>,
    benchmark: bool,
) -> Plan {
    if let Err(error) = plan_env(&opts, proc_cwd, &cwd, forced.as_deref(), &mut env) {
        return Plan {
            env,
            messages: vec![error],
            outcome: Err(1),
        };
    }
    let pattern = named_value(&forward, &["-t", "--testNamePattern"]);
    if let Some(error) = pattern.and_then(|it| crate::test_settings::pattern_error(&it)) {
        return Plan {
            env,
            messages: vec![format!("turbo-test: {error}")],
            outcome: Err(1),
        };
    }
    let found = find_tests(
        &opts,
        proc_cwd,
        (&cwd, forced.as_deref()),
        benchmark,
        &mut forward,
        &mut env,
    );
    let discovered = match found {
        Ok(found) => found,
        Err(error) => {
            messages.push(error);
            return Plan {
                env,
                messages,
                outcome: Err(1),
            };
        }
    };

    // Resolve the test file set: the discovered files, named relative to the process cwd as
    // vitest's (root-relative) names. Positional arguments are filters, as vitest's: the
    // discovered files whose root-relative path contains one (directories and file paths alike).
    let chosen = |list: Vec<PathBuf>| -> Vec<PathBuf> {
        list.into_iter()
            .filter(|t| {
                files.is_empty() || files.iter().any(|f| filter_matches(&cwd, proc_cwd, f, t))
            })
            .map(|t| t.strip_prefix(proc_cwd).map(Path::to_path_buf).unwrap_or(t))
            .collect()
    };
    let mut test_files = chosen(discovered.files);
    let types = unchecked_types(&chosen(discovered.type_tests));
    let notes = types.into_iter().chain(ask_vitest::unread_note());
    notes.for_each(|note| push_note(&mut env, note));
    if test_files.is_empty() {
        // vitest: exit 1 (0 with --passWithNoTests), the filters, include and exclude
        let code = i32::from(!opts.pass_with_no_tests);
        messages.push(no_files_message(code, &files, &cwd, forced.as_deref()));
        return Plan {
            env,
            messages,
            outcome: Err(code),
        };
    }

    // Select changed tests and transitive importers before applying the last-run filter.
    if let Some(code) = filter_git_changes(
        &opts,
        &cwd,
        proc_cwd,
        forced.as_deref(),
        &mut test_files,
        &mut messages,
    ) {
        return Plan {
            env,
            messages,
            outcome: Err(code),
        };
    }

    if let Some(code) = keep_since_last_run(
        &opts,
        &cwd,
        proc_cwd,
        forced.as_deref(),
        &mut test_files,
        &mut env,
        &mut messages,
    ) {
        return Plan {
            env,
            messages,
            outcome: Err(code),
        };
    }

    push_global_selection(&cwd, forced.as_deref(), &files, &opts, &mut env);

    // Effective argv for the runner loop: forwarded flags, then resolved files.
    let mut out = forward;
    out.extend(test_files.into_iter().map(|f| f.display().to_string()));
    Plan {
        env,
        messages,
        outcome: Ok(out),
    }
}

/// Apply the settings of the config and find the test files that it selects.
fn find_tests(
    opts: &Opts,
    proc_cwd: &Path,
    (cwd, forced): (&Path, Option<&Path>),
    benchmark: bool,
    forward: &mut Vec<String>,
    env: &mut Vec<(&'static str, String)>,
) -> Result<Found, String> {
    let error = |error: String| format!("turbo-test: {error}");
    if let Some(resolved) = crate::resolved_config::active() {
        push_opts_env(opts, proc_cwd, env);
        // (`--config` names the only config: one of Jest beside it does not count)
        let nested = u8::from(forced.is_none()).to_string();
        env.push(("TURBO_RUN_CONFIG_NESTED_JEST", nested));
        return apply_resolved(resolved, forward, env).map_err(error);
    }
    let covered = push_config_literals(cwd, forced, forward, env)?;
    config_env(opts, proc_cwd, cwd, forced, env);
    config_forward(cwd, forced, forward, covered);
    let dir_given = opts.root != opts.name_root;
    discover_checked_mode(cwd, forced, benchmark, dir_given).map_err(error)
}

fn apply_resolved(
    resolved: &crate::resolved_config::Resolved,
    forward: &mut Vec<String>,
    env: &mut Vec<(&'static str, String)>,
) -> Result<Found, String> {
    push_resolved_coverage(resolved, forward, env)?;
    resolved_config_env(resolved, env, forward)?;
    let tags = crate::tags_config::read(resolved.projects.iter().map(|p| &p.raw))?;
    push_tags(tags, forward, env)?;
    let files = resolved.files();
    check_resolved(resolved, &files, forward, env)?;
    push_runner_options(resolved, forward, env);
    let type_tests = resolved.type_tests();
    Ok(Found { files, type_tests })
}

/// What this runner cannot do stops a run that asked for Vite's config. Another one goes on, as it
/// does with a config that it parses, unless a failure could be missed, and says at its end what differs.
fn check_resolved(
    resolved: &crate::resolved_config::Resolved,
    files: &[PathBuf],
    forward: &[String],
    env: &mut Vec<(&'static str, String)>,
) -> Result<(), String> {
    if !resolved.is_automatic {
        check_resolved_environments(resolved, files)?;
    }
    let retry = crate::test_settings::RETRY_OPTIONS;
    match unlike_vitest(resolved, forward) {
        Some("delay") if resolved.is_automatic => {
            push_note(env, format!("turbo-test: warning: {retry}"));
            Ok(())
        }
        Some(_) => Err(retry.to_string()),
        None => Ok(()),
    }
}

/// The options of this runner that a config can have, and `includeTaskLocation`.
fn push_runner_options(
    resolved: &crate::resolved_config::Resolved,
    forward: &mut Vec<String>,
    env: &mut Vec<(&'static str, String)>,
) {
    let mut projects = resolved.projects.iter().map(|project| &project.raw);
    if projects.clone().any(|it| it["includeTaskLocation"] == true) {
        env.push(("TURBO_TASK_LOCATION", "1".to_string()));
    }
    let version = projects.find_map(|project| project["nodeFeatures"].as_u64());
    push_node_features(version.map(|it| it.to_string()), forward);
}

/// What a run says at its end about the files whose types are not checked.
fn unchecked_types(files: &[PathBuf]) -> Option<String> {
    const SHOWN: usize = 5;
    let names = files
        .iter()
        .take(SHOWN)
        .map(|file| file.display().to_string());
    let mut names = names.collect::<Vec<_>>().join(", ");
    if files.len() > SHOWN {
        names.push_str(&format!(" and {} more", files.len() - SHOWN));
    }
    (!files.is_empty()).then(|| format!("turbo-test: warning: test.typecheck is enabled in the config, and this runner does not check types. Not checked: {names}. Check them with `vitest run --typecheck.only`"))
}

fn filter_git_changes(
    opts: &Opts,
    cwd: &Path,
    proc_cwd: &Path,
    forced: Option<&Path>,
    files: &mut Vec<PathBuf>,
    messages: &mut Vec<String>,
) -> Option<i32> {
    let since = opts.changed.as_ref().filter(|_| !opts.since_last_run)?;
    keep_changed(since, cwd, proc_cwd, forced, files, messages)
}

/// The folder recorded dependencies belong to: `--root`, or the current directory.
fn record_root(opts: &Opts, proc_cwd: &Path) -> PathBuf {
    let root = opts.name_root.as_ref();
    root.map_or_else(
        || proc_cwd.to_path_buf(),
        |root| absolute_in(proc_cwd, Path::new(root)),
    )
}

/// Make the runner record what each test file depends on.
fn record_dependencies(
    opts: &Opts,
    proc_cwd: &Path,
    cwd: &Path,
    forced: Option<&Path>,
    env: &mut Vec<(&'static str, String)>,
) {
    let text = |path: &Path| path.to_string_lossy().into_owned();
    if let Some(path) = forced {
        env.push(("TURBO_TRACK_FORCED_CONFIG", text(path)));
    }
    if let Some(config) = crate::vite_watch::config(cwd, forced) {
        env.push(("TURBO_VITE_WATCH_CONFIG", text(&config)));
    }
    env.push(("TURBO_RECORD_DEPENDENCIES", "1".into()));
    let root = record_root(opts, proc_cwd);
    env.push(("TURBO_RUN_HISTORY_ROOT", text(&root)));
}

/// `--deps-json <file>`: record dependencies, and tell the runner where to list them.
fn request_deps_json(
    opts: &Opts,
    proc_cwd: &Path,
    cwd: &Path,
    forced: Option<&Path>,
    env: &mut Vec<(&'static str, String)>,
) -> Result<(), String> {
    let Some(target) = &opts.deps_json else {
        return Ok(());
    };
    if target.is_empty() {
        return Err("turbo-test: --deps-json needs a file name".into());
    }
    let target = absolute_in(proc_cwd, Path::new(target));
    if let Some(error) = crate::deps_json::refusal(&target) {
        return Err(error);
    }
    env.push((
        crate::deps_json::TARGET,
        target.to_string_lossy().into_owned(),
    ));
    record_dependencies(opts, proc_cwd, cwd, forced, env);
    Ok(())
}

fn keep_since_last_run(
    opts: &Opts,
    cwd: &Path,
    proc_cwd: &Path,
    forced: Option<&Path>,
    files: &mut Vec<PathBuf>,
    env: &mut Vec<(&'static str, String)>,
    messages: &mut Vec<String>,
) -> Option<i32> {
    if !opts.since_last_run {
        return None;
    }
    if find_config(cwd, forced)
        .and_then(|config| value_after_key(&strip_comments(&config.text), "cache"))
        .is_some_and(|value| value.trim().starts_with("false"))
    {
        messages.push("turbo-test: --since-last-run requires the test cache to be enabled.".into());
        return Some(1);
    }
    if opts.deps_json.is_none() {
        record_dependencies(opts, proc_cwd, cwd, forced, env);
    }
    env.push(("TURBO_RUN_HISTORY", "1".into()));
    let history_root = record_root(opts, proc_cwd);
    let cache = crate::run_history::load(&history_root);
    files.retain(|file| crate::run_history::changed(&cache, &absolute_in(proc_cwd, file)));
    if files.is_empty() {
        messages.push("turbo-test: --since-last-run: no changed test files — exiting 0.".into());
        return Some(0);
    }
    None
}

/// `plan`'s handling of the argument at `i` (into `opts`, `forward`, `files`, `messages`); the
/// index of the last token it consumed.
fn plan_arg(
    raw: &[String],
    mut i: usize,
    opts: &mut Opts,
    forward: &mut Vec<String>,
    files: &mut Vec<String>,
    messages: &mut Vec<String>,
) -> usize {
    let a = raw[i].clone();
    // `--key=value` inline form for launcher value-flags.
    let (key, inline_val): (&str, Option<String>) = match a.find('=') {
        Some(eq) if a.starts_with("--") => (&a[..eq], Some(a[eq + 1..].to_string())),
        _ => (a.as_str(), None),
    };
    if launcher_flag(key, opts, &mut || take_val(raw, &mut i, &inline_val)) {
        return i;
    }
    if let Some(end) = handle_dotted_vitest_flag(raw, i, &a, key, &inline_val, forward) {
        return end;
    }
    if !flag_takes_value(&a) {
        push_plain_arg(a, forward, files);
        return i;
    }
    forward_value_flag(raw, i, a, forward, messages)
}

/// `plan_arg`'s dotted-vitest-flag arm (`--sequence.seed 123`, `--browser.name chromium`, …).
/// Drops the flag and, when the next token is its value (a non-flag), that too — otherwise the
/// orphaned value token would be mistaken for a test-file path and hard-fail the run. Returns the
/// new `i` when this arm matched, `None` to fall through.
fn handle_dotted_vitest_flag(
    raw: &[String],
    mut i: usize,
    a: &str,
    key: &str,
    inline_val: &Option<String>,
    forward: &mut Vec<String>,
) -> Option<usize> {
    if a == SEQUENCE_CONCURRENT {
        forward.push(a.to_string());
        return Some(i);
    }
    if key.starts_with("--sequence") || key.starts_with("--browser") || key.starts_with("--inspect")
    {
        let _ = take_val(raw, &mut i, inline_val);
        return Some(i);
    }
    None
}

/// Dispatch a non-value-taking argument: a flag goes to `forward`, a non-empty bare token to
/// `files`. An empty token (a stray `""` from a shell wrapper) is dropped — as a filter it would
/// match every test file.
fn push_plain_arg(a: String, forward: &mut Vec<String>, files: &mut Vec<String>) {
    if a.starts_with('-') {
        forward.push(a);
    } else if !a.is_empty() {
        files.push(a);
    }
}

/// Forward a value-taking flag `a` at `i`, consuming its following value when one is present
/// (so the runner does not misread a test-file path as the value). Returns the new `i`. When no
/// value follows, the flag is dropped with a message (a `--coverage-*` one still implies
/// `--coverage`, as it does in the runner).
fn forward_value_flag(
    raw: &[String],
    i: usize,
    a: String,
    forward: &mut Vec<String>,
    messages: &mut Vec<String>,
) -> usize {
    if i + 1 < raw.len() && !raw[i + 1].starts_with('-') {
        forward.push(a);
        forward.push(raw[i + 1].clone());
        return i + 1;
    }
    messages.push(format!("turbo-test: ignoring '{a}': missing value"));
    if a.starts_with("--coverage") {
        forward.push("--coverage".to_string());
    }
    i
}

/// The value of the launcher value-flag at `*i`: inline `=v`, else the next non-flag token
/// (`*i` then moves onto it).
fn take_val(raw: &[String], i: &mut usize, inline: &Option<String>) -> Option<String> {
    if let Some(v) = inline.clone() {
        return Some(v);
    }
    if *i + 1 < raw.len() && !raw[*i + 1].starts_with('-') {
        *i += 1;
        return Some(raw[*i].clone());
    }
    None
}

/// A launcher flag `key` applied to `opts` (its value from `take_val`); whether it was one.
fn launcher_flag(key: &str, opts: &mut Opts, take_val: &mut dyn FnMut() -> Option<String>) -> bool {
    match key {
        "--passWithNoTests" => opts.pass_with_no_tests = true,
        "-c" | "--config" => opts.config = take_val(),
        // vitest distinguishes --root (project root) from --dir (test scan dir); turbo-test
        // scans the project root, so both override the discovery directory (last wins). Only
        // --root moves the base the files are named from (vitest's root).
        "--root" | "-r" | "--dir" => {
            opts.root = take_val();
            if key != "--dir" {
                opts.name_root = opts.root.clone();
            }
        }
        "--environment" => opts.environment = take_val(),
        // `--changed`'s arg is OPTIONAL: a following non-flag token is the `since` ref.
        "--changed" => {
            let value = take_val().unwrap_or_else(|| "true".to_string());
            opts.changed = (value != "false").then_some(value);
        }
        "--no-changed" => opts.changed = None,
        "--since-last-run" | "--sinceLastRun" => opts.since_last_run = true,
        "--deps-json" => opts.deps_json = Some(take_val().unwrap_or_default()),
        "--no-since-last-run" | "--no-sinceLastRun" => opts.since_last_run = false,
        "--isolate" => opts.isolate = Some(true),
        "--no-isolate" => opts.isolate = Some(false),
        // Globals are ALWAYS on in turbo-test; accept both spellings as no-ops.
        "--globals" => opts.globals = true,
        "--no-globals" => opts.globals = false,
        "--fileParallelism" => {}
        // vitest VALUE-taking flags with no effect on a native single-run runner. Consume the
        // flag AND its value HERE (inline `=v` or the next non-flag token) and drop both, so the
        // runner never sees them — the runner must NOT re-consume a value that may be absent
        // (a trailing `--pool`) and swallow a real test-file arg instead. `--no-file-parallelism`
        // is intentionally NOT here: it maps to real behavior (jobs=1) and is forwarded below.
        "--pool" | "--mode" | "--project" | "--exclude" => {
            let _ = take_val();
        }
        // Boolean / no-effect vitest flags — dropped (NO value consumed, so a following test
        // file isn't eaten).
        "--run"
        | "--clearCache" // (`ask_vitest` has seen it)
        | "--watch"
        | "-w"
        | "--no-watch"
        | "--logHeapUsage"
        | "--hideSkippedTests"
        | "--disableConsoleIntercept"
        | "--dom"
        | "--segfaultRetry"
        | "--printConsoleTrace"
        | "--color"
        | "--no-color"
        | "--inspect"
        | "--inspect-brk" => {}
        _ => return false,
    }
    true
}

/// Evaluate only when explicitly requested; never discover installed plugins.
fn push_ts_jest_mapper(
    cwd: &Path,
    forced: Option<&Path>,
    env: &mut Vec<(&'static str, String)>,
) -> Result<(), String> {
    if let Some(project) = crate::plugin_transforms::validate_vite(cwd)? {
        let compiler = crate::plugin_transforms::project_metadata(Path::new(&project))?;
        env.push(("TURBO_COMPAT_COMPILER", compiler));
        env.push(("TURBO_TSCONFIG_PROJECT", project));
    }
    let ts_jest = crate::plugin_transforms::ts_jest_enabled();
    let reporters = crate::plugin_reporters::enabled();
    if !ts_jest && !reporters {
        return Ok(());
    }
    let source = find_config(cwd, forced)
        .and_then(|config| config.source)
        .or_else(|| crate::plugin_transforms::jest_config(cwd));
    let Some(source) = source else {
        return if ts_jest {
            Err("TURBO_TS_JEST_COMPAT requires a Jest config".into())
        } else {
            Ok(())
        };
    };
    push_plugin_config(&source, ts_jest, reporters, env)
}

fn push_plugin_config(
    source: &Path,
    ts_jest: bool,
    reporters: bool,
    env: &mut Vec<(&'static str, String)>,
) -> Result<(), String> {
    let dir = source.parent().unwrap_or(Path::new("."));
    let value = if ts_jest {
        evaluate_ts_jest_config(source, dir)?
    } else {
        crate::plugin_transforms::reporter_metadata(dir, Some(source))?
    };
    if reporters {
        validate_reporter_metadata(&value)?;
    }
    if ts_jest {
        env.push(("TURBO_EVALUATED_MAPPER", value));
    }
    Ok(())
}

fn evaluate_ts_jest_config(source: &Path, dir: &Path) -> Result<String, String> {
    let text = std::fs::read_to_string(source).map_err(|error| error.to_string())?;
    if forced_jest_default(source, &text).is_none() {
        return Err("TURBO_TS_JEST_COMPAT requires the selected config to be a Jest config".into());
    }
    crate::plugin_transforms::evaluated_mapper(dir, Some(source))
}

fn validate_reporter_metadata(value: &str) -> Result<(), String> {
    let metadata = serde_json::from_str(value)
        .map_err(|error| format!("Invalid reporter config metadata: {error}"))?;
    crate::plugin_reporters::validate_config_metadata(&metadata)
}

/// The runner env `plan` derives from `opts` and the vitest config.
fn config_env(
    opts: &Opts,
    proc_cwd: &Path,
    cwd: &Path,
    forced: Option<&Path>,
    env: &mut Vec<(&'static str, String)>,
) {
    push_opts_env(opts, proc_cwd, env);
    push_config_env(opts, cwd, forced, env);
}

/// Opts-only switches: `--root`, `--passWithNoTests`, `--isolate`.
/// The `root` that Vite resolved.
fn resolved_root() -> Option<&'static Path> {
    crate::resolved_config::active().map(|it| it.root.as_path())
}

fn push_opts_env(opts: &Opts, proc_cwd: &Path, env: &mut Vec<(&'static str, String)>) {
    // `--root`: the reports name the files relative to it (cli.rs `display_names`).
    let given = opts.name_root.as_ref();
    let given = given.map(|root| absolute_in(proc_cwd, Path::new(root)));
    let of_config = || resolved_root().filter(|root| *root != proc_cwd);
    if let Some(root) = given.or_else(|| of_config().map(Path::to_path_buf)) {
        env.push(("TURBO_ROOT", root.display().to_string()));
    }

    // `--passWithNoTests` also covers a test file that collects no test at all (vitest: no
    // "No test suite found in file" error) → the runtime reads it per file.
    if opts.pass_with_no_tests {
        env.push(("TURBO_PASS_WITH_NO_TESTS", "1".to_string()));
    }

    if opts.globals {
        env.push(("TURBO_TEST_GLOBALS", "1".to_string()));
    }

    // `--isolate` / `--no-isolate` → the runner's reuse env switches (read per-file in runner.rs).
    match opts.isolate {
        Some(false) => env.push(("TURBO_REUSE_ISOLATE", "1".to_string())),
        Some(true) => env.push(("TURBO_NO_REUSE", "1".to_string())),
        None => {}
    }
}

/// Plugins whose use leaves vite's resolve conditions alone.
const NEUTRAL_PLUGINS: &[&str] = &[
    "@vitejs/plugin-react",
    "@vitejs/plugin-react-swc",
    "@vitejs/plugin-react-oxc",
    "@vitejs/plugin-vue",
    "@vitejs/plugin-vue-jsx",
    "vite-tsconfig-paths",
    "vite-plugin-svgr",
];

/// The solid plugins: they add the `browser` condition (in every environment) unless
/// `solid({ ssr: true })`. Their `solid` condition is left out: it selects untransformed Solid JSX.
const SOLID_PLUGINS: &[&str] = &["vite-plugin-solid", "vitest-plugin-solid"];

/// The objects of a config whose keys decide conditions, by their path from the config object.
const OPTION_OBJECTS: &[&str] = &["", "resolve", "ssr", "ssr.resolve"];

/// Imports a config can have that are not plugins.
fn is_not_a_plugin(source: &str) -> bool {
    matches!(source, "vite" | "vitest" | "path" | "url" | "fs" | "os")
        || source.starts_with("node:")
        || source.starts_with("vite/")
        || source.starts_with("vitest/")
}

/// The sources the config imports (`from '…'`, `import '…'`, `import('…')`, `require('…')`).
fn config_import_sources(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for marker in ["from", "import", "import(", "require("] {
        for (at, _) in text.match_indices(marker) {
            let rest = text[at + marker.len()..].trim_start();
            if rest.starts_with(['\'', '"', '`']) {
                out.extend(extract_quoted(rest).into_iter().next());
            }
        }
    }
    out
}

/// A plugin whose conditions turbo-test knows, or an import that is no plugin.
fn known_source(source: &str) -> bool {
    is_not_a_plugin(source) || NEUTRAL_PLUGINS.contains(&source) || SOLID_PLUGINS.contains(&source)
}

/// The source of the default import named `name`.
fn import_source(text: &str, name: &str) -> Option<String> {
    text.match_indices("import ").find_map(|(at, found)| {
        let rest = text[at + found.len()..].trim_start();
        let rest = rest.strip_prefix(name)?.trim_start().strip_prefix("from")?;
        extract_quoted(rest).into_iter().next()
    })
}

/// A key of an object literal in the config text.
struct ConfigKey<'a> {
    /// the keys of the objects around it, from the config object's (`ssr.resolve`); `?` for an
    /// object that is not a key's value
    path: String,
    key: &'a str,
    /// the text after its `:`; `None` for a shorthand property or a spread
    value: Option<&'a str>,
}

/// The scan of a config's brackets and object keys.
#[derive(Default)]
struct KeyScan<'a> {
    /// the open brackets, each with the key it is the value of
    open: Vec<(u8, &'a str)>,
    keys: Vec<ConfigKey<'a>>,
    quote: Option<u8>,
    unbalanced: bool,
}

fn is_ident(c: u8) -> bool {
    c == b'_' || c == b'$' || c.is_ascii_alphanumeric()
}

/// The identifier `s` ends with.
fn ident_tail(s: &str) -> &str {
    let start = s.bytes().rposition(|c| !is_ident(c)).map_or(0, |i| i + 1);
    &s[start..]
}

/// What the bracket after `before` is the value of: a key, an import clause or destructuring
/// pattern (`import`), or something else (`?`).
fn opener_key(before: &str) -> &str {
    let before = before.trim_end();
    if let Some(key) = before.strip_suffix(':') {
        return ident_tail(key.trim_end().trim_end_matches(['\'', '"']));
    }
    match ident_tail(before) {
        "import" | "const" | "let" | "var" => "import",
        _ => "?",
    }
}

impl<'a> KeyScan<'a> {
    /// The path of the object the scan is directly in; `None` outside an object, in a call's
    /// arguments, or in an import clause.
    fn path(&self) -> Option<String> {
        if self.open.last()?.0 != b'{' {
            return None;
        }
        let root = self.open.iter().position(|(c, _)| *c == b'{')?;
        let inside = &self.open[root..];
        if inside.iter().any(|(c, k)| *c == b'(' || *k == "import") {
            return None;
        }
        let keys = inside[1..].iter().filter(|(c, _)| *c == b'{');
        Some(keys.map(|(_, k)| *k).collect::<Vec<_>>().join("."))
    }

    fn push_key(&mut self, key: &'a str, value: Option<&'a str>) {
        if let Some(path) = self.path() {
            self.keys.push(ConfigKey { path, key, value });
        }
    }

    /// The identifier `text[at..end]`, recorded when it is a property of an object.
    fn word(&mut self, text: &'a str, at: usize, end: usize) {
        if !text[..at].trim_end().ends_with(['{', ',']) {
            return;
        }
        let next = skip_ws(text.as_bytes(), end);
        match text.as_bytes().get(next) {
            Some(b':') => self.push_key(&text[at..end], Some(text[next + 1..].trim_start())),
            Some(b',' | b'}') => self.push_key(&text[at..end], None),
            _ => {}
        }
    }

    /// A quoted property name (`'conditions':`) at `at`, recorded like a bare one; the index after
    /// it.
    fn quoted_key(&mut self, text: &'a str, at: usize) -> Option<usize> {
        let b = text.as_bytes();
        let quote = *b.get(at).filter(|c| matches!(c, b'\'' | b'"'))?;
        let end = at + 1 + b[at + 1..].iter().take_while(|c| is_ident(**c)).count();
        let colon = skip_ws(b, end + 1);
        let property = b.get(end) == Some(&quote) && b.get(colon) == Some(&b':');
        if !property || !text[..at].trim_end().ends_with(['{', ',']) {
            return None;
        }
        self.push_key(&text[at + 1..end], Some(text[colon + 1..].trim_start()));
        Some(end + 1)
    }

    /// Scan the token at `at`; the index after it.
    fn step(&mut self, text: &'a str, at: usize) -> usize {
        let b = text.as_bytes();
        if is_ident(b[at]) {
            let end = at + b[at..].iter().take_while(|c| is_ident(**c)).count();
            self.word(text, at, end);
            return end;
        }
        if b[at..].starts_with(b"...") {
            self.push_key("...", None);
            return at + 3;
        }
        if let Some(next) = self.quoted_key(text, at) {
            return next;
        }
        self.punctuation(text, at);
        at + 1
    }

    /// A quote or bracket at `at`.
    fn punctuation(&mut self, text: &'a str, at: usize) {
        match text.as_bytes()[at] {
            c @ (b'\'' | b'"' | b'`') => self.quote = Some(c),
            c @ (b'{' | b'[' | b'(') => self.open.push((c, opener_key(&text[..at]))),
            b'}' | b']' | b')' => self.unbalanced |= self.open.pop().is_none(),
            _ => {}
        }
    }
}

/// The object keys of the comment-free config `text`, and whether its quotes and brackets
/// balance (else the keys cannot be trusted).
fn config_keys(text: &str) -> (Vec<ConfigKey<'_>>, bool) {
    let b = text.as_bytes();
    let mut scan = KeyScan::default();
    let mut i = 0;
    while i < b.len() {
        i = match skip_non_code(b, i, &mut scan.quote) {
            Some(next) => next,
            None => scan.step(text, i),
        };
    }
    let balanced = !scan.unbalanced && scan.open.is_empty() && scan.quote.is_none();
    (scan.keys, balanced)
}

/// What the config's imports and `plugins` mean for package conditions.
#[derive(Debug, PartialEq)]
enum PluginConditions {
    /// proven: no plugin, or only ones that leave them alone
    Unchanged,
    /// proven: a plugin that adds `browser`
    Browser,
    /// the text does not prove which plugins and conditions apply
    Unknown,
}

/// The inside of the array literal `v` starts with, when nothing is done to it afterwards.
fn whole_array(v: &str) -> Option<&str> {
    let inner = array_inner(v)?;
    let after = v[inner.len() + 2..].trim_start();
    after.starts_with([',', '}']).then_some(inner)
}

/// The value of a solid plugin's `ssr` option as whether it adds `browser`: not with `true`;
/// `None` when it is not a literal.
fn ssr_browser(ssr: Option<String>) -> Option<bool> {
    let Some(ssr) = ssr else {
        return Some(true);
    };
    if ssr.starts_with("true") {
        return Some(false);
    }
    ssr.starts_with("false").then_some(true)
}

/// Whether `solid(args)` adds `browser`; `None` when `args` cannot be read.
fn solid_browser(args: &str) -> Option<bool> {
    let args = args.trim();
    if args.is_empty() {
        return Some(true);
    }
    let quoted = args.contains("'ssr'") || args.contains("\"ssr\"");
    let literal = args.starts_with('{') && !args.contains("...") && !quoted;
    let readable = literal && !shorthand_property(args, "ssr");
    readable.then(|| ssr_browser(value_after_key(args, "ssr")))?
}

/// Whether the `plugins` element (a call of an imported plugin) adds `browser`; `None` when
/// turbo-test does not know it.
fn plugin_call(element: &str, text: &str) -> Option<bool> {
    let (name, args) = element.strip_suffix(')')?.split_once('(')?;
    let source = import_source(text, name.trim())?;
    if SOLID_PLUGINS.contains(&source.as_str()) {
        return solid_browser(args);
    }
    NEUTRAL_PLUGINS.contains(&source.as_str()).then_some(false)
}

/// Whether any plugin of the `plugins` array adds `browser`; `None` when one is unknown.
fn plugin_list(inner: &str, text: &str) -> Option<bool> {
    split_top_level(inner)
        .iter()
        .filter(|e| !e.is_empty())
        .try_fold(false, |browser, e| Some(plugin_call(e, text)? || browser))
}

/// `value` is an array of string literals.
fn is_string_array(value: Option<&str>) -> bool {
    value
        .and_then(array_inner)
        .is_some_and(|inner| !has_code_outside_quotes(inner))
}

/// Whether an object key leaves the conditions readable from the text.
fn object_proven(k: &ConfigKey) -> bool {
    let path = k.path.as_str();
    let object = k.value.is_some_and(|v| v.starts_with('{'));
    match k.key {
        "..." => !OPTION_OBJECTS.contains(&path),
        "projects" | "extends" | "workspace" | "environments" => false,
        "resolve" => ["", "ssr"].contains(&path) && object,
        "ssr" => !path.is_empty() || object,
        _ => true,
    }
}

/// Whether the key leaves the conditions readable from the text.
fn key_proven(k: &ConfigKey) -> bool {
    match k.key {
        "conditions" | "mainFields" => {
            ["resolve", "ssr.resolve"].contains(&k.path.as_str()) && is_string_array(k.value)
        }
        _ => object_proven(k),
    }
}

/// The `plugins` of the config: whether they add `browser`; `None` when they are not proven.
fn proven_plugins(text: &str, keys: &[ConfigKey]) -> Option<bool> {
    let mut lists = keys.iter().filter(|k| k.key == "plugins").peekable();
    let imports_solid = config_import_sources(text)
        .iter()
        .any(|s| SOLID_PLUGINS.contains(&s.as_str()));
    if imports_solid && lists.peek().is_none() {
        return None;
    }
    lists.try_fold(false, |browser, k| {
        let inner = k
            .value
            .filter(|_| k.path.is_empty())
            .and_then(whole_array)?;
        Some(plugin_list(inner, text)? || browser)
    })
}

/// The text reaches into an option by member access (`config.resolve.conditions = …`,
/// `config.plugins.push(…)`), which the keys do not show.
fn reaches_into_options(text: &str) -> bool {
    [".resolve", ".ssr", ".conditions", ".mainFields", ".plugins"]
        .iter()
        .any(|member| {
            text.match_indices(member)
                .any(|(at, _)| changes_member(member, &text[at + member.len()..]))
        })
}

/// Whether `rest`, the text after the member access `member`, uses that option. `resolve` and `ssr`
/// are also method and flag names (`path.resolve(…)`): only an assignment or a further access.
fn changes_member(member: &str, rest: &str) -> bool {
    if rest.bytes().next().is_some_and(is_ident) {
        return false;
    }
    !matches!(member, ".resolve" | ".ssr") || rest.trim_start().starts_with(['=', '.', '['])
}

/// `rest`, what follows `import(` or `require(`, is one string literal.
fn names_its_module(rest: &str) -> bool {
    let mut chars = rest.trim_start().chars();
    let Some(quote @ ('\'' | '"' | '`')) = chars.next() else {
        return false;
    };
    chars
        .as_str()
        .split_once(quote)
        .is_some_and(|(_, after)| after.trim_start().starts_with([')', ',']))
}

/// The config loads a module whose name is not in its text.
fn loads_unnamed_module(text: &str) -> bool {
    ["import(", "require("].iter().any(|call| {
        text.match_indices(call)
            .any(|(at, _)| !names_its_module(&text[at + call.len()..]))
    })
}

/// Whether nothing in the config's text hides conditions from it.
fn config_readable(text: &str, keys: &[ConfigKey]) -> bool {
    !text.contains("mergeConfig")
        && !reaches_into_options(text)
        && !loads_unnamed_module(text)
        && keys.iter().all(key_proven)
        && config_import_sources(text).iter().all(|s| known_source(s))
}

fn plugin_conditions(text: &str) -> PluginConditions {
    let (keys, balanced) = config_keys(text);
    let readable = balanced && config_readable(text, &keys);
    match proven_plugins(text, &keys).filter(|_| readable) {
        None => PluginConditions::Unknown,
        Some(true) => PluginConditions::Browser,
        Some(false) => PluginConditions::Unchanged,
    }
}

/// `key` is an object property written in its shorthand form (`{ conditions }`: the value is a
/// variable).
fn shorthand_property(text: &str, key: &str) -> bool {
    let b = text.as_bytes();
    text.match_indices(key).any(|(at, _)| {
        let after = skip_ws(b, at + key.len());
        value_key_prev_ok(b, at) && matches!(b.get(after), Some(b',' | b'}'))
    })
}

/// `s` has an identifier or `.` outside its quoted strings.
fn has_code_outside_quotes(s: &str) -> bool {
    let mut quote: Option<char> = None;
    for c in s.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if matches!(c, '\'' | '"' | '`') => quote = Some(c),
            None if c.is_alphanumeric() || matches!(c, '.' | '_' | '$') => return true,
            None => {}
        }
    }
    false
}

/// The inside of the array literal `v` starts with (up to its closing bracket); `None` when `v` is
/// not one.
fn array_inner(v: &str) -> Option<&str> {
    let body = v.strip_prefix('[')?;
    let mut depth = 1usize;
    let mut quote: Option<char> = None;
    for (i, c) in body.char_indices() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"' | '`') => quote = Some(c),
            (None, '[') => depth += 1,
            (None, ']') => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return Some(&body[..i]);
        }
    }
    None
}

/// The strings of the config object's `<path>.<key>` array (also of an object a function body
/// returns), joined for the env.
fn config_list(keys: &[ConfigKey], path: &str, key: &str) -> String {
    keys.iter()
        .filter(|k| k.key == key && k.path.trim_start_matches("?.") == path)
        .find_map(|k| k.value.and_then(array_inner))
        .map(|inner| extract_quoted(inner).join("\u{1f}"))
        .unwrap_or_default()
}

/// The config's `ssr.noExternal` package names (`*` for `true`), which vitest inlines like
/// `server.deps.inline`. RegExp entries are not read.
fn no_external_list(keys: &[ConfigKey]) -> String {
    let value = keys
        .iter()
        .find(|k| k.key == "noExternal" && k.path.trim_start_matches("?.") == "ssr")
        .and_then(|k| k.value)
        .unwrap_or_default();
    if value.starts_with("true") {
        return "*".to_string();
    }
    let one = value.split([',', '}']).next().unwrap_or_default();
    extract_quoted(array_inner(value).unwrap_or(one)).join("\u{1f}")
}

/// The version of the `vite-plugin-solid` installed for the config in `dir`.
fn solid_plugin_version(dir: &Path) -> Option<Vec<u32>> {
    let manifest = dir.ancestors().find_map(|a| {
        std::fs::read_to_string(a.join("node_modules/vite-plugin-solid/package.json")).ok()
    })?;
    let manifest: serde_json::Value = serde_json::from_str(&manifest).ok()?;
    let version = manifest["version"].as_str()?;
    version
        .split(['.', '-'])
        .take(3)
        .map(|n| n.parse().ok())
        .collect()
}

/// Before 2.11.15 the solid plugin's `browser` reaches what Node is given too, so the externalised
/// packages of a DOM file get it as well (`TURBO_PLUGIN_BROWSER=all`).
fn widen_plugin_browser(dir: &Path, env: &mut [(&'static str, String)]) {
    if solid_plugin_version(dir).is_some_and(|v| v.as_slice() < [2, 11, 15].as_slice()) {
        env.iter_mut()
            .filter(|(name, _)| *name == "TURBO_PLUGIN_BROWSER")
            .for_each(|(_, value)| *value = "all".to_string());
    }
}

/// `resolve.conditions`, `resolve.mainFields` and `ssr.resolve.conditions` of the config, and the
/// plugins' share, as the env the runner resolves packages with (vitest: a DOM environment reads
/// `resolve.*`, the node one `ssr.resolve.*`). A config whose text does not prove which plugins
/// and conditions apply keeps the browser-like DOM set (`TURBO_DOM_LEGACY_CONDITIONS`): a plugin
/// may add the conditions a framework needs, and a browser build for a DOM test is a smaller fault
/// than a framework's server build.
fn package_condition_env(config_text: &str) -> Vec<(&'static str, String)> {
    let text = strip_comments(config_text);
    let (keys, _) = config_keys(&text);
    let plugins = match plugin_conditions(&text) {
        PluginConditions::Unknown => Some("TURBO_DOM_LEGACY_CONDITIONS"),
        PluginConditions::Browser => Some("TURBO_PLUGIN_BROWSER"),
        PluginConditions::Unchanged => None,
    };
    let lists = [
        ("TURBO_RESOLVE_CONDITIONS", "resolve", "conditions"),
        ("TURBO_RESOLVE_MAIN_FIELDS", "resolve", "mainFields"),
        ("TURBO_SSR_RESOLVE_CONDITIONS", "ssr.resolve", "conditions"),
    ]
    .map(|(name, path, key)| (name, config_list(&keys, path, key)));
    let lists = lists
        .into_iter()
        .chain([("TURBO_SSR_NO_EXTERNAL", no_external_list(&keys))]);
    plugins
        .map(|name| (name, "1".to_string()))
        .into_iter()
        .chain(lists.filter(|(_, value)| !value.is_empty()))
        .collect()
}

/// Config-fed env: `environment`, `server.deps.inline`, aliases, `includeTaskLocation`.
fn push_config_env(
    opts: &Opts,
    cwd: &Path,
    forced: Option<&Path>,
    env: &mut Vec<(&'static str, String)>,
) {
    push_selected_config(cwd, forced, env);
    push_environment(opts, cwd, forced, env);
    if let Some(config) = find_config(cwd, forced).filter(|c| c.source.is_some()) {
        let mut conditions = package_condition_env(&config.text);
        widen_plugin_browser(&config.dir, &mut conditions);
        env.extend(conditions);
    }

    // `server.deps.inline` → TURBO_DEPS_INLINE: the packages whose own imports see vi.mock
    // (vitest runs them through its module runner, turbo-test#216). `*` = `inline: true`.
    let inline = find_config(cwd, forced)
        .map(|c| config_deps_inline(&c.settings()))
        .unwrap_or_default();
    if !inline.is_empty() {
        env.push(("TURBO_DEPS_INLINE", inline.join("\u{1f}")));
    }

    // `resolve.alias` / `test.alias` (incl. what plugins like vite-tsconfig-paths' non-tsconfig
    // fallback emit) → TURBO_ALIAS, read by the runner's module resolver. Serialized as
    // `find\x1ftarget` records joined by `\x1e`. tsconfig `paths` are handled separately (native).
    let aliases = config_aliases(cwd, forced);
    if !aliases.is_empty() {
        let ser = aliases
            .iter()
            .map(|(k, v)| format!("{k}\u{1f}{v}"))
            .collect::<Vec<_>>()
            .join("\u{1e}");
        env.push(("TURBO_ALIAS", ser));
    }
    // `test.includeTaskLocation: true` → test locations in the JSON report, like the
    // `--includeTaskLocation` flag (which the runner reads itself).
    if find_config(cwd, forced).is_some_and(|c| config_true(&c.settings(), "includeTaskLocation")) {
        env.push(("TURBO_TASK_LOCATION", "1".to_string()));
    }
}

/// The config reads that can reject the run: the ts-jest mapper, the test tags and settings (their
/// errors are worded as the CLI prints them).
fn push_config_literals(
    cwd: &Path,
    forced: Option<&Path>,
    forward: &mut Vec<String>,
    env: &mut Vec<(&'static str, String)>,
) -> Result<bool, String> {
    push_ts_jest_mapper(cwd, forced, env)?;
    push_tags_env(cwd, forced, forward, env)
        .and_then(|()| push_test_settings(cwd, forced, forward, env))
        .and_then(|()| push_parsed_coverage(cwd, forced, forward, env))
        .map_err(|error| format!("turbo-test: {error}"))
}

/// Whether the parsed config turns coverage on; its flags are in `forward` then.
fn push_parsed_coverage(
    cwd: &Path,
    forced: Option<&Path>,
    forward: &mut Vec<String>,
    env: &mut Vec<(&'static str, String)>,
) -> Result<bool, String> {
    let Some(config) = find_config(cwd, forced).filter(|_| !no_coverage(forward, env)) else {
        return Ok(false);
    };
    let test = config.test();
    let Some(coverage) = crate::test_settings::coverage(&test) else {
        return Ok(false);
    };
    push_coverage(coverage, &config.dir, forward, env).map(|()| true)
}

/// The same for the config that Vite resolved.
fn push_resolved_coverage(
    resolved: &crate::resolved_config::Resolved,
    forward: &mut Vec<String>,
    env: &mut Vec<(&'static str, String)>,
) -> Result<(), String> {
    let coverage = &resolved.coverage;
    let given = |flags: &[&str]| {
        let mut forward = forward.iter();
        forward.any(|flag| flags.iter().any(|it| flag.starts_with(it)))
    };
    let is_on = coverage["enabled"] == true || given(&["--coverage"]);
    if !is_on || no_coverage(forward, env) {
        return Ok(());
    }
    if crate::vite_modules::enabled() {
        let has_minimum = given(&["--coverage-threshold"]);
        let note = crate::coverage_config::unmeasured(coverage, has_minimum)?;
        forward.push("--no-coverage".into());
        push_note(env, note);
        return Ok(());
    }
    push_coverage(coverage, &resolved.root, forward, env)
}

/// Whether the last word of the command line on coverage is `--no-coverage`, or it is a run of
/// benchmarks.
fn no_coverage(forward: &[String], env: &[(&'static str, String)]) -> bool {
    let mut flags = forward.iter().rev();
    let last = flags.find(|flag| flag.starts_with("--coverage") || *flag == "--no-coverage");
    last.is_some_and(|flag| flag == "--no-coverage")
        || env.iter().any(|(key, _)| *key == "TURBO_BENCH")
}

fn push_coverage(
    coverage: &serde_json::Value,
    root: &Path,
    forward: &mut Vec<String>,
    env: &mut Vec<(&'static str, String)>,
) -> Result<(), String> {
    let given = |flag: &str| has_flag(forward, flag);
    let coverage = crate::coverage_config::flags(coverage, root, given)?;
    forward.extend(coverage.flags);
    coverage
        .notes
        .into_iter()
        .for_each(|note| push_note(env, note));
    Ok(())
}

/// A line that the run prints at its end.
fn push_note(env: &mut Vec<(&'static str, String)>, note: String) {
    let notes = env
        .iter_mut()
        .find(|(key, _)| *key == crate::cli::END_NOTES_ENV);
    match notes {
        Some((_, notes)) => notes.push_str(&format!("\n{note}")),
        None => env.push((crate::cli::END_NOTES_ENV, note)),
    }
}

/// The settings of a Vitest config that must not be lost, as the flags or variables that set them.
fn push_test_settings(
    cwd: &Path,
    forced: Option<&Path>,
    forward: &mut Vec<String>,
    env: &mut Vec<(&'static str, String)>,
) -> Result<(), String> {
    let Some(config) = find_config(cwd, forced) else {
        return Ok(());
    };
    let given = |key: &str| {
        let mut flags = forward.iter().filter_map(|flag| flag.split('=').next());
        flags.any(|flag| setting_flags(key).contains(&flag))
    };
    let settings = crate::test_settings::read(&config.test(), given)?;
    let allow_only = settings.allow_only.map(|allow| match allow {
        true => "--allowOnly",
        false => "--no-allowOnly",
    });
    forward.extend(allow_only.map(String::from));
    if let Some(retry) = settings.retry {
        forward.extend(["--retry".to_string(), retry.to_string()]);
    }
    if let Some((source, flags)) = settings.name_pattern {
        crate::test_settings::pattern_error(&source).map_or(Ok(()), Err)?;
        env.push((crate::cli::NAME_ENV, source));
        env.push((crate::cli::NAME_FLAGS_ENV, flags));
    }
    if !settings.runtime.is_empty() {
        let runtime = serde_json::Value::from(settings.runtime);
        env.push((crate::test_settings::RUNTIME_ENV, runtime.to_string()));
    }
    Ok(())
}

/// The flags that replace a setting of the config.
fn setting_flags(key: &str) -> &'static [&'static str] {
    match key {
        "allowOnly" => &["--allowOnly", "--no-allowOnly"],
        "retry" => &["--retry"],
        _ => &["-t", "--testNamePattern"],
    }
}

/// Vitest's test tags from the config: `test.tags` (the definitions), `test.tagsFilter` and
/// `test.strictTags: false`. The `--tagsFilter` / `--strictTags` flags set the same variables
/// later (`cli::apply_cli_prelude`), so the command line wins over the config.
fn push_tags_env(
    cwd: &Path,
    forced: Option<&Path>,
    forward: &[String],
    env: &mut Vec<(&'static str, String)>,
) -> Result<(), String> {
    let Some(config) = find_config(cwd, forced) else {
        return Ok(());
    };
    let tags = crate::tags_config::read(std::iter::once(&*config.test()))?;
    push_tags(tags, forward, env)
}

const STRICT_FLAGS: [&str; 4] = [
    "--strictTags",
    "--strict-tags",
    "--no-strictTags",
    "--no-strict-tags",
];

/// The settings that were read. The runtime reports the fault when a test has a tag that is not
/// among the known ones: a strictness that was not read matters only then. A filter that may not
/// be the right one stops the run. What the command line has is not asked of the config.
fn push_tags(
    tags: crate::tags_config::TagsConfig,
    forward: &[String],
    env: &mut Vec<(&'static str, String)>,
) -> Result<(), String> {
    let given = |names: &[&str]| {
        let mut flags = forward.iter().filter_map(|flag| flag.split('=').next());
        flags.any(|flag| names.contains(&flag))
    };
    let filter = tags.filter_fault;
    if let Some(why) = filter.filter(|_| !given(&["--tagsFilter", "--tags-filter"])) {
        return Err(format!("cannot read test.tagsFilter from the config: {why}. Pass --tagsFilter on the command line instead"));
    }
    let strict = tags.strict_fault.filter(|_| !given(&STRICT_FLAGS));
    let strict = strict.map(|why| {
        format!("test.strictTags: {why}. Pass --strictTags or --no-strictTags on the command line instead")
    });
    let values = [
        (crate::cli::TAGS_ENV, tags.definitions),
        (crate::cli::TAGS_FAULT_ENV, tags.fault.or(strict)),
        (
            crate::cli::TAGS_FILTER_ENV,
            (!tags.filter.is_empty()).then(|| tags.filter.join("\u{1f}")),
        ),
        (
            crate::cli::STRICT_TAGS_ENV,
            tags.strict_off.then(|| "0".to_string()),
        ),
    ];
    env.extend(
        values
            .into_iter()
            .filter_map(|(name, value)| Some((name, value?))),
    );
    Ok(())
}

fn push_global_selection(
    cwd: &Path,
    forced: Option<&Path>,
    filters: &[String],
    opts: &Opts,
    env: &mut Vec<(&'static str, String)>,
) {
    let text = find_config(cwd, forced)
        .map(|config| config.text)
        .or_else(|| cwd.ancestors().find_map(jest_config_text_in));
    let Some(text) = text else { return };
    if crate::runner::config_string_value(&text, "globalSetup").is_none()
        && crate::runner::config_string_value(&text, "globalTeardown").is_none()
    {
        return;
    }
    let value = serde_json::json!({"patterns": filters, "onlyChanged": opts.changed.is_some(), "findRelatedTests": false});
    env.push(("TURBO_GLOBAL_SELECTION", value.to_string()));
}

fn push_selected_config(cwd: &Path, forced: Option<&Path>, env: &mut Vec<(&'static str, String)>) {
    let Some(config) = find_config(cwd, forced) else {
        if !cwd
            .ancestors()
            .any(|dir| jest_config_text_in(dir).is_some())
        {
            env.push(("TURBO_RUN_CONFIG_EMPTY", cwd.to_string_lossy().into_owned()));
        }
        return;
    };
    let path = config.source.expect("find_config retains its source path");
    let kind = if forced_jest_default(&path, &config.text).is_some() {
        "jest"
    } else {
        "vitest"
    };
    env.push((
        "TURBO_RUN_CONFIG",
        absolute_in(cwd, &path).to_string_lossy().into_owned(),
    ));
    env.push(("TURBO_RUN_CONFIG_KIND", kind.into()));
    env.push((
        "TURBO_RUN_CONFIG_NESTED_JEST",
        u8::from(forced.is_none()).to_string(),
    ));
}

// Keep the exported environment for launcher compatibility, but distinguish an implicit
// project default from an explicit run override so nearer per-file configs can own profiles.
fn push_environment(
    opts: &Opts,
    cwd: &Path,
    forced: Option<&Path>,
    env: &mut Vec<(&'static str, String)>,
) {
    let environment = opts
        .environment
        .clone()
        .or_else(|| project_environment(cwd, forced));
    if let Some(environment) = environment {
        env.push(("TURBO_ENV", environment));
        let implicit = opts.environment.is_none() && forced.is_none();
        env.push((
            "TURBO_ENV_FROM_CONFIG",
            if implicit { "1" } else { "0" }.into(),
        ));
    }
}

/// The runner flags `plan` fills from the vitest config unless passed explicitly: coverage
/// thresholds/include/exclude and the per-test timeout.
fn config_forward(cwd: &Path, forced: Option<&Path>, forward: &mut Vec<String>, covered: bool) {
    // Coverage: fill thresholds/include/exclude from vitest config unless passed explicitly, or
    // `covered` (the config itself has turned coverage on).
    let coverage_on = !covered && forward.iter().any(|f| f.starts_with("--coverage"));
    if coverage_on {
        if let Some(cov) = vitest_coverage(cwd, forced) {
            coverage_forward(&cov, forward);
        }
    }
    forward_config_numbers(cwd, forced, forward);
    forward_node_features(cwd, forced, forward);
    // `test.sequence.concurrent: true` (turbo-test#256)
    let seq = find_config(cwd, forced)
        .and_then(|c| scan_braced(&c.settings(), "sequence"))
        .is_some_and(|b| config_true(&b, "concurrent"));
    if seq && !has_flag(forward, SEQUENCE_CONCURRENT) {
        forward.push(SEQUENCE_CONCURRENT.to_string());
    }
}

/// Per-test timeout: honor the vitest config `test.testTimeout` unless the user passed
/// `--testTimeout` explicitly. Same for `hookTimeout` (turbo-test#255) and `maxConcurrency` (#256).
fn forward_config_numbers(cwd: &Path, forced: Option<&Path>, forward: &mut Vec<String>) {
    for key in ["testTimeout", "hookTimeout", "maxConcurrency"] {
        let flag = format!("--{key}");
        if has_flag(forward, &flag) {
            continue;
        }
        if let Some(v) = find_config(cwd, forced).and_then(|c| scan_number(&c.settings(), key)) {
            forward.push(flag);
            forward.push(v);
        }
    }
}

/// `test.nodeFeatures: 22|24|26` in vitest config → `--node-features N` (turbo-test#453). CLI
/// (`--node-features`) and env (`TURBO_NODE_FEATURES`) both outrank the config: CLI wins because
/// `has_flag` short-circuits; env wins because `install_runtime_flags` reads
/// `TURBO_NODE_FEATURES` directly, and a child process inherits it either from the ambient
/// environment or from `std::env::set_var` that `cli::parse_args` performs when `--node-features`
/// is on the command line.
fn forward_node_features(cwd: &Path, forced: Option<&Path>, forward: &mut Vec<String>) {
    let config = find_config(cwd, forced);
    let version = config.and_then(|config| scan_number(&config.settings(), "nodeFeatures"));
    push_node_features(version, forward);
}

fn push_node_features(version: Option<String>, forward: &mut Vec<String>) {
    let is_given =
        has_flag(forward, "--node-features") || std::env::var("TURBO_NODE_FEATURES").is_ok();
    let is_known = |it: &String| matches!(it.as_str(), "22" | "24" | "26");
    if let Some(version) = version.filter(is_known).filter(|_| !is_given) {
        forward.push("--node-features".to_string());
        forward.push(version);
    }
}

/// vitest's `--sequence.concurrent` (every test concurrent): forwarded to the runner.
const SEQUENCE_CONCURRENT: &str = "--sequence.concurrent";

/// Coverage thresholds/include/exclude from the config `cov`, unless `forward` passes them.
fn coverage_forward(cov: &CoverageCfg, forward: &mut Vec<String>) {
    forward_coverage_thresholds(cov.thresholds.as_ref(), forward);
    forward_coverage_globs(&cov.include, "--coverage-include", forward);
    forward_coverage_globs(&cov.exclude, "--coverage-exclude", forward);
    if cov.all && !has_flag(forward, "--coverage-all") {
        forward.push("--coverage-all".to_string());
    }
}

fn forward_coverage_thresholds(thr: Option<&String>, forward: &mut Vec<String>) {
    let Some(thr) = thr else { return };
    if has_flag(forward, "--coverage-thresholds") || has_flag(forward, "--coverage-threshold") {
        return;
    }
    forward.push("--coverage-thresholds".to_string());
    forward.push(thr.clone());
}

fn forward_coverage_globs(globs: &[String], flag: &str, forward: &mut Vec<String>) {
    if globs.is_empty() || has_flag(forward, flag) {
        return;
    }
    forward.push(flag.to_string());
    forward.push(globs.join(","));
}

/// The "No test files found" report: the exit `code`, the filters, include and exclude.
fn no_files_message(code: i32, files: &[String], cwd: &Path, forced: Option<&Path>) -> String {
    let mut msg = format!("No test files found, exiting with code {code}\n\n");
    if !files.is_empty() {
        msg.push_str(&format!("filter: {}\n", files.join(", ")));
    }
    match crate::resolved_config::active().map(|resolved| &resolved.projects[..]) {
        Some([project]) => msg.push_str(&patterns_text(&project.raw)),
        Some(projects) => projects.iter().for_each(|project| {
            let patterns = patterns_text(&project.raw);
            msg.push_str(&format!("\n|{}| \n\n{patterns}\n", project.name));
        }),
        None => {
            let test = find_config(cwd, forced).map(|config| config.test());
            msg.push_str(&patterns_text(&test.unwrap_or_default()));
        }
    }
    msg
}

/// The `include` and the `exclude` of a project, `test` as JSON.
fn patterns_text(test: &serde_json::Value) -> String {
    let list = |name: &str, default: &[&str]| {
        let own = texts(&test[name]).map(|it| it.join(", "));
        own.unwrap_or_else(|| default.join(", "))
    };
    let include = list("include", &[DEFAULT_INCLUDE]);
    let exclude = list("exclude", &DEFAULT_EXCLUDE);
    format!("include: {include}\nexclude:  {exclude}")
}

/// Select changed tests and their transitive importers; no matches is a successful empty run.
fn keep_changed(
    since: &str,
    cwd: &Path,
    proc_cwd: &Path,
    forced: Option<&Path>,
    test_files: &mut Vec<PathBuf>,
    messages: &mut Vec<String>,
) -> Option<i32> {
    if since != "true"
        && !since.is_empty()
        && run_git_lines(
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{since}^{{commit}}"),
            ],
            cwd,
        )
        .is_none()
    {
        messages.push(format!("turbo-test: --changed: invalid Git ref: {since}"));
        return Some(1);
    }
    let Some(changed) = git_changed(since, cwd) else {
        messages.push(
            "turbo-test: --changed: Git unavailable, not a repository, or Git diff failed."
                .to_string(),
        );
        return Some(1);
    };
    let before = test_files.len();
    let absolute: Vec<_> = test_files
        .iter()
        .map(|f| absolute_in(proc_cwd, f))
        .collect();
    let changed: Vec<_> = changed.into_iter().collect();
    // Deleted files cannot be resolved from the current tree, and configuration changes can
    // affect every test. Conservatively keep all candidates in those cases.
    if global_inputs_changed(forced, &changed) {
        return None;
    }
    let plugin_affected = match plugin_affected_tests(cwd, forced, &absolute, &changed, messages) {
        Ok(files) => files,
        Err(()) => return None,
    };
    let aliases = config_aliases(cwd, forced);
    let mut affected: HashSet<_> =
        crate::graph::affected_tests_with_aliases(&changed, &absolute, &aliases)
            .into_iter()
            .collect();
    affected.extend(plugin_affected);
    test_files.retain(|f| affected.contains(&absolute_in(proc_cwd, f)));
    if test_files.is_empty() {
        messages.push(format!(
            "turbo-test: --changed: no changed test files (of {before}) — exiting 0."
        ));
        return Some(0);
    }
    None
}

fn global_inputs_changed(forced: Option<&Path>, changed: &[PathBuf]) -> bool {
    changed
        .iter()
        .any(|path| !path.exists() || is_global_change(path))
        || forced_config_changed(forced, changed)
}

fn forced_config_changed(forced: Option<&Path>, changed: &[PathBuf]) -> bool {
    let Some(config) = forced else { return false };
    let config = crate::vite_watch::absolute(config);
    let mut inputs =
        crate::graph::transitive_imports(&config, &mut std::collections::HashMap::new());
    inputs.insert(config);
    changed
        .iter()
        .any(|path| inputs.contains(&crate::vite_watch::absolute(path)))
}

fn plugin_affected_tests(
    cwd: &Path,
    forced: Option<&Path>,
    tests: &[PathBuf],
    changed: &[PathBuf],
    messages: &mut Vec<String>,
) -> Result<HashSet<PathBuf>, ()> {
    if changed.is_empty() {
        return Ok(HashSet::new());
    }
    let Some(config) = crate::vite_watch::config(cwd, forced) else {
        return Ok(HashSet::new());
    };
    let graph = match crate::vite_watch::collect(cwd, &config, tests) {
        Ok(graph) => graph,
        Err(error) => {
            messages.push(format!(
                "turbo-test: --changed: {error}; running all candidate tests."
            ));
            return Err(());
        }
    };
    let changed: HashSet<_> = changed
        .iter()
        .map(|path| crate::vite_watch::absolute(path))
        .collect();
    Ok(tests
        .iter()
        .filter(|file| {
            let key = crate::vite_watch::absolute(file)
                .to_string_lossy()
                .into_owned();
            graph.get(&key).is_none_or(|deps| {
                deps.iter()
                    .any(|dep| changed.contains(&crate::vite_watch::absolute(dep)))
            })
        })
        .cloned()
        .collect())
}

fn is_global_change(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return true;
    };
    name == "package.json"
        || name == ".env"
        || name.starts_with(".env.")
        || name.starts_with("tsconfig")
        || name.starts_with("vitest.config.")
        || name.starts_with("vite.config.")
        || name.starts_with("jest.config.")
}

#[cfg(all(test, unix))]
#[path = "launcher_tests.rs"]
mod tests;
