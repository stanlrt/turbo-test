//! Options of `test` in the config that decide which tests run and how. Each has the same effect with
//! the config that the runner parses and with the one that Vite resolves; the expected results are
//! those of Vitest 5.1.2.
#![cfg(unix)]

mod common;
use common::{json_report, repo_root, turbo_test, Project, Run};

const MODES: [&str; 3] = ["TURBO_PLAIN", "TURBO_VITE_HOST", "TURBO_VITE_MODULES"];
const VITE_MODES: [&str; 2] = ["TURBO_VITE_HOST", "TURBO_VITE_MODULES"];

fn project(name: &str, config: &str, files: &[(&str, &str)]) -> Project {
    let p = Project::new(&format!("options-{name}"));
    let modules = p.dir.join("node_modules");
    std::os::unix::fs::symlink(repo_root().join("node_modules"), modules).unwrap();
    p.file("package.json", "{ \"type\": \"module\" }\n");
    p.file("vitest.config.ts", config);
    for (path, source) in files {
        p.file(path, source);
    }
    p
}

fn run(p: &Project, mode: &str, flags: &[&str], env: &[(&str, &str)]) -> Run {
    let mut args = vec!["--reporter", "json"];
    args.extend_from_slice(flags);
    turbo_test(&p.dir, &args, &[&[(mode, "1")], env].concat())
}

/// `file: test=status, …` of each file, and the exit code.
fn outcome(p: &Project, mode: &str, flags: &[&str], env: &[(&str, &str)]) -> (i32, Vec<String>) {
    let run = run(p, mode, flags, env);
    let report = json_report(&run);
    let files = report["testResults"].as_array().unwrap().iter();
    let text = |value: &serde_json::Value| value.as_str().unwrap_or_default().to_string();
    let mut lines: Vec<String> = files
        .map(|file| {
            let name = text(&file["name"]);
            let tests = file["assertionResults"].as_array().unwrap().iter();
            let tests = tests.map(|t| format!("{}={}", text(&t["fullName"]), text(&t["status"])));
            let tests: Vec<_> = tests.collect();
            let name = name.rsplit('/').next().unwrap_or_default();
            format!("{name}: {}", tests.join(", "))
        })
        .collect();
    lines.sort();
    (run.code.unwrap_or(-1), lines)
}

/// Two projects: `one` has the options `own`, `two` has none.
fn two_projects(own: &str) -> String {
    format!(
        "export default {{ test: {{ projects: [
  {{ test: {{ name: 'one', include: ['one.test.ts'], {own} }} }},
  {{ test: {{ name: 'two', include: ['two.test.ts'] }} }}] }} }}\n"
    )
}

const ONLY: &str = "import { it } from 'vitest'
it.only('a', () => {})
";

#[test]
fn allow_only_of_the_config_forbids_only_unless_the_flag_allows_it() {
    let config = "export default { test: { allowOnly: false } }\n";
    let p = project("only", config, &[("a.test.ts", ONLY)]);
    for mode in MODES {
        let all = outcome(&p, mode, &[], &[]);
        assert_eq!(all, (1, vec!["a.test.ts: a=failed".into()]), "{mode}");
        let all = outcome(&p, mode, &["--allowOnly"], &[]);
        assert_eq!(all, (0, vec!["a.test.ts: a=passed".into()]), "{mode}");
    }
    // the config wins over the default on CI
    let p = project(
        "only-ci",
        "export default { test: { allowOnly: true } }\n",
        &[("a.test.ts", ONLY)],
    );
    for mode in MODES {
        let ci = [("CI", "true")];
        assert_eq!(outcome(&p, mode, &[], &ci).0, 0, "{mode}");
        assert_eq!(outcome(&p, mode, &["--no-allowOnly"], &ci).0, 1, "{mode}");
    }
}

#[test]
fn an_allow_only_without_a_value_forbids_only() {
    for (name, value) in [("undefined", "undefined"), ("null", "null"), ("zero", "0")] {
        let config = format!("export default {{ test: {{ allowOnly: {value} }} }}\n");
        let p = project(&format!("only-{name}"), &config, &[("a.test.ts", ONLY)]);
        for mode in MODES {
            assert_eq!(outcome(&p, mode, &[], &[]).0, 1, "{mode} {value}");
        }
    }
    let config = "export default { test: { allowOnly: process.env.STRICT ? false : true } }\n";
    let p = project("only-condition", config, &[("a.test.ts", ONLY)]);
    for mode in MODES {
        assert_eq!(outcome(&p, mode, &[], &[]).0, 0, "{mode}");
        assert_eq!(outcome(&p, mode, &[], &[("STRICT", "1")]).0, 1, "{mode}");
    }
}

#[test]
fn allow_only_is_an_option_of_each_project() {
    let files = [("one.test.ts", ONLY), ("two.test.ts", ONLY)];
    let p = project("only-projects", &two_projects("allowOnly: false"), &files);
    let expected = ["one.test.ts: a=failed", "two.test.ts: a=passed"];
    for mode in VITE_MODES {
        assert_eq!(outcome(&p, mode, &[], &[]).1, expected, "{mode}");
    }
}

#[test]
fn an_allow_only_that_cannot_be_read_stops_the_run() {
    let config = "const strict = () => !!process.env.STRICT\n\
        export default { test: { allowOnly: strict() } }\n";
    let p = project("only-unread", config, &[("a.test.ts", ONLY)]);
    let stopped = run(&p, "TURBO_PLAIN", &[], &[]);
    let message = "cannot read test.allowOnly from the config: vitest.config.ts:2:37 is code that this runner does not follow (it parses the config and does not run it). Pass --allowOnly or --no-allowOnly on the command line instead";
    assert_eq!(stopped.code, Some(1), "{}", stopped.all());
    assert!(stopped.all().contains(message), "{}", stopped.all());
    assert_eq!(outcome(&p, "TURBO_PLAIN", &["--allowOnly"], &[]).0, 0);
    assert_eq!(outcome(&p, "TURBO_VITE_MODULES", &[], &[]).0, 1);
}

/// Both tests pass only if they run at the same time.
const TOGETHER: &str = "import { it } from 'vitest'
let open
const met = new Promise((resolve) => { open = resolve })
it('a', { timeout: 500 }, () => met)
it('b', () => { open() })
";

