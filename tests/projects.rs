//! `test.projects`: a file runs in each project that selects it, with the options of that project. The
//! same in every mode; the expected results are those of Vitest 5.1.2.
#![cfg(unix)]

mod common;
use common::{json_report, repo_root, turbo_test, Project, Run};

const MODES: [&str; 3] = ["TURBO_PLAIN", "TURBO_VITE_HOST", "TURBO_VITE_MODULES"];

fn project(name: &str, config: &str, files: &[(&str, &str)]) -> Project {
    let p = Project::new(&format!("projects-{name}"));
    let modules = p.dir.join("node_modules");
    std::os::unix::fs::symlink(repo_root().join("node_modules"), modules).unwrap();
    p.file("package.json", "{ \"type\": \"module\" }\n");
    p.file("vitest.config.ts", config);
    for (path, source) in files {
        p.file(path, source);
    }
    p
}

fn run(p: &Project, mode: &str, flags: &[&str]) -> Run {
    let args = [&["--reporter", "json"], flags].concat();
    turbo_test(&p.dir, &args, &[(mode, "1")])
}

/// `file: test=status, …` of each file, in alphabetical order, and the exit code.
fn outcome(p: &Project, mode: &str) -> (i32, Vec<String>) {
    let run = run(p, mode, &[]);
    let report = json_report(&run);
    let text = |value: &serde_json::Value| value.as_str().unwrap_or_default().to_string();
    let files = report["testResults"].as_array().unwrap().iter();
    let line = |file: &serde_json::Value| {
        let name = text(&file["name"]);
        let name = name.rsplit('/').next().unwrap_or_default();
        let tests = file["assertionResults"].as_array().unwrap().iter();
        let tests = tests.map(|t| format!("{}={}", text(&t["fullName"]), text(&t["status"])));
        format!("{name}: {}", tests.collect::<Vec<_>>().join(", "))
    };
    let mut lines: Vec<String> = files.map(line).collect();
    lines.sort();
    (run.code.unwrap_or(-1), lines)
}

/// The outcome is `code` and `lines` in every mode.
fn check(p: &Project, code: i32, lines: &[&str]) {
    let expected = lines.iter().map(|line| line.to_string()).collect();
    let expected = (code, expected);
    for mode in MODES {
        assert_eq!(outcome(p, mode), expected, "{mode}");
    }
}

const PASSES: &str = "import { it } from 'vitest'\nit('a', () => {})\n";
/// What the setup files of a run added, and the variables and the kind of its project.
const SEEN: &str = "import { it } from 'vitest'
it([...(globalThis.seen ?? []), process.env.NAME, typeof document].join(' '), () => {})\n";

fn seen_by(name: &str) -> String {
    format!("(globalThis.seen ??= []).push('{name}')\n")
}

/// Vitest gives it to the workers of all projects.
#[test]
fn env_of_the_config_reaches_a_project_that_does_not_extend_it() {
    let config = "export default { test: { env: { NAME: 'root' }, projects: ['pk/*',
  { extends: false, test: { name: 'in', include: ['a.test.ts'] } },
  { extends: false, test: { name: 'own', include: ['a.test.ts'], env: { NAME: 'own' } } }] } }\n";
    let files = [
        ("a.test.ts", SEEN),
        ("pk/x/x.test.ts", SEEN),
        ("pk/x/package.json", "{ \"name\": \"x\" }\n"),
    ];
    let p = project("env", config, &files);
    let expected = [
        "a.test.ts: own undefined=passed",
        "a.test.ts: root undefined=passed",
        "x.test.ts: root undefined=passed",
    ];
    check(&p, 0, &expected);
}

/// `b` is excluded in one project only, and `root` and `dir` are the folders of the others.
#[test]
fn a_file_runs_in_each_project_that_selects_it() {
    let config = "export default { test: { projects: [
  { test: { name: 'all', include: ['*.test.ts'] } },
  { test: { name: 'some', include: ['*.test.ts'], exclude: ['b.test.ts'] } },
  { root: './pk/x', test: { name: 'x' } },
  { test: { name: 'y', dir: './pk/y' } },
] } }\n";
    let files = [
        ("a.test.ts", PASSES),
        ("b.test.ts", PASSES),
        ("pk/x/x.test.ts", PASSES),
        ("pk/y/y.test.ts", PASSES),
        ("pk/z/z.test.ts", PASSES),
    ];
    let p = project("files", config, &files);
    let expected = ["a", "a", "b", "x", "y"].map(|name| format!("{name}.test.ts: a=passed"));
    check(&p, 0, &expected.each_ref().map(String::as_str));
}

