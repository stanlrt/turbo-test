//! Package conditions as vitest 5.1.2 resolves them (every expected map below was measured with
//! the real vitest, in node, jsdom and happy-dom): no implicit `browser` condition in any
//! environment, `resolve.conditions` / `resolve.mainFields` for a DOM environment and
//! `ssr.resolve.conditions` for the node one. A config with plugins turbo-test cannot tell the
//! conditions of keeps the browser-like DOM set, so a framework plugin never leaves a DOM test with
//! its server build; a solid plugin adds `browser`.
#![cfg(unix)]

mod common;
use common::{json_report, turbo_test, Project};

const DEFAULTS: &str = "{pa:'default',pb:'import',pc:'default',pd:'default',pe:'main',pf:'default',pg:'import',ph:'default'}";
const BROWSER_BUILDS: &str = "{pa:'browser',pb:'browser',pc:'browser',pd:'browser',pe:'browserfield',pf:'browser',pg:'import',ph:'custom'}";
const LEGACY_BROWSER_SET: &str = "{pa:'browser',pb:'browser',pc:'browser',pd:'browser',pe:'browserfield',pf:'browser',pg:'import',ph:'default'}";
const SOLID_STYLE: &str = "{pa:'browser',pb:'browser',pc:'browser',pd:'browser',pe:'main',pf:'browser',pg:'import',ph:'default'}";
const LEGACY_WITH_CUSTOM: &str = "{pa:'browser',pb:'browser',pc:'browser',pd:'browser',pe:'browserfield',pf:'browser',pg:'import',ph:'custom'}";

/// (package, package.json, [(file, source)]): each reports the build that was loaded.
type Package = (&'static str, String, Vec<(&'static str, String)>);
fn packages() -> Vec<Package> {
    let which = |w: &str| format!("module.exports = {{ which: '{w}' }};\n");
    let esm = |w: &str| format!("export const which = '{w}';\n");
    vec![
        (
            "pa",
            r#"{"name":"pa","version":"1.0.0","exports":{".":{"browser":"./b.js","default":"./d.js"}}}"#.into(),
            vec![("b.js", which("browser")), ("d.js", which("default"))],
        ),
        (
            "pb",
            r#"{"name":"pb","version":"1.0.0","type":"module","exports":{".":{"browser":"./b.js","import":"./i.js","default":"./d.js"}}}"#.into(),
            vec![("b.js", esm("browser")), ("i.js", esm("import")), ("d.js", esm("default"))],
        ),
        (
            "pc",
            r#"{"name":"pc","version":"1.0.0","exports":{".":{"browser":"./b.js","default":"./d.js"}}}"#.into(),
            vec![("b.js", esm("browser")), ("d.js", esm("default"))],
        ),
        (
            "pd",
            r#"{"name":"pd","version":"1.0.0","type":"module","exports":{".":{"browser":"./b.js","default":"./d.js"}}}"#.into(),
            vec![("b.js", esm("browser")), ("d.js", esm("default"))],
        ),
        (
            "pe",
            r#"{"name":"pe","version":"1.0.0","main":"cjs/index.js","module":"esm/index.js","browser":"browser/index.js"}"#.into(),
            vec![
                ("cjs/index.js", which("main")),
                ("esm/index.js", esm("module")),
                ("browser/index.js", which("browserfield")),
            ],
        ),
        (
            "pf",
            r#"{"name":"pf","version":"1.0.0","exports":{".":{"browser":"./b.mjs","default":"./d.mjs"}}}"#.into(),
            vec![("b.mjs", esm("browser")), ("d.mjs", esm("default"))],
        ),
        (
            "pg",
            r#"{"name":"pg","version":"1.0.0","exports":{".":{"module":"./m.js","import":"./i.mjs","require":"./r.js"}}}"#.into(),
            vec![("m.js", esm("module")), ("i.mjs", esm("import")), ("r.js", which("require"))],
        ),
        (
            "ph",
            r#"{"name":"ph","version":"1.0.0","exports":{".":{"custom":"./c.js","default":"./d.js"}}}"#.into(),
            vec![("c.js", which("custom")), ("d.js", which("default"))],
        ),
    ]
}

