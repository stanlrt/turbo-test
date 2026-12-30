//! Exercise the run-unit contract at the CLI, including the offsets both J-OS readers use.
#![cfg(unix)]

mod common;
use common::{json_report, turbo_test, Project};
use serde_json::Value;
use std::fs;

fn project(name: &str) -> Project {
    let p = Project::new(name);
    std::os::unix::fs::symlink(
        common::repo_root().join("node_modules"),
        p.path("node_modules"),
    )
    .unwrap();
    p.file("package.json", r#"{"name":"run-unit","type":"module"}"#);
    p.file(
        "vitest.config.js",
        r#"export default { test: { isolate: false, coverage: { include: ['app.ts'] } } }"#,
    );
    p
}

fn run(p: &Project, covered: bool, args: &[&str]) -> common::Run {
    let unit = p.path("unit");
    let mut env = vec![("TURBO_VITE_MODULES", "1"), ("TURBO_JOBS", "1")];
    if covered {
        env.extend([
            ("TURBO_JOS_RUN", unit.to_str().unwrap()),
            ("TURBO_JOS_REPO_ROOT", p.dir.to_str().unwrap()),
            ("TURBO_PROFILE", "1"),
        ]);
    }
    let r = turbo_test(&p.dir, args, &env);
    assert_eq!(r.code, Some(0), "{}", r.all());
    r
}

fn json(p: &Project, path: &str) -> Value {
    serde_json::from_slice(&fs::read(p.path(path)).unwrap()).unwrap()
}

fn events(p: &Project) -> Vec<Value> {
    fs::read_to_string(p.path("unit/events.jsonl"))
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect()
}

// Like filesFor and jos-coverage, pick the narrowest range enclosing a UTF-16 offset.
fn count(script: &Value, offset: u64) -> u64 {
    let (mut width, mut hits) = (u64::MAX, 0);
    for function in script["functions"].as_array().unwrap() {
        for range in function["ranges"].as_array().unwrap() {
            let start = range["startOffset"].as_u64().unwrap();
            let end = range["endOffset"].as_u64().unwrap();
            if (start..end).contains(&offset) && end - start < width {
                width = end - start;
                hits = range["count"].as_u64().unwrap();
            }
        }
    }
    assert_ne!(width, u64::MAX, "no range at {offset}");
    hits
}

fn recorded_script(p: &Project, file: &str, module: &str) -> (Value, u64, String) {
    let records = events(p);
    let flush = records
        .iter()
        .filter(|e| e["t"] == "coverage")
        .map(|e| json(p, &format!("unit/{}", e["path"].as_str().unwrap())))
        .find(|e| e["file"] == file)
        .unwrap();
    let script = flush["scripts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["path"] == module)
        .unwrap();
    let sha = script["transformed_sha256"].as_str().unwrap();
    let source = records
        .iter()
        .find(|s| s["t"] == "source" && s["transformed_sha256"] == sha)
        .unwrap();
    let prefix = source["wrapper"]["prefix_utf16"].as_u64().unwrap();
    let code = fs::read_to_string(p.path(&format!("unit/sources/{sha}.js"))).unwrap();
    (script.clone(), prefix, code)
}

fn check_counts(p: &Project, file: &str, expected: &[(&str, u64)]) {
    let (script, prefix, code) = recorded_script(p, file, "app.ts");
    for &(marker, hits) in expected {
        let pos = code
            .find(marker)
            .unwrap_or_else(|| panic!("{marker} in {code}"));
        let offset = prefix + code[..pos].encode_utf16().count() as u64;
        assert_eq!(count(&script, offset), hits, "{file}: {marker} in {code}");
    }
}

#[test]
fn compact_braced_arms_distinguish_a_false_condition_from_a_throw() {
    let p = project("jos-compact");
    p.file(
        "app.js",
        "export function read(flag, get) { if (flag){if (get()) return 1;} return 0; }",
    );
    p.file(
        "t.test.ts",
        r#"import { it, expect } from 'vitest';
import { read } from './app.js';
it('counts only the real implicit else', () => {
  expect(read(true, () => true)).toBe(1);
  expect(read(false, () => true)).toBe(0);
  expect(() => read(true, () => { throw new Error('stop'); })).toThrow('stop');
});"#,
    );
    run(&p, true, &["--reporter", "json"]);
    let (script, prefix, code) = recorded_script(&p, "t.test.ts", "app.js");
    let at = |pos: usize| count(&script, prefix + code[..pos].encode_utf16().count() as u64);
    let outer = code.find("if (flag)").unwrap();
    let arm = outer + code[outer..].find('{').unwrap();
    assert_eq!(at(outer), at(arm + 1) + 1, "{code}");
    assert_eq!(at(code.find("if (get())").unwrap()), 1);
}

#[test]
fn reused_worker_counts_each_file_even_when_the_same_branch_runs_again() {
    let p = project("jos-shared");
    p.file(
        "app.ts",
        r#"const label = "🪐";
export function choose(n = 42) {
  if (n > 0) return label + "positive";
  return "negative";
}
export const other = (x: boolean) => x ? "left" : "right";
export function unused() { return "never"; }
"#,
    );
    p.file(
        "a.test.ts",
        "import { it } from 'vitest'; import { choose, other } from './app';\n\
         it('a', () => { choose(); choose(1); choose(-1); other(false); });",
    );
    p.file(
        "b.test.ts",
        "import { it } from 'vitest'; import { choose, other } from './app';\n\
         it('b', () => { choose(2); other(true); other(true); });",
    );
    let r = run(&p, true, &["--reporter", "json"]);
    assert_eq!(json_report(&r)["numPassedTests"], 2);
    assert_eq!(json(&p, "unit/DONE")["files"], 2);
    check_counts(
        &p,
        "a.test.ts",
        &[
            ("if (", 3),
            ("positive", 2),
            ("negative", 1),
            ("42", 1),
            ("left", 0),
            ("right", 1),
            ("never", 0),
        ],
    );
    check_counts(
        &p,
        "b.test.ts",
        &[
            ("if (", 1),
            ("positive", 1),
            ("negative", 0),
            ("42", 0),
            ("left", 2),
            ("right", 0),
            ("never", 0),
        ],
    );
    assert!(!r.all().contains("runner.collector_take"), "{}", r.all());
}

#[test]
fn retained_and_reloaded_closures_contribute_to_one_module_count() {
    let p = project("jos-reset");
    p.file(
        "app.ts",
        r#"export function classify(n) {
  if (n > 0) return "positive";
  return "negative";
}"#,
    );
    p.file(
        "t.test.ts",
        r#"import { it, expect, vi } from 'vitest';
it('retains the first closure across a reset', async () => {
  const previous = await import('./app');
  expect(previous.classify(1)).toBe('positive');
  vi.resetModules();
  const current = await import('./app');
  expect(current.classify).not.toBe(previous.classify);
  expect(current.classify(1)).toBe('positive');
  expect(previous.classify(-1)).toBe('negative');
});"#,
    );
    run(&p, true, &["--reporter", "json"]);
    check_counts(
        &p,
        "t.test.ts",
        &[("function classify", 3), ("positive", 2), ("negative", 1)],
    );
}

#[test]
fn throwing_out_of_a_called_function_does_not_credit_the_following_statement() {
    let p = project("jos-unwind");
    p.file(
        "app.ts",
        r#"function fail() { throw new Error("stopped"); }
export function task() { fail(); return "unreachable"; }
"#,
    );
    p.file(
        "t.test.ts",
        "import { it, expect } from 'vitest'; import { task } from './app';\n\
         it('unwind', () => { expect(task).toThrow('stopped'); });",
    );
    run(&p, true, &["--reporter", "json"]);
    check_counts(&p, "t.test.ts", &[("stopped", 1), ("unreachable", 0)]);
}

#[test]
fn a_throw_does_not_take_an_implicit_else_or_reach_a_later_declarator() {
    let p = project("jos-decisions");
    p.file(
        "app.ts",
        r#"export function decide(predicate) {
  if (predicate()) return "accepted";
  return "rejected";
}
export function evaluate(first) {
  const a = first(), b = "second initializer";
  return a + b;
}
export function nested(ready, read) {
  if (ready) if (read()) return "nested hit";
  return "nested miss";
}
export function names() {
  const a = 1, fn = () => a, cls = class {};
  for (let i = 0, end = fn(); i < end; i++) return [fn.name, cls.name];
}
"#,
    );
    p.file(
        "t.test.ts",
        r#"import { it, expect } from 'vitest';
import { decide, evaluate, names, nested } from './app';
it('distinguishes an exception from a false test', () => {
  const fail = () => { throw new Error('halt'); };
  expect(() => decide(fail)).toThrow('halt');
  expect(decide(() => true)).toBe('accepted');
  expect(() => evaluate(fail)).toThrow('halt');
  expect(() => nested(true, fail)).toThrow('halt');
  expect(names()).toEqual(['fn', 'cls']);
});"#,
    );
    run(&p, true, &["--reporter", "json"]);
    check_counts(
        &p,
        "t.test.ts",
        &[
            ("if (", 1),
            ("accepted", 1),
            ("rejected", 0),
            ("second initializer", 0),
            ("if (ready)", 1),
            ("if (read())", 0),
            // The reader samples the unbraced outer then arm one unit in.
            ("f (read())", 1),
            ("nested hit", 0),
            ("nested miss", 0),
        ],
    );
}

