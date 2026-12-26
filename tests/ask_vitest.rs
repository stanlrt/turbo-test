//! A config that is not a literal: the project's own Vitest reads it, and the run has the files, the
//! tests and the options that Vitest has. The expected results are those of Vitest 5.1.2.
#![cfg(unix)]

mod common;
use common::{json_report, repo_root, turbo_test, Project, Run};
use serde_json::Value;

const PASSES: &str = "import { it } from 'vitest'\nit('x', () => {})\n";
const TAGGED: &str = "import { it } from 'vitest'
it('tagged', { tags: ['a'] }, () => {})
it('plain', () => {})
";
const HELPERS: &str = "import { configDefaults, defineConfig, mergeConfig } from 'vitest/config'\n";

/// A project without Vitest.
fn bare(name: &str, config: &str, files: &[(&str, &str)]) -> Project {
    let p = Project::new(&format!("ask-{name}"));
    p.file("package.json", "{ \"type\": \"module\" }\n");
    p.file("vitest.config.ts", config);
    for (path, source) in files {
        p.file(path, source);
    }
    p
}

fn project(name: &str, config: &str, files: &[(&str, &str)]) -> Project {
    let p = bare(name, config, files);
    let modules = p.dir.join("node_modules");
    std::os::unix::fs::symlink(repo_root().join("node_modules"), modules).unwrap();
    p
}

fn run(p: &Project, flags: &[&str], env: &[(&str, &str)]) -> Run {
    let args = [&["--reporter", "json"], flags].concat();
    turbo_test(&p.dir, &args, env)
}

/// The files of the run.
fn files(p: &Project, run: &Run) -> Vec<String> {
    let report = json_report(run);
    let files = report["testResults"].as_array().unwrap().iter();
    let root = p.dir.canonicalize().unwrap();
    let name = |file: &Value| {
        let path = std::path::Path::new(file["name"].as_str().unwrap());
        let path = path.canonicalize().unwrap();
        path.strip_prefix(&root).unwrap().display().to_string()
    };
    let mut files: Vec<String> = files.map(name).collect();
    files.sort();
    files
}

