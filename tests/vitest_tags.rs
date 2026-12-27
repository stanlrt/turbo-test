//! Vitest's test tags end to end: the `tags` option of `test` / `describe` (and its inheritance),
//! `@module-tag` file tags, the config's tag definitions and their `timeout` / `retry` options,
//! `--tagsFilter` (and the config's `tagsFilter`), `strictTags` and the errors. Every expectation
//! below was observed with vitest 5.1.2 on the same fixture (`--reporter json`), except where a
//! test says otherwise. A bad filter is reported per file, with Vitest's message (Vitest shows it
//! as an unhandled error of the run, with an empty file message).
#![cfg(unix)]

mod common;
mod modes;
use common::{json_report, turbo_test, Project, Run};
use serde_json::Value;

const CONFIG: &str = "export default { test: { tags: [{ name: 'fast' }, \
    { name: 'slow', description: 'takes long' }, { name: 'unit' }, { name: 'db' }] } }\n";

const TESTS: &str = "import { describe, it } from 'vitest'
it('plain', () => {})
it('fast one', { tags: ['fast'] }, () => {})
it('slow one', { tags: 'slow' }, () => {})
describe('db suite', { tags: ['db'] }, () => {
  it('inherits db', () => {})
  it('db and fast', { tags: ['fast'] }, () => {})
  describe('nested', { tags: ['unit'] }, () => { it('db unit', () => {}) })
})
it.skip('skipped fast', { tags: ['fast'] }, () => {})
it.each([1, 2])('each %i', { tags: ['unit'] }, () => {})
it.fails('fails fast', { tags: ['fast'] }, () => { throw new Error('x') })
";

fn project(name: &str, config: &str, files: &[(&str, &str)]) -> Project {
    let p = Project::new(name);
    p.file("vitest.config.ts", config);
    for (path, text) in files {
        p.file(path, text);
    }
    p
}

fn run_json(p: &Project, flags: &[&str]) -> (Run, Value) {
    let mut args = vec!["--reporter", "json"];
    args.extend_from_slice(flags);
    let run = turbo_test(&p.dir, &args, &[]);
    let report = json_report(&run);
    (run, report)
}

/// The `fullName`s of the tests with `status`, over every file.
fn named(report: &Value, status: &str) -> Vec<String> {
    report["testResults"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|file| file["assertionResults"].as_array().unwrap())
        .filter(|test| test["status"] == status)
        .map(|test| test["fullName"].as_str().unwrap().to_string())
        .collect()
}

fn passed(p: &Project, flags: &[&str]) -> Vec<String> {
    let (run, report) = run_json(p, flags);
    assert_eq!(run.code, Some(0), "{flags:?}: {}", run.all());
    named(&report, "passed")
}

/// The first file's load-error message of a run that must fail without running a test.
fn load_error(p: &Project, flags: &[&str]) -> String {
    let (run, report) = run_json(p, flags);
    assert_eq!(run.code, Some(1), "{flags:?}: {}", run.all());
    assert_eq!(report["numTotalTests"], 0, "{flags:?}: {}", run.all());
    report["testResults"][0]["message"]
        .as_str()
        .unwrap()
        .to_string()
}

const UNTAGGED: &str = "import { it } from 'vitest'\nit('plain', () => {})\n";

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn tags_filter_selects_by_expression() {
    let p = project("tags-filter", CONFIG, &[("a.test.ts", TESTS)]);
    let fast = ["fast one", "db suite db and fast", "fails fast"];
    // every test but the skipped one passes without a filter
    assert_eq!(passed(&p, &[]).len(), 9);
    for flags in [
        &["--tagsFilter=fast"][..],
        &["--tags-filter", "fast"],
        &["--tagsFilter", "f*"],
    ] {
        assert_eq!(passed(&p, flags), fast, "{flags:?}");
    }
    let cases: [(&str, &[&str]); 5] = [
        (
            "slow||unit",
            &["slow one", "db suite nested db unit", "each 1", "each 2"],
        ),
        (
            "db&&!unit",
            &["db suite inherits db", "db suite db and fast"],
        ),
        (
            "!fast",
            &[
                "plain",
                "slow one",
                "db suite inherits db",
                "db suite nested db unit",
                "each 1",
                "each 2",
            ],
        ),
        ("fast and not db", &["fast one", "fails fast"]),
        ("fast && slow", &[]),
    ];
    for (expression, expected) in cases {
        let flag = format!("--tagsFilter={expression}");
        assert_eq!(passed(&p, &[&flag]), expected, "{expression}");
    }
    // a repeated flag requires every expression
    let both = ["--tagsFilter=fast", "--tagsFilter=db"];
    assert_eq!(passed(&p, &both), ["db suite db and fast"]);
}

