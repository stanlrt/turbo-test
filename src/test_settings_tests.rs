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
        ("process.env.TT_SETTINGS_UNSET ? 2 : 0", Some(0)),
        ("process.env.TT_SETTINGS_UNSET ?? 1", Some(1)),
        ("Number(process.env.CI)", None),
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
        ("globals: process.env.TT_SETTINGS_UNSET === '1'", true),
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
    // (JavaScript compares the string as a number)
    assert_eq!(runtime("repeats: '2'")["repeats"], 2.0);
    assert!(test("repeats: 'two'").is_err());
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
    let all = serde_json::json!({ "sequenceShuffle": true, "sequenceSeed": 3.0, "shownSeed": 3.0 });
    // (a `describe` can have `shuffle` of its own)
    let seed_only = serde_json::json!({ "sequenceSeed": 3.0 });
    let files = serde_json::json!({ "sequenceSeed": 3.0, "shownSeed": 3.0 });
    for (options, expected) in [
        ("shuffle: true, seed: 3", &all),
        ("shuffle: { tests: true }, seed: 3", &all),
        ("shuffle: { files: true }, seed: 3", &files),
        ("shuffle: false, seed: 3", &seed_only),
        ("seed: 3", &seed_only),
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
fn env_has_the_values_that_are_known_and_names_the_others() {
    let read = runtime(
        "env: { ...process.env, A: 'x', B: 2, C: true, D: process.env.TT_SETTINGS_UNSET ?? 'd' }",
    );
    let known = serde_json::json!({ "A": "x", "B": 2.0, "C": true, "D": "d" });
    assert_eq!(read["env"], known);
    for (unread, named) in [
        (
            "loadEnv('test', '.')",
            "without it: test.env (vitest.config.ts:1:",
        ),
        (
            "{ A: token(), B: {} }",
            "without it: test.env.A, test.env.B.",
        ),
        ("{ ...load(), B: 1 }", "without it: ...load()."),
    ] {
        let read = test(&format!("env: {unread}")).unwrap();
        assert!(read.notes[0].contains(named), "{:?}", read.notes);
    }
    assert_eq!(test("env: process.env").unwrap(), Settings::default());
    let source = "import { env } from 'node:process'\nexport default { test: { env } }";
    assert_eq!(settings(source), Ok(Settings::default()));
}

/// `test` has a part that is not followed, and the word is an option of something else.
#[test]
fn an_option_of_another_part_of_the_config_does_not_stop_the_run() {
    let unknown = "...options()";
    for source in [
        format!("export default {{ build: {{ lib: {{ dir: 'x' }} }}, test: {{ {unknown} }} }}"),
        format!("const srv = {{ env: {{ A: '1' }}, repeats: 3, tagsFilter: [] }}\nexport default {{ server: srv, test: {{ {unknown} }} }}"),
        format!("const css = {{ repeats: 3, sequence: {{ hooks: 1 }} }}\nexport default {{ css: css.x, test: {{ {unknown} }} }}"),
        format!("export default {{ plugins: [plugin({{ allowOnly: 1, testNamePattern: 'x' }})], test: {{ {unknown} }} }}"),
        "export default ({ mode }) => { if (mode) return {}; return { build: { rollupOptions: { output: { dir: 'out', repeats: 1 } } }, test: { globals: true } } }".into(),
        "export default { test: { ...(process.env.TT_SETTINGS_UNSET && { repeats: 2 }) } }".into(),
        "export default { test: { ...(process.env.TT_SETTINGS_UNSET ? { repeats: 2 } : {}) } }".into(),
        "const shared = { unit: {}, e2e: { repeats: 2 } }\nexport default { test: { ...pick(shared.unit) } }".into(),
        "export default { test: { ...(on() ? { retry: 2 } : {}), ...(on() && { bail: 1 }) }, x: { dir: 1, repeats: 1 } }".into(),
    ] {
        assert_eq!(settings(&source), Ok(Settings::default()), "{source}");
        let found = discovery(&source, Path::new("vitest.config.ts"));
        assert_eq!(found, Ok(Discovery::default()), "{source}");
    }
}

#[test]
fn names_that_refer_to_each_other_have_an_end() {
    let source =
        "const a = { x: b, y: a.y }, b = { x: a, y: b.x }\nexport default { test: { ...pick(a, b) } }";
    assert_eq!(
        settings(&format!("{source} // repeats")),
        Ok(Settings::default())
    );
}

/// The same with the option in what the unknown part uses.
#[test]
fn an_option_in_the_part_that_is_not_followed_stops_the_run() {
    for source in [
        "export default { test: { ...pick({ repeats: 2 }) } }",
        "const own = { repeats: 2 }\nexport default { test: { ...pick(own) } }",
        "const pick = () => { if (on()) return { repeats: 2 }; return {} }\nexport default { test: { ...pick() } }",
        "const shared = { unit: { repeats: 2 } }\nexport default { test: { ...pick(shared.unit) } }",
        "const base = { test: { repeats: 2 } }\nexport default { test: { ...pick(base.test) } }",
        "const config = { test: {} }\nconfig.test.repeats = 2\nexport default config",
        "const test = {}\ntest.repeats = 2\nexport default { test }",
        "const config = { test: {} }\nchange(config)\nfunction change(it) { it.test.repeats = 2 }\nexport default config",
        "export default ({ mode }) => { if (mode) return {}; return { test: { repeats: 2 } } }",
        "export default { test: { ...(on() ? { repeats: 2 } : {}) } }",
    ] {
        let error = settings(source).unwrap_err();
        assert!(error.contains("cannot read test.repeats"), "{error}");
    }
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
    let dir = |value: &str| read(&format!("dir: {value}")).unwrap().dir;
    assert_eq!(dir("undefined"), None);
    assert_eq!(
        dir("process.env.TT_SETTINGS_UNSET || 'unit'"),
        Some("unit".into())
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
