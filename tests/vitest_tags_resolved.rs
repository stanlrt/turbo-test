//! Vitest's test tags under the Vite-resolved configuration (`TURBO_VITE_HOST=1`): the project's
//! own Vitest evaluates the config, so tags that are not literals work, and the config's
//! `tagsFilter`, tag definitions and `strictTags` reach the run as in the static path.
#![cfg(unix)]

mod common;
use common::{json_report, repo_root, turbo_test, Project};
use serde_json::Value;

const TESTS: &str = "import { it } from 'vitest'
it('plain', () => {})
it('fast one', { tags: ['fast'] }, () => {})
it('slow one', { tags: ['slow'] }, () => {})
it('undeclared', { tags: ['nope'] }, () => {})
";

/// A project whose config is `config`, with the repo's `node_modules` (vitest and its host).
fn project(name: &str, config: &str) -> Project {
    let p = Project::new(name);
    std::os::unix::fs::symlink(repo_root().join("node_modules"), p.dir.join("node_modules"))
        .unwrap();
    p.file("package.json", "{ \"type\": \"module\" }\n");
    p.file("vitest.config.ts", config);
    p.file("tags.test.ts", TESTS);
    p
}

fn passed(p: &Project, flags: &[&str]) -> (Option<i32>, Vec<String>, String) {
    let mut args = vec!["--reporter", "json"];
    args.extend_from_slice(flags);
    let run = turbo_test(&p.dir, &args, &[("TURBO_VITE_HOST", "1")]);
    let report = json_report(&run);
    let names = report["testResults"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|file| file["assertionResults"].as_array().unwrap())
        .filter(|test| test["status"] == "passed")
        .map(|test| test["fullName"].as_str().unwrap().to_string())
        .collect();
    (run.code, names, run.all())
}

#[test]
fn the_resolved_configs_tags_filter_selects_tests() {
    let config = "export default { test: { tags: [{ name: 'fast' }, { name: 'slow' }], \
        strictTags: false, tagsFilter: ['fast'] } }\n";
    let p = project("tags-resolved-filter", config);
    let (code, names, all) = passed(&p, &[]);
    assert_eq!(code, Some(0), "{all}");
    assert_eq!(names, ["fast one"], "{all}");
}

#[test]
fn tags_that_are_not_literals_are_read_from_the_evaluated_config() {
    let config = "const names = ['fast', 'slow']\n\
        export default { test: { tags: names.map((name) => ({ name })), tagsFilter: [names[1]] } }\n";
    let p = project("tags-resolved-computed", config);
    let (_, names, all) = passed(&p, &["--no-strictTags"]);
    assert_eq!(names, ["slow one"], "{all}");
}

#[test]
fn the_command_line_filter_wins_over_the_resolved_configs() {
    let config = "export default { test: { tags: [{ name: 'fast' }, { name: 'slow' }], \
        strictTags: false, tagsFilter: ['fast'] } }\n";
    let p = project("tags-resolved-flag", config);
    let (_, names, all) = passed(&p, &["--tagsFilter=slow"]);
    assert_eq!(names, ["slow one"], "{all}");
}

#[test]
fn an_undefined_tag_is_an_error_with_strict_tags_on() {
    let config = "export default { test: { tags: [{ name: 'fast' }] } }\n";
    let p = project("tags-resolved-strict", config);
    let run = turbo_test(&p.dir, &["--reporter", "json"], &[("TURBO_VITE_HOST", "1")]);
    let report: Value = json_report(&run);
    assert_eq!(run.code, Some(1), "{}", run.all());
    let message = report["testResults"][0]["message"].as_str().unwrap();
    assert!(
        message.contains(
            "The tag \"slow\" is not defined in the configuration. Available tags are:\n- fast"
        ),
        "{message}"
    );
}

/// A function config: its tags depend on the environment, so only the evaluated config knows them.
const LIVE_CONFIG: &str = "import { defineConfig } from 'vitest/config'
const LIVE = !!process.env.LIVE
export default defineConfig(() => ({ test: { tags: [{ name: 'live', skip: !LIVE, timeout: 600_000 }, { name: 'host' }] } }))
";

const LIVE_TESTS: &str = "import { it } from 'vitest'
import { writeFileSync } from 'node:fs'
it('live one', { tags: ['live'] }, () => { writeFileSync('ran-live', '1') })
it('host one', { tags: ['host'] }, () => { writeFileSync('ran-host', '1') })
";

fn live_project(name: &str) -> Project {
    let p = project(name, LIVE_CONFIG);
    p.file("tags.test.ts", LIVE_TESTS);
    p
}

fn ran(p: &Project, marker: &str) -> bool {
    p.path(marker).exists()
}