#[test]
fn filtered_out_tests_are_skipped_and_every_test_reports_its_tags() {
    let p = project("tags-report", CONFIG, &[("a.test.ts", TESTS)]);
    let (_, report) = run_json(&p, &["--tagsFilter=fast"]);
    assert_eq!(report["numPassedTests"], 3);
    assert_eq!(report["numPendingTests"], 7);
    assert_eq!(report["numFailedTests"], 0);
    let skipped = named(&report, "skipped");
    assert_eq!(skipped.len(), 7);
    assert!(skipped.contains(&"plain".to_string()));
    assert!(skipped.contains(&"skipped fast".to_string()));
    let tests = report["testResults"][0]["assertionResults"]
        .as_array()
        .unwrap();
    let tags_of = |name: &str| {
        let test = tests.iter().find(|t| t["fullName"] == name).unwrap();
        test["tags"].clone()
    };
    assert_eq!(tags_of("plain"), serde_json::json!([]));
    assert_eq!(tags_of("slow one"), serde_json::json!(["slow"]));
    assert_eq!(tags_of("db suite inherits db"), serde_json::json!(["db"]));
    assert_eq!(
        tags_of("db suite db and fast"),
        serde_json::json!(["db", "fast"])
    );
    assert_eq!(
        tags_of("db suite nested db unit"),
        serde_json::json!(["db", "unit"])
    );
    assert_eq!(tags_of("each 2"), serde_json::json!(["unit"]));
}

#[test]
fn a_suite_with_no_test_left_runs_no_hooks() {
    let hooked = "import { beforeAll, describe, it } from 'vitest'
describe('hooked', { tags: ['slow'] }, () => {
  beforeAll(() => { throw new Error('hook ran') })
  it('never when filtered', () => {})
})
it('free', { tags: ['fast'] }, () => {})
";
    let p = project("tags-hooks", CONFIG, &[("h.test.ts", hooked)]);
    assert_eq!(passed(&p, &["--tagsFilter=fast"]), ["free"]);
    let (run, report) = run_json(&p, &[]);
    assert_eq!(run.code, Some(1), "{}", run.all());
    assert_eq!(report["numPassedTests"], 1);
}

#[test]
fn config_tags_filter_applies_until_the_flag_replaces_it() {
    let config = "export default { test: { tags: [{ name: 'fast' }, { name: 'db' }], \
        tagsFilter: ['db'] } }\n";
    let tests = "import { it } from 'vitest'
it('db one', { tags: ['db'] }, () => {})
it('fast one', { tags: ['fast'] }, () => {})
";
    let p = project("tags-config-filter", config, &[("c.test.ts", tests)]);
    assert_eq!(passed(&p, &[]), ["db one"]);
    assert_eq!(passed(&p, &["--tagsFilter=fast"]), ["fast one"]);
    // the flags replace the config's filter (they are not added to it)
    let flags = ["--tagsFilter=db", "--tagsFilter=fast"];
    assert!(passed(&p, &flags).is_empty());
}

#[test]
fn module_tag_comments_tag_every_test_of_the_file() {
    let config = "export default { test: { tags: [{ name: 'db' }, { name: 'ui' }] } }\n";
    let tagged = "/**\n * @module-tag db\n * @module-tag ui\n */
import { it } from 'vitest'
it('in db file', () => {})
";
    let plain = "import { it } from 'vitest'\nit('in plain file', () => {})\n";
    let p = project(
        "tags-module",
        config,
        &[("d.test.ts", tagged), ("e.test.ts", plain)],
    );
    for filter in ["--tagsFilter=db", "--tagsFilter=db&&ui"] {
        let (run, report) = run_json(&p, &[filter]);
        assert_eq!(run.code, Some(0), "{}", run.all());
        assert_eq!(named(&report, "passed"), ["in db file"]);
        assert_eq!(named(&report, "skipped"), ["in plain file"]);
    }
    let (_, report) = run_json(&p, &[]);
    let tagged_file = report["testResults"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"].as_str().unwrap().ends_with("d.test.ts"))
        .unwrap();
    assert_eq!(
        tagged_file["assertionResults"][0]["tags"],
        serde_json::json!(["db", "ui"])
    );
}

#[test]
fn tag_options_apply_to_the_tests_with_the_tag() {
    let config = "export default { test: { tags: [
  { name: 'slow', timeout: 50 },
  { name: 'flaky', retry: 2, priority: 1 },
  { name: 'once', retry: 0, priority: 2 },
] } }\n";
    let tests = "import { describe, it } from 'vitest'
let flaky = 0
let both = 0
const sleep = () => new Promise((r) => setTimeout(r, 300))
it('tag timeout fails', { tags: ['slow'] }, sleep)
it('own timeout beats the tag', { tags: ['slow'], timeout: 2000 }, sleep)
it('tag retry passes', { tags: ['flaky'] }, () => { if (++flaky < 3) throw new Error('flaky') })
it('lowest priority number wins', { tags: ['once', 'flaky'] }, () => { if (++both < 3) throw new Error('both') })
describe('suite', { timeout: 2000 }, () => {
  it('tag beats suite timeout', { tags: ['slow'] }, sleep)
  it('suite timeout alone', sleep)
})
describe('tagged suite', { tags: ['slow'] }, () => { it('inherits the tag timeout', sleep) })
";
    let p = project("tags-options", config, &[("o.test.ts", tests)]);
    let (run, report) = run_json(&p, &[]);
    assert_eq!(run.code, Some(1), "{}", run.all());
    assert_eq!(
        named(&report, "passed"),
        strings(&[
            "own timeout beats the tag",
            "tag retry passes",
            "lowest priority number wins",
            "suite suite timeout alone",
        ])
    );
    assert_eq!(
        named(&report, "failed"),
        strings(&[
            "tag timeout fails",
            "suite tag beats suite timeout",
            "tagged suite inherits the tag timeout",
        ])
    );
}