/// The names of the tests that passed.
fn passed(run: &Run) -> Vec<String> {
    let report = json_report(run);
    let files = report["testResults"].as_array().unwrap().iter();
    let tests = files.flat_map(|file| file["assertionResults"].as_array().unwrap());
    let passed = tests.filter(|test| test["status"] == "passed");
    passed
        .map(|test| test["title"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn the_files_are_those_of_vitest() {
    let base = "export default { test: { include: ['src/**/*.test.ts'] } }\n";
    let helper = "import { defineConfig } from 'vitest/config'
export const pass = (config: any) => config
export const wrap = (options: any) => defineConfig({ test: { exclude: ['src/**', '**/node_modules/**'], ...options } })
export const curry = (mode: string) => (config: any) => mode === 'e2e' ? {} : config
export const second = (_: any, config: any) => config
";
    let tree = [
        ("a.test.ts", PASSES),
        ("src/b.test.ts", PASSES),
        ("tests/c.test.ts", PASSES),
        ("e2e/d.ts", PASSES),
        ("base.ts", base),
        ("helper.ts", helper),
    ];
    let cases: &[(&str, &str, &[&str])] = &[
        (
            "function",
            "HELPERS;export default defineConfig(({ mode }) => ({ test: { include: mode === 'e2e' ? ['e2e/*.ts'] : ['src/**/*.test.ts'] } }))",
            &["src/b.test.ts"],
        ),
        (
            "returns",
            "HELPERS;export default defineConfig(({ mode }) => { if (mode === 'e2e') return { test: { include: ['e2e/*.ts'] } }; return { test: { include: ['tests/**'] } } })",
            &["tests/c.test.ts"],
        ),
        (
            "async",
            "HELPERS;export default defineConfig(async () => ({ test: { include: await Promise.resolve(['tests/**']) } }))",
            &["tests/c.test.ts"],
        ),
        (
            "unset",
            "export default { test: { include: process.env.NOPE ? ['e2e/*.ts'] : ['src/**/*.test.ts'] } }",
            &["src/b.test.ts"],
        ),
        (
            "merge",
            "HELPERS;import base from './base'\nexport default mergeConfig(base, defineConfig({ test: { include: ['tests/**'] } }))",
            &["src/b.test.ts", "tests/c.test.ts"],
        ),
        (
            "spread",
            "import base from './base'\nexport default { ...base, test: { ...base.test, environment: 'node' } }",
            &["src/b.test.ts"],
        ),
        (
            "condition",
            "export default { test: { include: ['src/**/*.test.ts'], ...(process.env.NOPE ? {} : { include: ['tests/**'] }) } }",
            &["tests/c.test.ts"],
        ),
        (
            "concat",
            "HELPERS;export default { test: { exclude: configDefaults.exclude.concat(['src/**']) } }",
            &["a.test.ts", "tests/c.test.ts"],
        ),
        (
            "changed",
            "const include = ['src/**/*.test.ts']\ninclude.push('tests/**')\nexport default { test: { include } }",
            &["src/b.test.ts", "tests/c.test.ts"],
        ),
        (
            "later",
            "const config: any = { test: {} }\nconfig.test.include = ['src/**/*.test.ts']\nexport default config",
            &["src/b.test.ts"],
        ),
        (
            "mapped",
            "export default { test: { include: ['src', 'tests'].map((dir) => `${dir}/**/*.test.ts`) } }",
            &["src/b.test.ts", "tests/c.test.ts"],
        ),
        (
            "passed",
            "import { pass } from './helper'\nexport default pass({ test: { include: ['src/**/*.test.ts'] } })",
            &["src/b.test.ts"],
        ),
        (
            "wrapped",
            "import { wrap } from './helper'\nexport default wrap({ include: ['**/*.test.ts'] })",
            &["a.test.ts", "tests/c.test.ts"],
        ),
        (
            "curried",
            "import { curry } from './helper'\nexport default curry('e2e')({ test: { include: ['src/**/*.test.ts'] } })",
            &["a.test.ts", "src/b.test.ts", "tests/c.test.ts"],
        ),
        (
            "second",
            "import { second } from './helper'\nexport default second({ test: { include: ['e2e/*.ts'] } }, { test: { include: ['tests/**'] } })",
            &["tests/c.test.ts"],
        ),
        (
            "repeated",
            "export default { test: { include: ['e2e/*.ts'], include: ['src/**/*.test.ts'] } }",
            &["src/b.test.ts"],
        ),
        (
            "root",
            "export default { root: './src', test: { include: ['**/*.test.ts'] } }",
            &["src/b.test.ts"],
        ),
        (
            "dir",
            "import { fileURLToPath } from 'node:url'\nexport default { test: { dir: fileURLToPath(new URL('./tests', import.meta.url)) } }",
            &["tests/c.test.ts"],
        ),
    ];
    for (name, config, expected) in cases {
        let p = project(name, &config.replace("HELPERS;", HELPERS), &tree);
        let run = run(&p, &[], &[]);
        assert_eq!(files(&p, &run), *expected, "{name}: {}", run.all());
        assert_eq!(run.code, Some(0), "{name}: {}", run.all());
    }
}

#[test]
fn the_tags_are_those_of_vitest() {
    const TAGS: &str = "{ test: { tags: [{ name: 'a' }, { name: 'smoke' }] } }";
    const SMOKE: &str =
        "{ test: { tags: [{ name: 'a' }, { name: 'smoke' }], tagsFilter: ['smoke'] } }";
    let cases: &[(&str, &str, &[&str])] = &[
        (
            "undefined",
            "export default { test: { tags: undefined, tagsFilter: undefined, strictTags: false } }",
            &["tagged", "plain"],
        ),
        (
            "mode",
            "HELPERS;export default defineConfig(({ mode }) => { if (mode !== 'smoke') return {}; return SMOKE })",
            &[],
        ),
        (
            "known",
            "HELPERS;export default defineConfig(({ mode }) => mode === 'smoke' ? SMOKE : TAGS)",
            &["tagged", "plain"],
        ),
        (
            "and",
            "export default { test: { ...TAGS.test, ...(process.env.NOPE && { tagsFilter: ['smoke'] }) } }",
            &["tagged", "plain"],
        ),
        (
            "ternary",
            "export default { test: { tags: [{ name: 'a' }], ...(process.env.NOPE ? { tags: [] } : {}) } }",
            &["tagged", "plain"],
        ),
        (
            "var",
            "for (const m of [] as any[]) { var extra: any = SMOKE.test }\nexport default { test: { ...TAGS.test, ...extra } }",
            &["tagged", "plain"],
        ),
        (
            "deleted",
            "const config: any = SMOKE\ndelete config.test.tagsFilter\nexport default config",
            &["tagged", "plain"],
        ),
        (
            "alias",
            "const config: any = TAGS\nconst test = config.test\ntest.tagsFilter = ['a']\nexport default config",
            &["tagged"],
        ),
        (
            "key",
            "const key = 'tagsFilter'\nexport default { test: { ...TAGS.test, [key]: ['a'] } }",
            &["tagged"],
        ),
        (
            "generator",
            "const more = function* () { return SMOKE.test }\nexport default { test: { ...TAGS.test, ...more() } }",
            &["tagged", "plain"],
        ),
        (
            "strict",
            "export default { test: { strictTags: !process.env.NOPE } }",
            &[],
        ),
        (
            "loose",
            "export default { test: { strictTags: !!process.env.NOPE } }",
            &["tagged", "plain"],
        ),
        (
            "skipped",
            "export default { test: { tags: [{ name: 'a', skip: !process.env.NOPE }] } }",
            &["plain"],
        ),
    ];
    for (name, config, expected) in cases {
        let config = config.replace("HELPERS;", HELPERS);
        let config = config.replace("SMOKE", SMOKE).replace("TAGS", TAGS);
        let p = project(&format!("tags-{name}"), &config, &[("a.test.ts", TAGGED)]);
        let run = run(&p, &[], &[]);
        assert_eq!(passed(&run), *expected, "{name}: {}", run.all());
    }
}

/// A missing Node: Vitest cannot be asked.
const NO_NODE: (&str, &str) = ("TURBO_NODE", "/missing/node");

#[test]
fn a_literal_config_does_not_start_vitest() {
    let config = "import { resolve } from 'node:path'
import { configDefaults, defineConfig } from 'vitest/config'
const timeout = 1000
export default defineConfig({
  plugins: [((options: any) => ({ name: 'p', options }))({ include: ['x'] })],
  resolve: { alias: { '@': resolve(__dirname, 'src') } },
  test: {
    include: ['**/*.test.ts'],
    exclude: [...configDefaults.exclude, 'dist/**'],
    dir: resolve(__dirname, 'src'),
    testTimeout: timeout,
  },
})
";
    let tree = [("a.test.ts", PASSES), ("src/b.test.ts", PASSES)];
    let p = project("literal", config, &tree);
    let literal = run(&p, &[], &[NO_NODE]);
    assert_eq!(files(&p, &literal), ["src/b.test.ts"], "{}", literal.all());
    assert!(!literal.all().contains("turbo-test:"), "{}", literal.all());
    p.file(
        "vitest.config.ts",
        &config.replace("'dist/**'", "'dist/' + '**'"),
    );
    let asked = run(&p, &[], &[NO_NODE]);
    assert_eq!(asked.code, Some(1), "{}", asked.all());
}

#[test]
fn without_vitest_a_setting_that_could_hide_tests_stops_the_run() {
    for (option, setting, flags) in [
        ("include: ['*.test.ts'].concat()", "include", &[][..]),
        (
            "allowOnly: !process.env.NOPE",
            "allowOnly",
            &["--allowOnly"][..],
        ),
        (
            "strictTags: !process.env.NOPE",
            "strictTags",
            &["--strictTags"][..],
        ),
        (
            "tags: [{ name: 'a' }], tagsFilter: [].concat()",
            "tagsFilter",
            &["--tagsFilter=!a"][..],
        ),
        (
            "tags: [{ name: 'a', skip: !process.env.NOPE }]",
            "tags",
            &[][..],
        ),
        ("projects: ['packages/*']", "projects", &[][..]),
        (
            "coverage: { thresholds: { lines: +90 } }",
            "coverage.thresholds",
            &["--no-coverage"][..],
        ),
    ] {
        let config = format!("export default {{ test: {{ {option} }} }}\n");
        let p = bare(
            &format!("stop-{setting}"),
            &config,
            &[("a.test.ts", PASSES)],
        );
        let stopped = run(&p, &[], &[]);
        assert_eq!(stopped.code, Some(1), "{setting}: {}", stopped.all());
        let what = format!("cannot read test.{setting} from the config, so tests or failures could be missed: vitest.config.ts:1:");
        assert!(stopped.all().contains(&what), "{}", stopped.all());
        let [flag, ..] = flags else { continue };
        let name = flag.split('=').next().unwrap();
        assert!(stopped.all().contains(name), "{}", stopped.all());
        let replaced = run(&p, flags, &[]);
        assert_eq!(replaced.code, Some(0), "{setting}: {}", replaced.all());
        assert_eq!(passed(&replaced), ["x"], "{setting}");
    }
}

#[test]
fn without_vitest_another_setting_is_named_at_the_end() {
    let config = "const token = () => 'secret'.slice(1)
export default { test: { testTimeout: 5 * 1000, env: { TOKEN: token() }, globals: true } }\n";
    let test = "it(String(process.env.TOKEN), () => {})\n";
    let p = bare("note", config, &[("a.test.ts", test)]);
    let run = run(&p, &[], &[]);
    assert_eq!(run.code, Some(0), "{}", run.all());
    assert_eq!(passed(&run), ["undefined"], "{}", run.all());
    let note = "warning: cannot read test.testTimeout, test.env from the config, so the tests can run without: vitest.config.ts:2:";
    assert_eq!(run.all().matches(note).count(), 1, "{}", run.all());
}

/// Options that `TURBO_VITE_HOST=1` refuses, in a config that Vitest is asked for.
#[test]
fn what_the_vite_mode_refuses_does_not_stop_the_run() {
    let inline = |own: &str| {
        format!(
            "export default {{ test: {{ projects: [
  {{ test: {{ name: 'one', include: ['a.test.ts'], {own} }} }},
  {{ test: {{ name: 'two', include: ['b.test.ts'] }} }}] }} }}\n"
        )
    };
    let cases = [
        ("alias", "export default { resolve: { alias: [{ find: /^lib-(.*)$/, replacement: 'x/$1' }] }, test: { testTimeout: 5 * 1000 } }\n".to_string()),
        ("projects", inline("environment: 'node'")),
        ("timeouts", inline("testTimeout: 1000")),
    ];
    for (name, config) in cases {
        let tree = [("a.test.ts", PASSES), ("b.test.ts", PASSES)];
        let p = project(&format!("refused-{name}"), &config, &tree);
        let run = run(&p, &[], &[]);
        assert_eq!(
            files(&p, &run),
            ["a.test.ts", "b.test.ts"],
            "{name}: {}",
            run.all()
        );
        assert_eq!(run.code, Some(0), "{name}: {}", run.all());
    }
}

