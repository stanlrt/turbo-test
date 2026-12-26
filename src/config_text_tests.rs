use super::*;

const CONFIG: &str = "/app/vitest.config.ts";

fn flat(source: &str) -> String {
    settings(source, Path::new(CONFIG)).to_string()
}

fn read(options: &str) -> Value {
    let source = format!("import {{ configDefaults }} from 'vitest/config'\nimport {{ resolve }} from 'path'\nexport default {{ test: {{ {options} }} }}");
    Value::clone(&test(&source, Path::new(CONFIG)))
}

#[test]
fn the_options_of_test_come_first_and_without_those_of_helpers() {
    let source = "import { limits, tool } from './limits'
const setupFiles = ['./a.ts']
const config = { plugins: [tool({ isolate: false })], test: { coverage: limits({ testTimeout: 1 }), fakeTimers: { now: 0 }, typecheck: { include: ['x'] }, setupFiles, 'testTimeout': 2 }, define: { A: a } } // isolate: false
export default config";
    let expected = "import { limits, tool } from './limits'
export default { test: { setupFiles: ['./a.ts'], testTimeout: 2, fakeTimers: { now: 0 }, typecheck: { include: ['x'] } }, plugins: [tool({ isolate: false })], define: { A: a } }\n";
    assert_eq!(flat(source), expected);
}

#[test]
fn defaults_and_own_paths_are_written_out() {
    let source = "import { configDefaults } from 'vitest/config'
import { join } from 'node:path'
export default { test: { exclude: [...configDefaults.exclude, 'a'], setupFiles: [join(__dirname, './b.ts')] } }";
    let expected =
        "exclude: [\"**/node_modules/**\", \"**/.git/**\", 'a'], setupFiles: [\"/app/b.ts\"]";
    assert!(flat(source).contains(expected), "{}", flat(source));
}

#[test]
fn a_config_that_is_no_object_stays_as_it_is() {
    for source in [
        "import base from './base'\nexport default mergeConfig(base, { test: { isolate: false } })",
        "exports.default = { test: { isolate: false } }",
        "export default {",
    ] {
        assert_eq!(flat(source), source);
        assert_eq!(*test(source, Path::new(CONFIG)), Value::Null, "{source}");
    }
}

#[test]
fn test_is_json() {
    for (options, expected) in [
        ("", json!({})),
        (
            "a: 'x', b: `y`, c: 2, d: -1.5, e: true, f: null",
            json!({ "a": "x", "b": "y", "c": 2, "d": -1.5, "e": true, "f": null }),
        ),
        (
            "a: 600_000, 'b-c': { d: [1, ['x']] }",
            json!({ "a": 600000, "b-c": { "d": [1, ["x"]] } }),
        ),
        (
            "testNamePattern: /a b$/gi",
            json!({ "testNamePattern": { "source": "a b$", "flags": "i" } }),
        ),
        (
            "include: [...configDefaults.include, 'b']",
            json!({ "include": [DEFAULT_INCLUDE, "b"] }),
        ),
        (
            "dir: resolve(__dirname, '../src')",
            json!({ "dir": "/src" }),
        ),
    ] {
        assert_eq!(read(options), expected, "{options}");
    }
}

/// The run goes on without them, and names them.
#[test]
fn what_is_no_literal_is_left_out() {
    for (options, expected) in [
        ("retry: count(), bail: 1", json!({ "bail": 1 })),
        ("...shared, bail: 1", json!({ "bail": 1 })),
        (
            "env: { A: 'a', B: token(), ...more }",
            json!({ "env": { "A": "a" } }),
        ),
        ("setupFiles: ['a', b]", json!({})),
        // (without its `skip` the tag would run tests that Vitest skips)
        ("tags: [{ name: 'a', skip: !LIVE }]", json!({})),
    ] {
        assert_eq!(read(options), expected, "{options}");
    }
}