#[test]
fn sequence_concurrent_of_the_config_runs_the_tests_together() {
    let options = "sequence: { concurrent: true }";
    let config = format!("export default {{ test: {{ {options} }} }}\n");
    let p = project("concurrent", &config, &[("a.test.ts", TOGETHER)]);
    for mode in MODES {
        let all = outcome(&p, mode, &[], &[]);
        assert_eq!(
            all,
            (0, vec!["a.test.ts: a=passed, b=passed".into()]),
            "{mode}"
        );
    }
    let files = [("one.test.ts", TOGETHER), ("two.test.ts", TOGETHER)];
    let p = project("concurrent-projects", &two_projects(options), &files);
    let expected = [
        "one.test.ts: a=passed, b=passed",
        "two.test.ts: a=failed, b=passed",
    ];
    for mode in VITE_MODES {
        assert_eq!(outcome(&p, mode, &[], &[]).1, expected, "{mode}");
    }
}

const NAMES: &str = "import { it } from 'vitest'
it('apple', () => {})
it('Pear', () => {})
";

#[test]
fn the_name_pattern_of_the_config_selects_tests_unless_the_flag_does() {
    let config = "export default { test: { testNamePattern: /pear/gi } }\n";
    let p = project("pattern", config, &[("a.test.ts", NAMES)]);
    for mode in MODES {
        let all = outcome(&p, mode, &[], &[]);
        let expected = "a.test.ts: apple=skipped, Pear=passed";
        assert_eq!(all, (0, vec![expected.into()]), "{mode}");
        let all = outcome(&p, mode, &["-t", "a"], &[]);
        let expected = "a.test.ts: apple=passed, Pear=passed";
        assert_eq!(all, (0, vec![expected.into()]), "{mode}");
    }
    // each file has the pattern of its project, also in an isolate that ran the other one
    let files = [("one.test.ts", NAMES), ("two.test.ts", NAMES)];
    let p = project(
        "pattern-projects",
        &two_projects("testNamePattern: 'apple'"),
        &files,
    );
    let expected = [
        "one.test.ts: apple=passed, Pear=skipped",
        "two.test.ts: apple=passed, Pear=passed",
    ];
    for mode in VITE_MODES {
        for env in [&[][..], &[("TURBO_REUSE_ISOLATE", "1")]] {
            let all = outcome(&p, mode, &["--jobs", "1"], env);
            assert_eq!(all.1, expected, "{mode} {env:?}");
        }
    }
}

const STICKY: &str = "import { describe, it } from 'vitest'
it('apple', () => {})
it('Pear', () => {})
describe('grp', () => { it('apple pie', () => {}) })
it('apple tart', () => {})
";

#[test]
fn a_sticky_name_pattern_goes_on_from_its_last_match() {
    let config = "export default { test: { testNamePattern: /apple/y } }\n";
    let p = project("name-sticky", config, &[("a.test.ts", STICKY)]);
    let expected =
        "a.test.ts: apple=passed, Pear=skipped, grp apple pie=skipped, apple tart=passed";
    for mode in MODES {
        assert_eq!(outcome(&p, mode, &[], &[]).1, [expected], "{mode}");
    }
}

#[test]
fn an_invalid_name_pattern_stops_the_run() {
    let files = [("a.test.ts", STICKY)];
    let config = "export default { test: { testNamePattern: '(' } }\n";
    let p = project("name-invalid", config, &files);
    let plain = project("name-invalid-flag", "export default {}\n", &files);
    for mode in MODES {
        for (p, flags) in [(&p, &[][..]), (&plain, &["-t", "("]), (&plain, &["-t=("])] {
            let run = run(p, mode, flags, &[]);
            assert_eq!(run.code, Some(1), "{mode} {flags:?} {}", run.all());
            assert!(!run.all().contains("numTotalTests"), "{mode} {flags:?}");
        }
    }
}

const SECOND: &str = "import { expect, it } from 'vitest'
let runs = 0
it('a', () => { expect(++runs).toBe(2) })
let own = 0
it('own', { retry: 0 }, () => { expect(++own).toBe(1) })
";

#[test]
fn the_retry_of_the_config_holds_unless_the_flag_or_the_test_has_one() {
    let passes = "a=passed, own=passed";
    for retry in ["1", "{ count: 1 }"] {
        let config = format!("export default {{ test: {{ retry: {retry} }} }}\n");
        let p = project("retry", &config, &[("a.test.ts", SECOND)]);
        for mode in MODES {
            let all = outcome(&p, mode, &[], &[]);
            assert_eq!(all, (0, vec![format!("a.test.ts: {passes}")]), "{mode}");
            assert_eq!(outcome(&p, mode, &["--retry", "0"], &[]).0, 1, "{mode}");
        }
    }
    let files = [("one.test.ts", SECOND), ("two.test.ts", SECOND)];
    let p = project("retry-projects", &two_projects("retry: 1"), &files);
    let expected = [
        format!("one.test.ts: {passes}"),
        "two.test.ts: a=failed, own=passed".to_string(),
    ];
    for mode in VITE_MODES {
        assert_eq!(outcome(&p, mode, &[], &[]).1, expected, "{mode}");
    }
}

#[test]
fn a_retry_with_a_delay_or_a_condition_stops_the_run() {
    for (name, more) in [("delay", "delay: 5"), ("condition", "condition: /x/")] {
        let config = format!("export default {{ test: {{ retry: {{ count: 1, {more} }} }} }}\n");
        let p = project(&format!("retry-{name}"), &config, &[("a.test.ts", SECOND)]);
        for mode in VITE_MODES {
            let stopped = run(&p, mode, &[], &[]);
            assert_eq!(stopped.code, Some(1), "{mode}: {}", stopped.all());
            let message = "no delay and no condition for test.retry";
            assert!(stopped.all().contains(message), "{}", stopped.all());
            assert_eq!(outcome(&p, mode, &["--retry", "1"], &[]).0, 0, "{mode}");
        }
    }
}