#[test]
fn a_filter_naming_an_undefined_tag_or_malformed_is_an_error() {
    let p = project("tags-bad-filter", CONFIG, &[("a.test.ts", TESTS)]);
    let undefined = load_error(&p, &["--tagsFilter=nope"]);
    assert!(
        undefined.contains(
            "The tag pattern \"nope\" is not defined in the configuration. Available tags are:\n\
             - fast\n- slow: takes long\n- unit\n- db"
        ),
        "{undefined}"
    );
    let wildcard = load_error(&p, &["--tagsFilter=zz*"]);
    assert!(
        wildcard.contains("The tag pattern \"zz*\" is not defined"),
        "{wildcard}"
    );
    // strictTags does not relax a filter
    let lax = load_error(&p, &["--no-strictTags", "--tagsFilter=ghost"]);
    assert!(
        lax.contains("The tag pattern \"ghost\" is not defined"),
        "{lax}"
    );
    for (expression, message) in [
        ("fast &&", "unexpected end of expression in \"fast &&\""),
        ("(fast", "missing closing \")\" in \"(fast\""),
        ("fast)", "unexpected \")\" in \"fast)\""),
        ("fast unit", "unexpected \"unit\" in \"fast unit\""),
        // vitest's tokenizer never returns on a lone `&` / `|`: an error here
        ("fast & unit", "unexpected \"&\" in \"fast & unit\""),
    ] {
        let error = load_error(&p, &[&format!("--tagsFilter={expression}")]);
        assert!(
            error.contains(&format!("Invalid tags expression: {message}")),
            "{expression:?}: {error}"
        );
    }
}

#[test]
fn an_undefined_tag_is_an_error_unless_strict_tags_is_off() {
    let test_level = "import { it } from 'vitest'
it('ok', () => {})
it('bad', { tags: ['ghost'] }, () => {})
";
    let suite_level = "import { describe, it } from 'vitest'
describe('bad', { tags: ['ghost'] }, () => { it('x', () => {}) })
";
    let file_level = "// @module-tag ghost\nimport { it } from 'vitest'\nit('x', () => {})\n";
    for (name, source) in [
        ("test", test_level),
        ("suite", suite_level),
        ("file", file_level),
    ] {
        let p = project(
            &format!("tags-strict-{name}"),
            "export default { test: { tags: [{ name: 'fast' }] } }\n",
            &[("b.test.ts", source)],
        );
        let error = load_error(&p, &[]);
        assert!(
            error.contains("The tag \"ghost\" is not defined in the configuration. Available tags are:\n- fast"),
            "{name}: {error}"
        );
        for flag in ["--no-strictTags", "--no-strict-tags"] {
            let (run, report) = run_json(&p, &[flag]);
            assert_eq!(run.code, Some(0), "{name} {flag}: {}", run.all());
            assert_eq!(report["numFailedTests"], 0, "{}", run.all());
        }
    }
}

#[test]
fn strict_tags_false_in_the_config_allows_undefined_tags() {
    let source = "import { it } from 'vitest'\nit('bad', { tags: ['ghost'] }, () => {})\n";
    let p = project(
        "tags-strict-config",
        "export default { test: { tags: [{ name: 'fast' }], strictTags: false } }\n",
        &[("b.test.ts", source)],
    );
    assert_eq!(passed(&p, &[]), ["bad"]);
    assert_eq!(passed(&p, &["--tagsFilter=fast"]), Vec::<String>::new());
}

#[test]
fn a_config_without_tags_rejects_every_tag() {
    let source = "import { it } from 'vitest'\nit('bad', { tags: ['ghost'] }, () => {})\n";
    let p = project(
        "tags-no-config",
        "export default { test: {} }\n",
        &[("b.test.ts", source)],
    );
    let error = load_error(&p, &[]);
    assert!(
        error.contains(
            "The Vitest config doesn't define any \"tags\", cannot apply \"ghost\" tag for this test. See: https://vitest.dev/guide/test-tags"
        ),
        "{error}"
    );
    let untagged = "import { it } from 'vitest'\nit('plain', () => {})\n";
    let p = project(
        "tags-no-config-filter",
        "export default { test: {} }\n",
        &[("b.test.ts", untagged)],
    );
    let filter = load_error(&p, &["--tagsFilter=ghost"]);
    assert!(
        filter.contains("cannot apply \"ghost\" tag pattern for this test"),
        "{filter}"
    );
}

#[test]
fn skip_if_and_run_if_take_options_with_tags_and_timeout() {
    let tests = "import { it, test } from 'vitest'
const sleep = () => new Promise((r) => setTimeout(r, 300))
it.skipIf(false)('cond fast', { tags: ['fast'] }, () => {})
it.runIf(true)('cond slow', { tags: ['slow'], timeout: 50 }, sleep)
it.skipIf(true)('cond skipped', { tags: ['fast'] }, () => {})
it.runIf(false)('cond not run', { tags: ['slow'] }, () => {})
const extended = test.extend({})
extended.skip('extended skipped', { tags: ['fast'] }, () => {})
";
    let p = project("tags-conditional", CONFIG, &[("c.test.ts", tests)]);
    let (run, report) = run_json(&p, &[]);
    assert_eq!(run.code, Some(1), "{}", run.all());
    assert_eq!(named(&report, "passed"), ["cond fast"]);
    assert_eq!(named(&report, "failed"), ["cond slow"]);
    assert_eq!(
        named(&report, "skipped"),
        ["cond skipped", "cond not run", "extended skipped"]
    );
    let tests = report["testResults"][0]["assertionResults"]
        .as_array()
        .unwrap();
    let tags_of =
        |name: &str| tests.iter().find(|t| t["fullName"] == name).unwrap()["tags"].clone();
    assert_eq!(tags_of("cond skipped"), serde_json::json!(["fast"]));
    assert_eq!(tags_of("extended skipped"), serde_json::json!(["fast"]));
    // the filter leaves the slow test out, so nothing fails
    assert_eq!(passed(&p, &["--tagsFilter=fast"]), ["cond fast"]);
}

