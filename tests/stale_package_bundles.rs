//! A package is loaded as one bundle, which is cached. A bundle is not served any more once a
//! file in it changed, or a file appeared that is now found first.
#![cfg(unix)]
mod common;
use common::{repo_root, turbo_test, Project, Run};
use std::os::unix::fs::symlink;
use std::path::Path;
use std::time::{Duration, SystemTime};

/// The native bundler; [`FALLBACK`] selects esbuild.
const MODES: [&str; 1] = ["TURBO_PLAIN"];

/// A project whose test prints `X=` and the value of the package `kit`, which has these files.
fn project(name: &str, kit: &[(&str, &str)]) -> Project {
    let p = Project::new(&format!("stale-{name}"));
    let modules = p.path("node_modules");
    std::fs::create_dir(&modules).unwrap();
    for entry in std::fs::read_dir(repo_root().join("node_modules")).unwrap() {
        let entry = entry.unwrap();
        symlink(entry.path(), modules.join(entry.file_name())).unwrap();
    }
    p.file("package.json", r#"{ "type": "module" }"#);
    p.file(
        "vitest.config.mjs",
        "export default { test: { environment: 'node', globals: true } };",
    );
    p.file(
        "a.test.js",
        "import kit from 'kit'; test('a', () => { console.log('X=' + kit.x + ';'); });",
    );
    p.file(
        "node_modules/kit/package.json",
        r#"{ "name": "kit", "main": "i.js" }"#,
    );
    for (path, source) in kit {
        p.file(&format!("node_modules/kit/{path}"), source);
    }
    p
}

fn run(p: &Project, mode: &str) -> Run {
    // a cache of its own for each mode
    let cache = p.path(".tt-cache").join(mode);
    let env = [(mode, "1"), ("TURBO_CACHE_DIR", cache.to_str().unwrap())];
    turbo_test(&p.dir, &["--reporter", "verbose"], &env)
}

fn value(p: &Project, mode: &str) -> String {
    let run = run(p, mode);
    let all = run.all();
    let found = all
        .split_once("X=")
        .and_then(|(_, rest)| rest.split_once(';'));
    let found = found.unwrap_or_else(|| panic!("{mode}: no value in {all}"));
    found.0.to_string()
}

/// Every mode sees 1, twice, and after the `change` 5.
fn sees(name: &str, kit: &[(&str, &str)], change: impl Fn(&Project)) {
    for mode in MODES {
        let p = project(&format!("{name}-{mode}"), kit);
        assert_eq!(value(&p, mode), "1", "{name}, {mode}, cold");
        assert_eq!(value(&p, mode), "1", "{name}, {mode}, warm");
        let made = bundles(&p, mode);
        let prefix = if name.contains("esbuild") {
            "mrdep-"
        } else {
            "ntvdep-"
        };
        assert!(
            made.iter().any(|made| made.starts_with(prefix)),
            "{name}, {mode}: {made:?}"
        );
        change(&p);
        assert_eq!(value(&p, mode), "5", "{name}, {mode}, after the change");
    }
}

fn set_modified(path: &Path, time: SystemTime) {
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(time).unwrap();
}

const ENTRY: &str = "exports.x = require('./z').x;";
/// Valid in CommonJS and not in an ES module: only esbuild bundles the package.
const FALLBACK: &str = "exports.x = require('./z').x; if (exports.x) return;";

#[test]
fn a_file_inside_a_package_that_changed_is_read_again() {
    for (name, entry) in [("edit", ENTRY), ("edit-esbuild", FALLBACK)] {
        let kit = [("i.js", entry), ("z.js", "exports.x = 1;")];
        sees(name, &kit, |p| {
            p.file("node_modules/kit/z.js", "exports.x = 5;");
        });
    }
}

#[test]
fn an_edit_that_keeps_the_size_and_the_modification_time_is_seen() {
    let old = SystemTime::now() - Duration::from_secs(100_000);
    for (name, entry) in [("times", ENTRY), ("times-esbuild", FALLBACK)] {
        let kit = [("i.js", entry), ("z.js", "exports.x = 1;")];
        sees(name, &kit, |p| {
            let file = p.file("node_modules/kit/z.js", "exports.x = 5;");
            set_modified(&file, old);
        });
    }
}

#[test]
fn a_file_that_is_now_found_first_replaces_the_one_in_the_bundle() {
    for (name, entry) in [("first", ENTRY), ("first-esbuild", FALLBACK)] {
        let kit = [("i.js", entry), ("z/index.js", "exports.x = 1;")];
        sees(name, &kit, |p| {
            p.file("node_modules/kit/z.js", "exports.x = 5;");
        });
        sees(&format!("{name}-manifest"), &kit, |p| {
            p.file("node_modules/kit/q.js", "exports.x = 5;");
            p.file(
                "node_modules/kit/z/package.json",
                r#"{ "main": "../q.js" }"#,
            );
        });
    }
}

#[test]
fn a_link_inside_a_package_that_leads_elsewhere_is_followed_again() {
    for (name, entry) in [("link", ENTRY), ("link-esbuild", FALLBACK)] {
        let kit = [
            ("i.js", entry),
            ("one.js", "exports.x = 1;"),
            ("five.js", "exports.x = 5;"),
        ];
        for mode in MODES {
            let p = project(&format!("{name}-{mode}"), &kit);
            let link = p.path("node_modules/kit/z.js");
            symlink("one.js", &link).unwrap();
            assert_eq!(value(&p, mode), "1", "{name}, {mode}");
            std::fs::remove_file(&link).unwrap();
            symlink("five.js", &link).unwrap();
            assert_eq!(value(&p, mode), "5", "{name}, {mode}");
        }
    }
}

/// The names of the cached bundles that have a list of their inputs.
fn bundles(p: &Project, mode: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut folders = vec![p.path(".tt-cache").join(mode)];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            if entry.path().is_dir() {
                folders.push(entry.path());
            } else if name.starts_with("ntvdep-") || name.starts_with("mrdep-") {
                let text = std::fs::read_to_string(entry.path()).unwrap();
                assert!(text.contains("//# turbo-test-inputs="), "{name}");
                found.push(name);
            }
        }
    }
    found.sort();
    found
}