#[test]
fn labels_switch_fallthrough_and_short_circuits_count_only_taken_paths() {
    let p = project("jos-flow");
    p.file(
        "app.ts",
        r#"export function classify(values, { label = "unused default" }) {
  const result = [];
  outer: for (const n of values) {
    if (n === 0) continue outer;
    switch (n) {
      case 1: result.push("single"); break;
      case 2:
      case 3: result.push("pair"); break;
      default: result.push("unknown");
    }
  }
  let choice = null;
  choice ??= "picked";
  choice ??= "skipped";
  return [result, choice, label || "unused fallback"];
}"#,
    );
    p.file(
        "t.test.ts",
        r#"import { it, expect } from 'vitest';
import { classify } from './app';
it('visits cases in order', () => {
  expect(classify([0, 1, 2, 3], { label: 'given' }))
    .toEqual([['single', 'pair', 'pair'], 'picked', 'given']);
});"#,
    );
    run(&p, true, &["--reporter", "json"]);
    check_counts(
        &p,
        "t.test.ts",
        &[
            ("unused default", 0),
            ("continue outer", 1),
            ("case 1:", 1),
            ("case 2:", 1),
            ("case 3:", 2),
            ("pair", 2),
            ("unknown", 0),
            ("picked", 1),
            ("skipped", 0),
            ("unused fallback", 0),
        ],
    );
}

