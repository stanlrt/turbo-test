//! What Vitest's jsdom environment has beside the window: the global `jsdom`, and jsdom's animation
//! frames. Vitest itself is the control.
#![cfg(unix)]
mod common;
mod modes;
use common::{json_report, turbo_test, Project};

const NONE: &str = "import { expect, it } from 'vitest';
it('has no jsdom', () => { expect(typeof jsdom).toBe('undefined'); expect('jsdom' in globalThis).toBe(false); });
";

/// `a` and `d` are jsdom's files; the files between them have another environment.
fn project(isolate: bool) -> Project {
    let config = format!(
        "export default {{ test: {{ environment: 'jsdom', isolate: {isolate}, fileParallelism: false }} }};\n"
    );
    let page = include_str!("data/jsdom-global/page.test.js");
    let pragma = format!("// @vitest-environment jsdom\n{page}");
    let [happy, node] =
        ["happy-dom", "node"].map(|name| format!("// @vitest-environment {name}\n{NONE}"));
    let files = [
        ("package.json", r#"{"name":"jsdom-global","type":"module"}"#),
        ("vitest.config.mjs", &config),
        ("a.test.js", page),
        ("b.test.js", &happy),
        ("c.test.js", &node),
        ("d.test.js", &pragma),
    ];
    modes::project("jsdom-global", &files)
}

/// Real Vitest, with the repo's jsdom, passes `files` of the project.
fn vitest_passes(p: &Project, files: &[&str]) {
    let output = std::process::Command::new("node")
        .args([&["node_modules/vitest/vitest.mjs", "run"], files].concat())
        .current_dir(&p.dir)
        .output()
        .expect("Node is required as the control");
    let shown = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "Vitest: {shown}{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn vitest_passes_the_page() {
    vitest_passes(&project(true), &["a.test.js", "c.test.js"]);
}

#[test]
fn the_files_of_jsdom_have_it_and_no_others() {
    for isolate in [true, false] {
        for env in modes::MODES {
            modes::passes_in(&project(isolate), env, 14);
        }
    }
}

#[test]
fn an_address_that_this_page_cannot_have_is_an_error() {
    let source = "// @vitest-environment jsdom
import { expect, it } from 'vitest';
it('names it', () => {
  const { href } = location;
  expect(() => jsdom.reconfigure({ url: 'about:blank' })).toThrow('turbo-test: jsdom.reconfigure supports only http and https URLs, not \"about:blank\"');
  for (const name of ['cookieJar', 'virtualConsole']) expect(() => jsdom[name]).toThrow(`turbo-test: jsdom.${name} is not supported`);
  expect(() => jsdom.getInternalVMContext()).toThrow('turbo-test: jsdom.getInternalVMContext() is not supported');
  expect(location.href).toBe(href);
});
";
    let p = modes::project("jsdom-limits", &[("a.test.js", source)]);
    let run = turbo_test(&p.dir, &["--reporter", "json"], &[]);
    assert_eq!(json_report(&run)["numPassedTests"], 1, "{}", run.all());
}

fn window_project(isolate: bool, files: &[(&str, &str)]) -> Project {
    let config = format!(
        "export default {{ test: {{ environment: 'jsdom', isolate: {isolate}, fileParallelism: false, maxWorkers: 1 }} }};\n"
    );
    let own = [
        ("package.json", r#"{"name":"jsdom-window","type":"module"}"#),
        ("vitest.config.mjs", &config),
    ];
    modes::project("jsdom-window", &[&own, files].concat())
}

fn passes_as_in_vitest(isolate: bool, files: &[(&str, &str)], tests: u64) {
    vitest_passes(&window_project(isolate, files), &[]);
    for env in modes::MODES {
        modes::passes_in(&window_project(isolate, files), env, tests);
    }
}

#[test]
fn the_window_of_jsdom_is_beside_the_global() {
    let files = [
        (
            "window.test.js",
            include_str!("data/jsdom-window/window.test.js"),
        ),
        (
            "early.test.js",
            include_str!("data/jsdom-window/early.test.js"),
        ),
    ];
    passes_as_in_vitest(true, &files, 9);
}

/// A file has its own global and window, or with `isolate: false` all of a worker share them.
#[test]
fn a_setup_file_can_lead_the_global_to_the_window() {
    let config = |isolate: bool| {
        format!("export default {{ test: {{ environment: 'jsdom', isolate: {isolate}, fileParallelism: false, maxWorkers: 1, setupFiles: ['./setup.js'] }} }};\n")
    };
    let test = include_str!("data/jsdom-window/storage.test.js");
    let fresh = include_str!("data/jsdom-window/fresh.test.js");
    let files = [
        ("setup.js", include_str!("data/jsdom-window/setup.js")),
        ("a.test.js", test),
        ("b.test.js", test),
    ];
    let (apart, together) = (config(true), config(false));
    let isolated = [("vitest.config.mjs", &*apart), ("c.test.js", fresh)];
    passes_as_in_vitest(true, &[&files[..], &isolated].concat(), 5);
    let shared = [("vitest.config.mjs", &*together)];
    passes_as_in_vitest(false, &[&files[..], &shared].concat(), 4);
}
