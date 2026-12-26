//! Made with the picomatch of Vitest 5.1.2 (`dot: true`, `posix: true`).

use super::*;

const PATHS: [&str; 30] = [
    "a.test.ts",
    "a.browser.test.ts",
    ".hidden.ts",
    "a+b.ts",
    "src",
    "src/a.ts",
    "src/ab.ts",
    "src/bc.ts",
    "src/d.ts",
    "src/[.ts",
    "src/{a}.ts",
    "src/x.test.mts",
    "src/x.spec.cjsx",
    "src/x.test.tsx",
    "src/a/x.ts",
    "src/i/x.ts",
    "src/[id]/x.ts",
    "src/(g)/x.ts",
    "src/g/x.ts",
    "src/unit/x.ts",
    "src/deep/unit/x.ts",
    "src/unit/deep/x.ts",
    "src/.dot/x.ts",
    "lib/a.ts",
    "lib/unit",
    "lib/e2e/b/c.mts",
    "lib/__tests__/a.js",
    "lib/x-spec.ts",
    "node_modules/p/a.test.ts",
    "p/node_modules/q/a.ts",
];

/// A pattern, and the paths that it matches.
const MATCHES: &[(&str, &[&str])] = &[
    (
        "**/*.{test,spec}.?(c|m)[jt]s?(x)",
        &[
            "a.test.ts",
            "a.browser.test.ts",
            "src/x.test.mts",
            "src/x.spec.cjsx",
            "src/x.test.tsx",
            "node_modules/p/a.test.ts",
        ],
    ),
    (
        "**/*.test.ts",
        &["a.test.ts", "a.browser.test.ts", "node_modules/p/a.test.ts"],
    ),
    ("*.test.ts", &["a.test.ts", "a.browser.test.ts"]),
    (
        "src/**",
        &[
            "src",
            "src/a.ts",
            "src/ab.ts",
            "src/bc.ts",
            "src/d.ts",
            "src/[.ts",
            "src/{a}.ts",
            "src/x.test.mts",
            "src/x.spec.cjsx",
            "src/x.test.tsx",
            "src/a/x.ts",
            "src/i/x.ts",
            "src/[id]/x.ts",
            "src/(g)/x.ts",
            "src/g/x.ts",
            "src/unit/x.ts",
            "src/deep/unit/x.ts",
            "src/unit/deep/x.ts",
            "src/.dot/x.ts",
        ],
    ),
    (
        "src/**/*.ts",
        &[
            "src/a.ts",
            "src/ab.ts",
            "src/bc.ts",
            "src/d.ts",
            "src/[.ts",
            "src/{a}.ts",
            "src/a/x.ts",
            "src/i/x.ts",
            "src/[id]/x.ts",
            "src/(g)/x.ts",
            "src/g/x.ts",
            "src/unit/x.ts",
            "src/deep/unit/x.ts",
            "src/unit/deep/x.ts",
            "src/.dot/x.ts",
        ],
    ),
    ("src/**/unit/*.ts", &["src/unit/x.ts", "src/deep/unit/x.ts"]),
    (
        "**/node_modules/**",
        &["node_modules/p/a.test.ts", "p/node_modules/q/a.ts"],
    ),
    ("**/unit", &["lib/unit"]),
    (
        "src/*.ts",
        &[
            "src/a.ts",
            "src/ab.ts",
            "src/bc.ts",
            "src/d.ts",
            "src/[.ts",
            "src/{a}.ts",
        ],
    ),
    (
        "src/**.ts",
        &[
            "src/a.ts",
            "src/ab.ts",
            "src/bc.ts",
            "src/d.ts",
            "src/[.ts",
            "src/{a}.ts",
        ],
    ),
    ("src/a**/x.ts", &["src/a/x.ts"]),
    ("src/?.ts", &["src/a.ts", "src/d.ts", "src/[.ts"]),
    ("src/[id]/x.ts", &["src/i/x.ts", "src/[id]/x.ts"]),
    ("src/[!a].ts", &["src/d.ts", "src/[.ts"]),
    ("src/[a-c].ts", &["src/a.ts"]),
    ("src/(a|b).ts", &["src/a.ts"]),
    ("src/@(a|b).ts", &["src/a.ts"]),
    ("src/+(a|b).ts", &["src/a.ts", "src/ab.ts"]),
    ("src/*(a|b).ts", &["src/a.ts", "src/ab.ts"]),
    (
        "src/!(a).ts",
        &["src/bc.ts", "src/d.ts", "src/[.ts", "src/{a}.ts"],
    ),
    (
        "src/!(a|b)/*.ts",
        &[
            "src/i/x.ts",
            "src/[id]/x.ts",
            "src/(g)/x.ts",
            "src/g/x.ts",
            "src/unit/x.ts",
            "src/.dot/x.ts",
        ],
    ),
    (
        "!(src)/**/*.ts",
        &[
            "lib/a.ts",
            "lib/x-spec.ts",
            "node_modules/p/a.test.ts",
            "p/node_modules/q/a.ts",
        ],
    ),
    (
        "**/!(*.browser).test.ts",
        &["a.test.ts", "node_modules/p/a.test.ts"],
    ),
    (
        "**/!(*.browser).test.{ts,tsx}",
        &["a.test.ts", "src/x.test.tsx", "node_modules/p/a.test.ts"],
    ),
    ("src/{a,b}.ts", &["src/a.ts"]),
    (
        "src/{a,unit/**}/x.ts",
        &["src/a/x.ts", "src/unit/deep/x.ts"],
    ),
    ("src/{a}.ts", &["src/{a}.ts"]),
    ("src/{a..c}.ts", &["src/a.ts"]),
    ("src/{a,b{c,d}}.ts", &["src/a.ts", "src/bc.ts"]),
    (
        "{src,lib}/**/*.{ts,tsx}",
        &[
            "src/a.ts",
            "src/ab.ts",
            "src/bc.ts",
            "src/d.ts",
            "src/[.ts",
            "src/{a}.ts",
            "src/x.test.tsx",
            "src/a/x.ts",
            "src/i/x.ts",
            "src/[id]/x.ts",
            "src/(g)/x.ts",
            "src/g/x.ts",
            "src/unit/x.ts",
            "src/deep/unit/x.ts",
            "src/unit/deep/x.ts",
            "src/.dot/x.ts",
            "lib/a.ts",
            "lib/x-spec.ts",
        ],
    ),
    ("src/\\(g\\)/x.ts", &["src/(g)/x.ts"]),
    ("src/(g)/x.ts", &["src/(g)/x.ts", "src/g/x.ts"]),
    (
        "**",
        &[
            "a.test.ts",
            "a.browser.test.ts",
            ".hidden.ts",
            "a+b.ts",
            "src",
            "src/a.ts",
            "src/ab.ts",
            "src/bc.ts",
            "src/d.ts",
            "src/[.ts",
            "src/{a}.ts",
            "src/x.test.mts",
            "src/x.spec.cjsx",
            "src/x.test.tsx",
            "src/a/x.ts",
            "src/i/x.ts",
            "src/[id]/x.ts",
            "src/(g)/x.ts",
            "src/g/x.ts",
            "src/unit/x.ts",
            "src/deep/unit/x.ts",
            "src/unit/deep/x.ts",
            "src/.dot/x.ts",
            "lib/a.ts",
            "lib/unit",
            "lib/e2e/b/c.mts",
            "lib/__tests__/a.js",
            "lib/x-spec.ts",
            "node_modules/p/a.test.ts",
            "p/node_modules/q/a.ts",
        ],
    ),
    (
        "*",
        &[
            "a.test.ts",
            "a.browser.test.ts",
            ".hidden.ts",
            "a+b.ts",
            "src",
        ],
    ),
    (
        "**/*",
        &[
            "a.test.ts",
            "a.browser.test.ts",
            ".hidden.ts",
            "a+b.ts",
            "src",
            "src/a.ts",
            "src/ab.ts",
            "src/bc.ts",
            "src/d.ts",
            "src/[.ts",
            "src/{a}.ts",
            "src/x.test.mts",
            "src/x.spec.cjsx",
            "src/x.test.tsx",
            "src/a/x.ts",
            "src/i/x.ts",
            "src/[id]/x.ts",
            "src/(g)/x.ts",
            "src/g/x.ts",
            "src/unit/x.ts",
            "src/deep/unit/x.ts",
            "src/unit/deep/x.ts",
            "src/.dot/x.ts",
            "lib/a.ts",
            "lib/unit",
            "lib/e2e/b/c.mts",
            "lib/__tests__/a.js",
            "lib/x-spec.ts",
            "node_modules/p/a.test.ts",
            "p/node_modules/q/a.ts",
        ],
    ),
    ("**/.*", &[".hidden.ts"]),
    (
        "src/**/*",
        &[
            "src/a.ts",
            "src/ab.ts",
            "src/bc.ts",
            "src/d.ts",
            "src/[.ts",
            "src/{a}.ts",
            "src/x.test.mts",
            "src/x.spec.cjsx",
            "src/x.test.tsx",
            "src/a/x.ts",
            "src/i/x.ts",
            "src/[id]/x.ts",
            "src/(g)/x.ts",
            "src/g/x.ts",
            "src/unit/x.ts",
            "src/deep/unit/x.ts",
            "src/unit/deep/x.ts",
            "src/.dot/x.ts",
        ],
    ),
    (
        "**/*.@(ts|tsx)",
        &[
            "a.test.ts",
            "a.browser.test.ts",
            ".hidden.ts",
            "a+b.ts",
            "src/a.ts",
            "src/ab.ts",
            "src/bc.ts",
            "src/d.ts",
            "src/[.ts",
            "src/{a}.ts",
            "src/x.test.tsx",
            "src/a/x.ts",
            "src/i/x.ts",
            "src/[id]/x.ts",
            "src/(g)/x.ts",
            "src/g/x.ts",
            "src/unit/x.ts",
            "src/deep/unit/x.ts",
            "src/unit/deep/x.ts",
            "src/.dot/x.ts",
            "lib/a.ts",
            "lib/x-spec.ts",
            "node_modules/p/a.test.ts",
            "p/node_modules/q/a.ts",
        ],
    ),
    (
        "**/{unit,e2e}/**/*.?(m)ts",
        &[
            "src/unit/x.ts",
            "src/deep/unit/x.ts",
            "src/unit/deep/x.ts",
            "lib/e2e/b/c.mts",
        ],
    ),
    ("src/a.ts", &["src/a.ts"]),
    ("src/[.ts", &["src/[.ts"]),
    (
        "**/*{.test,-spec}.ts",
        &[
            "a.test.ts",
            "a.browser.test.ts",
            "lib/x-spec.ts",
            "node_modules/p/a.test.ts",
        ],
    ),
    ("**/__tests__/**/*.[jt]s?(x)", &["lib/__tests__/a.js"]),
    ("a+b.ts", &["a+b.ts"]),
    (
        "src/*/x.ts",
        &[
            "src/a/x.ts",
            "src/i/x.ts",
            "src/[id]/x.ts",
            "src/(g)/x.ts",
            "src/g/x.ts",
            "src/unit/x.ts",
            "src/.dot/x.ts",
        ],
    ),
    ("a!(b)c", &[]),
    (
        "src/!(*b).ts",
        &[
            "src/a.ts",
            "src/bc.ts",
            "src/d.ts",
            "src/[.ts",
            "src/{a}.ts",
        ],
    ),
    (
        "src/!(*b).{ts,js}",
        &[
            "src/a.ts",
            "src/bc.ts",
            "src/d.ts",
            "src/[.ts",
            "src/{a}.ts",
        ],
    ),
    (
        "src/{a,!(b)}.ts",
        &[
            "src/a.ts",
            "src/ab.ts",
            "src/d.ts",
            "src/[.ts",
            "src/{a}.ts",
        ],
    ),
    ("*.!(ts)", &["a.test.ts", "a.browser.test.ts", ".hidden.ts"]),
    (
        "src/*.!(mts)",
        &[
            "src/a.ts",
            "src/ab.ts",
            "src/bc.ts",
            "src/d.ts",
            "src/[.ts",
            "src/{a}.ts",
            "src/x.test.mts",
            "src/x.spec.cjsx",
            "src/x.test.tsx",
        ],
    ),
];

