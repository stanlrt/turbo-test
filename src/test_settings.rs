//! Settings of `test` whose silent loss would change which tests run or how: they are read from the
//! config's syntax tree, and one that cannot be read stops the run.

use crate::config_export::{is_undefined, Config, Gap, Node, Slot};
use crate::config_value::{is_scalar, is_true};
use oxc_allocator::Allocator;
use oxc_ast::ast::{Expression, ObjectPropertyKind};
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::{GetSpan, SourceType, Span};
use std::path::Path;

pub const RETRY_OPTIONS: &str = "this runner has no delay and no condition for test.retry, only a count. Pass --retry on the command line instead";

#[derive(Debug, Default, PartialEq)]
pub struct Settings {
    pub allow_only: Option<bool>,
    /// The source and the flags of `testNamePattern`.
    pub name_pattern: Option<(String, String)>,
    pub retry: Option<u64>,
    /// The settings that the runtime reads by these names.
    pub runtime: serde_json::Map<String, serde_json::Value>,
    /// What the run says at its end.
    pub notes: Vec<String>,
}

/// The environment variable with [`Settings::runtime`], as JSON.
pub const RUNTIME_ENV: &str = "TURBO_TEST_SETTINGS";

const VITE_READS: &str = "Set TURBO_VITE_MODULES=1: Vite then runs the config";

/// A file that does not parse stops the run when it names one of these.
const STRICT: [&str; 5] = [
    "allowOnly",
    "testNamePattern",
    "repeats",
    "sequence",
    "resolveSnapshotPath",
];

/// Read the settings of the config `text` (the file at `path`), but not those that the command line
/// has (`given`).
pub fn read(text: &str, path: &Path, given: impl Fn(&str) -> bool) -> Result<Settings, String> {
    let named = |key: &&str| -> bool { text.contains(*key) };
    if !STRICT.iter().chain(&["retry", "env"]).any(named) {
        return Ok(Settings::default());
    }
    let settings = with_reader(text, path, |reader| reader.settings(given));
    settings.unwrap_or_else(|error| match STRICT.iter().any(named) {
        true => Err(error),
        false => Ok(Settings::default()),
    })
}

/// The seed of the run, when the config has the tests in a random order.
pub fn shuffle_seed() -> Option<String> {
    let parsed = || {
        let settings = std::env::var(RUNTIME_ENV).ok()?;
        let settings: serde_json::Value = serde_json::from_str(&settings).ok()?;
        settings["shownSeed"].as_f64()
    };
    let resolved = |config: &crate::resolved_config::Resolved| config.seed;
    let config = crate::resolved_config::active();
    let seed = config.map_or_else(parsed, resolved);
    seed.map(|seed| seed.to_string())
}

/// Milliseconds since 1970: Vitest's seed when the config has none.
fn seed_of_now() -> serde_json::Value {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    (now.unwrap_or_default().as_millis() as u64).into()
}

/// Where a config looks for tests, `include` and `exclude` left out.
#[derive(Debug, Default, PartialEq)]
pub struct Discovery {
    /// The folder that is searched, from the config's own.
    pub dir: Option<String>,
    /// `includeSource`: the files that may have tests inside their source.
    pub in_source: Vec<String>,
    /// The files whose types Vitest checks.
    pub type_tests: Vec<String>,
}

/// Vitest's default `typecheck.include`.
const TYPE_TESTS: &str = "**/*.{test,spec}-d.{ts,tsx,js,jsx,mts,cts,mjs,cjs,mtsx,ctsx,mjsx,cjsx}";

/// The options of `test.coverage` that `coverage_config` applies, and where they are.
const COVERAGE_KEYS: [(&str, &str); 9] = [
    ("provider", "coverage.provider"),
    ("thresholds", "coverage.thresholds"),
    ("reporter", "coverage.reporter"),
    ("reportsDirectory", "coverage.reportsDirectory"),
    ("include", "coverage.include"),
    ("exclude", "coverage.exclude"),
    ("allowExternal", "coverage.allowExternal"),
    ("ignoreClassMethods", "coverage.ignoreClassMethods"),
    ("changed", "coverage.changed"),
];

/// Read the [`Discovery`] of the config `text` (the file at `path`).
pub fn discovery(text: &str, path: &Path) -> Result<Discovery, String> {
    let named = |key: &&str| -> bool { text.contains(*key) };
    if !["dir", "includeSource", "typecheck"].iter().any(named) {
        return Ok(Discovery::default());
    }
    let discovery = with_reader(text, path, |reader| reader.discovery());
    discovery.unwrap_or_else(|error| match named(&"includeSource") {
        true => Err(error),
        false => Ok(Discovery::default()),
    })
}