#[test]
fn snapshot_serializers_of_the_config_are_those_of_its_project() {
    let tests = "import { expect, it } from 'vitest'
it('a', () => { expect({ size: 1 }).toMatchInlineSnapshot('SIZE 1') })
";
    let serializer = "import { label } from './label'
export default { test: (value) => value?.size, serialize: (value) => `${label} ${value.size}` }
";
    let label = "export const label: string = 'SIZE'\n";
    let options = "snapshotSerializers: ['./size.ts']";
    let files = [
        ("one.test.ts", tests),
        ("two.test.ts", tests),
        ("size.ts", serializer),
        ("label.ts", label),
    ];
    let config = format!("export default {{ test: {{ {options} }} }}\n");
    let p = project("serializers", &config, &files);
    for mode in MODES {
        for env in [&[][..], &[("TURBO_REUSE_ISOLATE", "1")]] {
            assert_eq!(outcome(&p, mode, &[], env).0, 0, "{mode} {env:?}");
        }
    }
    let p = project("serializers-projects", &two_projects(options), &files);
    let expected = ["one.test.ts: a=passed", "two.test.ts: a=failed"];
    for mode in VITE_MODES {
        for env in [&[][..], &[("TURBO_REUSE_ISOLATE", "1")]] {
            let all = outcome(&p, mode, &["--jobs", "1"], env);
            assert_eq!(all.1, expected, "{mode} {env:?}");
        }
    }
}

/// Which globals of Vitest there are, and that the module `vitest` works without them.
const GLOBALS: &str = "import { afterEach, describe, expect, it, vi } from 'vitest'
import { size } from './size'
vi.mock('./size', () => ({ size: vi.fn(() => 2) }))
const names = ['describe', 'it', 'test', 'expect', 'vi', 'beforeAll', 'afterEach', 'onTestFailed']
afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks() })
describe('all', () => {
  it.each([1])('works %i', async () => {
    expect.soft(size()).toBe(2)
    expect(vi.isMockFunction(size)).toBe(true)
    vi.useFakeTimers().setSystemTime(5)
    expect(Date.now()).toBe(5)
    vi.stubGlobal('stubbed', 1)
    await expect.poll(() => 1).toBe(1)
  })
})
it(names.filter((name) => typeof globalThis[name] !== 'undefined').length === 0 ? 'hidden' : 'there', () => {})
";

#[test]
fn an_explicit_globals_false_hides_the_globals() {
    let files = [
        ("a.test.ts", GLOBALS),
        ("b.test.ts", GLOBALS),
        ("size.ts", "export const size = () => 1\n"),
    ];
    let runs = |name: &str, options: &str, expected: &str| {
        let config = format!("export default {{ test: {{ {options} }} }}\n");
        let p = project(name, &config, &files);
        let line = |file: &str| format!("{file}.test.ts: all works 1=passed, {expected}=passed");
        for mode in MODES {
            for env in [&[][..], &[("TURBO_REUSE_ISOLATE", "1")]] {
                let all = outcome(&p, mode, &["--jobs", "1"], env);
                assert_eq!(
                    all,
                    (0, vec![line("a"), line("b")]),
                    "{mode} {env:?} {options}"
                );
            }
        }
    };
    runs("globals-false", "globals: false", "hidden");
    // a config that does not say so keeps them
    runs("globals-unset", "", "there");
}

#[test]
fn globals_false_is_an_option_of_each_project() {
    let test = "import { it } from 'vitest'\nit(typeof globalThis.describe, () => {})\n";
    let files = [("one.test.ts", test), ("two.test.ts", test)];
    let own = two_projects("globals: false");
    let root = own.replace("projects:", "globals: false, projects:");
    let root = root.replace(
        "include: ['two.test.ts']",
        "include: ['two.test.ts'], globals: true",
    );
    let expected = [
        "one.test.ts: undefined=passed",
        "two.test.ts: function=passed",
    ];
    for (name, config) in [("own", own), ("root", root)] {
        let p = project(&format!("globals-{name}"), &config, &files);
        for mode in VITE_MODES {
            assert_eq!(outcome(&p, mode, &[], &[]).1, expected, "{name} {mode}");
        }
    }
}

#[test]
fn globals_of_a_setup_file_stay_under_globals_false() {
    let setup = "import { afterEach, expect, vi } from 'vitest'
globalThis.jest = vi
globalThis.expect = expect
globalThis.afterEach = afterEach
";
    let test = "import { expect as own, it } from 'vitest'
it('a', () => {
  own([typeof jest, typeof expect, typeof afterEach, typeof describe])
    .toEqual(['object', 'function', 'function', 'undefined'])
})
";
    let files = [
        ("setup.ts", setup),
        ("a.test.ts", test),
        ("b.test.ts", test),
    ];
    let expected = ["a.test.ts: a=passed", "b.test.ts: a=passed"];
    for (name, isolate) in [("isolate", ""), ("no-isolate", "isolate: false,")] {
        let config = format!(
            "export default {{ test: {{ {isolate} globals: false, setupFiles: ['./setup.ts'] }} }}\n"
        );
        let p = project(&format!("globals-setup-{name}"), &config, &files);
        for mode in MODES {
            for flags in [&["--jobs", "1"][..], &["--jobs", "1", "--no-isolate"]] {
                let all = outcome(&p, mode, flags, &[]);
                assert_eq!(all.1, expected, "{mode} {name} {flags:?}");
            }
        }
    }
}

#[test]
fn the_flag_globals_wins_over_globals_false() {
    let config = "export default { test: { globals: false } }\n";
    let test = "it('a', () => { expect(1).toBe(1) })\n";
    let p = project("globals-flag", config, &[("a.test.ts", test)]);
    for mode in MODES {
        assert_eq!(outcome(&p, mode, &["--globals"], &[]).0, 0, "{mode}");
        assert_eq!(outcome(&p, mode, &[], &[]).0, 1, "{mode}");
    }
}

const THIRD_RUN_FAILS: &str = "import { it } from 'vitest'
const runs = { a: 0, b: 0 }
it('a', () => { if (++runs.a === 3) throw new Error('third run') })
it('b', { repeats: 0 }, () => { if (++runs.b === 2) throw new Error('second run') })
";

#[test]
fn repeats_of_the_config_is_the_default_of_a_test() {
    let config = "export default { test: { repeats: 2 } }\n";
    let p = project("repeats", config, &[("a.test.ts", THIRD_RUN_FAILS)]);
    for mode in MODES {
        let all = outcome(&p, mode, &[], &[]);
        assert_eq!(
            all,
            (1, vec!["a.test.ts: a=failed, b=passed".into()]),
            "{mode}"
        );
    }
    // Vitest compares a string as a number
    let config = "export default { test: { repeats: '2' } }\n";
    let p = project("repeats-text", config, &[("a.test.ts", THIRD_RUN_FAILS)]);
    for mode in MODES {
        assert_eq!(outcome(&p, mode, &[], &[]).0, 1, "{mode}");
    }
    let files = [
        ("one.test.ts", THIRD_RUN_FAILS),
        ("two.test.ts", THIRD_RUN_FAILS),
    ];
    let p = project("repeats-projects", &two_projects("repeats: 2"), &files);
    let expected = [
        "one.test.ts: a=failed, b=passed",
        "two.test.ts: a=passed, b=passed",
    ];
    for mode in VITE_MODES {
        assert_eq!(outcome(&p, mode, &[], &[]).1, expected, "{mode}");
    }
}

