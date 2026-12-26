//! Unit tests for `tags_config.rs`: vitest's `tags`, `tagsFilter` and `strictTags`, and the `@module-tag` docblock tags.

use super::*;
use std::path::Path;

fn config(source: &str) -> Result<TagsConfig, String> {
    let test = crate::config_text::test(source, Path::new("vitest.config.ts"));
    read(std::iter::once(&*test))
}

/// The `test.tags` definitions of `export default { test: { <body> } }`.
fn defs(body: &str) -> serde_json::Value {
    let source = format!("export default {{ test: {{ {body} }} }}");
    let json = config(&source).unwrap().definitions.expect("a tags list");
    serde_json::from_str(&json).unwrap()
}

fn rejected(body: &str) -> String {
    config(&format!("export default {{ test: {{ {body} }} }}")).expect_err("wrong in Vitest too")
}

#[test]
fn definitions_read_name_description_and_options() {
    let defs = defs(
        "tags: [
        { name: 'fast' },
        { name: \"slow\", description: 'takes long', timeout: 30000, priority: 2 },
        { 'name': `flaky`, retry: 2, repeats: 3, meta: { owner: 'qa' } },
    ]",
    );
    assert_eq!(defs.as_array().unwrap().len(), 3);
    assert_eq!(defs[0], serde_json::json!({ "name": "fast" }));
    assert_eq!(
        defs[1],
        serde_json::json!({ "name": "slow", "description": "takes long", "timeout": 30000, "priority": 2 })
    );
    assert_eq!(
        defs[2],
        serde_json::json!({ "name": "flaky", "retry": 2, "repeats": 3, "meta": { "owner": "qa" } })
    );
}

#[test]
fn definitions_read_only_their_own_top_level_keys() {
    let defs = defs("tags: [{ name: 'a', description: 'timeout: 5, retry: 9', meta: { timeout: 1, retry: 2 } }]");
    assert_eq!(
        defs[0],
        serde_json::json!({ "name": "a", "description": "timeout: 5, retry: 9", "meta": { "timeout": 1, "retry": 2 } })
    );
}

#[test]
fn definitions_take_every_test_option_of_vitest() {
    let defs = defs(
        "tags: [{ name: 'live', description: 'd', priority: 1, timeout: 600_000, retry: 2, repeats: 3,
            concurrent: true, skip: true, only: false, todo: false, fails: true,
            meta: { owner: 'qa', list: [1, 'x', null, -2], nested: { ok: true } } }]",
    );
    assert_eq!(
        defs[0],
        serde_json::json!({ "name": "live", "description": "d", "priority": 1, "timeout": 600000,
            "retry": 2, "repeats": 3, "concurrent": true, "skip": true, "only": false,
            "todo": false, "fails": true,
            "meta": { "owner": "qa", "list": [1, "x", null, -2], "nested": { "ok": true } } })
    );
}

