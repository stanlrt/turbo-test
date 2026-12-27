//! `--deps-json <file>`: the list of what each test file that ran depends on.
#![cfg(unix)]
mod common;
use common::{turbo_test, Project, Run};
use serde_json::Value;

const NODE: &str = "module.exports = { testEnvironment: 'node' };";

fn project(name: &str) -> Project {
    let p = Project::new(name);
    p.with_esbuild();
    p.file("package.json", "{}");
    p.file("jest.config.js", NODE);
    p
}

fn run(p: &Project, args: &[&str]) -> Run {
    let args = [&["--deps-json", "deps.json"], args].concat();
    turbo_test(&p.dir, &args, &[])
}

fn read(p: &Project) -> Value {
    let text = std::fs::read_to_string(p.path("deps.json")).expect("the list was written");
    serde_json::from_str(&text).expect("the list is JSON")
}

/// Run `args`, which must pass, and return the list.
fn list(p: &Project, args: &[&str]) -> Value {
    let run = run(p, args);
    assert_eq!(run.code, Some(0), "{}", run.all());
    read(p)
}

fn entry<'a>(list: &'a Value, file: &str) -> &'a Value {
    let tests = list["tests"].as_array().unwrap();
    let found = tests.iter().find(|test| test["file"] == file);
    found.unwrap_or_else(|| panic!("{file} is not in {list}"))
}

fn dep<'a>(test: &'a Value, path: &str) -> Option<&'a Value> {
    let deps = test["deps"].as_array().unwrap();
    deps.iter().find(|dep| dep["path"] == path)
}

fn kind<'a>(test: &'a Value, path: &str) -> &'a str {
    dep(test, path).map_or("not listed", |dep| dep["kind"].as_str().unwrap())
}

fn files(list: &Value) -> Vec<&str> {
    let tests = list["tests"].as_array().unwrap();
    tests.iter().map(|t| t["file"].as_str().unwrap()).collect()
}

/// The reasons a test with this body is incomplete for, `a.test.js` being the only file.
fn why(p: &Project, source: &str, args: &[&str]) -> Vec<String> {
    p.file("a.test.js", source);
    run(p, args);
    reasons(p)
}

/// [`why`] of a test that passes with an opt-in feature switched on.
fn why_with(p: &Project, source: &str, switch: &str) -> Vec<String> {
    p.file("a.test.js", source);
    let run = turbo_test(&p.dir, &["--deps-json", "deps.json"], &[(switch, "1")]);
    assert_eq!(run.code, Some(0), "{}", run.all());
    reasons(p)
}

