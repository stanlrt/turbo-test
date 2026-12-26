use super::*;
use serde_json::json;

fn settings(test: Value) -> Settings {
    read(&test, |_| false).unwrap()
}

#[test]
fn allow_only_is_what_javascript_takes_for_true() {
    for (value, expected) in [
        (json!(true), true),
        (json!(false), false),
        (json!(null), false),
        (json!(0), false),
        (json!(1), true),
        (json!(""), false),
    ] {
        let read = settings(json!({ "allowOnly": value }));
        assert_eq!(read.allow_only, Some(expected), "{value}");
    }
    assert_eq!(settings(json!({})), Settings::default());
    assert_eq!(settings(Value::Null), Settings::default());
}

#[test]
fn a_setting_of_the_command_line_is_not_read() {
    let test = json!({ "allowOnly": false, "testNamePattern": "a", "retry": { "delay": 1 } });
    assert_eq!(read(&test, |_| true), Ok(Settings::default()));
}

#[test]
fn a_name_pattern_is_a_regular_expression_or_a_string() {
    for (value, expected) in [
        (
            json!({ "source": "a b$", "flags": "i" }),
            Some(("a b$", "i")),
        ),
        (json!("x.y"), Some(("x.y", ""))),
        (json!(""), None),
        (json!(null), None),
    ] {
        let expected = expected.map(|(source, flags)| (source.to_string(), flags.to_string()));
        let read = settings(json!({ "testNamePattern": value }));
        assert_eq!(read.name_pattern, expected, "{value}");
    }
}

#[test]
fn a_pattern_must_be_a_regular_expression() {
    for valid in [
        "a b",
        "a/b",
        "]",
        "a{",
        "(?<name>x)",
        "\\d+ (one|two)$",
        "(?i:a)",
    ] {
        assert_eq!(pattern_error(valid), None, "{valid}");
    }
    let error = pattern_error("(").unwrap();
    assert!(
        error.starts_with("invalid testNamePattern `(`: "),
        "{error}"
    );
}

#[test]
fn a_retry_is_a_count() {
    for (value, expected) in [
        (json!(2), Some(2)),
        (json!({ "count": 3 }), Some(3)),
        (json!(0), Some(0)),
        (json!(null), None),
    ] {
        assert_eq!(
            settings(json!({ "retry": value })).retry,
            expected,
            "{value}"
        );
    }
    let error = read(&json!({ "retry": { "count": 2, "delay": 50 } }), |_| false);
    assert_eq!(error, Err(RETRY_OPTIONS.to_string()));
}

fn runtime_of(test: Value) -> Value {
    settings(test).runtime.into()
}

#[test]
fn the_runtime_gets_repeats_hooks_and_scalar_variables() {
    assert_eq!(
        runtime_of(json!({ "repeats": 2, "retry": 2 })),
        json!({ "repeats": 2.0 })
    );
    // (JavaScript compares the string as a number)
    assert_eq!(
        runtime_of(json!({ "repeats": "2" })),
        json!({ "repeats": 2.0 })
    );
    let hooks = json!({ "sequence": { "hooks": "list" }, "hooks": "stack" });
    assert_eq!(runtime_of(hooks), json!({ "sequenceHooks": "list" }));
    let env = json!({ "env": { "A": "x", "B": 2, "C": true, "D": {} } });
    assert_eq!(
        runtime_of(env),
        json!({ "env": { "A": "x", "B": 2, "C": true } })
    );
}

#[test]
fn shuffle_is_a_boolean_or_an_object_and_a_seed_is_always_known() {
    let all = json!({ "sequenceShuffle": true, "sequenceSeed": 3.0, "shownSeed": 3.0 });
    // (a `describe` can have `shuffle` of its own)
    let seed_only = json!({ "sequenceSeed": 3.0 });
    let files = json!({ "sequenceSeed": 3.0, "shownSeed": 3.0 });
    for (sequence, expected) in [
        (json!({ "shuffle": true, "seed": 3 }), &all),
        (json!({ "shuffle": { "tests": true }, "seed": 3 }), &all),
        (json!({ "shuffle": { "files": true }, "seed": 3 }), &files),
        (json!({ "shuffle": false, "seed": 3 }), &seed_only),
        (json!({ "seed": 3 }), &seed_only),
    ] {
        let read = runtime_of(json!({ "sequence": sequence }));
        assert_eq!(&read, expected, "{sequence}");
    }
    let seed = runtime_of(json!({ "sequence": { "shuffle": true } }))["sequenceSeed"].as_f64();
    assert!(seed > Some(1.7e12));
}

#[test]
fn the_folder_and_the_other_test_files_of_a_config() {
    let all =
        json!({ "dir": "unit", "includeSource": ["src/*.ts"], "typecheck": { "enabled": true } });
    let expected = Discovery {
        dir: Some("unit".into()),
        in_source: vec!["src/*.ts".into()],
        type_tests: vec![TYPE_TESTS.into()],
    };
    assert_eq!(discovery(&all), expected);
    for none in [
        json!({ "typecheck": { "include": ["a"] } }),
        json!({ "dir": "" }),
    ] {
        assert_eq!(discovery(&none), Discovery::default(), "{none}");
    }
}

#[test]
fn coverage_counts_only_when_the_config_turns_it_on() {
    let on = json!({ "coverage": { "enabled": true, "reporter": "text" } });
    assert_eq!(coverage(&on), Some(&on["coverage"]));
    for off in [
        json!({}),
        json!({ "coverage": { "enabled": false, "reporter": "text" } }),
    ] {
        assert_eq!(coverage(&off), None, "{off}");
    }
}