#[test]
fn optional_chains_preserve_receivers_and_only_credit_evaluated_suffixes() {
    let p = project("jos-optional");
    p.file(
        "app.ts",
        r#"export function invoke(get, key, args) {
  const item = get();
  const Symbol = null;
  return [
    item?.take("member call").value,
    item?.[key()]?.("computed call").value,
    item?.take?.(...args).value,
    item?.take?.().value,
    item?.missing?.("never evaluated").value,
    item?.missing?.({ skippedProperty: () => 2 }),
    item?.missing?.([].map(() => 3)),
    item?.missing?.()?.unread,
    delete item?.discard,
    Symbol
  ];
}
export class Box {
  #value = 42;
  read(obj) { return obj?.#value; }
}"#,
    );
    p.file(
        "t.test.ts",
        r#"import { it, expect } from 'vitest';
import { invoke, Box } from './app';
it('respects every guard and argument list', () => {
  const calls = [];
  const receiver = {
    discard: 1,
    take(...args) { expect(this).toBe(receiver); calls.push(args); return { value: args.length }; }
  };
  let keys = 0, reads = 0;
  const key = () => { keys++; return 'take'; };
  const absent = invoke(() => { reads++; return null; }, key, [1, 2]);
  expect(absent.slice(0, 8)).toEqual(Array(8).fill(undefined));
  expect(absent[8]).toBe(true);
  const found = invoke(() => { reads++; return receiver; }, key, [1, 2]);
  expect(found.slice(0, 4)).toEqual([1, 1, 2, 0]);
  expect(calls).toEqual([['member call'], ['computed call'], [1, 2], []]);
  expect(receiver).not.toHaveProperty('discard');
  expect([keys, reads]).toEqual([1, 2]);
  const box = new Box();
  expect(box.read(null)).toBeUndefined();
  expect(box.read(box)).toBe(42);
});"#,
    );
    run(&p, true, &["--reporter", "json"]);
    check_counts(
        &p,
        "t.test.ts",
        &[
            ("take(", 1),
            ("member call", 1),
            ("key()", 1),
            ("computed call", 1),
            ("...args", 1),
            ("never evaluated", 0),
            ("skippedProperty", 0),
            ("map(", 0),
            ("unread", 0),
            ("discard", 1),
        ],
    );
}

