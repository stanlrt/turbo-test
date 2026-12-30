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
    let code = "const x = '🧩'; x?.alpha(x);\r\nif (x) x?.beta?.();\r\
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
    let function = r#"function kept(x) { x?.a(1); x?.b?.(); return "🧩;$c[1]++;"; }"#;
    let code = format!(r#"const \u0024c\u0024 = 4; {function}"#);
    let (script, plan) = Plan::build(&code).unwrap();
    let start = script.find("function kept").unwrap();
    let end = script.len() - CODE_SUFFIX.len();
    assert!(script[..plan.prefix].contains("($c$$,$c$$g="));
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
fn compact_nested_decisions_never_turn_a_throw_into_a_false_branch() {
    let code = "if (a){if (b()){if (c()) hit();}}";
    let (_, plan) = Plan::build(code).unwrap();
    assert_eq!(plan.decisions.len(), 3);
    for completed in [0, 1] {
        // Enter both outer arms. The last condition throws or returns false.
        let mut counts = vec![1; plan.slots];
        for decision in &plan.decisions {
            counts[decision.total] = 0;
        }
        let inner = &plan.decisions[0];
        counts[inner.then] = 0;
        counts[inner.total] = completed;
        let mut bytes = Vec::new();
        plan.write_functions(&mut bytes, &mut counts);
        let functions: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let ranges = functions[0]["ranges"].as_array().unwrap();
        for (at, _) in code.match_indices("if") {
            // Each outer arm is sampled at the next "i", not at its brace.
            let offset = (CODE_DEFINITION.len() + at) as u64;
            assert_eq!(sample(ranges, offset), completed as u64);
            assert_eq!(sample(ranges, offset + 1), 1);
        }
    }
}

#[test]
fn then_samples_can_hit_a_declaration_or_the_statement_after_an_empty_arm() {
    let code = "if (a){function f(){}}if (b);if (c()) hit();";
    let (_, plan) = Plan::build(code).unwrap();
    let f = plan.functions[1].ranges[0].slot;
    let [throwing, empty, outer] = plan.decisions.as_slice() else {
        panic!("expected three decisions");
    };
    assert_eq!(outer.sample, f);
    assert_eq!(empty.sample, throwing.total);
    // Both then arms run once, but nobody calls f and c throws.
    let mut counts = vec![0; plan.slots];
    counts[0] = 1;
    counts[outer.then] = 1;
    counts[empty.then] = 1;
    plan.write_functions(&mut Vec::new(), &mut counts);
    assert_eq!(counts[outer.total], 0);
    assert_eq!(counts[empty.total], 0);
    // A later test calling a retained f never evaluates the outer if.
    counts.fill(0);
    counts[f] = 3;
    plan.write_functions(&mut Vec::new(), &mut counts);
    assert_eq!(counts[outer.total], 0);
}

fn sample(ranges: &[serde_json::Value], offset: u64) -> u64 {
    ranges
        .iter()
        .filter_map(|range| {
            let start = range["startOffset"].as_u64()?;
            let end = range["endOffset"].as_u64()?;
            (start..end)
                .contains(&offset)
                .then_some((end - start, range["count"].as_u64()?))
        })
        .min()
        .unwrap()
        .1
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