fn reasons(p: &Project) -> Vec<String> {
    let list = read(p);
    let test = entry(&list, "a.test.js");
    let why = test["why"].as_array().unwrap();
    assert_eq!(test["complete"], why.is_empty(), "{test}");
    why.iter()
        .map(|w| w.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn lists_modules_configs_and_missing_candidates_of_every_file_that_ran() {
    let p = project("deps-basic");
    p.file(
        "src/pay.js",
        "import './rate.js'; export const pay = () => 1;",
    );
    p.file("src/rate.js", "export {};");
    p.file(
        "src/pay.test.js",
        "import { pay } from './pay'; test('pay', () => expect(pay()).toBe(1));",
    );
    p.file("src/red.test.js", "test('red', () => expect(1).toBe(2));");
    let run = run(&p, &[]);
    assert_eq!(run.code, Some(1), "{}", run.all());
    let list = read(&p);
    assert_eq!(list["version"], 1);
    assert_eq!(list["root"], p.dir.to_str().unwrap());
    assert_eq!(files(&list), ["src/pay.test.js", "src/red.test.js"]);

    let pay = entry(&list, "src/pay.test.js");
    assert_eq!(pay["result"], "passed");
    assert_eq!(pay["complete"], true, "{}", pay["why"]);
    assert_eq!(kind(pay, "src/pay.test.js"), "module");
    assert_eq!(kind(pay, "src/pay.js"), "module");
    assert_eq!(kind(pay, "src/rate.js"), "module");
    assert_eq!(kind(pay, "jest.config.js"), "config");
    assert_eq!(kind(pay, "package.json"), "config");
    assert_eq!(kind(pay, "src/package.json"), "missing");
    assert_eq!(kind(pay, "src/pay"), "missing");
    assert!(dep(pay, "src/pay").unwrap().get("hash").is_none());
    // printf 'export {};' | sha256sum
    assert_eq!(
        dep(pay, "src/rate.js").unwrap()["hash"],
        "2e29cd9a98755c46896f7a2d56524db2d6d96b248e36db46de14c30bf47c8d05"
    );
    let paths: Vec<_> = pay["deps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["path"].as_str().unwrap())
        .collect();
    let mut sorted = paths.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert!(!paths.contains(&""), "{paths:?}");
    assert_eq!(paths, sorted);

    let red = entry(&list, "src/red.test.js");
    assert_eq!(red["result"], "failed");
    assert_eq!(kind(red, "src/pay.js"), "not listed");
}

#[test]
fn alone_it_neither_selects_files_nor_writes_the_history() {
    let p = project("deps-alone");
    p.file("a.test.js", "test('a', () => {});");
    for _ in 0..2 {
        assert_eq!(files(&list(&p, &[])), ["a.test.js"]);
    }
    assert!(!p.path("node_modules/.cache/turbo-test").exists());
}

#[test]
fn with_since_last_run_it_lists_what_ran_and_an_empty_list_when_nothing_did() {
    let p = project("deps-since");
    p.file("data.txt", "one");
    let source = "test('a', () => { require('fs').readFileSync(__dirname + '/data.txt'); });";
    p.file("a.test.js", source);
    assert_eq!(files(&list(&p, &["--since-last-run"])), ["a.test.js"]);
    let history = p.path("node_modules/.cache/turbo-test/last-run.json");
    let history = std::fs::read_to_string(history).unwrap();
    assert!(!history.contains("turbo-test:list"), "{history}");
    let nothing = list(&p, &["--since-last-run"]);
    assert_eq!(nothing["version"], 1);
    assert_eq!(nothing["root"], p.dir.to_str().unwrap());
    assert!(files(&nothing).is_empty(), "{nothing}");
}

#[test]
fn a_list_that_cannot_be_written_fails_the_run() {
    let p = project("deps-unwritable");
    p.file("a.test.js", "test('a', () => {});");
    p.file("taken", "a file, not a folder");
    for args in [&[][..], &["no-such-file", "--passWithNoTests"][..]] {
        let args = [&["--deps-json=taken/deps.json"], args].concat();
        let run = turbo_test(&p.dir, &args, &[]);
        assert_eq!(run.code, Some(1), "{}", run.all());
        assert!(
            run.stderr.contains("failed to write --deps-json"),
            "{}",
            run.all()
        );
    }
    let missing = turbo_test(&p.dir, &["--deps-json"], &[]);
    assert_eq!(missing.code, Some(1), "{}", missing.all());
    assert!(
        missing.stderr.contains("`--deps-json` value is missing"),
        "{}",
        missing.all()
    );
}

#[test]
fn a_run_that_stops_before_its_tests_leaves_no_old_list() {
    let p = project("deps-stopped");
    p.file("a.test.js", "test('a', () => {});");
    list(&p, &[]);
    p.file(
        "setup.js",
        "module.exports = () => { throw new Error('no'); };",
    );
    p.file(
        "jest.config.js",
        "module.exports = { testEnvironment: 'node', globalSetup: './setup.js' };",
    );
    assert_eq!(run(&p, &[]).code, Some(1));
    assert!(files(&read(&p)).is_empty());
}

#[test]
fn files_read_through_fs_are_dependencies() {
    let p = project("deps-fs");
    p.file("data.txt", "one");
    let source = "const fs = require('fs'), os = require('os'), path = require('path');
      test('a', async () => {
        expect(fs.readFileSync(path.join(__dirname, 'data.txt'), 'utf8')).toBe('one');
        expect(fs.existsSync(path.join(__dirname, 'absent.txt'))).toBe(false);
        const handle = await fs.promises.open(path.join(__dirname, 'data.txt'));
        await handle.close();
        const own = fs.mkdtempSync(path.join(os.tmpdir(), 'own-'));
        fs.writeFileSync(path.join(own, 'out.txt'), 'mine');
        fs.copyFileSync(path.join(__dirname, 'data.txt'), path.join(own, 'copy.txt'));
        expect(fs.readdirSync(own)).toHaveLength(2);
        expect(fs.statSync(path.join(own, 'out.txt')).size).toBe(4);
        expect(fs.readFileSync(path.join(own, 'out.txt'), 'utf8')).toBe('mine');
        expect(1).toMatchSnapshot();
      });";
    p.file("a.test.js", source);
    let list = list(&p, &[]);
    let test = entry(&list, "a.test.js");
    assert_eq!(test["complete"], true, "{}", test["why"]);
    assert_eq!(kind(test, "data.txt"), "file");
    assert_eq!(kind(test, "absent.txt"), "missing");
    assert_eq!(kind(test, "vitest.workspace.ts"), "missing");
    assert_eq!(kind(test, "__snapshots__/a.test.js.snap"), "missing");
    assert!(
        !test["deps"].to_string().contains("own-"),
        "{}",
        test["deps"]
    );
}

#[test]
fn each_way_out_of_the_module_graph_makes_the_list_incomplete() {
    let p = project("deps-ways");
    p.file("folder/data.txt", "one");
    for (body, reason) in [
        ("require('child_process').execFileSync('true')", "starts programs"),
        ("return new Promise(done => require('child_process').spawn('true').on('close', done))", "starts programs"),
        ("return new Promise(done => { const s = require('net').createServer().listen(0, () => s.close(done)); })", "uses sockets or HTTP"),
        ("return new Promise(done => { const s = require('http').createServer().listen(0, () => s.close(done)); })", "uses sockets or HTTP"),
        ("require('fs').readdirSync(__dirname + '/folder')", "lists folders"),
        ("require('fs').statSync(__dirname + '/folder/data.txt')", "reads file metadata"),
        ("require('fs').existsSync(__dirname + '/folder')", "reads something that is not a regular file"),
        ("try { require('./no-such-module') } catch {}", "the import './no-such-module' could not be resolved"),
    ] {
        let source = format!("test('a', () => {{ {body} }});");
        assert_eq!(why(&p, &source, &[]), [reason], "{body}");
    }
}

#[test]
fn opt_in_features_that_reach_further_make_the_list_incomplete() {
    let p = project("deps-opt-in");
    let bridge = "test('a', () => {
      const answer = globalThis.__ttLegacyAddonRequest(JSON.stringify({ op: 'invalid' }));
      expect(JSON.parse(answer).error.code).toBe('ERR_BRIDGE_REQUEST');
    });";
    let reasons = why_with(&p, bridge, "TURBO_LEGACY_ADDON_BRIDGE");
    assert_eq!(reasons, ["loads a native addon"]);
    let green = "test('a', () => {});";
    let reasons = why_with(&p, green, "TURBO_TS_JEST_COMPAT");
    assert_eq!(reasons, ["the config file was run to read it"]);
}

#[cfg(feature = "dom-raster")]
#[test]
fn a_painted_page_makes_the_list_incomplete() {
    let p = project("deps-paint");
    p.file(
        "jest.config.js",
        "module.exports = { testEnvironment: 'jsdom' };",
    );
    let paint = "test('a', () => { globalThis.__ttRasterPaint('<p>x</p>', '', 20, 10); });";
    let reasons = why_with(&p, paint, "TURBO_DOM_RASTER");
    assert_eq!(reasons, ["paints with the fonts of the system"]);
}

/// Run a passing `a.test.js`, change one file and run again: when the change turns the test red,
/// the first list must have named the file or have been incomplete.
fn names_what_decides(p: &Project, source: &str, path: &str, changed: &str, switch: &str) {
    p.file("a.test.js", source);
    let envs = [(switch, "1")];
    let args = ["--deps-json", "deps.json"];
    let first = turbo_test(&p.dir, &args, &envs);
    assert_eq!(first.code, Some(0), "{}", first.all());
    let list = read(p);
    let test = entry(&list, "a.test.js");
    let named = dep(test, path).is_some() || test["complete"] == false;
    assert!(named, "{path} is not in a complete list: {test}");
    p.file(path, changed);
    let _ = std::fs::remove_dir_all(p.path(".tt-cache"));
    let second = turbo_test(&p.dir, &args, &envs);
    assert_eq!(
        second.code,
        Some(1),
        "{path} decides nothing: {}",
        second.all()
    );
}

const UNSET: &str = "TURBO_DEPS_TEST_UNUSED";

#[test]
fn every_file_of_a_tsconfig_chain_is_listed() {
    let p = project("deps-chain");
    p.file(
        "tsconfig.json",
        r#"{ "extends": "./base.json", "references": [{ "path": "./part" }] }"#,
    );
    let marked = "\u{feff}{ \"extends\": \"kit/deep.json\" }";
    p.file("base.json", marked);
    p.file(
        "node_modules/kit/deep.json",
        r#"{ "extends": "./deeper.json" }"#,
    );
    p.file("node_modules/kit/deeper.json", "{}");
    p.file("part/tsconfig.json", "{}");
    p.file("a.test.ts", "test('a', () => {});");
    let list = list(&p, &[]);
    let test = entry(&list, "a.test.ts");
    assert_eq!(test["complete"], true, "{}", test["why"]);
    for file in [
        "base.json",
        "node_modules/kit/deep.json",
        "node_modules/kit/deeper.json",
        "part/tsconfig.json",
    ] {
        assert_eq!(kind(test, file), "config", "{file}");
    }
}

#[test]
fn a_package_file_of_any_name_is_followed_with_what_was_tried_before_it() {
    let source = "const kit = require('kit'); test('a', () => expect(kit.x).toBe(1));";
    let p = project("deps-package-names");
    p.file(
        "node_modules/kit/package.json",
        r#"{ "name": "kit", "main": "entry" }"#,
    );
    p.file("node_modules/kit/entry", "exports.x = require('./z').x;");
    p.file("node_modules/kit/z/index.js", "exports.x = 1;");
    p.file("a.test.js", source);
    let list = list(&p, &[]);
    let test = entry(&list, "a.test.js");
    assert_eq!(test["complete"], true, "{}", test["why"]);
    assert_eq!(kind(test, "node_modules/kit/z/index.js"), "module");
    assert_eq!(kind(test, "node_modules/kit/z/package.json"), "missing");
    p.file(
        "node_modules/kit/entry",
        "exports.x = require('dep').x + require('./z').x;",
    );
    p.file("node_modules/dep/index.js", "exports.x = 0;");
    let nested = self::list(&p, &[]);
    // `dep` could be installed below `kit`: the missing folder stands for all that is in it
    let test = entry(&nested, "a.test.js");
    assert_eq!(kind(test, "node_modules/kit/node_modules"), "missing");
    names_what_decides(&p, source, "node_modules/kit/z.js", "exports.x = 5;", UNSET);
}

#[test]
fn a_bundle_is_made_again_when_a_file_in_it_changes() {
    let p = project("deps-stale-bundle");
    p.file(
        "node_modules/kit/package.json",
        r#"{ "name": "kit", "main": "i.js" }"#,
    );
    p.file("node_modules/kit/i.js", "exports.x = require('./z').x;");
    p.file("node_modules/kit/z.js", "exports.x = 1;");
    let source = "const kit = require('kit'); test('a', () => expect(kit.x).toBe(1));";
    assert!(why(&p, source, &[]).is_empty());
    assert!(
        why(&p, source, &[]).is_empty(),
        "the bundle is still current"
    );
    p.file("node_modules/kit/z.js", "exports.x = 5;");
    let changed = whole(&p, &source.replace("toBe(1)", "toBe(5)"));
    assert_eq!(changed["result"], "passed", "{changed}");
}

#[test]
fn a_file_that_is_not_an_earlier_list_is_never_replaced() {
    let p = project("deps-target");
    let source = "test('a', () => {});";
    p.file("a.test.js", source);
    p.file("vitest.config.js", "export default {");
    for args in [
        &["--deps-json", "a.test.js"][..],
        &["no-such-file", "--deps-json=a.test.js"],
    ] {
        let run = turbo_test(&p.dir, args, &[]);
        assert_eq!(run.code, Some(1), "{}", run.all());
        assert!(
            run.stderr.contains("not a list from an earlier run"),
            "{}",
            run.all()
        );
        assert_eq!(
            std::fs::read_to_string(p.path("a.test.js")).unwrap(),
            source
        );
    }
}

#[test]
fn changes_outside_its_own_temporary_folder_make_the_list_incomplete() {
    let p = project("deps-changes");
    p.file("x.txt", "1");
    let changes = "changes files outside a temporary folder of its own";
    let metadata = "reads file metadata";
    for (body, reason) in [
        ("fs.unlinkSync(R('n.txt'))", changes),
        ("fs.mkdirSync(R('made'))", changes),
        ("fs.mkdirSync(R('no/made'))", changes),
        ("fs.rmdirSync(R('no'))", changes),
        ("fs.renameSync(R('no'), R('no2'))", changes),
        ("fs.symlinkSync(R('x.txt'), R('link'))", changes),
        ("fs.symlinkSync(R('no'), own() + '/link')", changes),
        ("fs.mkdtempSync(R('made-'))", changes),
        ("fs.mkdtempSync(R('no/made-'))", changes),
        ("fs.writeFileSync(R('out.txt'), 'x')", changes),
        ("fs.writeFileSync(R('no/out.txt'), 'x')", changes),
        ("fs.appendFileSync(R('x.txt'), '')", changes),
        ("fs.closeSync(fs.openSync(R('out2.txt'), 'wx'))", changes),
        ("fs.closeSync(fs.openSync(R('x.txt'), 'r+'))", changes),
        ("fs.copyFileSync(R('x.txt'), R('copy.txt'), 1)", changes),
        ("fs.chmodSync(R('x.txt'), 0o644)", changes),
        (
            "const f = fs.openSync(R('x.txt')); fs.fstatSync(f); fs.closeSync(f)",
            metadata,
        ),
        (
            "fs.readSync(0, Buffer.alloc(1))",
            "uses a file descriptor it did not open",
        ),
        ("process.chdir(R('no'))", ""),
        ("process.chdir(__dirname)", metadata),
        (
            "const to = own() + '/copy'; fs.copyFileSync(R('x.txt'), to); fs.statSync(to)",
            metadata,
        ),
    ] {
        let source = format!(
            "const fs = require('fs'), path = require('path'), R = n => path.join(__dirname, n);
             const own = () => fs.mkdtempSync(path.join(require('os').tmpdir(), 'own-'));
             test('a', () => {{ try {{ {body} }} catch (e) {{}} }});"
        );
        let expected: Vec<&str> = Some(reason).filter(|r| !r.is_empty()).into_iter().collect();
        assert_eq!(why(&p, &source, &[]), expected, "{body}");
    }
}

#[test]
fn a_serializer_and_what_it_reads_are_listed() {
    let p = Project::new("deps-serializer");
    p.with_esbuild();
    p.file("package.json", "{}");
    p.file("vitest.config.js", "export default { test: { environment: 'node', snapshotSerializers: ['./serializer.js'] } };");
    p.file(
        "serializer.js",
        "import fs from 'node:fs'; import { mark } from './mark.js';
      const text = fs.readFileSync(new URL('./text.txt', import.meta.url), 'utf8');
      export default { test: v => v === 1, serialize: () => text + mark };",
    );
    p.file("mark.js", "export const mark = '!';");
    p.file("text.txt", "one");
    p.file("a.test.js", "import { test, expect } from 'vitest'; test('a', () => expect(1).toMatchInlineSnapshot('one!'));");
    let list = list(&p, &[]);
    let test = entry(&list, "a.test.js");
    assert_eq!(kind(test, "serializer.js"), "module");
    assert_eq!(kind(test, "mark.js"), "module");
    assert_eq!(kind(test, "text.txt"), "file");
}

#[test]
fn a_component_with_a_block_in_another_file_makes_the_list_incomplete() {
    let p = Project::new("deps-vue");
    p.with_esbuild();
    let vue = common::repo_root().join("node_modules");
    for name in ["vue", "@vue"] {
        std::os::unix::fs::symlink(vue.join(name), p.path("node_modules").join(name)).unwrap();
    }
    p.file("package.json", "{}");
    p.file(
        "vitest.config.js",
        "export default { test: { environment: 'jsdom' } };",
    );
    p.file(
        "Pay.vue",
        "<template src=\"./pay.html\"></template><script>export default { name: 'Pay' }</script>",
    );
    p.file("pay.html", "<p>one</p>");
    let source = "import { test, expect } from 'vitest'; import Pay from './Pay.vue';
      test('a', () => expect(Pay.render.toString()).toContain('one'));";
    let list_of = |p: &Project| {
        p.file("a.test.js", source);
        turbo_test(&p.dir, &["--deps-json", "deps.json"], &[("TURBO_VUE", "1")])
    };
    let run = list_of(&p);
    let list = read(&p);
    let test = entry(&list, "a.test.js");
    let why = test["why"].to_string();
    assert!(
        why.contains("a component keeps a block in another file"),
        "{why} {}",
        run.all()
    );
}

#[test]
fn a_word_that_only_looks_like_an_import_is_no_gap() {
    let p = project("deps-words");
    p.file("types.ts", "export type Pay = number;");
    let source = "// taken from 'nowhere'\nimport type { Pay } from './types';\n\
      import type { Gone } from './generated/gone';\n\
      const label = \"from 'a' to 'b'\"; test('a', () => expect(label).toContain('a'));";
    p.file("a.test.ts", source);
    let list = list(&p, &[]);
    let test = entry(&list, "a.test.ts");
    assert_eq!(test["complete"], true, "{}", test["why"]);
}

#[test]
fn a_watched_folder_makes_the_list_incomplete() {
    let p = project("deps-watch");
    p.file("folder/data.txt", "one");
    let source = "test('a', () => { require('fs').watch(__dirname + '/folder').close(); });";
    let reasons = why(&p, source, &[]);
    assert!(
        reasons.contains(&"watches files".to_string()),
        "{reasons:?}"
    );
}

#[test]
fn a_partial_run_makes_the_list_incomplete() {
    let p = project("deps-partial");
    let two = "test('one', () => {}); test('two', () => {});";
    let pattern = "only the tests that match a name pattern or a tags filter ran";
    assert_eq!(why(&p, two, &["-t", "one"]), [pattern]);
    let only = "only the tests marked with .only ran";
    assert_eq!(
        why(&p, "test.only('one', () => {});", &["--allowOnly"]),
        [only]
    );
    assert_eq!(
        why(
            &p,
            "test('one', { only: true }, () => {});",
            &["--allowOnly"]
        ),
        [only]
    );
    let retried = "let n = 0; test('one', () => expect(++n).toBe(2));";
    assert_eq!(why(&p, retried, &["--retry", "2"]), ["a test was retried"]);
    let red = "test('one', () => expect(1).toBe(2));";
    assert_eq!(
        why(&p, red, &["--bail", "1"]),
        ["the run stopped early (--bail)"]
    );
    assert!(why(&p, red, &[]).is_empty());
    let broken = why(&p, "throw new Error('no');", &[]);
    assert!(
        broken.contains(&"the file did not load".to_string()),
        "{broken:?}"
    );
}

#[test]
fn run_wide_inputs_that_no_list_can_name_make_it_incomplete() {
    let p = project("deps-run-wide");
    p.file("setup.js", "module.exports = () => {};");
    p.file(
        "jest.config.js",
        "module.exports = { testEnvironment: 'node', globalSetup: './setup.js' };",
    );
    let green = "test('a', () => {});";
    assert_eq!(why(&p, green, &[]), ["runs a global setup or teardown"]);
    std::fs::remove_file(p.path("jest.config.js")).unwrap();
    p.file(
        "vitest.config.js",
        "export default { test: { environment: 'node', isolate: false } };",
    );
    assert_eq!(
        why(&p, green, &[]),
        ["shares modules with other test files"]
    );
    p.file(
        "vitest.config.js",
        "export default { plugins: [{}], test: { environment: 'node' } };",
    );
    assert_eq!(why(&p, green, &[]), ["the Vite module graph is not known"]);
    p.file(
        "vitest.config.js",
        "export default { test: { environment: 'node' } };",
    );
    p.file("parts/one.js", "export default 1;");
    let glob = "const all = import.meta.glob('./parts/*.js'); test('a', () => expect(Object.keys(all)).toHaveLength(1));";
    assert_eq!(why(&p, glob, &[]), ["expands import.meta.glob"]);
}

#[test]
fn a_native_addon_makes_the_list_incomplete() {
    let p = project("deps-addon");
    p.file("addon.node", "not an addon");
    let reasons = why(
        &p,
        "test('a', () => { try { require('./addon.node'); } catch {} });",
        &[],
    );
    assert_eq!(reasons, ["loads a native addon"]);
}

#[test]
fn the_files_inside_a_package_and_its_links_are_listed() {
    let p = project("deps-package");
    p.file(
        "store/kit/package.json",
        r#"{"name":"kit","version":"1.0.0","main":"index.js"}"#,
    );
    p.file(
        "store/kit/index.js",
        "module.exports = require('./lib/inner.js');",
    );
    p.file("store/kit/lib/inner.js", "exports.one = 1;");
    std::os::unix::fs::symlink(p.path("store/kit"), p.path("node_modules/kit")).unwrap();
    p.file(
        "node_modules/plain/package.json",
        r#"{"name":"plain","module":"index.mjs"}"#,
    );
    p.file(
        "node_modules/plain/index.mjs",
        "export * from './inner.mjs';",
    );
    p.file("node_modules/plain/inner.mjs", "export const two = 2;");
    let source = "import { one } from 'kit'; import { two } from 'plain'; test('a', () => expect(one + two).toBe(3));";
    p.file("a.test.js", source);
    let list = list(&p, &[]);
    let test = entry(&list, "a.test.js");
    assert_eq!(test["complete"], true, "{}", test["why"]);
    for file in [
        "store/kit/index.js",
        "store/kit/lib/inner.js",
        "node_modules/plain/index.mjs",
        "node_modules/plain/inner.mjs",
    ] {
        assert_eq!(kind(test, file), "module", "{file}");
    }
    assert_eq!(kind(test, "node_modules/plain/package.json"), "config");
    let link = dep(test, "node_modules/kit/package.json").expect("the link");
    assert_eq!(link["target"], "store/kit/package.json");
}

#[test]
fn configs_beside_the_modules_and_extended_tsconfigs_are_listed() {
    let p = project("deps-tsconfig");
    p.file("base.json", "{}");
    p.file(
        "app/tsconfig.json",
        r#"{ "extends": "../base", /* note */ "compilerOptions": {} }"#,
    );
    p.file("app/pay.ts", "export const pay: number = 1;");
    p.file(
        "app/pay.test.ts",
        "import { pay } from './pay'; test('a', () => expect(pay).toBe(1));",
    );
    let first = list(&p, &[]);
    let test = entry(&first, "app/pay.test.ts");
    assert_eq!(test["complete"], true, "{}", test["why"]);
    assert_eq!(kind(test, "app/tsconfig.json"), "config");
    assert_eq!(kind(test, "base.json"), "config");
    std::fs::remove_file(p.path("base.json")).unwrap();
    let second = list(&p, &[]);
    let why = &entry(&second, "app/pay.test.ts")["why"];
    assert_eq!(
        why.to_string(),
        r#"["a tsconfig names a file that was not found"]"#
    );
}

#[test]
fn a_run_started_by_a_test_does_not_write_the_list() {
    let p = project("deps-nested");
    p.file("inner/package.json", "{}");
    p.file("inner/b.test.js", "test('b', () => {});");
    let exe = env!("CARGO_BIN_EXE_turbo-test");
    let source = format!("test('a', () => {{ require('child_process').execFileSync({exe:?}, [], {{ cwd: __dirname + '/inner' }}); expect(process.env.TURBO_DEPS_JSON).toBeUndefined(); }}, 60000);");
    p.file("a.test.js", &source);
    assert_eq!(files(&list(&p, &["a.test"])), ["a.test.js"]);
    assert!(!p.path("node_modules/.cache/turbo-test").exists());
}

/// The entry of `a.test.js` in a list that is complete.
fn whole(p: &Project, source: &str) -> Value {
    p.file("a.test.js", source);
    let list = list(p, &[]);
    let test = entry(&list, "a.test.js").clone();
    assert_eq!(test["complete"], true, "{}", test["why"]);
    test
}

#[test]
fn a_folder_that_a_file_could_shadow_is_listed() {
    let p = project("deps-folder");
    p.file("z.js", "exports.v = 1;");
    p.file("z/other.txt", "");
    p.file("y/index.js", "exports.v = 1;");
    let source = "test('a', () => { expect(require('./z').v + require('./y').v).toBe(2); });";
    let test = whole(&p, source);
    assert_eq!(kind(&test, "z"), "folder");
    assert_eq!(kind(&test, "y"), "folder");
    assert!(dep(&test, "z").unwrap().get("hash").is_none());
}

#[test]
fn a_missing_path_names_its_real_place_and_the_file_in_its_way() {
    let p = project("deps-missing");
    p.file("real/k", "");
    p.file("q", "1");
    std::os::unix::fs::symlink("real", p.path("ln")).unwrap();
    std::os::unix::fs::symlink("gone", p.path("dangling")).unwrap();
    let test = whole(
        &p,
        "const fs = require('fs'), at = n => __dirname + '/' + n;
         test('a', () => {
           expect(fs.existsSync(at('ln/n.txt'))).toBe(false);
           expect(fs.existsSync(at('dangling'))).toBe(false);
           expect(() => fs.statSync(at('dangling'))).toThrow('ENOENT');
           expect(() => fs.readFileSync(at('q/b'))).toThrow('ENOTDIR');
         });",
    );
    assert_eq!(kind(&test, "ln/n.txt"), "missing");
    assert_eq!(dep(&test, "ln/n.txt").unwrap()["target"], "real/n.txt");
    assert_eq!(kind(&test, "dangling"), "missing");
    assert_eq!(dep(&test, "dangling").unwrap()["target"], "gone");
    assert_eq!(kind(&test, "q/b"), "missing");
    assert_eq!(kind(&test, "q"), "file");
}

#[test]
fn looking_at_a_link_itself_is_reading_metadata_wherever_it_leads() {
    let p = project("deps-lstat");
    std::os::unix::fs::symlink("gone", p.path("dangling")).unwrap();
    for (body, reason) in [
        ("fs.lstatSync(R('dangling'))", "reads file metadata"),
        ("fs.lstatSync(R('no'))", ""),
    ] {
        let source = format!(
            "const fs = require('fs'), R = n => __dirname + '/' + n;
             test('a', () => {{ try {{ {body} }} catch (e) {{}} }});"
        );
        let expected: Vec<&str> = Some(reason).filter(|r| !r.is_empty()).into_iter().collect();
        assert_eq!(why(&p, &source, &[]), expected, "{body}");
    }
}

#[test]
fn what_chooses_the_file_a_tsconfig_extends_is_listed() {
    let p = project("deps-extends");
    p.file("app/tsconfig.json", r#"{ "extends": ["@o/ts", "./near"] }"#);
    p.file("app/near.json", "{}");
    p.file(
        "node_modules/@o/ts/package.json",
        r#"{ "tsconfig": "a.json" }"#,
    );
    p.file("node_modules/@o/ts/a.json", "{}");
    p.file("app/a.test.ts", "test('a', () => {});");
    let list = list(&p, &[]);
    let test = entry(&list, "app/a.test.ts");
    assert_eq!(test["complete"], true, "{}", test["why"]);
    for file in [
        "app/near.json",
        "node_modules/@o/ts/a.json",
        "node_modules/@o/ts/package.json",
    ] {
        assert_eq!(kind(test, file), "config", "{file}");
    }
    for path in ["app/near", "app/node_modules"] {
        assert_eq!(kind(test, path), "missing", "{path}");
    }
}

#[test]
fn a_tsconfig_that_cannot_be_read_makes_the_list_incomplete() {
    let p = project("deps-odd-tsconfig");
    let green = "test('a', () => {});";
    p.file("base.json", "{}");
    for text in [
        "{ 'extends': './base.json' }",
        "{ \"extends\": \"./base.json\" \"files\": [] }",
    ] {
        p.file("tsconfig.json", text);
        let reasons = why(&p, green, &[]);
        assert_eq!(reasons, ["a dependency could not be read"], "{text}");
    }
}

#[test]
fn a_target_written_during_the_run_is_left_as_it_is() {
    let p = project("deps-target-taken");
    let source =
        "test('a', () => { require('fs').writeFileSync(__dirname + '/deps.json', 'mine'); });";
    p.file("a.test.js", source);
    let run = run(&p, &[]);
    assert_eq!(run.code, Some(1), "{}", run.all());
    assert!(
        run.stderr.contains("is not a list from an earlier run"),
        "{}",
        run.all()
    );
    let kept = std::fs::read_to_string(p.path("deps.json")).unwrap();
    assert_eq!(kept, "mine");
}

#[test]
fn the_target_may_be_an_empty_file_or_a_link_to_a_list() {
    let p = project("deps-target-kinds");
    p.file("a.test.js", "test('a', () => {});");
    p.file("out/list.json", "");
    std::os::unix::fs::symlink("out/list.json", p.path("deps.json")).unwrap();
    for _ in 0..2 {
        assert_eq!(files(&list(&p, &[])), ["a.test.js"]);
        assert!(p.path("deps.json").is_symlink());
        assert!(p.path("out/list.json").is_file());
    }
}

/// The paths of a tsconfig take a test to `src/l.js` before the package `shared`.
fn paths_project(name: &str) -> Project {
    let p = project(name);
    p.file("src/l.js", "exports.v = 'mine';");
    p.file("node_modules/shared/l.js", "exports.v = 'package';");
    p
}

#[test]
fn the_paths_of_a_tsconfig_count_and_are_listed() {
    let source = "import { v } from 'shared/l'; test('a', () => expect(v).toBe('mine'));";
    let own =
        r#"{ "compilerOptions": { "baseUrl": ".", "paths": { "shared/*": ["no/*", "src/*"] } } }"#;
    let from_root = r#"{ "compilerOptions": { "paths": { "shared/*": ["${configDir}/src/*"] } } }"#;
    let referenced = r#"{ "compilerOptions": { "paths": { "shared/*": ["./src/*"] } } }"#;
    for (name, own, base, text) in [
        ("deps-paths-own", own, "conf/base.json", "{}"),
        (
            "deps-paths-inherited",
            r#"{ "extends": "./conf/base.json" }"#,
            "conf/base.json",
            from_root,
        ),
        (
            "deps-paths-referenced",
            r#"{ "files": [], "references": [{ "path": "./part.json" }] }"#,
            "part.json",
            referenced,
        ),
    ] {
        let p = paths_project(name);
        p.file("tsconfig.json", own);
        p.file(base, text);
        p.file("a.test.ts", source);
        let plain = turbo_test(&p.dir, &[], &[]);
        assert_eq!(plain.code, Some(0), "{name}: {}", plain.all());
        let list = list(&p, &[]);
        let test = entry(&list, "a.test.ts");
        assert_eq!(test["complete"], true, "{name}: {}", test["why"]);
        assert_eq!(kind(test, "src/l.js"), "module", "{name}");
        assert_eq!(kind(test, "tsconfig.json"), "config", "{name}");
        assert_eq!(
            kind(test, "node_modules/shared/l.js"),
            "not listed",
            "{name}"
        );
        if name == "deps-paths-own" {
            assert_eq!(kind(test, "no/l"), "missing", "{test}");
            continue;
        }
        assert_ne!(kind(test, base), "not listed", "{name}: {test}");
    }
}
