use super::*;

fn settings(source: &str) -> Result<Settings, String> {
    read(source, Path::new("vitest.config.ts"), |_| false)
}

fn test(options: &str) -> Result<Settings, String> {
    settings(&format!("export default {{ test: {{ {options} }} }}"))
}

#[test]
fn allow_only_is_a_boolean_or_a_variable_of_the_environment() {
    std::env::remove_var("TT_SETTINGS_UNSET");
    for (value, expected) in [
        ("true", Some(true)),
        ("false", Some(false)),
        ("undefined", Some(false)),
        ("null", Some(false)),
        ("0", Some(false)),
        ("1", Some(true)),
        ("process.env.TT_SETTINGS_UNSET ? false : true", Some(true)),
        (
            "process.env.PATH ? !!process.env.TT_SETTINGS_UNSET : true",
            Some(false),
        ),
        ("!process.env.TT_SETTINGS_UNSET", Some(true)),
        ("!!process.env.TT_SETTINGS_UNSET", Some(false)),
        ("!process.env.PATH", Some(false)),
    ] {
        let read = test(&format!("allowOnly: {value}")).unwrap();
        assert_eq!(read.allow_only, expected, "{value}");
    }
    assert_eq!(test("").unwrap(), Settings::default());
}

#[test]
fn a_setting_that_cannot_be_read_stops_the_run_unless_the_flag_is_given() {
    let source = "export default { test: { allowOnly: check() } }";
    for unread in [
        source,
        "export default { test: { allowOnly: {} } }",
        "export default { test: { allowOnly: true, ...(CI ? { allowOnly: false } : {}) } }",
        "export default (env) => { if (env) return { test: { allowOnly: false } }; return {} }",
    ] {
        let error = settings(unread).unwrap_err();
        assert!(error.contains("cannot read test.allowOnly from the config: vitest.config.ts:1:"));
        assert!(
            error.contains("Pass --allowOnly or --no-allowOnly"),
            "{error}"
        );
        let given = read(unread, Path::new("vitest.config.ts"), |_| true);
        assert_eq!(given, Ok(Settings::default()));
    }
    // nothing in these says that the setting is there
    for source in [
        "export default make()",
        "import base from './base' // allowOnly\nexport default base",
        "import base from './base'\nexport default mergeConfig(base, { test: { allowOnly: undefined } })",
        "export default { plugins: [x({ allowOnly: 1 })] }",
    ] {
        assert_eq!(settings(source), Ok(Settings::default()), "{source}");
    }
    assert!(settings("export default { allowOnly: ").is_err());
}

#[test]
fn a_name_pattern_is_a_regular_expression_or_a_string() {
    for (value, expected) in [
        ("/a b$/gi", Some(("a b$", "i"))),
        ("'x.y'", Some(("x.y", ""))),
        ("''", None),
        ("undefined", None),
    ] {
        let expected = expected.map(|(source, flags)| (source.to_string(), flags.to_string()));
        let read = test(&format!("testNamePattern: {value}")).unwrap();
        assert_eq!(read.name_pattern, expected, "{value}");
    }
    let error = test("testNamePattern: new RegExp(NAME)").unwrap_err();
    assert!(
        error.contains("cannot read test.testNamePattern"),
        "{error}"
    );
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
        ("2", Some(2)),
        ("{ count: 3 }", Some(3)),
        ("0", Some(0)),
        ("process.env.CI ? 2 : 0", None),
        ("retries", None),
        ("undefined", None),
    ] {
        assert_eq!(
            test(&format!("retry: {value}")).unwrap().retry,
            expected,
            "{value}"
        );
    }
    let error = test("retry: { count: 2, delay: 50 }").unwrap_err();
    assert_eq!(error, RETRY_OPTIONS);
}

#[test]
fn only_an_explicit_false_turns_the_globals_off() {
    for (options, off) in [
        ("globals: false", true),
        ("globals: true", false),
        ("globals: undefined", false),
        ("globals: useGlobals()", false),
        ("coverage: { globals: false }", false),
        ("", false),
    ] {
        let source = format!("export default {{ test: {{ {options} }} }}");
        let read = globals_off(&source, Path::new("vitest.config.ts"));
        assert_eq!(read, off, "{options}");
    }
}

fn runtime(options: &str) -> serde_json::Value {
    test(options).unwrap().runtime.into()
}

#[test]
fn repeats_is_a_number_or_stops_the_run() {
    assert_eq!(runtime("repeats: 2")["repeats"], 2.0);
    assert_eq!(runtime("retry: 2"), serde_json::json!({}));
    let error = test("repeats: count()").unwrap_err();
    assert!(error.starts_with("cannot read test.repeats from the config: vitest.config.ts:1:"));
    assert!(error.ends_with("Set TURBO_VITE_MODULES=1: Vite then runs the config"));
}

