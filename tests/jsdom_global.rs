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

#[test]
fn vitest_passes_the_page() {
    let p = project(true);
    let output = std::process::Command::new("node")
        .args([
            "node_modules/vitest/vitest.mjs",
            "run",
            "a.test.js",
            "c.test.js",
        ])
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
