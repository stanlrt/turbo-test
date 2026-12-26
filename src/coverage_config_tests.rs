use super::*;
use serde_json::json;

fn read(coverage: Value) -> Result<Flags, String> {
    flags(&coverage, Path::new("/app"), |_| false)
}

/// The value of the flag `name`.
fn value(all: &Flags, name: &str) -> Option<String> {
    let at = all.flags.iter().position(|flag| flag == name)?;
    all.flags.get(at + 1).cloned()
}

#[test]
fn a_config_becomes_the_flags_of_the_runner() {
    let all = read(json!({
        "provider": "v8",
        "thresholds": { "lines": 80, "branches": 70.5, "perFile": true },
        "reporter": [["lcov", {}], "text-summary"],
        "reportsDirectory": "./out",
        "include": ["src/**", "lib/**"],
        "exclude": ["**/*.d.ts"],
    }))
    .unwrap();
    assert_eq!(
        value(&all, "--coverage-thresholds").unwrap().len(),
        "lines=80,branches=70.5".len()
    );
    assert!(all.flags.contains(&"--coverage-per-file".to_string()));
    assert_eq!(value(&all, "--coverage-reporter").unwrap(), "lcov,text");
    assert!(value(&all, "--coverage-dir").unwrap().ends_with("out"));
    assert_eq!(value(&all, "--coverage-include").unwrap(), "src/**,lib/**");
    assert_eq!(value(&all, "--coverage-exclude").unwrap(), "**/*.d.ts");
    assert!(all.flags.contains(&"--coverage-all".to_string()));
    assert_eq!(all.notes, [] as [&str; 0]);
}

#[test]
fn without_options_the_report_is_that_of_vitest_as_far_as_it_exists() {
    for reporter in [Value::Null, json!(["text", "html", "clover", "json"])] {
        let all = read(json!({ "reporter": reporter })).unwrap();
        assert_eq!(value(&all, "--coverage-reporter").unwrap(), "text,html");
        assert!(!all.flags.contains(&"--coverage-all".to_string()));
        assert_eq!(all.notes, [] as [&str; 0]);
    }
}

#[test]
fn a_threshold_that_cannot_be_checked_stops_the_run() {
    let hundred = read(json!({ "thresholds": { "100": true, "autoUpdate": false } })).unwrap();
    let expected = "lines=100,functions=100,branches=100,statements=100";
    assert_eq!(value(&hundred, "--coverage-thresholds").unwrap(), expected);
    for thresholds in [
        json!({ "lines": -10 }),
        json!({ "src/**": { "lines": 90 } }),
        json!({ "perFile": { "lines": 90 } }),
    ] {
        let error = read(json!({ "thresholds": thresholds })).unwrap_err();
        assert!(
            error.contains("cannot check test.coverage.thresholds['"),
            "{error}"
        );
    }
    let coverage = json!({ "thresholds": { "src/**": { "lines": 90 } } });
    let given = |flag: &str| flag == "--coverage-thresholds";
    assert!(flags(&coverage, Path::new("/app"), given).is_ok());
    assert!(read(json!({ "provider": "custom" })).is_err());
}

#[test]
fn what_the_report_lacks_is_a_note() {
    let all = read(json!({
        "provider": "istanbul",
        "reporter": ["cobertura", "text"],
        "thresholds": { "autoUpdate": true },
        "allowExternal": true,
    }))
    .unwrap();
    let text = all.notes.join("\n");
    for part in ["istanbul", "cobertura", "autoUpdate", "allowExternal"] {
        assert!(text.contains(part), "{part} {text}");
    }
    assert_eq!(all.notes.len(), 4);
    let none = read(json!({ "reporter": [] })).unwrap();
    assert_eq!(value(&none, "--coverage-reporter").unwrap(), "none");
}