/// `test.coverage` of the config `text` (the file at `path`), when that turns coverage on.
pub fn coverage(
    text: &str,
    path: &Path,
    given: impl Fn(&str) -> bool,
) -> Result<Option<serde_json::Value>, String> {
    if !text.contains("coverage") || !text.contains("enabled") {
        return Ok(None);
    }
    with_reader(text, path, |reader| reader.coverage(given)).unwrap_or(Ok(None))
}

/// Whether `test.globals` is `false`; a value that cannot be read is not.
pub fn globals_off(text: &str, path: &Path) -> bool {
    let is_off = |reader: &Reader| {
        let value = reader.value("globals");
        let value = value.ok().flatten().and_then(|it| reader.config.known(it));
        value == Some(Some(false.into()))
    };
    text.contains("globals") && with_reader(text, path, is_off).unwrap_or(false)
}

fn with_reader<T>(text: &str, path: &Path, read: impl FnOnce(&Reader) -> T) -> Result<T, String> {
    let allocator = Allocator::default();
    let source_type = SourceType::from_path(path).unwrap_or_default();
    let parsed = Parser::new(&allocator, text, source_type).parse();
    if let Some(error) = parsed.errors.first() {
        return Err(format!("could not parse the config: {error}"));
    }
    let program = allocator.alloc(parsed.program);
    let semantic = SemanticBuilder::new().build(program).semantic;
    let config = Config::new(&semantic);
    let reader = Reader {
        root: config.exported_config(program),
        config,
        text,
        path,
    };
    Ok(read(&reader))
}

struct Reader<'s, 'a> {
    config: Config<'s, 'a>,
    root: Result<Node<'a>, Gap>,
    text: &'a str,
    path: &'s Path,
}