#[test]
fn a_pattern_matches_the_paths_that_picomatch_matches() {
    for (pattern, expected) in MATCHES {
        let found: Vec<&str> = PATHS
            .into_iter()
            .filter(|it| matches(pattern, it))
            .collect();
        assert_eq!(&found, expected, "{pattern}");
        assert_eq!(fault(pattern), None);
    }
}

#[test]
fn a_form_that_is_not_known_is_a_fault() {
    for pattern in ["src/!(a/b)/*.ts", "{1..10}.ts", "[[:alpha:]].ts"] {
        let fault = fault(pattern).unwrap();
        assert!(fault.starts_with(&format!("`{pattern}`: ")), "{fault}");
        assert!(!matches(pattern, "a.ts"));
    }
}

#[test]
fn a_pattern_is_taken_from_its_folder() {
    for (pattern, expected) in [
        ("./src/*.ts", "src/*.ts"),
        ("src//unit/", "src/unit"),
        ("src/../lib/*.ts", "lib/*.ts"),
        ("/app/src/**", "src/**"),
    ] {
        assert_eq!(normalized(pattern, "/app").unwrap(), expected);
    }
    for outside in ["../lib/*.ts", "/other/*.ts", "/apple/*.ts"] {
        let error = normalized(outside, "/app").unwrap_err();
        assert_eq!(error, format!("`{outside}` leads out of the folder /app"));
    }
}

#[test]
fn a_pattern_with_an_exclamation_mark_is_of_the_other_list() {
    let list = |globs: &[&str]| globs.iter().map(|it| it.to_string()).collect::<Vec<_>>();
    let include = list(&["src/*.ts", "!src/a.ts", "!(lib)/*.js"]);
    let exclude = list(&["!src/b.ts", "../other/**", "dist/"]);
    let (include, exclude) = of_walk(Some(include), exclude, Path::new("/app")).unwrap();
    assert_eq!(include.unwrap(), list(&["src/*.ts", "!(lib)/*.js"]));
    assert_eq!(exclude, list(&["src/a.ts", "dist"]));
}

#[test]
fn an_include_that_cannot_be_matched_stops() {
    for (glob, why) in [
        ("../lib/*.ts", "leads out of the folder /app"),
        ("{1..10}.ts", "the range `{1..10}` is not supported"),
    ] {
        let error = of_walk(Some(vec![glob.into()]), vec![], Path::new("/app")).unwrap_err();
        assert!(error.contains(why), "{error}");
        assert!(error.contains("TURBO_VITE_MODULES=1"), "{error}");
    }
}