/// The test `t` has the name of the order in which its hooks ran.
const HOOKS: &str =
    "import { afterEach, beforeEach, describe, expect, it } from 'vitest'
const log = []
let met
const both = () => new Promise((open, no) => { met = open; setTimeout(no, 300, new Error('alone')) })
beforeEach(() => { log.push('b1'); return () => log.push('c1') })
beforeEach(() => { log.push('b2'); return () => log.push('c2') })
afterEach(() => { log.push('a1') })
afterEach(() => { log.push('a2') })
it('first', () => {})
describe('together', () => {
  beforeEach(both)
  beforeEach(() => met())
  it('b', () => {})
})
const order = 'ORDER'
it('order', () => expect(log.slice(0, 6).join()).toBe(order))
";

#[test]
fn sequence_hooks_of_the_config_sets_the_order_of_the_hooks() {
    // (`together` passes only if its hooks run at the same time)
    for (hooks, order, together) in [
        ("stack", "b1,b2,a2,a1,c2,c1", "failed"),
        ("list", "b1,b2,a1,a2,c1,c2", "failed"),
        ("parallel", "b1,b2,a1,a2,c1,c2", "passed"),
    ] {
        let config = format!("export default {{ test: {{ sequence: {{ hooks: '{hooks}' }} }} }}\n");
        let test = HOOKS.replace("ORDER", order);
        let p = project(&format!("hooks-{hooks}"), &config, &[("a.test.ts", &test)]);
        let expected = format!("a.test.ts: first=passed, together b={together}, order=passed");
        for mode in MODES {
            let all = outcome(&p, mode, &[], &[]);
            assert_eq!(all.1, [expected.as_str()], "{mode} {hooks}");
        }
    }
}

#[test]
fn hooks_that_run_together_report_every_failure() {
    let config = "export default { test: { sequence: { hooks: 'parallel' } } }\n";
    let test = "import { beforeEach, it } from 'vitest'
beforeEach(() => { throw new Error('one') })
beforeEach(() => { throw new Error('two') })
it('a', () => {})
";
    let p = project("hooks-fail", config, &[("a.test.ts", test)]);
    for mode in MODES {
        let run = run(&p, mode, &[], &[]);
        let report = json_report(&run).to_string();
        for message in ["Error: one", "Error: two"] {
            assert!(report.contains(message), "{mode} {report}");
        }
    }
}

/// The names of the tests are printed in the order in which they ran.
const ORDER: &str = "import { afterAll, describe, it } from 'vitest'
const ran = []
const add = (name) => it(name, () => { ran.push(name) })
for (const name of ['a', 'b', 'c', 'd', 'e']) add(name)
describe('in', () => { for (const name of ['f', 'g', 'h']) add(name) })
describe('last', () => { add('i') })
describe('set', { shuffle: false }, () => { for (const name of ['j', 'k', 'l']) add(name) })
afterAll(() => console.log('ran ' + ran.join('')))
";

#[test]
fn sequence_shuffle_of_the_config_runs_the_tests_in_the_order_of_the_seed() {
    let declared = "ran abcdefghijkl";
    for (name, shuffle, expected) in [
        ("shuffle", "shuffle: true, seed: 3", "ran aecdbjklihgf"),
        (
            "shuffle-tests",
            "shuffle: { tests: true }, seed: 8",
            "ran jklhfgibdeac",
        ),
        ("shuffle-off", "shuffle: false, seed: 3", declared),
    ] {
        let config = format!("export default {{ test: {{ sequence: {{ {shuffle} }} }} }}\n");
        let p = project(name, &config, &[("a.test.ts", ORDER)]);
        for mode in MODES {
            let json = run(&p, mode, &[], &[]).all();
            let human = turbo_test(&p.dir, &["--reporter", "default"], &[(mode, "1")]).all();
            for text in [json, human] {
                assert!(text.contains(expected), "{mode} {shuffle} {text}");
                let seed = text.contains("Running tests with seed \"");
                assert_eq!(seed, expected != declared, "{mode} {shuffle} {text}");
            }
        }
    }
}

/// `sequence.shuffle` is off: only the describe is in a random order, that of the seed.
#[test]
fn the_seed_of_the_config_is_that_of_a_describe_with_shuffle() {
    let test = ORDER.replace("shuffle: false", "shuffle: true");
    for (name, sequence, is_shown) in [
        ("seed-only", "seed: 2", false),
        ("seed-files", "shuffle: { files: true }, seed: 2", true),
    ] {
        let config = format!("export default {{ test: {{ sequence: {{ {sequence} }} }} }}\n");
        let p = project(name, &config, &[("a.test.ts", &test)]);
        for mode in MODES {
            let text = run(&p, mode, &[], &[]).all();
            assert!(text.contains("ran abcdefghikjl"), "{mode} {text}");
            let shown = text.contains("Running tests with seed \"2\"");
            assert_eq!(shown, is_shown, "{mode} {name} {text}");
        }
    }
}

#[test]
fn a_shuffled_run_reports_its_seed_and_lists_the_tests_as_declared() {
    let config = "export default { test: { sequence: { shuffle: true } } }\n";
    let p = project("shuffle-seed", config, &[("a.test.ts", ORDER)]);
    let names = "a.test.ts: a=passed, b=passed, c=passed, d=passed, e=passed, in f=passed, in g=passed, in h=passed, last i=passed, set j=passed, set k=passed, set l=passed";
    for mode in MODES {
        let text = run(&p, mode, &[], &[]).all();
        let seed = text.split("Running tests with seed \"").nth(1).unwrap();
        let seed: u64 = seed.split('"').next().unwrap().parse().unwrap();
        assert!(seed > 1_700_000_000_000, "{mode} {seed}");
        assert_eq!(outcome(&p, mode, &[], &[]).1, [names], "{mode}");
    }
}

