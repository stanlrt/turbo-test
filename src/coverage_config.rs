//! `test.coverage` of a config that turns coverage on, as the runner's own coverage flags. What the
//! runner cannot check as Vitest does stops the run; what only the report lacks is a note.

use serde_json::Value;
use std::path::Path;

const METRICS: [&str; 4] = ["lines", "functions", "branches", "statements"];
/// Vitest's reporters when the config names none.
const DEFAULT_REPORTERS: [&str; 4] = ["text", "html", "clover", "json"];

#[derive(Debug, Default, PartialEq)]
pub struct Flags {
    pub flags: Vec<String>,
    /// What the run says at its end.
    pub notes: Vec<String>,
}

/// The flags for the options `coverage` of the config in the folder `root`, but not those that the
/// command line has (`given`).
pub fn flags(coverage: &Value, root: &Path, given: impl Fn(&str) -> bool) -> Result<Flags, String> {
    let mut all = Flags::default();
    all.flags.push("--coverage".into());
    all.notes.extend(provider_note(&coverage["provider"])?);
    let any_given = |flags: [&str; 2]| flags.into_iter().any(&given);
    if !any_given(["--coverage-thresholds", "--coverage-threshold"]) {
        add_thresholds(&coverage["thresholds"], &mut all)?;
    }
    if !any_given(["--coverage-reporter", "--coverage-reporters"]) {
        add_reporters(&coverage["reporter"], &mut all);
    }
    let folder = coverage["reportsDirectory"].as_str().unwrap_or("coverage");
    let folder = root.join(folder).to_string_lossy().into_owned();
    let include = globs(&coverage["include"]);
    // (with `include`, Vitest counts the files that no test loads)
    let rest = include.as_ref().map(|_| "--coverage-all".to_string());
    for (flag, value) in [
        ("--coverage-dir", Some(folder)),
        ("--coverage-include", include),
        ("--coverage-exclude", globs(&coverage["exclude"])),
    ] {
        if let Some(value) = value.filter(|_| !given(flag)) {
            all.flags.extend([flag.to_string(), value]);
        }
    }
    all.flags.extend(rest);
    let mut without_effect = vec!["allowExternal", "ignoreClassMethods", "changed"];
    without_effect.retain(|option| is_set(&coverage[*option]));
    let notes = without_effect.into_iter();
    all.notes
        .extend(notes.map(|it| note(&format!("test.coverage.{it} has no effect here"))));
    Ok(all)
}

/// What a run that cannot measure coverage does with a config that turns it on: thresholds stop it,
/// and without them it only says so. `has_minimum`: the command line has thresholds.
pub fn unmeasured(coverage: &Value, has_minimum: bool) -> Result<String, String> {
    let without = "this runner does not measure coverage with TURBO_VITE_MODULES=1";
    let mut thresholds = coverage["thresholds"].as_object().into_iter().flatten();
    match has_minimum || thresholds.any(|(_, value)| is_set(value)) {
        true => Err(format!("{without}, and the coverage thresholds need it. Pass --no-coverage, set TURBO_VITE_HOST=1 instead, or run the coverage with Vitest")),
        false => Ok(note(&format!("coverage is off: {without}"))),
    }
}

fn note(text: &str) -> String {
    format!("turbo-test: warning: {text}")
}

fn is_set(value: &Value) -> bool {
    let is_empty = value.as_array().is_some_and(Vec::is_empty);
    !is_empty && !value.is_null() && value != false
}

fn globs(list: &Value) -> Option<String> {
    let globs: Vec<&str> = list.as_array()?.iter().filter_map(Value::as_str).collect();
    (!globs.is_empty()).then(|| globs.join(","))
}

fn provider_note(provider: &Value) -> Result<Option<String>, String> {
    match provider.as_str().unwrap_or("v8") {
        "v8" => Ok(None),
        "istanbul" => Ok(Some(note("test.coverage.provider is istanbul, and this runner measures with V8: the numbers can differ"))),
        other => Err(format!("this runner has no test.coverage.provider '{other}'. Pass --no-coverage, or run the coverage with Vitest")),
    }
}

fn add_thresholds(thresholds: &Value, all: &mut Flags) -> Result<(), String> {
    let mut minimums = Vec::new();
    for (key, value) in thresholds.as_object().into_iter().flatten() {
        match key.as_str() {
            _ if !is_set(value) => {}
            "100" => minimums.extend(METRICS.map(|metric| format!("{metric}=100"))),
            "perFile" if value == true => all.flags.push("--coverage-per-file".into()),
            "autoUpdate" => all.notes.push(note(
                "test.coverage.thresholds.autoUpdate has no effect here",
            )),
            metric if METRICS.contains(&metric) && value.as_f64() >= Some(0.0) => {
                minimums.insert(0, format!("{metric}={value}"));
            }
            _ => return Err(threshold_error(key)),
        }
    }
    if !minimums.is_empty() {
        let minimums = minimums.join(",");
        all.flags.extend(["--coverage-thresholds".into(), minimums]);
    }
    Ok(())
}

fn threshold_error(key: &str) -> String {
    format!("this runner cannot check test.coverage.thresholds['{key}']: it knows one lowest percentage for each of lines, functions, branches and statements, of the whole or of each file. Pass --coverage-thresholds or --no-coverage, or run the coverage with Vitest")
}

/// The names in `coverage.reporter`: one name, or a list of names and `[name, options]`.
fn reporter_names(reporter: &Value) -> Option<Vec<&str>> {
    let list = match reporter {
        Value::String(_) => std::slice::from_ref(reporter),
        list => list.as_array()?,
    };
    let names = list.iter().map(|it| it.as_str().or(it[0].as_str()));
    Some(names.map(Option::unwrap_or_default).collect())
}

fn add_reporters(reporter: &Value, all: &mut Flags) {
    // (Vitest adds `text-summary` itself for an agent)
    let named = reporter_names(reporter).filter(|names| {
        let mut names = names.iter().filter(|name| **name != "text-summary");
        !DEFAULT_REPORTERS.iter().all(|it| names.next() == Some(it)) || names.next().is_some()
    });
    let names = named.unwrap_or_else(|| vec!["text", "html"]);
    let mut known = Vec::new();
    let mut unknown = Vec::new();
    for name in names {
        match name {
            "text" | "text-summary" => known.push("text"),
            "lcov" | "lcovonly" => known.push("lcov"),
            "html" | "json-summary" => known.push(name),
            other => unknown.push(other),
        }
    }
    if !unknown.is_empty() {
        let unknown = unknown.join(", ");
        all.notes.push(note(&format!("test.coverage.reporter: this runner does not write {unknown} (it has text, html, lcov and json-summary)")));
    }
    // (`none`: an empty list prints and writes nothing)
    let known = if known.is_empty() {
        "none".into()
    } else {
        known.join(",")
    };
    all.flags.extend(["--coverage-reporter".into(), known]);
}

#[cfg(test)]
#[path = "coverage_config_tests.rs"]
mod tests;