#[test]
fn projects_are_folders_and_the_values_of_code_too() {
    let config = "export default { test: { projects: ['pk/*', ...['z'].map((name) => (
  { test: { name, include: ['a.test.ts'] } }))] } }\n";
    let own = "export default { test: { name: 'x', include: ['*.test.ts'] } }\n";
    let files = [
        ("a.test.ts", PASSES),
        ("b.test.ts", PASSES),
        ("pk/x/x.test.ts", PASSES),
        ("pk/x/vitest.config.ts", own),
        ("pk/y/y.test.ts", PASSES),
        ("pk/y/package.json", "{ \"name\": \"y\" }\n"),
    ];
    let p = project("folders", config, &files);
    let expected = [
        "a.test.ts: a=passed",
        "x.test.ts: a=passed",
        "y.test.ts: a=passed",
    ];
    check(&p, 0, &expected);
}

/// A project adds its setup files to those of the config, unless `extends` is `false`.
#[test]
fn a_file_has_the_options_of_the_project_it_runs_in() {
    let config = "export default { test: { setupFiles: ['./root.ts'], projects: [
  { test: { name: 'x', env: { NAME: 'x' }, setupFiles: ['./x.ts'], environment: 'jsdom' } },
  { test: { name: 'y', env: { NAME: 'y' } } },
  { extends: false, test: { name: 'z', setupFiles: ['./x.ts'] } },
] } }\n";
    let (root, x) = (seen_by("root"), seen_by("x"));
    let files = [("a.test.ts", SEEN), ("root.ts", &root), ("x.ts", &x)];
    let p = project("options", config, &files);
    let expected = [
        "a.test.ts: root x x object=passed",
        "a.test.ts: root y undefined=passed",
        "a.test.ts: x  undefined=passed",
    ];
    check(&p, 0, &expected);
}

#[test]
fn a_test_fails_or_passes_by_the_options_of_its_project() {
    let source = "import { expect, it } from 'vitest'
let runs = 0
it('a', async () => { await new Promise((done) => setTimeout(done, 100)); expect(++runs).toBe(2) })\n";
    let config = "export default { test: { include: ['a.test.ts'], retry: 1, projects: [
  { test: { name: 'retry' } },
  { test: { name: 'once', retry: 0 } },
  { test: { name: 'slow', testTimeout: 20 } },
] } }\n";
    let p = project("outcomes", config, &[("a.test.ts", source)]);
    let expected = ["failed", "failed", "passed"].map(|status| format!("a.test.ts: a={status}"));
    check(&p, 1, &expected.each_ref().map(String::as_str));
}

#[test]
fn an_alias_leads_to_the_module_of_the_project() {
    let config = "import { fileURLToPath } from 'node:url'
const own = (name) => ({
  resolve: { alias: { lib: fileURLToPath(new URL(`./${name}.ts`, import.meta.url)) } }, test: { name } })
export default { test: { projects: [own('x'), own('y')] } }\n";
    let test = "import { it } from 'vitest'
import { name } from 'lib'
import { inner } from './shared'
it(name + inner, () => {})\n";
    let files = [
        ("a.test.ts", test),
        ("shared.ts", "export { name as inner } from 'lib'\n"),
        ("x.ts", "export const name = 'x'\n"),
        ("y.ts", "export const name = 'y'\n"),
    ];
    let p = project("aliases", config, &files);
    check(&p, 0, &["a.test.ts: xx=passed", "a.test.ts: yy=passed"]);
}

#[test]
fn projects_do_not_share_an_isolate() {
    let config = "export default { test: { isolate: false, setupFiles: ['./x.ts'], projects: [
  { test: { name: 'x', environment: 'jsdom' } }, { test: { name: 'y', globals: false } }] } }\n";
    let x = seen_by("x");
    let files = [("a.test.ts", SEEN), ("x.ts", &x)];
    let p = project("isolates", config, &files);
    let expected = [
        "a.test.ts: x  object=passed",
        "a.test.ts: x  undefined=passed",
    ];
    check(&p, 0, &expected);
}