#[test]
fn resolve_snapshot_path_of_the_config_names_the_file_of_the_snapshots() {
    let config = "export default { test: {
  resolveSnapshotPath: (test, extension) => test.replace('a.test.ts', 'kept/a') + extension } }\n";
    let test = "import { expect, it } from 'vitest'
it('a', () => expect(1).toMatchSnapshot())
it('b', async () => { await expect('text').toMatchFileSnapshot('b.txt') })
";
    let kept =
        "// Vitest Snapshot v1, https://vitest.dev/guide/snapshot.html\n\nexports[`a 1`] = `2`;\n";
    let files = [
        ("a.test.ts", test),
        ("b.txt", "text"),
        ("kept/a.snap", kept),
    ];
    for mode in VITE_MODES {
        let p = project("snapshot-path", config, &files);
        let all = outcome(&p, mode, &[], &[]);
        assert_eq!(
            all,
            (1, vec!["a.test.ts: a=failed, b=passed".into()]),
            "{mode}"
        );
        assert_eq!(outcome(&p, mode, &["-u"], &[]).0, 0, "{mode}");
        let updated = std::fs::read_to_string(p.dir.join("kept/a.snap")).unwrap();
        assert_eq!(updated, kept.replace('2', "1"), "{mode}");
        assert!(!p.dir.join("__snapshots__").exists(), "{mode}");
    }
    let p = project("snapshot-path-plain", config, &files);
    let stopped = run(&p, "TURBO_PLAIN", &[], &[]);
    let message = "cannot read test.resolveSnapshotPath from the config: vitest.config.ts:2:24 is code that this runner does not follow (it parses the config and does not run it). Set TURBO_VITE_MODULES=1: Vite then runs the config";
    assert_eq!(stopped.code, Some(1), "{}", stopped.all());
    assert!(stopped.all().contains(message), "{}", stopped.all());
}

const VARIABLES: &str = "import { expect, it } from 'vitest'
it('a', () => expect([process.env.NAME, process.env.COUNT, import.meta.env.NAME]).toEqual(['x', '2', 'x']))
";

#[test]
fn env_of_the_config_is_in_process_env() {
    let config = "export default { test: { env: { NAME: 'x', COUNT: 2 } } }\n";
    let files = [("a.test.ts", VARIABLES), ("b.test.ts", VARIABLES)];
    let p = project("env", config, &files);
    let expected = ["a.test.ts: a=passed", "b.test.ts: a=passed"];
    for mode in MODES {
        for env in [&[][..], &[("TURBO_REUSE_ISOLATE", "1")]] {
            let all = outcome(&p, mode, &["--jobs", "1"], env);
            assert_eq!(all.1, expected, "{mode} {env:?}");
        }
    }
}

#[test]
fn a_variable_that_cannot_be_read_is_named_at_the_end() {
    let config = "const token = () => 'secret'.slice(1)
export default { test: { env: { ...process.env, NAME: 'x', COUNT: process.env.UNSET_COUNT ?? 2, TOKEN: [token()] } } }\n";
    let p = project("env-unread", config, &[("a.test.ts", VARIABLES)]);
    let run = run(&p, "TURBO_PLAIN", &[], &[]);
    assert_eq!(run.code, Some(0), "{}", run.all());
    let note = "cannot read from the config, so the tests run without it: test.env.TOKEN. Set TURBO_VITE_MODULES=1";
    assert!(run.all().contains(note), "{}", run.all());
}

/// `dir` and `env` are options of `build` and `server`, and `test` has a part that is not followed.
#[test]
fn an_option_of_another_part_of_the_config_stops_nothing() {
    let config = "const ci = () => !!process.env.CI
const options = () => { if (ci()) return { retry: 2 }; return {} }
export default {
  build: { rollupOptions: { output: { dir: 'out' } } },
  server: { env: { A: '1' }, repeats: 3 },
  test: { ...(ci() ? { retry: 2 } : {}), ...options() },
}\n";
    let p = project("other-part", config, &[("a.test.ts", PASSES)]);
    for mode in MODES {
        let run = run(&p, mode, &[], &[]);
        assert_eq!(run.code, Some(0), "{mode} {}", run.all());
        assert!(!run.all().contains("cannot read"), "{mode} {}", run.all());
    }
}

const PASSES: &str = "import { it } from 'vitest'\nit('a', () => {})\n";

#[test]
fn dir_may_be_made_from_the_path_of_the_config() {
    let files = [("top.test.ts", PASSES), ("unit/one.test.ts", PASSES)];
    let config = "import { resolve } from 'node:path'
export default { test: { dir: resolve(__dirname, process.env.UNSET_DIR || 'unit') } }\n";
    let p = project("dir-path", config, &files);
    for mode in MODES {
        let all = outcome(&p, mode, &[], &[]);
        assert_eq!(all.1, ["one.test.ts: a=passed"], "{mode}");
    }
    let config = "export default { test: { dir: 'unit' } }\n";
    let files = [("unit/one.test.ts", PASSES), ("other/two.test.ts", PASSES)];
    let p = project("dir-flag", config, &files);
    for mode in MODES {
        let all = outcome(&p, mode, &["--dir", "other"], &[]);
        assert_eq!(all.1, ["two.test.ts: a=passed"], "{mode}");
    }
}

#[test]
fn dir_of_the_config_is_the_folder_with_the_tests() {
    let config = "export default { test: { dir: './unit', include: ['*.test.ts'] } }\n";
    let test = "import { it } from 'vitest'\nit('a', () => {})\n";
    let files = [
        ("top.test.ts", test),
        ("unit/one.test.ts", test),
        ("unit/deep/two.test.ts", test),
        ("other/three.test.ts", test),
    ];
    let p = project("dir", config, &files);
    for mode in MODES {
        assert_eq!(
            outcome(&p, mode, &[], &[]).1,
            ["one.test.ts: a=passed"],
            "{mode}"
        );
    }
}

const IN_SOURCE: &str = "export const add = (a: number, b: number) => a + b
if (import.meta.vitest) {
  const { expect, it } = import.meta.vitest
  it('adds', () => expect(add(1, 2)).toBe(4))
}
";