#[test]
fn a_setting_can_be_inside_another() {
    let hooks = |options: &str| runtime(options)["sequenceHooks"].clone();
    assert_eq!(hooks("sequence: { hooks: 'list' }"), "list");
    assert_eq!(hooks("sequence: { ...{ hooks: 'list' } }"), "list");
    assert_eq!(
        hooks("sequence: { shuffle: false }, hooks: 'list'"),
        serde_json::Value::Null
    );
    let error = test("sequence: { hooks: order() }").unwrap_err();
    assert!(error.contains("cannot read test.sequence.hooks from the config"));
}

#[test]
fn shuffle_is_a_boolean_or_an_object_and_a_seed_is_always_known() {
    let seeded = serde_json::json!({ "sequenceShuffle": true, "sequenceSeed": 3.0 });
    let none = serde_json::json!({});
    for (options, expected) in [
        ("shuffle: true, seed: 3", &seeded),
        ("shuffle: { tests: true }, seed: 3", &seeded),
        ("shuffle: { files: true }, seed: 3", &none),
        ("shuffle: false, seed: 3", &none),
    ] {
        let read = runtime(&format!("sequence: {{ {options} }}"));
        assert_eq!(&read, expected, "{options}");
    }
    let seed = runtime("sequence: { shuffle: true, seed: Date.now() }")["sequenceSeed"].as_f64();
    assert!(seed > Some(1.7e12));
    let error = test("sequence: { shuffle: random() }").unwrap_err();
    assert!(error.contains("cannot read test.sequence.shuffle from the config"));
}

#[test]
fn env_has_literal_values_or_stops_the_run() {
    let read = runtime("env: { A: 'x', B: 2, C: true }");
    assert_eq!(
        read["env"],
        serde_json::json!({ "A": "x", "B": 2.0, "C": true })
    );
    for unread in [
        "env: loadEnv('test', '.')",
        "env: { A: process.env.A }",
        "env: { A: {} }",
    ] {
        let error = test(unread).unwrap_err();
        assert!(
            error.contains("cannot read test.env from the config"),
            "{unread}"
        );
    }
    // code that is not followed counts only when the file has a property `env`
    let hidden = |code: &str| {
        settings(&format!(
            "export default () => {{ if (a) {{ {code} }} return {{}} }}"
        ))
    };
    assert_eq!(hidden("return process.env.A"), Ok(Settings::default()));
    assert!(hidden("return { test: { env: {} } }").is_err());
}

#[test]
fn the_folder_and_the_other_test_files_of_a_config() {
    let read = |options: &str| {
        let source = format!("export default {{ test: {{ {options} }} }}");
        discovery(&source, Path::new("vitest.config.ts"))
    };
    let all = read("dir: 'unit', includeSource: ['src/*.ts'], typecheck: { enabled: true }");
    let expected = Discovery {
        dir: Some("unit".into()),
        in_source: vec!["src/*.ts".into()],
        type_tests: vec![TYPE_TESTS.into()],
    };
    assert_eq!(all, Ok(expected));
    assert_eq!(
        read("typecheck: { include: ['a'] }"),
        Ok(Discovery::default())
    );
    assert!(read("dir: folder()").is_err());
    assert!(read("includeSource: sources()").is_err());
}

#[test]
fn coverage_counts_only_when_the_config_turns_it_on() {
    let read = |source: &str| coverage(source, Path::new("vitest.config.ts"), |_| false);
    let of = |options: &str| {
        read(&format!(
            "export default {{ test: {{ coverage: {{ {options} }} }} }}"
        ))
    };
    let on = of("enabled: true, thresholds: { lines: 80 }, reporter: 'text'");
    let expected = serde_json::json!({ "thresholds": { "lines": 80.0 }, "reporter": "text" });
    assert_eq!(on, Ok(Some(expected)));
    for off in [
        "",
        "thresholds: limits()",
        "enabled: false, thresholds: limits()",
    ] {
        assert_eq!(of(off), Ok(None), "{off}");
    }
    assert!(of("enabled: true, thresholds: limits()").is_err());
    assert!(of("enabled: isOn()").is_err());
    // in code that is not followed, only `enabled` of `coverage` counts
    let hidden = |test: &str| {
        read(&format!(
            "export default () => {{ if (a) return {{ test: {{ {test} }} }}; return {{}} }}"
        ))
    };
    assert_eq!(
        hidden("coverage: { include: ['src'] }, browser: { enabled: true }"),
        Ok(None)
    );
    assert!(hidden("coverage: { enabled: true }").is_err());
}