/// That of the config runs once, and that of a project without files does not run.
#[test]
fn each_global_setup_runs_once() {
    let setup = |name: &str| {
        format!("import {{ appendFileSync }} from 'node:fs'
export default ({{ provide }}) => {{ appendFileSync('log.txt', '{name}+'); provide('from', '{name}'); return () => appendFileSync('log.txt', '{name}-') }}\n")
    };
    let config = "export default { test: { globalSetup: ['./g.ts'], projects: [
  { test: { name: 'one' } },
  { test: { name: 'two', globalSetup: ['./x.ts'] } },
  { test: { name: 'none', include: ['none.ts'], globalSetup: ['./y.ts'] } },
] } }\n";
    let test = "import { inject, it } from 'vitest'\nit(inject('from'), () => {})\n";
    let [g, x, y] = ["g", "x", "y"].map(setup);
    let files = [
        ("a.test.ts", test),
        ("g.ts", &g),
        ("x.ts", &x),
        ("y.ts", &y),
    ];
    let p = project("setup", config, &files);
    for mode in MODES {
        p.file("log.txt", "");
        let expected = ["a.test.ts: g=passed", "a.test.ts: x=passed"].map(String::from);
        assert_eq!(outcome(&p, mode), (0, expected.to_vec()), "{mode}");
        let log = std::fs::read_to_string(p.dir.join("log.txt")).unwrap();
        assert_eq!(log, "x+g+g-x-", "{mode}");
    }
}

#[test]
fn projects_that_vitest_refuses_stop_the_run() {
    let one = "{ test: { name: 'one', include: ['one.test.ts'] } }";
    for (name, projects, message) in [
        (
            "twice",
            format!("{one}, {one}"),
            "Project name \"one\" is not unique",
        ),
        ("none", String::new(), "No projects were found"),
    ] {
        let config = format!("export default {{ test: {{ projects: [{projects}] }} }}");
        let p = project(name, &config, &[("one.test.ts", PASSES)]);
        for mode in MODES {
            let run = run(&p, mode, &[]);
            assert_eq!(run.code, Some(1), "{name} {mode} {}", run.all());
            assert!(run.all().contains(message), "{name} {mode} {}", run.all());
        }
    }
}

#[test]
fn the_reports_name_the_project() {
    let config = "export default { test: { projects: [
  { test: { name: 'x' } }, { test: { name: 'y', environment: 'jsdom' } }] } }\n";
    let test = "import { expect, it } from 'vitest'
it('a', () => expect(typeof document).toBe('object'))\n";
    let p = project("names", config, &[("a.test.ts", test)]);
    let env = [("TURBO_LEGACY_REPORTER", "0"), ("NO_COLOR", "1")];
    let run = turbo_test(&p.dir, &["--reporter", "verbose"], &env);
    assert_eq!(run.code, Some(1), "{}", run.all());
    for line in [
        " × |x| a.test.ts > a ",
        " ✓ |y| a.test.ts > a ",
        " FAIL  |x| a.test.ts > a",
    ] {
        assert!(run.all().contains(line), "{line}: {}", run.all());
    }
}

#[test]
fn a_run_without_files_shows_the_patterns_of_each_project() {
    let config = "export default { test: { projects: [
  { test: { name: 'x', include: ['x.*'] } }, { test: { name: 'y', exclude: ['z'] } }] } }\n";
    let p = project("no-files", config, &[]);
    let run = run(&p, "TURBO_PLAIN", &["zzz"]);
    assert_eq!(run.code, Some(1), "{}", run.all());
    let shown = "filter: zzz

|x|\u{20}

include: x.*
exclude:  **/node_modules/**, **/.git/**

|y|\u{20}

include: **/*.{test,spec}.?(c|m)[jt]s?(x)
exclude:  z
";
    assert!(run.all().contains(shown), "{}", run.all());
}

#[test]
fn globals_false_is_an_option_of_each_kind_of_project() {
    let config = "export default { test: { projects: [
  () => ({ test: { name: 'function', include: ['a.test.ts'], globals: false } }), './pk/*'] } }\n";
    let own = |globals: bool| format!("export default {{ test: {{ globals: {globals} }} }}\n");
    let test = "import { it as own } from 'vitest'\nown(typeof globalThis.it, () => {})\n";
    let (off, on) = (own(false), own(true));
    let files = [
        ("a.test.ts", test),
        ("pk/x/x.test.ts", test),
        ("pk/x/vitest.config.ts", &off),
        ("pk/y/y.test.ts", test),
        ("pk/y/vitest.config.ts", &on),
    ];
    let p = project("globals", config, &files);
    let expected = [
        "a.test.ts: undefined=passed",
        "x.test.ts: undefined=passed",
        "y.test.ts: function=passed",
    ];
    check(&p, 0, &expected);
}