#[test]
fn a_config_tags_filter_must_be_an_array() {
    let config = "export default { test: { tags: [{ name: 'a' }], tagsFilter: 'a' } }\n";
    let p = project("tags-config-string", config, &[("a.test.ts", UNTAGGED)]);
    let run = turbo_test(&p.dir, &["--reporter", "json"], &[]);
    assert_eq!(run.code, Some(1), "{}", run.all());
    let message = "test.tagsFilter must be an array of expression strings";
    assert!(run.all().contains(message), "{}", run.all());
}

#[test]
fn run_if_and_skip_if_chain_into_each_and_for() {
    let tests = "import { describe, it, test } from 'vitest'
test.runIf(true).each([[1, 2], [3, 4]])('run each %i %i', { tags: ['fast'] }, (a, b) => {})
test.skipIf(true).each([1, 2])('skip each $a %i', () => {})
it.skipIf(false).each([{ a: 'x' }])('plain each $a', { tags: ['slow'] }, () => {})
test.runIf(false).each([1])('not run each %i', () => {})
it.runIf(true).for([[1, 2]])('run for %i', { tags: ['fast'] }, ([a, b]) => {})
it.skipIf(true).for([1])('skip for %i', () => {})
describe.runIf(true).each([1, 2])('suite each %i', () => { it('inner', { tags: ['slow'] }, () => {}) })
describe.skipIf(true).each([1])('skipped suite %i', () => { it('inner', () => {}) })
describe.skipIf(false).for([1])('suite for %i', () => { it('inner for', () => {}) })
describe.runIf(false).for([1])('skipped suite for %i', () => { it('inner for', () => {}) })
";
    let p = project("tags-conditional-each", CONFIG, &[("e.test.ts", tests)]);
    let (run, report) = run_json(&p, &[]);
    assert_eq!(run.code, Some(0), "{}", run.all());
    assert_eq!(
        named(&report, "passed"),
        strings(&[
            "run each 1 2",
            "run each 3 4",
            "plain each x",
            "run for 1",
            "suite each 1 inner",
            "suite each 2 inner",
            "suite for 1 inner for",
        ])
    );
    assert_eq!(
        named(&report, "skipped"),
        strings(&[
            "skip each $a 1",
            "skip each $a 2",
            "not run each 1",
            "skip for 1",
            "skipped suite 1 inner",
            "skipped suite for 1 inner for",
        ])
    );
    let tests = report["testResults"][0]["assertionResults"]
        .as_array()
        .unwrap();
    let tags_of =
        |name: &str| tests.iter().find(|t| t["fullName"] == name).unwrap()["tags"].clone();
    assert_eq!(tags_of("run each 3 4"), serde_json::json!(["fast"]));
    assert_eq!(tags_of("suite each 2 inner"), serde_json::json!(["slow"]));
    assert_eq!(
        passed(&p, &["--tagsFilter=fast"]),
        ["run each 1 2", "run each 3 4", "run for 1"]
    );
}

const OPTION_CONFIG: &str = "export default { test: { tags: [
  { name: 'off', skip: true },
  { name: 'later', todo: true },
  { name: 'inv', fails: true },
  { name: 'lowprio', skip: true, priority: 2 },
  { name: 'hiprio', skip: false, priority: 1 },
  { name: 'meta', meta: { owner: 'qa' } },
  { name: 'plain' },
] } }\n";

#[test]
fn tag_definitions_apply_every_test_option_of_vitest() {
    let tests = "import { describe, it } from 'vitest'
it('skipped by tag', { tags: ['off'] }, () => { throw new Error('ran') })
it('own option beats the tag', { tags: ['off'], skip: false }, () => {})
it('todo by tag', { tags: ['later'] }, () => { throw new Error('ran') })
it('fails by tag', { tags: ['inv'] }, () => { throw new Error('expected') })
it('lowest priority number wins', { tags: ['lowprio', 'hiprio'] }, () => {})
it.skipIf(false)('chain beats the tag', { tags: ['off'] }, () => {})
it.runIf(false)('runIf false', { tags: ['plain'] }, () => {})
describe('described', { tags: ['off'] }, () => { it('inherits the skip', () => { throw new Error('ran') }) })
it('reads tag meta', { tags: ['meta'] }, (ctx) => { if (ctx.task.meta.owner !== 'qa') throw new Error('no meta') })
it('own skip', { skip: true }, () => { throw new Error('ran') })
it('own todo', { todo: true }, () => {})
it('own fails', { fails: true }, () => { throw new Error('x') })
";
    let p = project("tags-modes", OPTION_CONFIG, &[("t.test.ts", tests)]);
    let (run, report) = run_json(&p, &[]);
    assert_eq!(run.code, Some(0), "{}", run.all());
    assert_eq!(
        named(&report, "passed"),
        strings(&[
            "own option beats the tag",
            "fails by tag",
            "lowest priority number wins",
            "chain beats the tag",
            "reads tag meta",
            "own fails",
        ])
    );
    assert_eq!(
        named(&report, "skipped"),
        strings(&[
            "skipped by tag",
            "runIf false",
            "described inherits the skip",
            "own skip"
        ])
    );
    assert_eq!(named(&report, "todo"), ["todo by tag", "own todo"]);
}