#[test]
fn include_source_of_the_config_runs_the_tests_inside_the_source() {
    let config = "export default { test: { includeSource: ['src/**/*.ts'] } }\n";
    let test = "import { expect, it } from 'vitest'
import { add } from './src/add'
it('a', () => expect(add(1, 2)).toBe(3))
";
    let files = [
        ("a.test.ts", test),
        ("src/add.ts", IN_SOURCE),
        ("src/none.ts", "export const none = 0\n"),
    ];
    let p = project("in-source", config, &files);
    // (what the source of `add` registers is not a test of `a.test.ts`)
    let expected = ["a.test.ts: a=passed", "add.ts: adds=failed"];
    for mode in MODES {
        for env in [&[][..], &[("TURBO_REUSE_ISOLATE", "1")]] {
            let all = outcome(&p, mode, &["--jobs", "1"], env);
            assert_eq!(
                (all.0, all.1),
                (1, expected.map(String::from).to_vec()),
                "{mode} {env:?}"
            );
        }
    }
}

#[test]
fn a_run_says_which_types_it_does_not_check() {
    let types = "import { expectTypeOf, it } from 'vitest'
it('type', () => expectTypeOf(1).toBeString())
";
    let test = "import { it } from 'vitest'\nit('a', () => {})\n";
    let files = [
        ("a.test.ts", test),
        ("a.test-d.ts", types),
        ("types/b.ts", types),
    ];
    let enabled = "typecheck: { enabled: true }";
    let own = "typecheck: { enabled: true, include: ['types/*.ts'] }";
    let off = "typecheck: { include: ['types/*.ts'] }";
    for (name, options, unchecked) in [
        ("types", enabled, Some("Not checked: a.test-d.ts.")),
        ("types-own", own, Some("Not checked: types/b.ts.")),
        ("types-off", off, None),
    ] {
        let p = project(
            name,
            &format!("export default {{ test: {{ {options} }} }}\n"),
            &files,
        );
        for mode in MODES {
            assert_eq!(
                outcome(&p, mode, &[], &[]),
                (0, vec!["a.test.ts: a=passed".into()]),
                "{mode} {name}"
            );
            let text = run(&p, mode, &[], &[]).all();
            let warned = text.contains("test.typecheck is enabled in the config");
            assert_eq!(warned, unchecked.is_some(), "{mode} {name} {text}");
            assert!(
                text.contains(unchecked.unwrap_or_default()),
                "{mode} {name} {text}"
            );
        }
    }
}

/// Those that measure coverage.
const COVERAGE_MODES: [&str; 2] = ["TURBO_PLAIN", "TURBO_VITE_HOST"];

/// `half` runs one of its two functions, and no test loads `unused`.
const HALF: &str = "export function used() {
  return 1
}
export function other() {
  return 2
}
";
const USES_HALF: &str = "import { expect, it } from 'vitest'
import { used } from './src/half'
it('a', () => expect(used()).toBe(1))
";

fn coverage_project(name: &str, coverage: &str) -> Project {
    let files = [
        ("a.test.ts", USES_HALF),
        ("src/half.ts", HALF),
        ("src/unused.ts", HALF),
    ];
    let config = format!("export default {{ test: {{ coverage: {{ {coverage} }} }} }}\n");
    project(&format!("coverage-{name}"), &config, &files)
}

#[test]
fn coverage_that_the_config_turns_on_checks_its_thresholds() {
    for (name, options, code, expected) in [
        ("met", "thresholds: { functions: 50 }", 0, "thresholds met"),
        (
            "unmet",
            "thresholds: { functions: 60 }",
            1,
            "functions 50.00% < 60%",
        ),
        (
            "all",
            "include: ['src/**'], thresholds: { 100: true }",
            1,
            "functions 25.00% < 100%",
        ),
        (
            "file",
            "include: ['src/**'], thresholds: { functions: 20, perFile: true }",
            1,
            "src/unused.ts: functions 0.00% < 20%",
        ),
    ] {
        let p = coverage_project(name, &format!("enabled: true, {options}"));
        for mode in COVERAGE_MODES {
            let run = run(&p, mode, &[], &[]);
            assert_eq!(run.code, Some(code), "{mode} {name} {}", run.all());
            assert!(run.all().contains(expected), "{mode} {name} {}", run.all());
            assert!(p.dir.join("coverage/index.html").exists(), "{mode} {name}");
            let without = outcome(&p, mode, &["--no-coverage"], &[]);
            assert_eq!(without.0, 0, "{mode} {name}");
        }
    }
}

#[test]
fn coverage_that_the_config_does_not_turn_on_changes_nothing() {
    let options = "provider: 'custom', thresholds: { 'src/**': { lines: 100 } }";
    for (name, enabled) in [("absent", ""), ("off", "enabled: false,")] {
        let p = coverage_project(name, &format!("{enabled} {options}"));
        for mode in MODES {
            let run = run(&p, mode, &[], &[]);
            assert_eq!(run.code, Some(0), "{mode} {name} {}", run.all());
            assert!(
                !run.all().contains("% lines"),
                "{mode} {name} {}",
                run.all()
            );
            assert!(!p.dir.join("coverage").exists(), "{mode} {name}");
        }
    }
}

#[test]
fn the_flag_coverage_checks_the_thresholds_of_the_config() {
    for (name, enabled) in [("flag", ""), ("flag-off", "enabled: false,")] {
        let options = "include: ['src/half.ts'], thresholds: { functions: 60 }";
        let p = coverage_project(name, &format!("{enabled} {options}"));
        for mode in COVERAGE_MODES {
            let run = run(&p, mode, &["--coverage"], &[]);
            assert_eq!(run.code, Some(1), "{mode} {name} {}", run.all());
            let unmet = "functions 50.00% < 60%";
            assert!(run.all().contains(unmet), "{mode} {name} {}", run.all());
        }
        let stopped = run(&p, "TURBO_VITE_MODULES", &["--coverage"], &[]);
        assert_eq!(stopped.code, Some(1), "{}", stopped.all());
        let message = "does not measure coverage with TURBO_VITE_MODULES=1";
        assert!(stopped.all().contains(message), "{}", stopped.all());
    }
}

#[test]
fn coverage_include_takes_files_and_folders() {
    for (name, include, expected) in [
        ("a-file", "'src/half.ts'", "functions 50.00% < 60%"),
        ("a-folder", "'src'", "functions 25.00% < 60%"),
        ("a-slash", "'src/'", "functions 25.00% < 60%"),
        ("a-dot", "'./src/**'", "functions 25.00% < 60%"),
    ] {
        let options =
            format!("enabled: true, include: [{include}], thresholds: {{ functions: 60 }}");
        let p = coverage_project(name, &options);
        for mode in COVERAGE_MODES {
            let run = run(&p, mode, &[], &[]);
            assert!(run.all().contains(expected), "{mode} {name} {}", run.all());
        }
    }
}

