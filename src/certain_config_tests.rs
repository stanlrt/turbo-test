use super::*;

fn settings(source: &str) -> Vec<String> {
    let doubts = doubts(source, Path::new("/app/vitest.config.ts"));
    doubts.into_iter().map(|doubt| doubt.setting).collect()
}

#[test]
fn a_literal_config_leaves_nothing_open() {
    for source in [
        "export default {}",
        "module.exports = { test: { include: ['a'] } }",
        "import babel from 'babel'\nexport default { plugins: [babel({ config: 'a' })], test: {} }",
        "import vue from '@vitejs/plugin-vue'\nexport default { plugins: [vue({ include: [/a/] })], define: { A: a() } }",
        "import { defineConfig } from 'vitest/config'\nexport default defineConfig({ test: { include: ['a'], retry: 1, bail: -1, env: { A: `b` } } })",
        "import { defineConfig as define } from 'vite'\nconst config = { test: { globals: true } } satisfies Config\nexport default define(config as any)",
        "const exclude = ['a', 'b']\nexport default { test: { exclude, testNamePattern: /a/, name: null } }",
        "import { configDefaults } from 'vitest/config'\nexport default { test: { exclude: [...configDefaults.exclude, 'e2e/**'] } }",
        "import path, { join } from 'node:path'\nexport default { test: { dir: path.resolve(__dirname, 'src'), setupFiles: [join(__dirname, 'a', 'b.ts')] } }",
        "export default { test: { coverage: { enabled: true, thresholds: { lines: 80 } } } }",
    ] {
        assert_eq!(settings(source), [""; 0], "{source}");
    }
}

#[test]
fn every_other_form_is_a_doubt() {
    for (test, expected) in [
        ("include: globs()", "include"),
        ("include: ['a', glob]", "include"),
        ("include: [...globs, 'a']", "include"),
        ("include: ['a'].concat('b')", "include"),
        ("include: ['a', process.env.A && 'b']", "include"),
        ("include: process.env.A ? ['a'] : ['b']", "include"),
        ("include: [`${a}/b`]", "include"),
        ("include: ['a' + 'b']", "include"),
        ("exclude: [...configDefaults.exclude]", "exclude"),
        ("dir: resolve(__dirname, 'a')", "dir"),
        ("root: 'src'", "root"),
        ("projects: []", "projects"),
        ("include: 'a'", "include"),
        ("exclude: null", "exclude"),
        ("include: ['a', /b/]", "include"),
        ("exclude: [1]", "exclude"),
        ("includeSource: 'a'", "includeSource"),
        ("bail: 1, bail: 2", "bail"),
        ("timeout: Infinity", "timeout"),
        ("dir: undefined", "dir"),
        ("workspace: 'a.ts'", "projects"),
        ("env: { A: a }", "env"),
        ("env: { ...process.env }", "env"),
        ("onConsoleLog() {}", "onConsoleLog"),
        ("get include() { return ['a'] }", "include"),
        ("['include']: ['a']", ""),
        ("...shared", ""),
        ("coverage: { thresholds: limits }", "coverage.thresholds"),
        ("coverage: { exclude: more }", "coverage.exclude"),
        ("coverage: { ...more }", "coverage"),
        ("coverage", "coverage"),
        ("resolveSnapshotPath: (path) => path", "resolveSnapshotPath"),
    ] {
        let source = format!("export default {{ test: {{ {test} }} }}");
        assert_eq!(settings(&source), [expected], "{source}");
    }
}

#[test]
fn a_config_that_is_no_literal_can_have_any_setting() {
    for source in [
        "",
        "export default {",
        "module.exports = { test: {} }\nmodule.exports.test.include = ['a']",
        "exports.default = { test: {} }",
        "module.exports = { __esModule: true, default: { test: {} } }",
        "export default { plugins: [{ name: 'a', config() {} }], test: {} }",
        "const own = () => ({ name: 'a', config: hook })\nexport default { plugins: [own()], test: {} }",
        "export default { plugins: [{ name: 'a', configResolved(config) {} }], test: {} }",
        "export default { plugins: [{ name: 'a', configEnvironment: hook }], test: {} }",
        "export default { plugins: [{ name: 'a', configureVitest({ project }) {} }], test: {} }",
        "class Own { config() {} }\nexport default { plugins: [new Own()], test: {} }",
        "class Own { config = () => {} }\nexport default { plugins: [new Own()], test: {} }",
        "const own = { name: 'a' }\nown.config = () => {}\nexport default { plugins: [own], test: {} }",
        "export default () => ({ test: {} })",
        "export default defineConfig({ test: {} })",
        "import { defineConfig } from './own'\nexport default defineConfig({ test: {} })",
        "import { defineConfig } from 'vitest/config'\nexport default defineConfig(() => ({ test: {} }))",
        "import { defineConfig } from 'vitest/config'\nexport default defineConfig({ test: {} }, { a: 1 })",
        "import { mergeConfig } from 'vitest/config'\nexport default mergeConfig({}, { test: {} })",
        "let config = { test: {} }\nexport default config",
        "const config = { test: {} }\nconfig.test.include = ['a']\nexport default config",
        "const { config } = { config: { test: {} } }\nexport default config",
        "export default { ...base }",
        "export default { test: options }",
        "export default { test: { ...{ include: ['a'] } } }",
    ] {
        assert_eq!(settings(source), [""], "{source}");
    }
    let own = "import { dirname, resolve } from 'node:path'\nconst __dirname = dirname('/a/b')
export default { test: { dir: resolve(__dirname, 'c') } }";
    assert_eq!(settings(own), ["dir"]);
    assert_eq!(
        settings("export default { root: './src', test: {} }"),
        ["root"]
    );
}

#[test]
fn only_what_hides_tests_or_failures_is_decisive() {
    let decisive = |setting: &str| {
        let (setting, place) = (setting.to_string(), String::new());
        Doubt { setting, place }.is_decisive()
    };
    for setting in [
        "",
        "include",
        "projects",
        "coverage",
        "coverage.thresholds",
        "strictTags",
    ] {
        assert!(decisive(setting), "{setting}");
    }
    for setting in [
        "env",
        "setupFiles",
        "coverage.exclude",
        "testTimeout",
        "environment",
    ] {
        assert!(!decisive(setting), "{setting}");
    }
}

#[test]
fn a_doubt_has_its_place() {
    let source = "export default {\n  test: { include: globs() } }";
    let doubts = doubts(source, Path::new("/app/vite.config.ts"));
    assert_eq!(doubts[0].place, "vite.config.ts:2:20");
}