#[test]
fn a_tag_with_only_runs_only_its_tests() {
    let config =
        "export default { test: { tags: [{ name: 'solo', only: true }, { name: 'other' }] } }\n";
    let tests = "import { it } from 'vitest'
it('plain', () => {})
it('other', { tags: ['other'] }, () => {})
it('solo one', { tags: ['solo'] }, () => {})
";
    let p = project("tags-only", config, &[("s.test.ts", tests)]);
    let (run, report) = run_json(&p, &[]);
    assert_eq!(run.code, Some(0), "{}", run.all());
    assert_eq!(named(&report, "passed"), ["solo one"]);
    assert_eq!(named(&report, "skipped"), ["plain", "other"]);
}

#[test]
fn a_tag_whose_definition_cannot_be_read_is_an_error_of_its_tests() {
    let source = "import { it } from 'vitest'\nit('live', { tags: ['live'] }, () => {})\n";
    for (name, config, message) in [
        (
            "unknown",
            "export default { test: { tags: [{ name: 'live', shuffle: true }] } }\n",
            "test.tags: tag `live` option `shuffle` is not an option this runner applies to tagged tests; remove it",
        ),
        (
            "type",
            "export default { test: { tags: [{ name: 'live', skip: 'yes' }] } }\n",
            "test.tags: tag `live` option `skip` must be true or false, not \"yes\"",
        ),
    ] {
        let p = project(&format!("tags-unreadable-{name}"), config, &[("l.test.ts", source)]);
        for flags in [&[][..], &["--no-strictTags"]] {
            let error = load_error(&p, flags);
            assert!(error.starts_with("Cannot read the tag \"live\" from the config:"), "{error}");
            assert!(error.contains(message), "{name}: {error}");
        }
        let error = load_error(&p, &["--tagsFilter=live"]);
        assert!(error.starts_with("Cannot read the tag"), "{error}");
        p.file("l.test.ts", UNTAGGED);
        assert_eq!(passed(&p, &[]), ["plain"], "{name}");
    }
}

#[test]
fn a_config_with_numeric_separators_is_read() {
    let config =
        "export default { test: { tags: [{ name: 'host', timeout: 600_000, skip: false }] } }\n";
    let source = "import { it } from 'vitest'\nit('host', { tags: ['host'] }, () => {})\n";
    let p = project("tags-separators", config, &[("h.test.ts", source)]);
    assert_eq!(passed(&p, &["--tagsFilter=host"]), ["host"]);
}

#[test]
fn definitions_from_the_environment_skip_or_run_the_tagged_tests() {
    // the runner reads the definitions from `TURBO_TEST_TAGS`: a resolved config (already
    // evaluated, `skip: !LIVE` a boolean by then) hands them over the same way
    let source = "import { it } from 'vitest'\nit('live', { tags: ['live'] }, () => {})\n";
    let p = project(
        "tags-env-definitions",
        "export default { test: {} }\n",
        &[("l.test.ts", source)],
    );
    for (skip, expected_passed, expected_skipped) in [(true, 0, 1), (false, 1, 0)] {
        let defs = format!("[{{\"name\":\"live\",\"skip\":{skip}}}]");
        let run = turbo_test(
            &p.dir,
            &["--reporter", "json"],
            &[("TURBO_TEST_TAGS", &defs)],
        );
        let report = json_report(&run);
        assert_eq!(run.code, Some(0), "{}", run.all());
        assert_eq!(report["numPassedTests"], expected_passed, "skip {skip}");
        assert_eq!(report["numPendingTests"], expected_skipped, "skip {skip}");
    }
}

/// `config` and `tests` (`a.test.ts`), run in every way a project is loaded: each report.
fn in_every_mode(name: &str, config: &str, tests: &str) -> Vec<Value> {
    in_every_mode_with(name, config, tests, &[])
}

fn in_every_mode_with(name: &str, config: &str, tests: &str, flags: &[&str]) -> Vec<Value> {
    let args = [&["--reporter", "json"], flags].concat();
    let files = [("vitest.config.ts", config), ("a.test.ts", tests)];
    let p = modes::project(name, &files);
    let reports = modes::MODES.iter().map(|env| {
        let run = turbo_test(&p.dir, &args, env);
        json_report(&run)
    });
    reports.collect()
}

/// `(fullName, status)` of the tests of a report.
fn outcomes(report: &Value) -> Vec<(&str, &str)> {
    let files = report["testResults"].as_array().unwrap().iter();
    files
        .flat_map(|file| file["assertionResults"].as_array().unwrap())
        .map(|t| {
            (
                t["fullName"].as_str().unwrap(),
                t["status"].as_str().unwrap(),
            )
        })
        .collect()
}

const MODE_CONFIG: &str = "export default { test: { tags: [
  { name: 'off', skip: true }, { name: 'on', skip: false }, { name: 'later', todo: true },
  { name: 'solo', only: true }, { name: 'inv', fails: true }, { name: 'plain' },
] } }\n";