impl<'a> Reader<'_, 'a> {
    fn settings(&self, given: impl Fn(&str) -> bool) -> Result<Settings, String> {
        let mut settings = Settings::default();
        if !given("allowOnly") {
            settings.allow_only = self.allow_only()?;
        }
        if !given("testNamePattern") {
            settings.name_pattern = self.name_pattern()?;
        }
        settings.retry = self.retry(given("retry"))?;
        self.add_runtime(&mut settings.runtime)?;
        settings.notes.extend(self.add_env(&mut settings.runtime));
        Ok(settings)
    }

    fn discovery(&self) -> Result<Discovery, String> {
        let in_source = self.read("includeSource", VITE_READS, texts)?;
        Ok(Discovery {
            dir: self.dir()?,
            in_source: in_source.unwrap_or_default(),
            type_tests: self.type_tests(),
        })
    }

    fn dir(&self) -> Result<Option<String>, String> {
        let dir = |value| self.config.known_path(value, self.path).map(Some);
        let is_unset = |dir: &String| !dir.is_empty();
        Ok(self.read_as("dir", VITE_READS, dir)?.filter(is_unset))
    }

    fn coverage(&self, given: impl Fn(&str) -> bool) -> Result<Option<serde_json::Value>, String> {
        let way_out = "Pass --coverage or --no-coverage on the command line instead";
        let enabled = match given("--coverage") {
            true => {
                let enabled = self.value("coverage.enabled").ok().flatten();
                enabled.and_then(|it| self.truth(it))
            }
            false => self.read_as("coverage.enabled", way_out, |it| self.truth(it).map(Some))?,
        };
        if enabled != Some(true) {
            return Ok(None);
        }
        let mut coverage = serde_json::Map::new();
        for (option, key) in COVERAGE_KEYS {
            let unread = |error: String| match given(&format!("--coverage-{option}")) {
                true => Ok(None),
                false => Err(error),
            };
            let value = self.read(key, VITE_READS, Some).or_else(unread)?;
            coverage.extend(value.map(|value| (option.to_string(), value)));
        }
        Ok(Some(coverage.into()))
    }

    fn type_tests(&self) -> Vec<String> {
        let enabled = self.value("typecheck.enabled").ok().flatten();
        if enabled.is_none_or(|it| self.truth(it) == Some(false)) {
            return Vec::new();
        }
        let include = self.value("typecheck.include").ok().flatten();
        let include = include.and_then(|it| self.config.known(it)).flatten();
        let include = include.and_then(texts);
        include.unwrap_or_else(|| vec![TYPE_TESTS.to_string()])
    }

    /// The value of `test.<key>`; `None` when nothing in the file sets it.
    fn value(&self, key: &'static str) -> Result<Option<&'a Expression<'a>>, Gap> {
        let slot = self.config.setting(self.root, key);
        if let Some(gap) = self.may_set(&slot, key) {
            return Err(gap);
        }
        let mut last = None;
        for value in slot.values {
            match self.config.settle(value)? {
                node if is_undefined(node) => {}
                Node::Value(value) => last = Some(value),
                node => return Err(Gap::unfollowed(node)),
            }
        }
        Ok(last)
    }

    /// A gap that can replace the values, when its code has the setting.
    fn may_set(&self, slot: &Slot<'a>, key: &str) -> Option<Gap> {
        let decides = slot.values.is_empty() || slot.gap_is_last;
        slot.gap
            .filter(|gap| decides && !gap.imported && self.config.sets(key, slot))
    }

    /// The value of `test.<key>` as `known` reads it (`undefined` and `null` are none). One that it
    /// cannot read stops the run, with the `way_out`.
    fn read<T>(
        &self,
        key: &'static str,
        way_out: &str,
        known: impl FnOnce(serde_json::Value) -> Option<T>,
    ) -> Result<Option<T>, String> {
        self.read_as(key, way_out, |value| match self.config.known(value)? {
            None | Some(serde_json::Value::Null) => Some(None),
            Some(value) => known(value).map(Some),
        })
    }

    /// The same for a setting that is not JSON.
    fn read_as<T>(
        &self,
        key: &'static str,
        way_out: &str,
        known: impl FnOnce(&'a Expression<'a>) -> Option<Option<T>>,
    ) -> Result<Option<T>, String> {
        let unread = |gap: Gap| {
            let why = gap.why(self.text, self.path);
            format!("cannot read test.{key} from the config: {why}. {way_out}")
        };
        let Some(value) = self.value(key).map_err(unread)? else {
            return Ok(None);
        };
        known(value).ok_or_else(|| unread(Gap::unfollowed(Node::Value(value))))
    }

    fn truth(&self, value: &'a Expression<'a>) -> Option<bool> {
        self.config.known(value).map(|value| is_true(&value))
    }

    /// Whether the config sets `test.<key>` to `undefined`: that replaces Vitest's default, unless
    /// `mergeConfig` gets it, which leaves it out.
    fn is_undefined(&self, key: &'static str) -> bool {
        let slot = self.config.setting(self.root, key);
        let value = slot.values.first().map(|it| self.config.settle(*it));
        let is_only = slot.values.len() == 1 && slot.gap.is_none();
        is_only && matches!(value, Some(Ok(node)) if is_undefined(node))
    }

    fn allow_only(&self) -> Result<Option<bool>, String> {
        let way_out = "Pass --allowOnly or --no-allowOnly on the command line instead";
        let known = self.read_as("allowOnly", way_out, |it| self.truth(it).map(Some))?;
        let is_undefined = || self.is_undefined("allowOnly").then_some(false);
        Ok(known.or_else(is_undefined))
    }

    fn name_pattern(&self) -> Result<Option<(String, String)>, String> {
        let way_out = "Pass --testNamePattern on the command line instead";
        let pattern = |value| match pattern(value) {
            Some(pattern) => Some(Some(pattern)),
            None => match self.config.known(value)? {
                None => Some(None),
                Some(value) => Some(Some((value.as_str()?.to_string(), String::new()))),
            },
        };
        let pattern = self.read_as("testNamePattern", way_out, pattern)?;
        Ok(pattern.filter(|(source, _)| !source.is_empty()))
    }

    fn add_runtime(
        &self,
        runtime: &mut serde_json::Map<String, serde_json::Value>,
    ) -> Result<(), String> {
        let text = |value: serde_json::Value| value.is_string().then_some(value);
        let repeats = self.read("repeats", VITE_READS, |it| number(&it))?;
        let hooks = self.read("sequence.hooks", VITE_READS, text)?;
        let shuffle = self.read("sequence.shuffle", VITE_READS, shuffles)?;
        let (tests, files) = shuffle.unwrap_or_default();
        self.read("resolveSnapshotPath", VITE_READS, |_| None::<()>)?;
        let seed = self.seed(tests || files);
        let settings = [
            ("repeats", repeats.map(Into::into)),
            ("sequenceHooks", hooks),
            ("shownSeed", seed.clone().filter(|_| tests || files)),
            // (a `describe` can have `shuffle` of its own)
            ("sequenceSeed", seed),
            ("sequenceShuffle", tests.then_some(true.into())),
        ];
        let set = settings.into_iter();
        runtime.extend(set.filter_map(|(key, value)| Some((key.to_string(), value?))));
        Ok(())
    }

    /// Add the variables of `test.env`, and say which are not known.
    fn add_env(&self, runtime: &mut serde_json::Map<String, serde_json::Value>) -> Option<String> {
        // `import { env } from 'node:process'` is there without the config
        let slot = self.config.setting(self.root, "env");
        let is_environment =
            |it: &Node<'a>| matches!(it, Node::Value(it) if self.config.is_environment(it));
        if slot.values.last().is_some_and(is_environment) {
            return None;
        }
        let mut unread = Vec::new();
        let mut known = serde_json::Map::new();
        match self.value("env") {
            Ok(None) => return None,
            Ok(Some(value)) => self.variables(value, &mut known, &mut unread),
            Err(gap) => unread.push(format!("test.env ({})", gap.why(self.text, self.path))),
        }
        if !known.is_empty() {
            runtime.insert("env".into(), known.into());
        }
        let unread = (!unread.is_empty()).then(|| unread.join(", "))?;
        Some(format!("turbo-test: warning: cannot read from the config, so the tests run without it: {unread}. {VITE_READS}"))
    }

    fn variables(
        &self,
        env: &'a Expression<'a>,
        known: &mut serde_json::Map<String, serde_json::Value>,
        unread: &mut Vec<String>,
    ) {
        if self.config.is_environment(env) {
            return;
        }
        let Expression::ObjectExpression(object) = env else {
            let gap = Gap::unfollowed(Node::Value(env));
            return unread.push(format!("test.env ({})", gap.why(self.text, self.path)));
        };
        for property in &object.properties {
            match property {
                ObjectPropertyKind::SpreadProperty(it) => {
                    match self.config.settle(Node::Value(&it.argument)) {
                        Ok(Node::Value(more @ Expression::ObjectExpression(_))) => {
                            self.variables(more, known, unread);
                        }
                        Ok(Node::Value(more)) if self.config.is_environment(more) => {}
                        _ => unread.push(format!("...{}", self.code(it.argument.span()))),
                    }
                }
                ObjectPropertyKind::ObjectProperty(it) => {
                    let name = it.key.static_name().map(|name| name.to_string());
                    let value = self.config.known(&it.value).filter(|_| !it.method);
                    match (name, value) {
                        (Some(name), Some(value)) if is_scalar(&value) => {
                            known.extend(value.map(|value| (name, value)));
                        }
                        (name, _) => unread
                            .push(format!("test.env.{}", name.unwrap_or_else(|| "[…]".into()))),
                    }
                }
            }
        }
    }

    fn code(&self, at: Span) -> &'a str {
        at.source_text(self.text)
    }

    /// A seed that is not known is one like `Date.now()`: another one does as well.
    fn seed(&self, is_needed: bool) -> Option<serde_json::Value> {
        let seed = self.value("sequence.seed").ok().flatten();
        let known = seed.and_then(|it| self.config.known(it)).flatten();
        let known = known.and_then(|it| number(&it)).map(Into::into);
        known.or_else(|| is_needed.then(seed_of_now))
    }

    /// A count that is not a literal is left out: without it a test fails that could pass.
    fn retry(&self, given: bool) -> Result<Option<u64>, String> {
        let value = self.value("retry").ok().flatten().filter(|_| !given);
        let Some(retry) = value.and_then(|it| self.config.known(it)).flatten() else {
            return Ok(None);
        };
        let others = retry
            .as_object()
            .is_some_and(|it| it.keys().any(|key| key != "count"));
        if others {
            return Err(RETRY_OPTIONS.to_string());
        }
        let count = retry.as_f64().or(retry["count"].as_f64());
        Ok(count.map(|count| count.max(0.0) as u64))
    }
}