#[test]
fn the_same_package_installed_again_keeps_its_bundle() {
    let mode = MODES[0];
    let kit = [("i.js", ENTRY), ("z.js", "exports.x = 1;")];
    let p = project("again", &kit);
    assert_eq!(value(&p, mode), "1");
    let before = bundles(&p, mode);
    assert_eq!(before.len(), 1, "{before:?}");
    // a bundle that is made again would lose this
    let cache = std::fs::read_dir(p.path(".tt-cache").join(mode))
        .unwrap()
        .next()
        .unwrap();
    let cache = cache.unwrap().path().join(&before[0]);
    let text = std::fs::read_to_string(&cache).unwrap();
    std::fs::write(&cache, format!("/* kept */{text}")).unwrap();
    let old = SystemTime::now() - Duration::from_secs(1_000_000);
    for (path, source) in kit {
        let path = p.path("node_modules/kit").join(path);
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, source).unwrap();
        set_modified(&path, old);
    }
    assert_eq!(value(&p, mode), "1");
    let text = std::fs::read_to_string(&cache).unwrap();
    assert!(text.starts_with("/* kept */"), "the bundle was made again");
}

#[test]
fn a_setup_file_bundle_follows_its_imports() {
    // the bundle of whole files, with the module runner switched off
    let p = project("setup", &[("i.js", "exports.x = 0;")]);
    p.file(
        "a.test.js",
        "import { x } from '@/part'; test('a', () => { console.log('X=' + x + ';'); });",
    );
    p.file("src/part.js", "export { x } from './deep.js';");
    p.file("src/deep.js", "export const x = 1;");
    p.file(
        "tsconfig.json",
        r#"{ "compilerOptions": { "baseUrl": ".", "paths": { "@/*": ["./src/*"] } } }"#,
    );
    p.file("other/part.js", "export const x = 7;");
    let mode = "TURBO_NO_MR";
    assert_eq!(value(&p, mode), "1");
    assert_eq!(value(&p, mode), "1");
    p.file("src/deep.js", "export const x = 5;");
    assert_eq!(value(&p, mode), "5");
    p.file(
        "tsconfig.json",
        r#"{ "compilerOptions": { "baseUrl": ".", "paths": { "@/*": ["./other/*"] } } }"#,
    );
    assert_eq!(value(&p, mode), "7");
}