#[test]
fn coverage_that_cannot_be_checked_stops_the_run() {
    for (name, options, message) in [
        (
            "glob",
            "thresholds: { 'src/**': { lines: 90 } }",
            "cannot check test.coverage.thresholds['src/**']",
        ),
        (
            "custom",
            "provider: 'custom', customProviderModule: './own'",
            "no test.coverage.provider 'custom'",
        ),
    ] {
        let p = coverage_project(name, &format!("enabled: true, {options}"));
        for mode in COVERAGE_MODES {
            let run = run(&p, mode, &[], &[]);
            assert_eq!(run.code, Some(1), "{mode} {name}");
            assert!(run.all().contains(message), "{mode} {name} {}", run.all());
        }
    }
}

#[test]
fn what_the_coverage_report_lacks_is_said_at_the_end() {
    let p = coverage_project("notes", "enabled: true, reporter: ['text', 'cobertura']");
    for mode in COVERAGE_MODES {
        let run = run(&p, mode, &[], &[]);
        assert_eq!(run.code, Some(0), "{mode} {}", run.all());
        assert!(
            run.all().contains("does not write cobertura"),
            "{mode} {}",
            run.all()
        );
    }
}

#[test]
fn thresholds_stop_a_run_that_does_not_measure_coverage() {
    let mode = "TURBO_VITE_MODULES";
    let p = coverage_project("modules", "enabled: true, thresholds: { lines: 10 }");
    let stopped = run(&p, mode, &[], &[]);
    assert_eq!(stopped.code, Some(1), "{}", stopped.all());
    let message =
        "does not measure coverage with TURBO_VITE_MODULES=1, and the coverage thresholds";
    assert!(stopped.all().contains(message), "{}", stopped.all());
    assert_eq!(outcome(&p, mode, &["--no-coverage"], &[]).0, 0);
    let p = coverage_project("modules-report", "enabled: true");
    let run = run(&p, mode, &[], &[]);
    assert_eq!(run.code, Some(0), "{}", run.all());
    assert!(run.all().contains("coverage is off"));
}

/// The files that a run with this `test` of the config selects.
fn selected(p: &Project, mode: &str) -> Vec<String> {
    let (code, files) = outcome(p, mode, &[], &[]);
    assert_eq!(code, 0, "{mode}");
    let name = |line: String| line.split(':').next().unwrap_or_default().to_string();
    files.into_iter().map(name).collect()
}

#[test]
fn include_and_exclude_take_the_patterns_of_vitest() {
    let names = ["a.test.mts", "b.browser.test.ts", "c.test.ts", "d.spec.ts"];
    let files = names.map(|name| (name, PASSES));
    for (name, options, expected) in [
        ("optional", "include: ['**/*.test.?(c|m)ts']", &names[..3]),
        ("either", "include: ['*.@(test|spec).ts']", &names[1..]),
        (
            "negated",
            "include: ['**/!(*.browser).test.ts']",
            &names[2..3],
        ),
        ("minus", "include: ['*.test.ts', '!b.*']", &names[2..3]),
        ("folder", "include: ['./*.spec.ts']", &names[3..]),
        (
            "exclude",
            "exclude: ['**/*.test.?(m)ts', '**/node_modules/**']",
            &names[3..],
        ),
    ] {
        let config = format!("export default {{ test: {{ {options} }} }}\n");
        let p = project(&format!("patterns-{name}"), &config, &files);
        for mode in MODES {
            assert_eq!(selected(&p, mode), expected, "{mode} {options}");
        }
    }
}

#[test]
fn a_pattern_that_is_not_known_stops_the_run() {
    for (name, glob, why) in [
        (
            "range",
            "{1..10}.test.ts",
            "the range `{1..10}` is not supported",
        ),
        ("outside", "../lib/*.ts", "leads out of the folder"),
    ] {
        let config = format!("export default {{ test: {{ include: ['{glob}', '*.ts'] }} }}\n");
        let p = project(
            &format!("unknown-{name}"),
            &config,
            &[("a.test.ts", PASSES)],
        );
        let stopped = run(&p, "TURBO_PLAIN", &[], &[]);
        assert_eq!(stopped.code, Some(1), "{}", stopped.all());
        assert!(stopped.all().contains(why), "{}", stopped.all());
        assert!(
            stopped.all().contains("TURBO_VITE_MODULES=1"),
            "{}",
            stopped.all()
        );
    }
}

/// A helper before `include` has an `include` of its own, and `exclude` comes from a name.
#[test]
fn include_and_exclude_are_the_options_of_test() {
    let config = "import { defineConfig, mergeConfig, configDefaults } from 'vitest/config'
const limits = ({ include }) => ({ include, thresholds: { lines: 1 } })
const slow = ['**/*.slow.test.ts']
const base = defineConfig({ test: { coverage: limits({ include: ['src/**/*.ts'] }), include: ['src/*.test.ts'] } })
export default mergeConfig(base, defineConfig({ test: { include: ['more/*.test.ts'], exclude: [...configDefaults.exclude, ...slow] } }))\n";
    let files = [
        ("src/a.test.ts", PASSES),
        ("src/b.slow.test.ts", PASSES),
        ("src/c.ts", "export const c = 1\n"),
        ("more/d.test.ts", PASSES),
        ("other/e.test.ts", PASSES),
    ];
    let p = project("own-include", config, &files);
    for mode in MODES {
        assert_eq!(selected(&p, mode), ["a.test.ts", "d.test.ts"], "{mode}");
    }
    // without an `include` of its own `test` has the default one
    let config = "const limits = (options) => options
export default { test: { coverage: limits({ include: ['src/**/*.ts'], exclude: ['**/*.test.ts'] }) } }\n";
    let p = project("helper-include", config, &files);
    let expected = ["a.test.ts", "b.slow.test.ts", "d.test.ts", "e.test.ts"];
    for mode in MODES {
        assert_eq!(selected(&p, mode), expected, "{mode}");
    }
}