fn project(config: &str) -> Project {
    let p = Project::new("dom-package-conditions");
    p.with_esbuild();
    p.file("package.json", "{\"type\":\"module\"}\n");
    for (name, manifest, files) in packages() {
        p.file(&format!("node_modules/{name}/package.json"), &manifest);
        for (file, source) in files {
            p.file(&format!("node_modules/{name}/{file}"), &source);
        }
    }
    p.file("vitest.config.mjs", config);
    p
}

fn test_source(expected: &str) -> String {
    let names = ["pa", "pb", "pc", "pd", "pe", "pf", "pg", "ph"];
    let imports: String = names
        .iter()
        .map(|n| format!("import * as {n} from '{n}';\n"))
        .collect();
    let map: String = names
        .iter()
        .map(|n| format!("{n}: w({n}),"))
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "import {{ test, expect }} from 'vitest';\n{imports}\
         const w = (m) => m.which ?? m.default?.which;\n\
         test('builds', () => {{ expect(JSON.stringify({{ {map} }})).toBe(JSON.stringify({expected})); }});\n"
    )
}

fn run(config: &str, expected: &str) {
    let p = project(config);
    p.file("c.test.js", &test_source(expected));
    let r = turbo_test(&p.dir, &["--jobs", "1", "--reporter", "json"], &[]);
    let j = json_report(&r);
    assert_eq!(
        (j["numPassedTests"].as_u64(), j["numFailedTests"].as_u64()),
        (Some(1), Some(0)),
        "config: {config}\n{}",
        r.all()
    );
}

#[test]
fn no_environment_resolves_the_browser_condition_by_default() {
    for env in ["node", "jsdom", "happy-dom"] {
        run(
            &format!("export default {{ test: {{ environment: '{env}' }} }};\n"),
            DEFAULTS,
        );
    }
}

#[test]
fn a_dom_environment_reads_resolve_conditions_and_main_fields() {
    for env in ["jsdom", "happy-dom"] {
        run(
            &format!("export default {{ resolve: {{ conditions: ['browser', 'custom'], mainFields: ['browser', 'module', 'main'] }}, test: {{ environment: '{env}' }} }};\n"),
            BROWSER_BUILDS,
        );
    }
}

#[test]
fn the_node_environment_reads_ssr_resolve_conditions_only() {
    run(
        "export default { ssr: { resolve: { conditions: ['custom'] } }, resolve: { conditions: ['browser'] }, test: { environment: 'node' } };\n",
        "{pa:'default',pb:'import',pc:'default',pd:'default',pe:'main',pf:'default',pg:'import',ph:'custom'}",
    );
}

#[test]
fn a_plugin_turbo_test_does_not_know_keeps_the_browser_like_set_in_a_dom_environment() {
    // a stand-in for a framework plugin that edits the resolve conditions: not evaluated, so its
    // conditions are unknown and a DOM test must not get a server build
    run(
        "import fake from 'fake-framework-plugin';\nexport default { plugins: [fake()], test: { environment: 'jsdom' } };\n",
        LEGACY_BROWSER_SET,
    );
    // a config value that cannot be read is the same
    run(
        "const conditions = ['browser'];\nexport default { resolve: { conditions }, test: { environment: 'happy-dom' } };\n",
        LEGACY_BROWSER_SET,
    );
}

#[test]
fn a_solid_plugin_adds_the_browser_condition_and_a_react_plugin_changes_nothing() {
    run(
        "import solid from 'vite-plugin-solid';\nexport default { plugins: [solid()], test: { environment: 'jsdom' } };\n",
        SOLID_STYLE,
    );
    run(
        "import react from '@vitejs/plugin-react';\nexport default { plugins: [react()], test: { environment: 'jsdom' } };\n",
        DEFAULTS,
    );
}

#[test]
fn an_unknown_plugin_keeps_explicit_conditions_in_a_dom_environment() {
    run(
        "import fake from 'fake-framework-plugin';\nexport default { plugins: [fake()], resolve: { conditions: ['custom'] }, test: { environment: 'jsdom' } };\n",
        LEGACY_WITH_CUSTOM,
    );
}

/// A config that does not show its plugins (a shorthand, another file) may hold a framework one.
#[test]
fn a_config_that_does_not_prove_its_plugins_keeps_the_browser_like_set() {
    for config in [
        "const plugins = [];\nexport default { plugins, test: { environment: 'jsdom' } };\n",
        "const own = [];\nexport default { plugins: [...own], test: { environment: 'jsdom' } };\n",
    ] {
        run(config, LEGACY_BROWSER_SET);
    }
}