#[test]
fn definitions_decode_every_kind_of_escape() {
    let defs =
        defs(r#"tags: [{ name: 'it\'s,"ok"', description: "a\r\n\t\0\x41\u0042\u{43}\\" }]"#);
    assert_eq!(defs[0]["name"], "it's,\"ok\"");
    assert_eq!(defs[0]["description"], "a\r\n\t\0ABC\\");
}

#[test]
fn non_ascii_config_text_is_read() {
    let source = "const café = 'é'\n// naïve — ünïcode\nexport default { test: { tags: [{ name: 'données', description: '日本語' }], tagsFilter: ['données'] } }";
    let tags = config(source).unwrap();
    assert!(tags.definitions.unwrap().contains("données"));
    assert_eq!(tags.filter, ["données"]);
}

#[test]
fn comments_may_sit_anywhere() {
    let source = "export default { test: { /* a */ tags /* b */ : /* c */ [ // d\n\
        { name: 'a', // note\n timeout: 5 /* e */ }, // f\n\
        /* g */ { name: 'b' } // h\n ], tagsFilter: [ // i\n 'a' // j\n ] } }";
    let tags = config(source).unwrap();
    let defs: serde_json::Value = serde_json::from_str(&tags.definitions.unwrap()).unwrap();
    assert_eq!(defs[0], serde_json::json!({ "name": "a", "timeout": 5 }));
    assert_eq!(defs[1], serde_json::json!({ "name": "b" }));
    assert_eq!(tags.filter, ["a"]);
}

#[test]
fn regex_literals_and_templates_do_not_hide_the_tags() {
    let source = "const a = /^@\\//, b = /\\/*/, c = /['\"]/, d = `x${`y${1}`}z`, e = \"/*\"\n\
        export default { test: { include: [/['\"`]/.source], tags: [{ name: 'a' }], \
        tagsFilter: ['a'], strictTags: false } }";
    let tags = config(source).unwrap();
    assert_eq!(tags.definitions.as_deref(), Some(r#"[{"name":"a"}]"#));
    assert_eq!(tags.filter, ["a"]);
    assert!(tags.strict_off);
}

#[test]
fn quoted_keys_are_found() {
    let source = "export default { 'test': { \"tags\": [{ 'name': 'a' }], 'tagsFilter': ['a'], \"strictTags\": false } }";
    let tags = config(source).unwrap();
    assert_eq!(tags.definitions.as_deref(), Some(r#"[{"name":"a"}]"#));
    assert_eq!(tags.filter, ["a"]);
    assert!(tags.strict_off);
}

#[test]
fn only_a_literal_false_turns_strict_tags_off() {
    for (body, off) in [
        ("strictTags: false", true),
        ("strictTags: (false)", true),
        ("strictTags: true", false),
        ("", false),
    ] {
        let source = format!("export default {{ test: {{ {body} }} }}");
        assert_eq!(config(&source).unwrap().strict_off, off, "{body}");
    }
    assert!(
        !config("// strictTags: false\nexport default {}")
            .unwrap()
            .strict_off
    );
}

#[test]
fn nothing_is_found_where_there_are_no_tag_keys() {
    assert_eq!(
        config("export default { test: {} }"),
        Ok(TagsConfig::default())
    );
    let source =
        "const tags = []\n// tags: [{ name: 'old' }]\n/* tags: oops */\nconst s = 'tags: nope'\n\
        export default { test: { tags: [{ name: 'real' }] } }";
    assert_eq!(
        config(source).unwrap().definitions.as_deref(),
        Some(r#"[{"name":"real"}]"#)
    );
    let empty = "export default { test: { fileTags: [], tags: [] } }";
    assert_eq!(config(empty), Ok(TagsConfig::default()));
}

#[test]
fn resolved_definitions_get_the_same_check() {
    let ok = serde_json::json!({ "name": "a", "skip": true, "timeout": "Infinity", "meta": {} });
    assert_eq!(tag_definition(0, &ok), Ok(ok.clone()));
    for (raw, message) in [
        (serde_json::json!("a"), "must be an object literal"),
        (serde_json::json!({ "skip": true }), "tag #3 needs a `name`"),
        (
            serde_json::json!({ "name": "a", "skip": "yes" }),
            "option `skip` must be true or false",
        ),
        (
            serde_json::json!({ "name": "a", "retry": "Infinity" }),
            "option `retry` must be a number",
        ),
        (
            serde_json::json!({ "name": "a", "bogus": 1 }),
            "option `bogus` is not an option",
        ),
    ] {
        let error = tag_definition(2, &raw).unwrap_err();
        assert!(error.contains(message), "{raw}: {error}");
    }
}

#[test]
fn tags_filter_must_be_an_array_of_strings() {
    for body in ["tagsFilter: 'db && !slow'", "tagsFilter: 'a'"] {
        assert_eq!(rejected(body), FILTER_NOT_ARRAY);
    }
    let source = "export default { test: { tagsFilter: [\"a || b\", 'c, d', `e`] } }";
    assert_eq!(config(source).unwrap().filter, ["a || b", "c, d", "e"]);
}

#[test]
fn module_tags_come_from_comment_leads() {
    let src = "/**\n * @module-tag db\n * @module-tag slow/disk\n */\n// @module-tag unit-fast\nimport x from 'x'\n";
    assert_eq!(module_tags(src), ["db", "slow/disk", "unit-fast"]);
}

#[test]
fn module_tags_ignore_text_that_is_not_a_tag_comment() {
    assert!(module_tags("const s = '@module-tag db'\n").is_empty());
    assert!(module_tags("// @module-tagdb\n").is_empty());
    assert!(module_tags("// @module-tag\n").is_empty());
    assert!(module_tags("// @module-tag   \n").is_empty());
    assert!(module_tags("it('x', () => {})\n").is_empty());
}

#[test]
fn module_tags_match_the_regex_vitest_uses() {
    // `(\/\/|\*)\s*@module-tag\s+([\w\-/]+)\b`, a match searching on after the previous one
    for (src, tags) in [
        ("// @module-tag db-\n", &["db"][..]),
        ("// @module-tag a/b/\n", &["a/b"]),
        ("// @module-tag -x\n", &["-x"]),
        ("// @module-tag -\n", &[]),
        ("// @module-tag //\n", &[]),
        ("/** @module-tag a */", &["a"]),
        ("//@module-tag   é\n", &[]),
        ("// @module-tag a // @module-tag b\n", &["a", "b"]),
        ("// @module-tag a @module-tag b\n", &["a"]),
        ("/* x @module-tag a */\n// @module-tag b\n", &["b"]),
        ("// @module-tag a.b\n", &["a"]),
        ("// @module-tag café\n", &["caf"]),
    ] {
        assert_eq!(module_tags(src), tags, "{src:?}");
    }
}

fn resolved(projects: &[serde_json::Value]) -> Result<TagsConfig, String> {
    read(projects.iter())
}

#[test]
fn resolved_config_reads_every_option_filter_and_strictness() {
    let config = resolved(&[serde_json::json!({
        "tags": [
            { "name": "fast" },
            { "name": "live", "skip": true, "timeout": 600000, "retry": 1, "meta": { "owner": "qa" } },
            { "name": "slow", "priority": "Infinity" },
        ],
        "tagsFilter": ["fast", "!slow"],
        "strictTags": false,
    })])
    .unwrap();
    let defs: serde_json::Value = serde_json::from_str(&config.definitions.unwrap()).unwrap();
    assert_eq!(defs[1]["skip"], true);
    assert_eq!(defs[1]["meta"]["owner"], "qa");
    assert_eq!(defs[2]["priority"], "Infinity");
    assert_eq!(config.filter, ["fast", "!slow"]);
    assert!(config.strict_off);
}

#[test]
fn resolved_config_without_tags_is_empty() {
    let config = resolved(&[serde_json::json!({ "tags": [], "strictTags": true })]).unwrap();
    assert_eq!(config, TagsConfig::default());
}

#[test]
fn resolved_config_errors_are_the_config_file_errors() {
    let message = |project: serde_json::Value| resolved(&[project]).expect_err("rejected");
    assert!(message(serde_json::json!({ "tags": "fast" })).contains("not an array literal"));
    let fault = |tag: serde_json::Value| {
        let read = resolved(&[serde_json::json!({ "tags": [tag] })]);
        read.unwrap().fault.expect("a fault")
    };
    assert!(fault("fast".into()).contains("must be an object literal"));
    assert!(fault(serde_json::json!({ "timeout": 1 })).contains("needs a `name` string literal"));
    assert!(fault(serde_json::json!({ "name": "a", "retry": "x" }))
        .contains("option `retry` must be a number"));
    assert!(fault(serde_json::json!({ "name": "a", "tags": [] }))
        .contains("option `tags` is not an option"));
    assert_eq!(
        message(serde_json::json!({ "tagsFilter": "fast" })),
        FILTER_NOT_ARRAY
    );
    assert_eq!(
        message(serde_json::json!({ "tagsFilter": [1] })),
        "test.tagsFilter must hold string literals"
    );
}

#[test]
fn resolved_projects_must_agree() {
    let read = resolved(&[
        serde_json::json!({ "tagsFilter": ["a"], "strictTags": true, "tags": [{ "name": "a" }, { "name": "b" }] }),
        serde_json::json!({ "tagsFilter": ["b"], "strictTags": false, "tags": [{ "name": "a", "retry": 1 }] }),
    ])
    .unwrap();
    assert!(read.filter_fault.unwrap().contains("differ in tagsFilter"));
    assert!(read.strict_fault.unwrap().contains("differ in strictTags"));
    assert!(read.fault.unwrap().contains("the tag \"a\" differently"));
    assert_eq!(read.definitions.as_deref(), Some(r#"[{"name":"b"}]"#));
    let same = serde_json::json!({ "tagsFilter": ["a"], "tags": [{ "name": "a" }] });
    let read = resolved(&[same.clone(), same]).unwrap();
    assert_eq!(read.filter, ["a"]);
    assert_eq!(
        (read.fault, read.filter_fault, read.strict_fault),
        (None, None, None)
    );
}

#[test]
fn names_and_priorities_are_checked_as_vitest_does() {
    for (tags, message) in [
        ("{ name: 'a' }, { name: 'a' }", "\"a\" is already defined"),
        (
            "{ name: '' }",
            "must have a \"name\" property, received: {\"name\":\"\"}",
        ),
        ("{ name: 'a\\tb' }", "cannot contain spaces."),
        (
            "{ name: 'a|b' }",
            "cannot contain \"!\", \"*\", \"&\", \"|\", \"(\", or \")\".",
        ),
        (
            "{ name: 'NOT' }",
            "cannot be a logical operator like \"and\", \"or\", \"not\".",
        ),
        (
            "{ name: 'a', priority: -1 }",
            "Tag \"a\": priority must be a non-negative number.",
        ),
    ] {
        let error = rejected(&format!("tags: [{tags}]"));
        assert!(error.contains(message), "{tags}: {error}");
    }
    defs("tags: [{ name: 'android', priority: 0 }, { name: 'a-b/c.d' }]");
    let twice = serde_json::json!({ "tags": [{ "name": "a" }, { "name": "a" }] });
    assert!(resolved(&[twice]).unwrap_err().contains("already defined"));
}