#[test]
fn an_include_that_may_hide_tests_stops_the_run_or_is_named() {
    let config = "const globs = () => ['*.test.ts'].concat()\nexport default { test: { include: globs() } }\n";
    let p = project("unread-include", config, &[("a.test.ts", PASSES)]);
    let stopped = run(&p, "TURBO_PLAIN", &[], &[]);
    assert_eq!(stopped.code, Some(1), "{}", stopped.all());
    let message =
        "cannot read test.include from the config, so tests could be missed: vitest.config.ts:2:35";
    assert!(stopped.all().contains(message), "{}", stopped.all());
    assert_eq!(selected(&p, "TURBO_VITE_MODULES"), ["a.test.ts"]);
    let config = "import { mergeConfig } from 'vitest/config'\nimport shared from './shared'\nexport default mergeConfig(shared, { test: {} })\n";
    let shared = "export default { test: { include: ['*.check.ts'] } }\n";
    let files = [
        ("a.test.ts", PASSES),
        ("b.check.ts", PASSES),
        ("shared.ts", shared),
    ];
    let p = project("shared-include", config, &files);
    let run = run(&p, "TURBO_PLAIN", &[], &[]);
    let note = "the config takes options from `./shared`, which this runner does not read";
    assert!(run.all().contains(note), "{}", run.all());
}

/// `root` is the folder of the tests and of what the config names; `--root` wins, and the config file is there.
#[test]
fn root_of_the_config_and_of_the_flag_is_the_folder_of_the_run() {
    let seen = "import { it } from 'vitest'\nit(String(globalThis.seen), () => {})\n";
    let files = [
        ("a.test.ts", seen),
        ("src/b.test.ts", seen),
        ("src/deep/c.test.ts", seen),
        ("src/setup.ts", "globalThis.seen = 'src'\n"),
        ("setup.ts", "globalThis.seen = 'top'\n"),
    ];
    for (name, options) in [
        (
            "vite",
            "root: './src', test: { include: ['*.test.ts'], setupFiles: ['./setup.ts'] }",
        ),
        (
            "test",
            "test: { root: './src', include: ['*.test.ts'], setupFiles: ['./setup.ts'] }",
        ),
    ] {
        let p = project(
            &format!("root-{name}"),
            &format!("export default {{ {options} }}\n"),
            &files,
        );
        for mode in VITE_MODES {
            let all = outcome(&p, mode, &[], &[]);
            assert_eq!(all.1, ["b.test.ts: src=passed"], "{name} {mode}");
        }
    }
    let config =
        "export default { test: { include: ['**/*.test.ts'], setupFiles: ['./setup.ts'] } }\n";
    let p = project("root-flag", "export default {}\n", &files);
    p.file("src/vitest.config.ts", config);
    let expected = ["b.test.ts: src=passed", "c.test.ts: src=passed"];
    for mode in VITE_MODES {
        let all = outcome(&p, mode, &["--root", "src"], &[]);
        assert_eq!(all.1, expected, "{mode}");
        let one = outcome(&p, mode, &["--root", "src", "deep/c"], &[]);
        assert_eq!(one.1, expected[1..], "{mode}");
    }
}

#[test]
fn each_project_has_its_own_aliases() {
    let test = "import { it } from 'vitest'
import { name } from 'lib'
import { inner } from './shared'
it(name + inner + Object.values(import.meta.glob('@/*.ts', { eager: true, import: 'name' })), () => {})\n";
    let own = |name: &str| {
        format!("{{ resolve: {{ alias: {{ lib: here('./{name}/lib.ts'), '@': here('./{name}') }} }}, test: {{ name: '{name}', include: ['{name}.test.ts'] }} }}")
    };
    let config = format!(
        "import {{ fileURLToPath }} from 'node:url'
const here = (path) => fileURLToPath(new URL(path, import.meta.url))
export default {{ test: {{ projects: [{}, {}] }} }}\n",
        own("one"),
        own("two")
    );
    let files = [
        ("one.test.ts", test),
        ("two.test.ts", test),
        ("one/lib.ts", "export const name = 1\n"),
        ("two/lib.ts", "export const name = 2\n"),
        ("shared.ts", "export { name as inner } from 'lib'\n"),
    ];
    let p = project("aliases-projects", &config, &files);
    for mode in VITE_MODES {
        for env in [&[][..], &[("TURBO_REUSE_ISOLATE", "1")]] {
            let all = outcome(&p, mode, &["--jobs", "1"], env);
            assert_eq!(
                all.1,
                ["one.test.ts: 21=passed", "two.test.ts: 42=passed"],
                "{mode} {env:?}"
            );
        }
    }
}

#[test]
fn each_project_has_its_own_timeout() {
    let config = "export default { test: { projects: [
  { test: { name: 'one', include: ['a.test.ts'], testTimeout: 50 } },
  { test: { name: 'two', include: ['b.test.ts'], testTimeout: Infinity } }] } }\n";
    let slow = "import { it } from 'vitest'
it('slow', () => new Promise((done) => setTimeout(done, 400)))\n";
    let files = [("a.test.ts", slow), ("b.test.ts", slow)];
    let p = project("timeouts", config, &files);
    for mode in VITE_MODES {
        let own = ["a.test.ts: slow=failed", "b.test.ts: slow=passed"];
        assert_eq!(outcome(&p, mode, &[], &[]).1, own, "{mode}");
        let flag = ["a.test.ts: slow=passed", "b.test.ts: slow=passed"];
        let all = outcome(&p, mode, &["--testTimeout=3000"], &[]);
        assert_eq!(all.1, flag, "{mode}");
    }
}

/// Options of the config by other means than a literal in `test`.
#[test]
fn literal_options_are_those_of_test() {
    let config = "const tool = () => ({ name: 'tool' })
const setup = './setup.ts'
const shared = { environment: 'jsdom', setupFiles: setup }
export default {
  plugins: [tool({ environment: 'node', testTimeout: 1, setupFiles: ['./other.ts'], clearMocks: false })],
  test: { ...shared, clearMocks: true, testTimeout: process.env.UNSET_TIMEOUT ? 1 : 900 },
}\n";
    let test = "import { expect, it, vi } from 'vitest'
const mock = vi.fn()
it('a', async () => { mock(); await new Promise((done) => setTimeout(done, 50)); expect([typeof document, globalThis.ready]).toEqual(['object', true]) })
it('b', () => expect(mock).not.toHaveBeenCalled())\n";
    let files = [
        ("a.test.ts", test),
        ("setup.ts", "globalThis.ready = true\n"),
    ];
    let p = project("other-options", config, &files);
    for mode in MODES {
        let all = outcome(&p, mode, &[], &[]);
        assert_eq!(
            all,
            (0, vec!["a.test.ts: a=passed, b=passed".into()]),
            "{mode}"
        );
    }
}