#[test]
fn a_test_has_one_mode_from_its_merged_options() {
    let tests = "import { describe, it } from 'vitest'
const fail = () => { throw new Error('ran') }
it('skip and todo', { skip: true, todo: true }, fail)
it('off and later', { tags: ['off', 'later'] }, fail)
it.skip('chain skip, tag on', { tags: ['on'] }, fail)
it.skip('chain skip, own false', { skip: false }, () => {})
it.fails('chain fails, own false', { fails: false }, () => {})
it.todo('todo', { tags: ['plain'] })
it('no function', { tags: ['plain'] })
describe('skipped', { skip: true }, () => { it('on', { tags: ['on'] }, fail); it('bare', fail) })
describe('failing', { fails: true }, () => { it('bare', fail) })
describe('later', { todo: true }, () => { it('bare', fail) })
it('undefined is not set', { skip: undefined }, () => {})
describe('skipped', { skip: true }, () => { it('own false', { skip: false }, fail) })
";
    for report in in_every_mode("tags-one-mode", MODE_CONFIG, tests) {
        assert_eq!(
            outcomes(&report),
            [
                ("skip and todo", "skipped"),
                ("off and later", "skipped"),
                ("chain skip, tag on", "skipped"),
                ("chain skip, own false", "passed"),
                ("chain fails, own false", "passed"),
                ("todo", "todo"),
                ("no function", "todo"),
                ("skipped on", "skipped"),
                ("skipped bare", "skipped"),
                ("failing bare", "passed"),
                ("later bare", "todo"),
                ("undefined is not set", "passed"),
                ("skipped own false", "skipped"),
            ]
        );
    }
}

#[test]
fn only_beats_skip_and_todo() {
    let tests = "import { describe, it } from 'vitest'
it('plain', () => {})
it.skip('chain skip', { tags: ['solo'] }, () => {})
it('off', { tags: ['off', 'solo'] }, () => {})
it('later', { tags: ['later', 'solo'] }, () => {})
it.todo('todo', { tags: ['solo'] })
it('own only false', { tags: ['solo'], only: false }, () => {})
it.only('chain only', { tags: ['off'] }, () => {})
describe('suite', { only: true }, () => { it('inner', () => {}) })
it('own only', { only: true }, () => {})
it.skip('chain skip, own only', { only: true }, () => {})
it.only('chain only, own false', { only: false }, () => {})
";
    for report in in_every_mode("tags-only-first", MODE_CONFIG, tests) {
        assert_eq!(
            outcomes(&report),
            [
                ("plain", "skipped"),
                ("chain skip", "passed"),
                ("off", "passed"),
                ("later", "passed"),
                ("todo", "failed"),
                ("own only false", "skipped"),
                ("chain only", "passed"),
                ("suite inner", "passed"),
                ("own only", "passed"),
                ("chain skip, own only", "passed"),
                ("chain only, own false", "skipped"),
            ]
        );
        let todo = &report["testResults"][0]["assertionResults"][4];
        let message = todo["failureMessages"][0].as_str().unwrap();
        assert!(
            message.starts_with("Error: Test function is not found. Did you add it using `setFn`?"),
            "{message}"
        );
    }
}

#[test]
fn a_timeout_applies_to_every_kind_of_test() {
    let config = "export default { test: { tags: [{ name: 'fast', timeout: 50 }] } }\n";
    let tests = "import { describe, it } from 'vitest'
const sleep = () => new Promise((r) => setTimeout(r, 300))
const extended = it.extend({ page: 1 })
extended('extended tag', { tags: ['fast'] }, async ({ page }) => { await sleep() })
extended('extended own', { timeout: 50 }, async ({ page }) => { await sleep() })
extended.fails('extended fails', { tags: ['fast'] }, async ({ page }) => { await sleep() })
extended.todo('extended todo', { tags: ['fast'] })
it.fails('fails tag', { tags: ['fast'] }, sleep)
it.fails('fails own', { timeout: 50 }, sleep)
describe('suite', { timeout: 50 }, () => {
  it('inherits', sleep)
  it('own', { timeout: 5000 }, sleep)
  describe('nested', () => { it('inherits', sleep) })
})
function body() { it('test', sleep) }
describe('number', body, 50)
describe.each([1])('each %i', body, 50)
describe.for([1])('for %i', body, 50)
";
    for report in in_every_mode("tags-timeouts", config, tests) {
        assert_eq!(
            outcomes(&report),
            [
                ("extended tag", "failed"),
                ("extended own", "failed"),
                ("extended fails", "passed"),
                ("extended todo", "todo"),
                ("fails tag", "passed"),
                ("fails own", "passed"),
                ("suite inherits", "failed"),
                ("suite own", "passed"),
                ("suite nested inherits", "failed"),
                ("number test", "failed"),
                ("each 1 test", "failed"),
                ("for 1 test", "failed"),
            ]
        );
    }
}

#[test]
fn a_retry_of_0_beats_the_runs() {
    let config = "export default { test: { tags: [{ name: 'once', retry: 0 }] } }\n";
    let tests = "import { describe, it } from 'vitest'
const flaky = (n = 1) => { let runs = 0; return () => { if (runs++ < n) throw new Error('again') } }
it('default', flaky())
it('tag', { tags: ['once'] }, flaky())
it('own', { retry: 0 }, flaky())
it('own over tag', { tags: ['once'], retry: 1 }, flaky())
describe('suite', { retry: 0 }, () => { it('inherits', flaky()); it('own', { retry: 1 }, flaky()) })
describe('twice', { retry: 2 }, () => { it('inherits', flaky(2)) })
";
    for report in in_every_mode_with("tags-retry-0", config, tests, &["--retry=1"]) {
        assert_eq!(
            outcomes(&report),
            [
                ("default", "passed"),
                ("tag", "failed"),
                ("own", "failed"),
                ("own over tag", "passed"),
                ("suite inherits", "failed"),
                ("suite own", "passed"),
                ("twice inherits", "passed"),
            ]
        );
    }
}