/// The config of an app beside that of Jest: Vitest, which is not there, is asked only when the config
/// has something about tests.
#[test]
fn a_project_of_jest_goes_on() {
    let test = "test('x', () => { expect(typeof jest.fn).toBe('function') })\n";
    let p = Project::new("ask-jest");
    p.file("package.json", "{}\n");
    p.file("jest.config.js", "module.exports = { clearMocks: true }\n");
    p.file("a.test.js", test);
    for (config, is_asked) in [
        ("export default () => ({ plugins: [] })\n", false),
        (
            "export default () => ({ plugins: [], test: { globals: true } })\n",
            true,
        ),
    ] {
        p.file("vite.config.ts", config);
        let run = run(&p, &[], &[NO_NODE]);
        assert_eq!(files(&p, &run), ["a.test.js"], "{}", run.all());
        assert_eq!(run.code, Some(0), "{}", run.all());
        let is_told = run.all().contains("cannot start the Vite host");
        assert_eq!(is_told, is_asked, "{}", run.all());
    }
    let p = project(
        "beside-jest",
        "",
        &[("a.test.js", test), ("b.test.js", test)],
    );
    std::fs::remove_file(p.dir.join("vitest.config.ts")).unwrap();
    p.file("jest.config.js", "module.exports = {}\n");
    let config = "export default () => ({ test: { include: ['b.*'] } })\n";
    p.file("vite.config.ts", config);
    let run = run(&p, &[], &[]);
    assert_eq!(files(&p, &run), ["b.test.js"], "{}", run.all());
}

