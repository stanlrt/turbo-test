use super::*;

const CONFIG: &str = "/app/vitest.config.ts";

fn flat(source: &str) -> String {
    settings(source, Path::new(CONFIG)).to_string()
}

fn read(source: &str) -> Result<Globs, String> {
    globs(source, Path::new(CONFIG))
}

#[test]
fn the_options_of_test_come_first_and_without_those_of_helpers() {
    let source = "import { limits } from './limits'
const base = { environment: 'jsdom', setupFiles: ['./a.ts'] } // isolate: false
export default mergeConfig({ plugins: [tool({ isolate: false })], test: base }, {
  server: { deps: { inline: ['x'] } },
  test: { coverage: limits({ testTimeout: 1 }), fakeTimers: { now: 0 }, setupFiles: ['./b.ts'], testTimeout: process.env.TT_TEXT_UNSET ? 1 : 2 },
})";
    let expected = "import { limits } from './limits'
export default { test: { environment: 'jsdom', setupFiles: [\"./a.ts\", \"./b.ts\"], testTimeout: 2, fakeTimers: { now: 0 } }, plugins: [tool({ isolate: false })], server: { deps: { inline: [\"x\"] } } }\n";
    assert_eq!(flat(source).replace("\"jsdom\"", "'jsdom'"), expected);
}

#[test]
fn a_config_that_is_not_followed_stays_as_it_is() {
    for source in [
        "import base from './base'\nexport default mergeConfig(base, { test: { isolate: false } })",
        "export default { test: options() }",
        "export default {",
    ] {
        assert_eq!(flat(source), source);
    }
}

#[test]
fn include_and_exclude_are_those_of_test() {
    let default = DEFAULT_INCLUDE;
    for (source, include, exclude) in [
        ("{ plugins: [tool({ include: ['x'] })], test: {} }", None, None),
        ("{ test: { coverage: limits({ include: ['src/**'] }) } }", None, None),
        ("{ test: { coverage: { exclude: ['x'] }, include: ['a', `b`] } }", Some(vec!["a", "b"]), None),
        ("mergeConfig({ test: { include: ['a'] } }, { test: { include: ['b'] } })", Some(vec!["a", "b"]), None),
        ("{ test: { ...{ include: ['a'] }, include: ['b'] } }", Some(vec!["b"]), None),
        ("{ test: { include: [...configDefaults.include, 'b'], exclude: [...configDefaults.exclude] } }", Some(vec![default, "b"]), Some(DEFAULT_EXCLUDE.to_vec())),
        ("{ test: { include: process.env.TT_TEXT_UNSET ? ['a'] : ['b'] } }", Some(vec!["b"]), None),
        ("defineAppConfig({ test: { include: ['a'] } })", Some(vec!["a"]), None),
        // (too much runs, not too little)
        ("{ test: { exclude: ['a', ...more()] } }", None, Some([&DEFAULT_EXCLUDE[..], &["a"]].concat())),
    ] {
        let source = format!("import {{ defineAppConfig, limits, tool }} from 'app-config'\nexport default {source}");
        let list = |globs: Option<Vec<&str>>| globs.map(|it| it.into_iter().map(String::from).collect());
        let expected = Globs { include: list(include), exclude: list(exclude), note: None };
        assert_eq!(read(&source), Ok(expected), "{source}");
    }
}

#[test]
fn an_include_that_is_not_known_stops_the_run() {
    for source in [
        "export default { test: { include: globs() } }",
        "export default { test: { include: ['a', glob()] } }",
        "export default { test: { ...options({ include: ['a'] }) } }",
        "export default () => { if (on()) return { test: { include: ['a'] } }; return {} }",
        "const config = { test: { include: ['a'] } }\nconfig.test.include.push('b')\nexport default config",
        "export default mergeConfig(own('a'), { test: {} })\nfunction own(a) { if (a) return { test: { include: [a] } }; return {} }",
    ] {
        let error = read(source).unwrap_err();
        assert!(error.contains("so tests could be missed: vitest.config.ts:"), "{error}");
        assert!(error.contains("Set TURBO_VITE_MODULES=1"), "{error}");
    }
    // nothing says that `test` has one
    for source in [
        "export default { optimizeDeps: { include: ['a'] }, test: { ...options() } }",
        "export default () => { if (on()) return { resolve: { include: 1 } }; return {} }",
    ] {
        assert_eq!(read(source), Ok(Globs::default()), "{source}");
    }
}

#[test]
fn another_module_that_may_have_an_include_is_named() {
    let dir = std::env::temp_dir().join(format!("tt-config-text-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("vite.config.ts"),
        "export default { optimizeDeps: { include: ['a'] } }",
    )
    .unwrap();
    std::fs::write(
        dir.join("shared.ts"),
        "export const shared = { include: ['a'] }",
    )
    .unwrap();
    let note = |import: &str, config: &str| {
        let source = format!("import {import}\nexport default {config}");
        globs(&source, &dir.join("vitest.config.ts")).unwrap().note
    };
    let merged = "mergeConfig(base, { test: {} })";
    assert_eq!(note("base from './vite.config'", merged), None);
    let shared = note("{ shared } from './shared.ts'", "{ test: { ...shared } }").unwrap();
    assert!(
        shared.contains("takes options from `./shared.ts`"),
        "{shared}"
    );
    assert!(note("base from '@app/config'", merged).is_some());
    // what comes later replaces it
    assert_eq!(
        note(
            "{ shared } from './shared.ts'",
            "{ test: { ...shared, include: ['b'] } }"
        ),
        None
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
