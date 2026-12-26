//! Settings of `test` whose silent loss would change which tests run or how: they are read from the
//! config's syntax tree, and one that cannot be read stops the run.

use crate::config_export::{is_undefined, Config, Gap, Node, Slot};
use crate::tags_config::{literal_json, string_value};
use oxc_allocator::Allocator;
use oxc_ast::ast::{Expression, UnaryOperator};
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::{GetSpan, SourceType};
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
        settings["sequenceSeed"].as_f64()
    };
    let resolved = |config: &crate::resolved_config::Resolved| {
        let mut sequences = config.projects.iter().map(|it| &it.raw["sequence"]);
        sequences.find(|it| it["shuffle"] == true)?["seed"].as_f64()
    };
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
        matches!(value, Ok(Some(Expression::BooleanLiteral(it))) if !it.value)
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
        Ok(settings)
    }

    fn discovery(&self) -> Result<Discovery, String> {
        let in_source = self.read("includeSource", VITE_READS, texts)?;
        Ok(Discovery {
            dir: self.read("dir", VITE_READS, string_value)?,
            in_source: in_source.unwrap_or_default(),
            type_tests: self.type_tests(),
        })
    }

    fn coverage(&self, given: impl Fn(&str) -> bool) -> Result<Option<serde_json::Value>, String> {
        let way_out = "Pass --coverage or --no-coverage on the command line instead";
        let enabled = match given("--coverage") {
            true => self
                .value("coverage.enabled")
                .ok()
                .flatten()
                .and_then(|it| truth(it, self.text)),
            false => self.read("coverage.enabled", way_out, |value| truth(value, self.text))?,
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
            let value = self.read(key, VITE_READS, literal_json).or_else(unread)?;
            coverage.extend(value.map(|value| (option.to_string(), value)));
        }
        Ok(Some(coverage.into()))
    }

    fn type_tests(&self) -> Vec<String> {
        let enabled = self.value("typecheck.enabled").ok().flatten();
        if enabled.is_none_or(|it| truth(it, self.text) == Some(false)) {
            return Vec::new();
        }
        let include = self.value("typecheck.include").ok().flatten();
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

    /// A gap that can replace the values, when the file names the setting.
    fn may_set(&self, slot: &Slot<'a>, key: &'static str) -> Option<Gap> {
        let decides = slot.values.is_empty() || slot.gap_is_last;
        let is_common_word = key.contains('.') || matches!(key, "dir" | "env");
        let named = || match is_common_word {
            true => self.config.sets(key),
            false => self.config.names(key),
        };
        slot.gap.filter(|gap| decides && !gap.imported && named())
    }

    /// The value of `test.<key>` as `known` reads it. One that it cannot read stops the run, with
    /// the `way_out`.
    fn read<T>(
        &self,
        key: &'static str,
        way_out: &str,
        known: impl FnOnce(&'a Expression<'a>) -> Option<T>,
    ) -> Result<Option<T>, String> {
        let unread = |gap: Gap| {
            let why = gap.why(self.text, self.path);
            format!("cannot read test.{key} from the config: {why}. {way_out}")
        };
        let Some(value) = self.value(key).map_err(unread)? else {
            return Ok(None);
        };
        let known = known(value).map(Some);
        known.ok_or_else(|| unread(Gap::unfollowed(Node::Value(value))))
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
        let known = self.read("allowOnly", way_out, |value| truth(value, self.text))?;
        let is_undefined = || self.is_undefined("allowOnly").then_some(false);
        Ok(known.or_else(is_undefined))
    }

    fn name_pattern(&self) -> Result<Option<(String, String)>, String> {
        let way_out = "Pass --testNamePattern on the command line instead";
        let pattern = self.read("testNamePattern", way_out, pattern)?;
        Ok(pattern.filter(|(source, _)| !source.is_empty()))
    }

    fn add_runtime(
        &self,
        runtime: &mut serde_json::Map<String, serde_json::Value>,
    ) -> Result<(), String> {
        let number = |value| literal_json(value).filter(serde_json::Value::is_number);
        let text = |value| string_value(value).map(serde_json::Value::from);
        let repeats = self.read("repeats", VITE_READS, number)?;
        let hooks = self.read("sequence.hooks", VITE_READS, text)?;
        let shuffle = self.shuffle()?;
        let env = self.read("env", VITE_READS, variables)?;
        self.read("resolveSnapshotPath", VITE_READS, |_| None::<()>)?;
        let settings = [
            ("env", env),
            ("repeats", repeats),
            ("sequenceHooks", hooks),
            ("sequenceSeed", shuffle.as_ref().map(|_| self.seed())),
            ("sequenceShuffle", shuffle),
        ];
        let set = settings.into_iter();
        runtime.extend(set.filter_map(|(key, value)| Some((key.to_string(), value?))));
        Ok(())
    }

    /// `true` when the tests of a file run in a random order.
    fn shuffle(&self) -> Result<Option<serde_json::Value>, String> {
        let shuffles = |value| {
            let of_tests = || {
                let shuffle = literal_json(value)?;
                Some(
                    shuffle
                        .as_object()?
                        .get("tests")
                        .is_some_and(|it| it == true),
                )
            };
            truth(value, self.text).or_else(of_tests)
        };
        let shuffle = self.read("sequence.shuffle", VITE_READS, shuffles)?;
        Ok(shuffle.filter(|shuffle| *shuffle).map(Into::into))
    }

    /// A seed that is not a literal is one like `Date.now()`: another one does as well.
    fn seed(&self) -> serde_json::Value {
        let seed = self.value("sequence.seed").ok().flatten();
        let known = seed.and_then(literal_json);
        let known = known.filter(serde_json::Value::is_number);
        known.unwrap_or_else(seed_of_now)
    }

    /// A count that is not a literal is left out: without it a test fails that could pass.
    fn retry(&self, given: bool) -> Result<Option<u64>, String> {
        let value = self.value("retry").ok().flatten();
        let Some(value) = value.filter(|_| !given) else {
            return Ok(None);
        };
        let Some(retry) = literal_json(value) else {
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

/// The source and flags of a regular expression literal, or of a string that Vitest makes one of.
fn pattern(value: &Expression) -> Option<(String, String)> {
    if let Expression::RegExpLiteral(it) = value {
        let source = it.regex.pattern.text.to_string();
        // (one name after another is tested with it: `g` would go on from the last match)
        return Some((source, it.regex.flags.to_string().replace('g', "")));
    }
    string_value(value).map(|source| (source, String::new()))
}

/// An object of literal values, as JSON.
fn variables(value: &Expression) -> Option<serde_json::Value> {
    let variables = literal_json(value)?;
    let mut values = variables.as_object()?.values();
    let is_flat = !values.any(|it| it.is_object() || it.is_array());
    is_flat.then_some(variables)
}

/// The strings of a literal list.
fn texts(value: &Expression) -> Option<Vec<String>> {
    let list = literal_json(value)?;
    let texts = list.as_array()?.iter();
    texts.map(|it| it.as_str().map(String::from)).collect()
}

/// The truth of a scalar literal, `undefined`, `process.env.NAME`, `!` before one of these, and
/// `a ? b : c` of them.
fn truth(value: &Expression, text: &str) -> Option<bool> {
    match value.get_inner_expression() {
        Expression::ConditionalExpression(it) => match truth(&it.test, text)? {
            true => truth(&it.consequent, text),
            false => truth(&it.alternate, text),
        },
        Expression::UnaryExpression(it) if it.operator == UnaryOperator::LogicalNot => {
            truth(&it.argument, text).map(|truth| !truth)
        }
        Expression::StaticMemberExpression(it) => {
            let object = it.object.span().source_text(text);
            let value = std::env::var_os(it.property.name.as_str());
            (object == "process.env").then(|| value.is_some_and(|value| !value.is_empty()))
        }
        other => literal_truth(other),
    }
}

fn literal_truth(value: &Expression) -> Option<bool> {
    if is_undefined(Node::Value(value)) {
        return Some(false);
    }
    match literal_json(value)? {
        serde_json::Value::Bool(it) => Some(it),
        serde_json::Value::Null => Some(false),
        serde_json::Value::Number(it) => Some(it.as_f64() != Some(0.0)),
        serde_json::Value::String(it) => Some(!it.is_empty()),
        _ => None,
    }
}

#[cfg(test)]
#[path = "test_settings_tests.rs"]
mod tests;
