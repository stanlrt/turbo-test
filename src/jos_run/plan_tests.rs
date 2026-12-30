use super::*;

fn location(code: &str, marker: &str) -> (u32, u32) {
    let before = &code[..code.find(marker).unwrap()];
    let line = before
        .rsplit(['\n', '\r', '\u{2028}', '\u{2029}'])
        .next()
        .unwrap();
    (
        line.encode_utf16().count() as u32 + 1,
        before.encode_utf16().count() as u32,
    )
}

#[test]
fn original_positions_survive_astral_text_nested_probes_and_all_js_line_endings() {
    let code = "const x = '🧩'; alpha(x);\r\nif (x) beta(x);\r\
                const y = x ? gamma() : 0;\u{2028}x && delta();\u{2029}epsilon();\nzeta();";
    let (script, plan) = Plan::build(code).unwrap();
    for (i, name) in ["alpha", "beta", "gamma", "delta", "epsilon", "zeta"]
        .iter()
        .enumerate()
    {
        let line = (i + 1) as u32;
        let (col, at) = location(&script[plan.prefix..], name);
        let (want_col, want_at) = location(code, name);
        let (column_shift, script_shift) = plan.corrections(line, col);
        let position = plan.prefix as u32 + at - script_shift;
        assert_eq!(col - column_shift, want_col);
        assert_eq!(position, CODE_DEFINITION.len() as u32 + want_at);
        assert!(plan.matches_position(line, want_col, position));
        assert!(!plan.matches_position(line, want_col, position + 1));
    }
    assert!(!plan.matches_position(0, 1, 0));
}

#[test]
fn escaped_bindings_and_user_text_cannot_be_mistaken_for_a_counter() {
    let function = r#"function kept() { return "🧩;$c[1]++;"; }"#;
    let code = format!(r#"const \u0024c\u0024 = 4; {function}"#);
    let (script, plan) = Plan::build(&code).unwrap();
    let start = script.find("function kept").unwrap();
    let end = script.len() - CODE_SUFFIX.len();
    assert!(script[..plan.prefix].contains("$c$$=>"));
    assert_eq!(
        plan.original_function(&script, &script[start..end]),
        Some(function)
    );
    assert!(plan.original_function(&script, "foreign()").is_none());
}

#[test]
fn invalid_source_is_left_to_the_native_compiler() {
    assert!(Plan::build("const = ;").is_none());
}

#[test]
fn raw_function_names_follow_bindings_methods_and_explicit_names() {
    let code = r#"
        const arrow = () => 1, named = function original() {};
        const obj = { run: () => 2, get value() { return 1; } };
        class Box { set item(x) {} }
        let callback;
        callback = () => 3;
    "#;
    let (_, plan) = Plan::build(code).unwrap();
    let names: Vec<_> = plan.functions.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "",
            "arrow",
            "original",
            "run",
            "get value",
            "set item",
            "callback"
        ]
    );
}