/// `vite.config.ts` has the word `test` and no tests: nothing of what Vitest says about it counts.
#[test]
fn the_config_of_an_app_changes_nothing_for_jest() {
    let app = "process.env.LEAK = '1'
export default ({ mode }) => ({ root: './src', define: { T: mode === 'test' } })\n";
    let jest = "module.exports = { testEnvironment: 'jsdom', setupFilesAfterEnv: ['<rootDir>/setup.js'], testTimeout: 100 }\n";
    let test = "test('x', () => {
  expect([typeof document, globalThis.ready, process.env.LEAK]).toEqual(['object', 1, undefined])
})
test('slow', async () => { await new Promise((done) => setTimeout(done, 400)) })\n";
    let p = project("app", "", &[("a.test.js", test), ("src/b.test.js", test)]);
    std::fs::remove_file(p.dir.join("vitest.config.ts")).unwrap();
    p.file("package.json", "{}\n");
    p.file("vite.config.ts", app);
    p.file("jest.config.js", jest);
    p.file("setup.js", "globalThis.ready = 1\n");
    let run = run(&p, &[], &[]);
    assert_eq!(
        files(&p, &run),
        ["a.test.js", "src/b.test.js"],
        "{}",
        run.all()
    );
    assert_eq!(passed(&run), ["x", "x"], "{}", run.all());
}