#[test]
fn a_taken_arm_can_skip_an_optional_suffix_after_a_single_utf16_unit() {
    let p = project("jos-optional-arm");
    p.file(
        "app.js",
        r#"export function touch(ready, e, π) {
  if (ready) e?.close();
  if (ready) π?.["field"];
  if (ready) e?.("argument");
  if (!ready) return; else e?.save();
}"#,
    );
    p.file(
        "t.test.ts",
        r#"import { it } from 'vitest';
import { touch } from './app.js';
it('takes each arm with a nullish base', () => touch(true, null, undefined));"#,
    );
    run(&p, true, &["--reporter", "json"]);
    let (script, prefix, code) = recorded_script(&p, "t.test.ts", "app.js");
    let at = |pos: usize| count(&script, prefix + code[..pos].encode_utf16().count() as u64);
    assert_eq!(at(code.find("if (ready)").unwrap()), 1, "{code}");
    let suffixes: Vec<_> = code.match_indices("?.").collect();
    assert_eq!(suffixes.len(), 4, "{code}");
    for (pos, _) in suffixes {
        assert_eq!(at(pos), 1, "{code}");
        assert_eq!(at(pos + 1), 0, "{code}");
    }
}

#[test]
fn coverage_keeps_stack_strings_structured_sites_task_locations_and_inline_updates() {
    let p = project("jos-positions");
    p.file(
        "app.ts",
        r#"export function caller(x: boolean) {
  const tag = "🌐"; tag?.valueOf?.(); if (x) return new Error(tag).stack;
}
export function missing(api) { return api?.load(1); }
export function empty(api) { return api?.load(); }
"#,
    );
    let entry = r#"import { it, expect } from 'vitest';
import { writeFileSync } from 'node:fs';
import { caller, missing, empty } from './app';
const id = (x: string) => x; it('sites', () => {
  const text = caller(true);
  const old = Error.prepareStackTrace;
  Error.prepareStackTrace = (_, sites) => sites.slice(0, 2).map(s => [s.getLineNumber(), s.getColumnNumber(), s.getPosition(), String(s)]);
  const structured = caller(true);
  Error.prepareStackTrace = old;
  const messages = [missing, empty].map(fn => {
    try { fn({}); } catch (error) { return error.message; }
  });
  expect(messages.every(message => message.includes('load'))).toBe(true);
  writeFileSync('positions.json', JSON.stringify([text.split('\n').slice(0, 3), structured, messages]));
  expect(id('first')).toMatchInlineSnapshot(); expect(id('second')).toMatchInlineSnapshot();
});
"#;
    let capture = |covered| {
        let path = p.file("t.test.ts", entry);
        let args = ["--reporter", "json", "--includeTaskLocation", "-u"];
        let report = json_report(&run(&p, covered, &args));
        let location = report["testResults"][0]["assertionResults"][0]["location"].clone();
        let updated = fs::read_to_string(path).unwrap();
        assert_eq!(location["line"], 4);
        assert_eq!(
            updated.matches("toMatchInlineSnapshot(`").count(),
            2,
            "{updated}"
        );
        (location, updated, json(&p, "positions.json"))
    };
    let plain = capture(false);
    assert_eq!(capture(true), plain);
}

