//! Settings of `test` that change which tests run or how, from `test` as JSON (`config_text::test`).

use crate::config_text::texts;
use oxc_allocator::Allocator;
use serde_json::{Map, Value};

pub const RETRY_OPTIONS: &str = "this runner has no delay and no condition for test.retry, only a count. Pass --retry on the command line instead";

#[derive(Debug, Default, PartialEq)]
pub struct Settings {
    pub allow_only: Option<bool>,
    /// The source and the flags of `testNamePattern`.
    pub name_pattern: Option<(String, String)>,
    pub retry: Option<u64>,
    /// The settings that the runtime reads by these names.
    pub runtime: Map<String, Value>,
}

/// The environment variable with [`Settings::runtime`], as JSON.
pub const RUNTIME_ENV: &str = "TURBO_TEST_SETTINGS";

/// Read the settings of `test`, but not those that the command line has (`given`).
pub fn read(test: &Value, given: impl Fn(&str) -> bool) -> Result<Settings, String> {
    let of = |key: &str| test.get(key).filter(|_| !given(key));
    Ok(Settings {
        allow_only: of("allowOnly").map(is_true),
        name_pattern: of("testNamePattern").and_then(name_pattern),
        retry: of("retry").map_or(Ok(None), retry)?,
        runtime: runtime(test),
    })
}

/// The seed of the run, when the config has the tests in a random order.
pub fn shuffle_seed() -> Option<String> {
    let parsed = || {
        let settings = std::env::var(RUNTIME_ENV).ok()?;
        let settings: Value = serde_json::from_str(&settings).ok()?;
        settings["shownSeed"].as_f64()
    };
    let resolved = |config: &crate::resolved_config::Resolved| config.seed;
    let config = crate::resolved_config::active();
    let seed = config.map_or_else(parsed, resolved);
    seed.map(|seed| seed.to_string())
}

/// Milliseconds since 1970: Vitest's seed when the config has none.
fn seed_of_now() -> Value {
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
const TYPE_TESTS: &str = "**/*.{test,spec}-d.?(c|m)[jt]s?(x)";

/// Read the [`Discovery`] of `test`.
pub fn discovery(test: &Value) -> Discovery {
    let typecheck = &test["typecheck"];
    let type_tests = is_true(&typecheck["enabled"])
        .then(|| texts(&typecheck["include"]).unwrap_or_else(|| vec![TYPE_TESTS.to_string()]));
    let dir = test["dir"].as_str().filter(|dir| !dir.is_empty());
    Discovery {
        dir: dir.map(String::from),
        in_source: texts(&test["includeSource"]).unwrap_or_default(),
        type_tests: type_tests.unwrap_or_default(),
    }
}

/// `test.coverage`, when that turns coverage on.
pub fn coverage(test: &Value) -> Option<&Value> {
    let coverage = &test["coverage"];
    is_true(&coverage["enabled"]).then_some(coverage)
}

/// Whether JavaScript takes the value for true.
fn is_true(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(value) => value.as_f64() != Some(0.0),
        Value::String(value) => !value.is_empty(),
        _ => true,
    }
}

fn name_pattern(pattern: &Value) -> Option<(String, String)> {
    let source = pattern.as_str().or(pattern["source"].as_str());
    let source = source.filter(|source| !source.is_empty())?;
    let flags = pattern["flags"].as_str().unwrap_or_default();
    Some((source.to_string(), flags.to_string()))
}

fn retry(retry: &Value) -> Result<Option<u64>, String> {
    let mut keys = retry.as_object().into_iter().flat_map(Map::keys);
    if keys.any(|key| key != "count") {
        return Err(RETRY_OPTIONS.to_string());
    }
    let count = retry.as_f64().or(retry["count"].as_f64());
    Ok(count.map(|count| count.max(0.0) as u64))
}

fn runtime(test: &Value) -> Map<String, Value> {
    let sequence = &test["sequence"];
    let (tests, files) = shuffles(&sequence["shuffle"]);
    let is_random = tests || files;
    let seed = number(&sequence["seed"]).map(Value::from);
    let seed = seed.or_else(|| is_random.then(seed_of_now));
    let env = test["env"].as_object().map(|env| {
        let scalars = env
            .iter()
            .filter(|(_, it)| !it.is_array() && !it.is_object());
        let scalars = scalars.map(|(key, value)| (key.clone(), value.clone()));
        Value::from(scalars.collect::<Map<_, _>>())
    });
    let settings = [
        ("repeats", number(&test["repeats"]).map(Value::from)),
        (
            "sequenceHooks",
            sequence.get("hooks").filter(|it| it.is_string()).cloned(),
        ),
        ("shownSeed", seed.clone().filter(|_| is_random)),
        // (a `describe` can have `shuffle` of its own)
        ("sequenceSeed", seed),
        ("sequenceShuffle", tests.then_some(true.into())),
        ("env", env),
    ];
    let set = settings.into_iter();
    set.filter_map(|(key, value)| Some((key.to_string(), value?)))
        .collect()
}

/// Why `source` is not a regular expression.
pub fn pattern_error(source: &str) -> Option<String> {
    let allocator = Allocator::default();
    let options = oxc_regular_expression::Options::default();
    let parser = oxc_regular_expression::LiteralParser::new(&allocator, source, None, options);
    let error = parser.parse().err()?;
    Some(format!("invalid testNamePattern `{source}`: {error}"))
}

/// A number, or a string that JavaScript compares as one.
pub fn number(value: &Value) -> Option<f64> {
    let text = || value.as_str()?.trim().parse().ok();
    value.as_f64().or_else(text)
}

/// Whether the tests of a file, and the files, run in a random order.
fn shuffles(shuffle: &Value) -> (bool, bool) {
    match shuffle {
        Value::Object(_) => (is_true(&shuffle["tests"]), is_true(&shuffle["files"])),
        _ => (is_true(shuffle), is_true(shuffle)),
    }
}

#[cfg(test)]
#[path = "test_settings_tests.rs"]
mod tests;