/// `a`, `b` in the node environment and jsdom: a solid plugin adds `browser` to both, `ssr: true`
/// to neither.
#[test]
fn a_solid_plugin_adds_the_browser_condition_to_the_node_environment_unless_ssr() {
    for (options, want) in [("", SOLID_STYLE), ("{ ssr: true }", DEFAULTS)] {
        run(
            &format!("import solid from 'vite-plugin-solid';\nexport default {{ plugins: [solid({options})], test: {{ environment: 'node' }} }};\n"),
            want,
        );
    }
}

/// vitest 5.1.2 leaves a module package to Node, which gets `ssr.resolve.conditions`; it inlines
/// untyped ES module syntax and what `server.deps.inline` names, which read `resolve.conditions`.
#[test]
fn imports_inside_an_externalised_package_take_the_ssr_conditions() {
    for (inline, typed) in [("", "srv"), ("inline: ['typed']", "custom")] {
        let p = project(&format!(
            "export default {{ resolve: {{ conditions: ['custom'] }}, ssr: {{ resolve: {{ conditions: ['srv'] }} }}, test: {{ environment: 'jsdom', server: {{ deps: {{ {inline} }} }} }} }};\n"
        ));
        p.file(
            "node_modules/leaf/package.json",
            r#"{"name":"leaf","version":"1.0.0","type":"module","exports":{".":{"custom":"./c.js","srv":"./s.js","default":"./d.js"}}}"#,
        );
        for (file, which) in [("c.js", "custom"), ("s.js", "srv"), ("d.js", "default")] {
            p.file(
                &format!("node_modules/leaf/{file}"),
                &format!("export const which = '{which}';\n"),
            );
        }
        for (name, kind) in [("typed", r#","type":"module""#), ("untyped", "")] {
            p.file(
                &format!("node_modules/{name}/package.json"),
                &format!(r#"{{"name":"{name}","version":"1.0.0","main":"index.js"{kind}}}"#),
            );
            p.file(
                &format!("node_modules/{name}/index.js"),
                "export { which } from 'leaf';\n",
            );
        }
        p.file(
            "c.test.js",
            &format!(
                "import {{ test, expect }} from 'vitest';\n\
                 import {{ which as direct }} from 'leaf';\n\
                 import {{ which as typed }} from 'typed';\n\
                 import {{ which as untyped }} from 'untyped';\n\
                 test('builds', () => {{ expect([direct, typed, untyped]).toEqual(['custom', '{typed}', 'custom']); }});\n"
            ),
        );
        let r = turbo_test(&p.dir, &["--jobs", "1", "--reporter", "json"], &[]);
        assert_eq!(
            json_report(&r)["numPassedTests"].as_u64(),
            Some(1),
            "{inline}\n{}",
            r.all()
        );
    }
}

/// vitest 5.1.2 with `vite-plugin-solid` in jsdom: before the plugin's 2.11.15 the packages Node
/// loads get `browser` too, from then on they do not.
#[test]
fn the_solid_plugin_version_decides_browser_inside_externalised_packages() {
    for (version, nested) in [("2.11.14", "browser"), ("2.11.17", "default")] {
        let p = project(
            "import solid from 'vite-plugin-solid';\nexport default { plugins: [solid()], test: { environment: 'jsdom' } };\n",
        );
        p.file(
            "node_modules/vite-plugin-solid/package.json",
            &format!(r#"{{"name":"vite-plugin-solid","version":"{version}"}}"#),
        );
        p.file(
            "node_modules/outer/package.json",
            r#"{"name":"outer","version":"1.0.0","type":"module","exports":"./i.js"}"#,
        );
        p.file(
            "node_modules/outer/i.js",
            "export { which as nested } from 'pd';\n",
        );
        p.file(
            "c.test.js",
            &format!(
                "import {{ test, expect }} from 'vitest';\n\
                 import {{ which }} from 'pd';\n\
                 import {{ nested }} from 'outer';\n\
                 test('builds', () => {{ expect([which, nested]).toEqual(['browser', '{nested}']); }});\n"
            ),
        );
        let r = turbo_test(&p.dir, &["--jobs", "1", "--reporter", "json"], &[]);
        assert_eq!(
            json_report(&r)["numPassedTests"].as_u64(),
            Some(1),
            "{version}\n{}",
            r.all()
        );
    }
}
