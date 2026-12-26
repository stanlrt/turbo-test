use super::*;
use oxc_ast::ast::Statement;

/// What `read` makes of the default export of `source`.
fn exported<T>(
    source: &str,
    read: impl for<'s, 'a> Fn(&Config<'s, 'a>, &'a Expression<'a>) -> T,
) -> T {
    let allocator = oxc_allocator::Allocator::default();
    let parser = oxc_parser::Parser::new(&allocator, source, oxc_span::SourceType::ts());
    let program = allocator.alloc(parser.parse().program);
    let semantic = oxc_semantic::SemanticBuilder::new().build(program).semantic;
    let exported = program.body.iter().find_map(|statement| match statement {
        Statement::ExportDefaultDeclaration(it) => it.declaration.as_expression(),
        _ => None,
    });
    read(&Config::new(&semantic), exported.unwrap())
}

fn known(value: &str) -> Option<Known> {
    let source = format!("const on = !!process.env.TT_VALUE_UNSET\nexport default ({value})");
    exported(&source, |config, value| config.known(value))
}

#[test]
fn a_value_of_literals_and_the_environment_is_known() {
    std::env::remove_var("TT_VALUE_UNSET");
    std::env::set_var("TT_VALUE_SET", "yes");
    for (value, expected) in [
        ("process.env.TT_VALUE_SET === 'yes'", "true"),
        ("process.env.TT_VALUE_SET !== 'yes'", "false"),
        ("process.env.TT_VALUE_UNSET === undefined", "true"),
        ("process.env.TT_VALUE_UNSET === null", "false"),
        ("process.env.TT_VALUE_UNSET == null", "true"),
        ("process.env.TT_VALUE_UNSET ?? 'a'", "\"a\""),
        ("process.env.TT_VALUE_SET ?? 'a'", "\"yes\""),
        ("process.env['TT_VALUE_UNSET'] || 'b'", "\"b\""),
        ("process.env.TT_VALUE_SET && [1, ...['a']]", "[1.0,\"a\"]"),
        ("on ? 1 : 2", "2.0"),
        (
            "{ a: on, ...(on && { b: 1 }), c: undefined }",
            "{\"a\":false}",
        ),
        ("`${process.env.TT_VALUE_SET}-${5}`", "\"yes-5\""),
        ("process.env.VITEST", "\"true\""),
        ("!0", "true"),
    ] {
        let value = known(value).unwrap_or_else(|| panic!("{value} is not known"));
        assert_eq!(value.unwrap().to_string(), expected);
    }
    assert_eq!(known("process.env.TT_VALUE_UNSET"), Some(None));
    for unknown in [
        "f()",
        "f() ? 1 : 1",
        "[f()]",
        "1 < 2",
        "1 == '1'",
        "[] === []",
        "{ get a() { return 1 } }",
        "a.b",
    ] {
        assert_eq!(known(unknown), None, "{unknown}");
    }
}

#[test]
fn a_path_may_be_made_from_that_of_the_config() {
    let path = |value: &str| {
        let source = format!("import path, {{ join, resolve, dirname }} from 'node:path'\nimport {{ fileURLToPath }} from 'url'\nconst here = dirname(fileURLToPath(import.meta.url))\nexport default ({value})");
        exported(&source, |config, value| {
            config.known_path(value, Path::new("/app/vitest.config.ts"))
        })
    };
    for value in [
        "resolve(__dirname, 'unit')",
        "path.join(__dirname, '/unit')",
        "path.resolve('/other', import.meta.dirname, 'unit')",
        "resolve(here, 'unit')",
        "fileURLToPath(new URL('unit', import.meta.url))",
        "`${here}/unit`",
    ] {
        assert_eq!(path(value).as_deref(), Some("/app/unit"), "{value}");
    }
    assert_eq!(path("'unit'").as_deref(), Some("unit"));
    for unknown in [
        "find('unit')",
        "resolve(find())",
        "new URL('https://example.com/unit')",
    ] {
        assert_eq!(path(unknown), None, "{unknown}");
    }
}