/// Why `source` is not a regular expression.
pub fn pattern_error(source: &str) -> Option<String> {
    let allocator = Allocator::default();
    let options = oxc_regular_expression::Options::default();
    let parser = oxc_regular_expression::LiteralParser::new(&allocator, source, None, options);
    let error = parser.parse().err()?;
    Some(format!("invalid testNamePattern `{source}`: {error}"))
}

/// The source and flags of a regular expression literal.
fn pattern(value: &Expression) -> Option<(String, String)> {
    let Expression::RegExpLiteral(it) = value else {
        return None;
    };
    let source = it.regex.pattern.text.to_string();
    // (one name after another is tested with it: `g` would go on from the last match)
    Some((source, it.regex.flags.to_string().replace('g', "")))
}

/// A number, or a string that JavaScript compares as one.
pub fn number(value: &serde_json::Value) -> Option<f64> {
    let text = || value.as_str()?.trim().parse().ok();
    value.as_f64().or_else(text)
}

/// Whether the tests of a file, and the files, run in a random order.
fn shuffles(shuffle: serde_json::Value) -> Option<(bool, bool)> {
    let part = |key: &str| Some(is_true(&Some(shuffle.get(key)?.clone())));
    match &shuffle {
        serde_json::Value::Object(_) => Some((
            part("tests").unwrap_or_default(),
            part("files").unwrap_or_default(),
        )),
        serde_json::Value::Array(_) => None,
        _ => {
            let both = is_true(&Some(shuffle));
            Some((both, both))
        }
    }
}

/// The strings of a list.
fn texts(list: serde_json::Value) -> Option<Vec<String>> {
    let texts = list.as_array()?.iter();
    texts.map(|it| it.as_str().map(String::from)).collect()
}

#[cfg(test)]
#[path = "test_settings_tests.rs"]
mod tests;