#[test]
fn a_retry_that_could_hide_a_failure_stops_the_run() {
    let config = |retry: &str| format!("export default () => ({{ test: {{ retry: {retry} }} }})\n");
    let p = project(
        "retry",
        &config("{ count: 1, condition: /x/ }"),
        &[("a.test.ts", PASSES)],
    );
    let stopped = run(&p, &[], &[]);
    assert_eq!(stopped.code, Some(1), "{}", stopped.all());
    let message = "no delay and no condition for test.retry";
    assert!(stopped.all().contains(message), "{}", stopped.all());
    p.file("vitest.config.ts", &config("{ count: 1, delay: 5 }"));
    let told = run(&p, &[], &[]);
    assert_eq!(told.code, Some(0), "{}", told.all());
    assert!(told.all().contains(message), "{}", told.all());
}

#[test]
fn a_plugin_of_the_config_and_a_workspace_file_are_asked_about() {
    let hook = "export default { plugins: [{ name: 'p', config: () => ({ test: { include: ['b.*'] } }) }], test: {} }\n";
    let tree = [("a.test.ts", PASSES), ("b.test.ts", PASSES)];
    let p = project("hook", hook, &tree);
    let own = run(&p, &[], &[]);
    assert_eq!(files(&p, &own), ["b.test.ts"], "{}", own.all());
    let p = project("workspace", "export default { test: {} }\n", &tree);
    let literal = run(&p, &[], &[NO_NODE]);
    assert_eq!(literal.code, Some(0), "{}", literal.all());
    p.file("vitest.workspace.ts", "export default []\n");
    let asked = run(&p, &[], &[NO_NODE]);
    let place = "cannot read test.projects from the config, so tests or failures could be missed: vitest.workspace.ts";
    assert!(asked.all().contains(place), "{}", asked.all());
}

#[test]
fn a_config_reads_the_command_line_of_vitest() {
    let config = "const [, program, command, ...flags] = process.argv
const include = program.endsWith('vitest.mjs') && command === 'run' && flags.includes('--no-coverage') ? ['a.*'] : ['b.*']
export default { test: { include } }\n";
    let tree = [("a.test.ts", PASSES), ("b.test.ts", PASSES)];
    let p = project("argv", config, &tree);
    for flags in [&["--no-coverage"][..], &["run", "--no-coverage"]] {
        let args = [flags, &["--reporter", "json"]].concat();
        let run = turbo_test(&p.dir, &args, &[]);
        assert_eq!(files(&p, &run), ["a.test.ts"], "{flags:?}: {}", run.all());
    }
}

/// The host's folders that are left.
fn left(p: &Project) -> Vec<String> {
    let entries = std::fs::read_dir(p.dir.join(".tt-cache"));
    let entries = entries.into_iter().flatten().flatten();
    let names = entries.map(|it| it.file_name().to_string_lossy().into_owned());
    names
        .filter(|name| name.starts_with("vite-host-"))
        .collect()
}

