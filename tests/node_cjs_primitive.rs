//! An ES module Node runs (a `"type": "module"` package) importing a CommonJS module whose
//! `module.exports` is a primitive gets Node's namespace of it: `default` and `'module.exports'`
//! the value, `export *` passing `'module.exports'` on (turbo-test#193), on the module runner and
//! the ES-module graph loader. Expected: vitest 4.1.12 on the same project (Node 26 runs `pk`).
#![cfg(unix)]

mod common;
use common::{turbo_test, Project};

#[test]
fn a_primitive_module_exports_is_nodes_namespace_default() {
    for esbuild in [false, true] {
        let p = Project::new(if esbuild { "ncp-mr" } else { "ncp-graph" });
        if esbuild {
            p.with_esbuild();
        }
        p.file("package.json", r#"{"name":"ncp","type":"module"}"#);
        p.file(
            "node_modules/pk/package.json",
            r#"{"name":"pk","type":"module","exports":"./index.js"}"#,
        );
        p.file(
            "node_modules/pk/index.js",
            "import v from './c.cjs';\nimport * as ns from './c.cjs';\nexport * from './s.cjs';\nexport { v, ns };\n",
        );
        p.file("node_modules/pk/c.cjs", "module.exports = 42;\n");
        p.file("node_modules/pk/s.cjs", "module.exports = 'str';\n");
        p.file(
            "a.test.js",
            "import { test, expect } from 'vitest';\nimport * as all from 'pk';\nimport { v, ns } from 'pk';\n\
             test('a', () => { expect([v, Object.keys(ns), ns.default, Object.keys(all)]).toEqual([42, ['default', 'module.exports'], 42, ['module.exports', 'ns', 'v']]); });\n",
        );
        let r = turbo_test(&p.dir, &[], &[]);
        assert!(
            r.stdout.contains("Tests  1 passed (1)"),
            "esbuild={esbuild}\n{}",
            r.all()
        );
    }
}

/// A test file or a module of the project that imports such a package gets the value as `default`.
#[test]
fn a_primitive_module_exports_is_the_default_import_of_a_test() {
    for esbuild in [false, true] {
        let p = Project::new(if esbuild { "ncp-test-mr" } else { "ncp-test" });
        if esbuild {
            p.with_esbuild();
        }
        p.file("package.json", r#"{"name":"ncp","type":"module"}"#);
        let mut test = String::from("import { test, expect } from 'vitest';\n");
        let values = [
            "42",
            "''",
            "'/a/path'",
            "true",
            "null",
            "undefined",
            "7n",
            "-0",
            "0",
        ];
        for (n, value) in values.iter().enumerate() {
            p.file(
                &format!("node_modules/p{n}/package.json"),
                &format!(r#"{{"name":"p{n}"}}"#),
            );
            p.file(
                &format!("node_modules/p{n}/index.js"),
                &format!("module.exports = {value};\n"),
            );
            test += &format!(
                "import v{n} from 'p{n}';\nimport * as ns{n} from 'p{n}';\n\
                 test('p{n}', async () => {{\n  expect(v{n}).toBe({value});\n  expect(ns{n}.default).toBe({value});\n  \
                 expect((await import('p{n}')).default).toBe({value});\n}});\n"
            );
        }
        test += "test('a name of the value', () => expect(ns2.length).toBe(7));\n";
        p.file("all.js", "export * from 'p2';\nexport const own = 1;\n");
        p.file("node_modules/obj/package.json", r#"{"name":"obj"}"#);
        p.file("node_modules/obj/index.js", "module.exports = { a: 1 };\n");
        test += "import { default as four } from 'p0';\nimport { default as obj, a } from 'obj';\ntest('default as', () => expect([four, obj.a, a]).toEqual([42, 1, 1]));\n";
        test += "import * as all from './all.js';\ntest('re-exported', () => expect(Object.keys(all)).not.toContain('0'));\n";
        p.file("a.test.js", &test);
        let r = turbo_test(&p.dir, &[], &[]);
        assert!(
            r.stdout.contains("Tests  12 passed (12)"),
            "esbuild={esbuild}\n{}",
            r.all()
        );
    }
}

/// Jest's automock of a plain value is the value itself.
#[test]
fn an_automocked_primitive_stays_itself_under_jest() {
    let p = Project::new("ncp-jest");
    p.with_esbuild();
    p.file("package.json", "{}");
    p.file(
        "jest.config.js",
        "module.exports = { testEnvironment: 'node' };",
    );
    p.file("node_modules/num/index.js", "module.exports = 42;\n");
    p.file("own.js", "module.exports = 'text';\n");
    p.file(
        "a.test.js",
        "jest.mock('num'); jest.mock('./own');\n\
         test('a', () => expect([require('num'), require('./own'), jest.requireMock('num')]).toEqual([42, 'text', 42]));\n",
    );
    let r = turbo_test(&p.dir, &[], &[]);
    assert_eq!(r.code, Some(0), "{}", r.all());
}

/// ts-jest and babel-jest read `default` of a module that is marked as an ES module, and add none.
#[test]
fn a_marked_module_without_a_default_has_none_under_jest() {
    let p = Project::new("ncp-jest-marked");
    p.with_esbuild();
    p.file("package.json", "{}");
    p.file(
        "jest.config.js",
        "module.exports = { testEnvironment: 'node' };",
    );
    p.file(
        "node_modules/marked/index.js",
        "exports.__esModule = true; exports.y = 1;\n",
    );
    p.file(
        "a.test.js",
        "import x, { y } from 'marked'; import { default as z } from 'marked';\n\
         test('a', () => expect([x, y, z]).toEqual([undefined, 1, undefined]));\n",
    );
    let r = turbo_test(&p.dir, &[], &[]);
    assert_eq!(r.code, Some(0), "{}", r.all());
}