#[test]
fn methods_class_arms_and_serialized_functions_keep_their_semantics() {
    let p = project("jos-methods");
    p.file(
        "app.ts",
        r#"const key = () => "computed";
export class Service {
  constructor() { this.value = 1; }
  idleMethod() { return this.value; }
  get idleGetter() { return this.value; }
  static idleStatic() { return 1; }
  static [key()]() { return 2; }
  static usedStatic() { return 3; }
}
export const obj = {
  get hidden() { return "getter body"; },
  idle: function() { return "idle body"; },
  twice(n) { return n * 2; }
};
export const choose = (yes) => yes ? class Selected {} : class Omitted {};
export function anonymous(cls = class {}) { return cls.name; }
export const serial = (n) => { const value = n + 2; return value?.valueOf?.(); };
"#,
    );
    p.file(
        "t.test.ts",
        r#"import { it, expect } from 'vitest';
import { obj, choose, anonymous, serial, Service } from './app';
it('executes a copy outside the closure', () => {
  expect(Service.usedStatic()).toBe(3);
  expect(Service.usedStatic()).toBe(3);
  expect(choose(true).name).toBe('Selected');
  expect(anonymous()).toBe('cls');
  expect(obj.twice(3)).toBe(6);
  expect(obj.twice(4)).toBe(8);
  const copy = new Function('return (' + serial.toString() + ')')();
  expect(copy(3)).toBe(5);
});"#,
    );
    run(&p, true, &["--reporter", "json"]);
    check_counts(
        &p,
        "t.test.ts",
        &[
            ("constructor()", 0),
            ("idleMethod", 0),
            ("get idleGetter", 0),
            ("static idleStatic", 0),
            ("static [", 0),
            ("key()", 1),
            ("usedStatic", 2),
            ("get hidden", 0),
            ("idle:", 0),
            ("twice(", 2),
            ("class Selected", 1),
            ("class Omitted", 0),
            ("n + 2", 0),
        ],
    );
}

#[test]
fn native_only_run_units_still_use_precise_v8_ranges() {
    let p = project("jos-native");
    p.file(
        "app.ts",
        "export function called() { return 'native hit'; }",
    );
    p.file(
        "t.test.ts",
        "import { it } from 'vitest'; import { called } from './app';\n\
         it('twice', () => { called(); called(); });",
    );
    let unit = p.path("unit");
    let env = [
        ("TURBO_VITE_MODULES", "0"),
        ("TURBO_JOS_RUN", unit.to_str().unwrap()),
        ("TURBO_JOS_REPO_ROOT", p.dir.to_str().unwrap()),
        ("TURBO_JOBS", "1"),
    ];
    let result = turbo_test(&p.dir, &["--reporter", "json"], &env);
    assert_eq!(result.code, Some(0), "{}", result.all());
    assert_eq!(json(&p, "unit/run.json")["coverage"]["provider"], "v8-raw");
    check_counts(&p, "t.test.ts", &[("native hit", 2)]);
}

#[test]
fn fresh_isolate_records_vite_and_native_require_in_one_flush() {
    let p = project("jos-mixed");
    p.file(
        "vitest.config.js",
        "export default { test: { isolate: true } };",
    );
    p.file(
        "native.cjs",
        "module.exports = function add(n) { return n + 10; };",
    );
    p.file("app.ts", "export const twice = (n) => n * 2;");
    p.file(
        "position.ts",
        "export function site() { const msg = 'here'; return new Error(msg).stack; }",
    );
    p.file(
        "t.test.ts",
        r#"import { it, expect } from 'vitest';
import { createRequire } from 'node:module';
import { writeFileSync } from 'node:fs';
import { twice } from './app';
import { site } from './position';
const load = createRequire(import.meta.url);
const add = load('./native.cjs');
const native = load('./position.ts').site;
it('mixed', () => {
  expect(twice(add(2))).toBe(24);
  expect(native).not.toBe(site);
  const old = Error.prepareStackTrace;
  Error.prepareStackTrace = (_, [s]) => [s.getFileName(), s.getLineNumber(), s.getColumnNumber(), s.getPosition(), String(s)];
  const positions = [site(), native()];
  Error.prepareStackTrace = old;
  expect(positions[0][0]).toBe(positions[1][0]);
  writeFileSync('positions.json', JSON.stringify(positions));
});"#,
    );
    run(&p, false, &["--reporter", "json"]);
    let plain = json(&p, "positions.json");
    run(&p, true, &["--reporter", "json"]);
    assert_eq!(json(&p, "positions.json"), plain);
    check_counts(&p, "t.test.ts", &[("n * 2", 1)]);
    let records = events(&p);
    let mut coverage = records.iter().filter(|e| e["t"] == "coverage");
    let first = coverage.next().unwrap()["path"].as_str().unwrap();
    assert!(coverage.next().is_none());
    let flush = json(&p, &format!("unit/{first}"));
    let native = flush["scripts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["path"] == "native.cjs")
        .unwrap();
    assert!(
        native["functions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| { f["functionName"] == "add" && f["ranges"][0]["count"] == 1 }),
        "{native}"
    );
}