#[test]
fn nothing_of_the_host_is_left() {
    let include =
        |glob: &str| format!("export default () => ({{ test: {{ include: ['{glob}'] }} }})\n");
    let failing = "import { it } from 'vitest'\nit('x', () => { throw new Error('x') })\n";
    for (name, config, flags, code) in [
        ("none", include("none"), &[][..], 1),
        (
            "fails",
            "throw new Error('no config')\n".to_string(),
            &[],
            1,
        ),
        ("bail", include("*.test.ts"), &["--bail", "1"], 1),
        ("root", include("x"), &["--root", "missing"], 1),
        ("flag", include("*.test.ts"), &["--exclude", "x"], 1),
    ] {
        let tree = [("a.test.ts", failing), ("b.test.ts", failing)];
        let p = project(&format!("left-{name}"), &config, &tree);
        let run = run(&p, flags, &[]);
        assert_eq!(run.code, Some(code), "{name}: {}", run.all());
        assert_eq!(left(&p), [""; 0], "{name}: {}", run.all());
    }
}

/// The config never comes to an end, and the runner is killed.
#[test]
#[cfg(target_os = "linux")]
fn the_host_ends_with_the_runner() {
    for (name, code) in [
        ("loops", "while (true) {}"),
        (
            "waits",
            "await new Promise(() => setInterval(() => {}, 1000))",
        ),
    ] {
        let config = format!(
            "import {{ writeFileSync }} from 'node:fs'
writeFileSync('pid', String(process.pid))\n{code}\nexport default () => ({{}})\n"
        );
        let p = project(&format!("killed-{name}"), &config, &[("a.test.ts", PASSES)]);
        let exe = env!("CARGO_BIN_EXE_turbo-test");
        let mut command = common::command(exe, &p.dir, &[], &[], &[]);
        let quiet = command
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        let mut runner = quiet.spawn().unwrap();
        let until = |what: &str, is_done: &dyn Fn() -> bool| {
            let start = std::time::Instant::now();
            while !is_done() {
                assert!(start.elapsed().as_secs() < 20, "{name}: {what}");
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        };
        let pid = || std::fs::read_to_string(p.dir.join("pid")).unwrap_or_default();
        until("the config runs", &|| !pid().is_empty());
        runner.kill().unwrap();
        runner.wait().unwrap();
        let host = std::path::Path::new("/proc").join(pid());
        until("the host ends", &|| !host.exists());
    }
}

/// It runs until the timer of the config has failed.
const WAITS: &str = "import { existsSync, writeFileSync } from 'node:fs'
import { it } from 'vitest'
it('x', () => {
  writeFileSync('started', '')
  const start = performance.now()
  while (!existsSync('failed') && performance.now() - start < 5000);
})\n";

/// It is shown, and the tests go on.
#[test]
fn an_error_of_the_config_while_the_tests_run_fails_the_run() {
    for failure in [
        "throw new Error('not caught')",
        "Promise.reject(new Error('not caught'))",
    ] {
        let config = format!(
            "import {{ existsSync, writeFileSync }} from 'node:fs'
const waits = setInterval(() => {{
  if (!existsSync('started')) return
  clearInterval(waits)
  writeFileSync('failed', '')
  {failure}
}}, 10)
export default () => ({{}})\n"
        );
        for env in [
            &[][..],
            &[("TURBO_VITE_HOST", "1")],
            &[("TURBO_VITE_MODULES", "1")],
        ] {
            let p = project("uncaught", &config, &[("a.test.ts", WAITS)]);
            let run = run(&p, &[], env);
            assert_eq!(passed(&run), ["x"], "{env:?}: {}", run.all());
            assert_eq!(run.code, Some(1), "{env:?}: {}", run.all());
            assert!(run.all().contains("not caught"), "{env:?}: {}", run.all());
        }
    }
}

/// Vitest leaves an exception to the handler that a config sets.
#[test]
fn an_error_that_a_handler_of_the_config_takes_does_not_fail_the_run() {
    let later = "const waits = setInterval(() => {
  if (!existsSync('started')) return
  clearInterval(waits)
  writeFileSync('failed', '')
  throw new Error('taken')
}, 10)";
    // while the config loads, too
    let early = "setTimeout(() => { writeFileSync('failed', ''); throw new Error('taken') }, 0)