#[test]
fn a_test_without_a_function_is_a_todo_and_a_skipped_one_stays_skipped() {
    let tests = "import { describe, it } from 'vitest'
it.each([1])('each %i')
it.for([1])('for %i', { tags: ['plain'] })
it.skip.each([1])('skip each %i')
it.skipIf(false).each([1])('if each %i')
it.extend({}).for([1])('extended for %i')
describe('option', { todo: true }, () => {
  it.skip('skip', () => {})
  it('run', () => {})
  describe('nested', () => { it.skip('skip', () => {}) })
})
describe.todo('chain', () => {
  it.skip('skip', () => {})
  it('run', () => {})
  it.todo('todo')
})
";
    for report in in_every_mode("tags-no-function", MODE_CONFIG, tests) {
        assert_eq!(
            outcomes(&report),
            [
                ("each 1", "todo"),
                ("for 1", "todo"),
                ("skip each 1", "skipped"),
                ("if each 1", "todo"),
                ("extended for 1", "todo"),
                ("option skip", "skipped"),
                ("option run", "todo"),
                ("option nested skip", "skipped"),
                ("chain skip", "skipped"),
                ("chain run", "todo"),
                ("chain todo", "todo"),
            ]
        );
    }
}

#[test]
fn the_message_of_a_load_error_is_its_own() {
    for (index, (source, message)) in [
        (
            "class MyErr extends Error { name = 'MyErr' }\nthrow new MyErr('custom')",
            "custom",
        ),
        ("throw new Error('FooError: nested')", "FooError: nested"),
        ("throw { message: 'plain', code: 5 }", "plain"),
        ("throw { code: 5 }", ""),
        ("throw 'text: x'", "text: x"),
    ]
    .into_iter()
    .enumerate()
    {
        for report in in_every_mode(&format!("tags-load-error-{index}"), CONFIG, source) {
            let file = &report["testResults"][0];
            assert_eq!(file["message"], message, "{source}");
            assert_eq!(file["status"], "failed", "{source}");
        }
    }
}

#[test]
fn a_todo_test_has_its_tags_and_they_are_checked() {
    let tests = "import { it } from 'vitest'\nit.todo('later', { tags: ['fast'] })\n";
    let p = project("tags-todo", CONFIG, &[("a.test.ts", tests)]);
    let (_, report) = run_json(&p, &[]);
    let test = &report["testResults"][0]["assertionResults"][0];
    assert_eq!(test["status"], "todo");
    assert_eq!(test["tags"], serde_json::json!(["fast"]));
    // left out by a filter it is skipped
    let (_, report) = run_json(&p, &["--tagsFilter=slow"]);
    assert_eq!(named(&report, "skipped"), ["later"]);
    p.file("a.test.ts", &tests.replace("fast", "ghost"));
    let error = load_error(&p, &[]);
    assert!(
        error.starts_with("The tag \"ghost\" is not defined"),
        "{error}"
    );
}

#[test]
fn meta_comes_from_the_tags_then_the_describes_then_the_test() {
    let config =
        "export default { test: { tags: [{ name: 'm', meta: { a: 'tag', b: 'tag', c: 'tag' } }, \
        { name: 'n', meta: { a: 'low', d: [1] }, priority: 2 }] } }\n";
    let tests = "import { describe, expect, it } from 'vitest'
it('none', () => {})
it('tags', { tags: ['m', 'n'] }, () => {})
describe('outer', { meta: { b: 'outer', c: 'outer' } }, () => {
  describe('inner', { meta: { c: 'inner' } }, () => {
    it('all', { tags: ['m'], meta: { own: true } }, ({ task }) => {
      expect({ ...task.suite.meta }).toEqual({ b: 'outer', c: 'inner' })
      task.meta.late = 'set by the test'
    })
    it.skip('skipped', () => {})
  })
})
";
    for report in in_every_mode("tags-meta", config, tests) {
        let tests = report["testResults"][0]["assertionResults"].as_array();
        let meta: Vec<&Value> = tests.unwrap().iter().map(|t| &t["meta"]).collect();
        assert_eq!(
            meta,
            [
                &serde_json::json!({}),
                &serde_json::json!({ "a": "low", "b": "tag", "c": "tag", "d": [1] }),
                &serde_json::json!({ "a": "tag", "b": "outer", "c": "inner", "own": true, "late": "set by the test" }),
                &serde_json::json!({ "b": "outer", "c": "inner" }),
            ]
        );
        assert_eq!(report["numPassedTests"], 3);
    }
}