fn statuses(run: &common::Run) -> Vec<(String, String)> {
    json_report(run)["testResults"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|file| file["assertionResults"].as_array().unwrap())
        .map(|t| {
            let text = |key: &str| t[key].as_str().unwrap().to_string();
            (text("title"), text("status"))
        })
        .collect()
}

fn live_run(p: &Project, flags: &[&str], env: &[(&str, &str)]) -> common::Run {
    let mut args = vec!["--reporter", "json"];
    args.extend_from_slice(flags);
    let mut all = vec![("TURBO_VITE_HOST", "1")];
    all.extend_from_slice(env);
    turbo_test(&p.dir, &args, &all)
}

#[test]
fn a_function_configs_skipped_tag_never_runs_its_tests() {
    let p = live_project("tags-resolved-live-off");
    let run = live_run(&p, &[], &[]);
    assert_eq!(run.code, Some(0), "{}", run.all());
    assert!(!ran(&p, "ran-live"), "the live test ran: {}", run.all());
    assert!(ran(&p, "ran-host"), "{}", run.all());
    let rows = statuses(&run);
    assert!(
        rows.contains(&("live one".into(), "skipped".into())),
        "{rows:?}"
    );
    assert!(
        rows.contains(&("host one".into(), "passed".into())),
        "{rows:?}"
    );
}

#[test]
fn a_function_configs_tag_runs_when_its_condition_holds() {
    let p = live_project("tags-resolved-live-on");
    let run = live_run(&p, &[], &[("LIVE", "1")]);
    assert_eq!(run.code, Some(0), "{}", run.all());
    assert!(ran(&p, "ran-live"), "{}", run.all());
    assert!(ran(&p, "ran-host"), "{}", run.all());
}

#[test]
fn tags_filter_runs_only_the_matching_tests_of_a_function_config() {
    let p = live_project("tags-resolved-live-filter");
    let run = live_run(&p, &["--tags-filter=host"], &[("LIVE", "1")]);
    assert_eq!(run.code, Some(0), "{}", run.all());
    assert!(ran(&p, "ran-host"), "{}", run.all());
    assert!(!ran(&p, "ran-live"), "the live test ran: {}", run.all());
}

/// A config that is no literal is evaluated without `TURBO_VITE_HOST=1` too.
#[test]
fn the_config_is_also_evaluated_without_the_variable() {
    let p = live_project("tags-resolved-live-asked");
    let run = turbo_test(&p.dir, &["--reporter", "json"], &[]);
    assert_eq!(run.code, Some(0), "{}", run.all());
    assert!(!ran(&p, "ran-live"), "the live test ran: {}", run.all());
    assert!(ran(&p, "ran-host"), "{}", run.all());
}

#[test]
fn the_host_evaluates_the_config_named_inline() {
    let p = project(
        "tags-resolved-named",
        "export default { test: { tags: [{ name: 'fast' }, { name: 'slow' }], strictTags: false } }\n",
    );
    p.file(
        "other.config.ts",
        "export default { test: { tags: [{ name: 'fast' }, { name: 'slow' }], \
         strictTags: false, tagsFilter: ['slow'] } }\n",
    );
    for flag in ["--config=other.config.ts", "-c=other.config.ts"] {
        let (_, names, all) = passed(&p, &[flag]);
        assert_eq!(names, ["slow one"], "{flag}\n{all}");
    }
}

#[test]
fn a_tag_that_projects_define_differently_is_an_error_where_a_test_has_it() {
    let config = "export default { test: { projects: [
  { test: { name: 'one', include: ['a.test.ts'], tags: [{ name: 'fast', retry: 1 }] } },
  { test: { name: 'two', include: ['b.test.ts'], tags: [{ name: 'fast', retry: 2 }] } },
] } }\n";
    let p = project("resolved-tags-differ", config);
    let plain = "import { it } from 'vitest'\nit('plain', () => {})\n";
    let tagged = "import { it } from 'vitest'\nit('plain', { tags: ['fast'] }, () => {})\n";
    p.file("a.test.ts", plain);
    p.file("b.test.ts", plain);
    let (code, names, output) = passed(&p, &[]);
    assert_eq!(code, Some(0), "{output}");
    assert_eq!(names, ["plain", "plain"]);
    p.file("b.test.ts", tagged);
    for flags in [&[][..], &["--no-strictTags"]] {
        let run = live_run(&p, flags, &[]);
        assert_eq!(run.code, Some(1), "{}", run.all());
        assert_eq!(
            statuses(&run),
            [("plain".to_string(), "passed".to_string())]
        );
        assert!(
            run.all().contains("the projects define the tag"),
            "{}",
            run.all()
        );
    }
}