await new Promise((done) => setTimeout(done, 50))";
    for (handler, failure) in [("on", later), ("once", later), ("on", early)] {
        let config = format!(
            "import {{ existsSync, writeFileSync }} from 'node:fs'
process.{handler}('uncaughtException', () => {{}})
{failure}
export default () => ({{}})\n"
        );
        for env in [
            &[][..],
            &[("TURBO_VITE_HOST", "1")],
            &[("TURBO_VITE_MODULES", "1")],
        ] {
            let p = project("taken", &config, &[("a.test.ts", WAITS)]);
            let run = run(&p, &[], env);
            assert_eq!(run.code, Some(0), "{handler} {env:?}: {}", run.all());
        }
    }
}

/// A run that is large enough for several processes that transform. Each of them runs the config.
fn run_with_many_files(config: &str) -> Run {
    let test = "import { it } from 'vitest'
it('x', () => {
  const start = performance.now()
  while (performance.now() - start < 200);
})\n";
    let names: Vec<String> = (0..40).map(|n| format!("f{n}.test.ts")).collect();
    let files: Vec<(&str, &str)> = names.iter().map(|name| (name.as_str(), test)).collect();
    let p = project("lock", config, &files);
    let env = [("TURBO_VITE_MODULES", "1"), ("TURBO_JOBS", "4")];
    run(&p, &[], &env)
}

/// What the first process holds is taken in the others. Vitest has one process and sees no error.
#[test]
fn a_lock_file_of_the_config_does_not_fail_a_run_with_many_files() {
    for lock in [
        "openSync('lock', 'wx')",
        "promises.writeFile('lock', '', { flag: 'wx' })",
    ] {
        let config = format!(
            "import {{ openSync, promises, rmSync }} from 'node:fs'
setTimeout(() => {lock}, 300)
process.on('exit', () => rmSync('lock', {{ force: true }}))
export default () => ({{}})\n"
        );
        let run = run_with_many_files(&config);
        assert_eq!(run.code, Some(0), "{lock}: {}", run.all());
    }
}

/// A plugin can take a port or a folder when it first needs it, once in each process. What it takes for
/// each file fails in Vitest too.
#[test]
fn a_plugin_hook_that_takes_the_same_folder_again_fails_a_run_with_many_files() {
    for make in ["mkdirSync('made')", "promises.mkdir('made')"] {
        for (limit, code) in [("1", 0), ("Infinity", 1)] {
            let config = format!(
                "import {{ mkdirSync, promises }} from 'node:fs'
let left = {limit}
try {{ mkdirSync('made'); left = 0 }} catch {{}}
const plugin = {{
  name: 'makes-a-folder',
  transform(_, id) {{ if (/f\\d+.test/.test(id) && left-- > 0) setTimeout(() => {make}, 1) }},
}}
export default () => ({{ plugins: [plugin] }})\n"
            );
            let run = run_with_many_files(&config);
            assert_eq!(run.code, Some(code), "{limit} {make}: {}", run.all());
        }
    }
}

/// The handler of a config takes what fails beside it, not that the config itself cannot be loaded.
#[test]
fn a_config_that_fails_ends_the_run_also_when_it_has_a_handler() {
    let plugin = "export default () => ({ plugins: [{ name: 'p', config() { throw new Error('no config') } }] })";
    for failure in ["throw new Error('no config')", plugin] {
        // (a run that hangs ends too, without the message)
        let config = format!(
            "process.on('uncaughtException', () => {{}})
setTimeout(() => process.exit(0), 10000).unref()
{failure}\n"
        );
        for env in [
            &[][..],
            &[("TURBO_VITE_HOST", "1")],
            &[("TURBO_VITE_MODULES", "1")],
        ] {
            let p = project("fails", &config, &[("a.test.ts", WAITS)]);
            let run = run(&p, &[], env);
            assert_eq!(run.code, Some(1), "{failure} {env:?}: {}", run.all());
            assert!(run.all().contains("no config"), "{env:?}: {}", run.all());
        }
    }
}