#[test]
fn an_undefined_tag_has_vitests_message_and_an_undefined_module_tag_stops_the_import() {
    let config =
        "export default { test: { setupFiles: ['./setup.ts'], tags: [{ name: 'fast' }] } }\n";
    let mark = "import { appendFileSync } from 'node:fs'\nappendFileSync('ran.log', 'x')\n";
    let message =
        "The tag \"ghost\" is not defined in the configuration. Available tags are:\n- fast";
    let module = format!("// @module-tag ghost\n{mark}");
    let test = "import { it } from 'vitest'\nit('bad', { tags: ['ghost'] }, () => {})\n";
    for (name, source, imported) in [("module", module.as_str(), false), ("test", test, true)] {
        let files = [
            ("vitest.config.ts", config),
            ("setup.ts", mark),
            ("a.test.ts", source),
        ];
        let p = modes::project(&format!("tags-undefined-{name}"), &files);
        for env in modes::MODES {
            let run = turbo_test(&p.dir, &["--reporter", "json"], env);
            let report = json_report(&run);
            assert_eq!(run.code, Some(1), "{name} {env:?}: {}", run.all());
            assert_eq!(report["testResults"][0]["message"], message, "{env:?}");
            let ran = std::fs::remove_file(p.path("ran.log")).is_ok();
            assert_eq!(ran, imported, "{name} {env:?}");
        }
    }
}

#[test]
fn only_the_test_options_of_the_exported_config_hold_tags() {
    let source = "import { it } from 'vitest'\nit('plain', () => {})\n";
    for (name, config) in [
        ("plugin", "const story = (o: any) => ({ name: 'story' })\n\
            export default { plugins: [story({ tags: { only: ['x'] }, tagsFilter: 'x' })], test: {} }"),
        ("provide", "export default { test: { provide: { tags: 'x' } } }"),
        ("define", "export default { define: { META: { tags: ['x'] } }, test: {} }"),
        ("constant", "const meta = { tags: ['x'] }\nexport default { define: { M: JSON.stringify(meta) } }"),
    ] {
        let p = project(&format!("tags-elsewhere-{name}"), config, &[("a.test.ts", source)]);
        assert_eq!(passed(&p, &[]), ["plain"], "{name}");
    }
    // and one elsewhere does not hide the real ones
    let config = "const p = (o: any) => ({ name: 'p' })\n\
        export default { plugins: [p({ tags: [{ name: 'other' }], strictTags: false })], test: { tags: [{ name: 'a' }] } }";
    let tagged = "import { it } from 'vitest'\nit('t', { tags: ['a'] }, () => {})\n";
    let p = project("tags-elsewhere-too", config, &[("a.test.ts", tagged)]);
    assert_eq!(passed(&p, &[]), ["t"]);
    p.file("a.test.ts", &tagged.replace("'a'", "'other'"));
    assert!(load_error(&p, &[]).starts_with("The tag \"other\" is not defined"));
}

#[test]
fn wrong_tag_definitions_are_startup_errors() {
    let source = "import { it } from 'vitest'\nit('plain', () => {})\n";
    let cases = [
        ("{ name: 'a' }, { name: 'a' }", "Tag name \"a\" is already defined in \"test.tags\". Tag names must be unique."),
        ("{ name: '' }", "Each tag defined in \"test.tags\" must have a \"name\" property, received: {\"name\":\"\"}"),
        ("{ name: 'a b' }", "Tag name \"a b\" is invalid. Tag names cannot contain spaces."),
        ("{ name: 'a*' }", "Tag name \"a*\" is invalid. Tag names cannot contain \"!\", \"*\", \"&\", \"|\", \"(\", or \")\"."),
        ("{ name: 'and' }", "Tag name \"and\" is invalid. Tag names cannot be a logical operator like \"and\", \"or\", \"not\"."),
        ("{ name: 'a', priority: -1 }", "Tag \"a\": priority must be a non-negative number."),
    ];
    for (index, (tags, message)) in cases.into_iter().enumerate() {
        let config = format!("export default {{ test: {{ tags: [{tags}] }} }}");
        let name = format!("tags-wrong-{index}");
        let p = project(&name, &config, &[("a.test.ts", source)]);
        let run = turbo_test(&p.dir, &["--reporter", "json"], &[]);
        assert_eq!(run.code, Some(1), "{tags}: {}", run.all());
        assert!(run.all().contains(message), "{tags}: {}", run.all());
        assert!(!run.all().contains("numTotalTests"), "{}", run.all());
    }
}

#[test]
fn strict_tags_takes_a_value_and_list_tags_does_not_run_the_tests() {
    let source = "import { it } from 'vitest'\nit('bad', { tags: ['ghost'] }, () => {})\n";
    let p = project("tags-flags", CONFIG, &[("a.test.ts", source)]);
    for flag in ["--strictTags=false", "--strict-tags=false"] {
        assert_eq!(passed(&p, &[flag]), ["bad"]);
    }
    load_error(&p, &["--strictTags=true"]);
    for flag in ["--list-tags", "--listTags", "--list-tags=json"] {
        let run = turbo_test(&p.dir, &[flag], &[]);
        assert_eq!(run.code, Some(1), "{flag}");
        assert!(run.all().contains("does not support"), "{}", run.all());
        assert!(!run.all().contains("Test Files"), "{}", run.all());
    }
}

#[test]
fn a_jest_load_error_has_the_name_of_the_error() {
    let p = Project::new("tags-jest-load-error");
    p.file(
        "jest.config.js",
        "module.exports = { testEnvironment: 'node' }\n",
    );
    let class = "class M extends Error { constructor(m) { super(m); this.name = 'My' } }";
    for (source, message) in [
        (format!("{class}\nthrow new M('cust')\n"), "My: cust"),
        ("throw { message: 'plain' }\n".to_string(), "plain"),
        ("throw 'str'\n".to_string(), "str"),
    ] {
        p.file("a.test.js", &source);
        let (_, report) = run_json(&p, &[]);
        assert_eq!(report["testResults"][0]["message"], message, "{source}");
    }
}
