//! Whether a Vitest config means only what its text says. `test` must be a literal: no condition, no
//! call and no spread of an object. Everything else is a doubt, and the project's own Vitest is asked
//! (`launcher::ask_vitest`). There is no guess here: a form that is not listed is a doubt. What a
//! plugin does to `test` in its `config()` hook is not seen.

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, ArrayExpressionElement, CallExpression, ExportDefaultDeclarationKind, Expression,
    IdentifierReference, ImportDeclaration, ObjectExpression, ObjectProperty, ObjectPropertyKind,
    PropertyKey, PropertyKind, Statement, UnaryOperator,
};
use oxc_ast::AstKind;
use oxc_parser::Parser;
use oxc_semantic::{Semantic, SemanticBuilder};
use oxc_span::{GetSpan, SourceType, Span};
use std::path::Path;

/// A setting that the text does not tell.
#[derive(Clone, Debug, PartialEq)]
pub struct Doubt {
    /// Its path in `test` (`coverage.thresholds`); empty when it can be any setting.
    pub setting: String,
    /// `file:line:column`
    pub place: String,
}

/// The settings without which tests are left out, or a failure is not seen.
const DECISIVE: [&str; 13] = [
    "allowOnly",
    "coverage",
    "coverage.thresholds",
    "dir",
    "exclude",
    "include",
    "includeSource",
    "projects",
    "root",
    "strictTags",
    "tags",
    "tagsFilter",
    "testNamePattern",
];

impl Doubt {
    pub fn is_decisive(&self) -> bool {
        let is_in_thresholds = self.setting.starts_with("coverage.thresholds");
        is_in_thresholds || self.setting.is_empty() || DECISIVE.contains(&self.setting.as_str())
    }
}

/// What the config `text` (the file at `path`) leaves open.
pub fn doubts(text: &str, path: &Path) -> Vec<Doubt> {
    let allocator = Allocator::default();
    let source_type = SourceType::from_path(path).unwrap_or_default();
    let parsed = Parser::new(&allocator, text, source_type).parse();
    let mut found = Vec::new();
    if parsed.errors.is_empty() {
        let program = allocator.alloc(parsed.program);
        let semantic = SemanticBuilder::new().build(program).semantic;
        let reader = Reader {
            semantic: &semantic,
        };
        reader.program(&program.body, &mut found);
    } else {
        found.push((String::new(), Span::default()));
    }
    let doubt = |(setting, at): (String, Span)| Doubt {
        setting,
        place: crate::config_export::place(text, path, at.start),
    };
    found.into_iter().map(doubt).collect()
}

type Found = Vec<(String, Span)>;

struct Reader<'s, 'a> {
    semantic: &'s Semantic<'a>,
}

impl<'a> Reader<'_, 'a> {
    fn program(&self, body: &'a [Statement<'a>], found: &mut Found) {
        let config = body.iter().find_map(|statement| match statement {
            Statement::ExportDefaultDeclaration(it) => Some(&it.declaration),
            _ => None,
        });
        match config.and_then(ExportDefaultDeclarationKind::as_expression) {
            Some(config) => self.config(config, found),
            None => found.push((String::new(), Span::default())),
        }
    }

    fn config(&self, config: &'a Expression<'a>, found: &mut Found) {
        let config = self.value(config);
        let argument = match config {
            Expression::CallExpression(call) => self.defined(call).unwrap_or(config),
            config => config,
        };
        let Expression::ObjectExpression(object) = self.value(argument) else {
            return found.push((String::new(), argument.span()));
        };
        for option in &object.properties {
            match named(option) {
                Some(("test", it)) => self.test(&it.value, found),
                Some(("root", it)) => found.push(("root".into(), it.span)),
                Some(_) => {}
                None => found.push((String::new(), option.span())),
            }
        }
    }

    /// The argument of `defineConfig(…)`.
    fn defined(&self, call: &'a CallExpression<'a>) -> Option<&'a Expression<'a>> {
        let Expression::Identifier(callee) = &call.callee else {
            return None;
        };
        let (name, import) = self.import(callee)?;
        let is_helper = matches!(name, "defineConfig" | "defineProject")
            && matches!(import.source.value.as_str(), "vite" | "vitest/config");
        let [argument] = call.arguments.as_slice() else {
            return None;
        };
        argument.as_expression().filter(|_| is_helper)
    }

    fn test(&self, test: &'a Expression<'a>, found: &mut Found) {
        let Expression::ObjectExpression(options) = self.value(test) else {
            return found.push((String::new(), test.span()));
        };
        for option in &options.properties {
            match named(option) {
                Some((name @ ("projects" | "root" | "workspace"), it)) => {
                    let name = name.replace("workspace", "projects");
                    found.push((name, it.span));
                }
                Some(("coverage", it)) => self.coverage(&it.value, found),
                Some((_, it)) if self.is_literal(&it.value) => {}
                Some((name, it)) => found.push((name.to_string(), it.value.span())),
                None => found.push((name_of(option).unwrap_or_default().into(), option.span())),
            }
        }
    }

    /// Each option for itself: only the thresholds are decisive.
    fn coverage(&self, coverage: &'a Expression<'a>, found: &mut Found) {
        let Expression::ObjectExpression(options) = self.value(coverage) else {
            return found.push(("coverage".into(), coverage.span()));
        };
        for option in &options.properties {
            match named(option) {
                Some((_, it)) if self.is_literal(&it.value) => {}
                Some((name, it)) => found.push((format!("coverage.{name}"), it.value.span())),
                None => found.push(("coverage".into(), option.span())),
            }
        }
    }

    /// The value itself, or that of a `const` which nothing else uses.
    fn value(&self, value: &'a Expression<'a>) -> &'a Expression<'a> {
        let value = value.get_inner_expression();
        let Expression::Identifier(id) = value else {
            return value;
        };
        let constant = self.constant(id).map(Expression::get_inner_expression);
        constant.unwrap_or(value)
    }

    fn constant(&self, id: &IdentifierReference<'a>) -> Option<&'a Expression<'a>> {
        let scoping = self.semantic.scoping();
        let symbol = scoping.get_reference(id.reference_id.get()?).symbol_id()?;
        let declaration = self
            .semantic
            .nodes()
            .kind(scoping.symbol_declaration(symbol));
        let AstKind::VariableDeclarator(it) = declaration else {
            return None;
        };
        let is_plain = it.kind.is_const() && it.id.is_binding_identifier();
        let is_used_once = scoping.get_resolved_references(symbol).count() == 1;
        it.init.as_ref().filter(|_| is_plain && is_used_once)
    }

    /// The name that `id` is imported by, and the import.
    fn import(&self, id: &IdentifierReference<'a>) -> Option<(&'a str, &'a ImportDeclaration<'a>)> {
        let (nodes, scoping) = (self.semantic.nodes(), self.semantic.scoping());
        let symbol = scoping.get_reference(id.reference_id.get()?).symbol_id()?;
        let declaration = scoping.symbol_declaration(symbol);
        let AstKind::ImportDeclaration(import) = nodes.parent_kind(declaration) else {
            return None;
        };
        let name = match nodes.kind(declaration) {
            AstKind::ImportSpecifier(it) => it.imported.name().as_str(),
            _ => "",
        };
        Some((name, import))
    }

    fn is_literal(&self, value: &'a Expression<'a>) -> bool {
        match self.value(value) {
            Expression::StringLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
            | Expression::RegExpLiteral(_) => true,
            Expression::TemplateLiteral(it) => it.expressions.is_empty(),
            Expression::UnaryExpression(it) => {
                it.operator == UnaryOperator::UnaryNegation && it.argument.is_number_literal()
            }
            Expression::ArrayExpression(it) => it.elements.iter().all(|it| self.is_item(it)),
            Expression::ObjectExpression(it) => self.is_object(it),
            Expression::CallExpression(it) => self.is_own_path(it),
            _ => false,
        }
    }

    fn is_item(&self, item: &'a ArrayExpressionElement<'a>) -> bool {
        match item {
            ArrayExpressionElement::SpreadElement(it) => self.is_default(&it.argument),
            item => item.as_expression().is_some_and(|it| self.is_literal(it)),
        }
    }

    fn is_object(&self, object: &'a ObjectExpression<'a>) -> bool {
        let mut options = object.properties.iter();
        options.all(|option| named(option).is_some_and(|(_, it)| self.is_literal(&it.value)))
    }

    /// `configDefaults.include` or `configDefaults.exclude`
    fn is_default(&self, value: &'a Expression<'a>) -> bool {
        let Expression::StaticMemberExpression(member) = value else {
            return false;
        };
        let Expression::Identifier(object) = &member.object else {
            return false;
        };
        matches!(member.property.name.as_str(), "include" | "exclude")
            && self.import(object).is_some_and(|(name, import)| {
                name == "configDefaults" && import.source.value == "vitest/config"
            })
    }

    /// `resolve(__dirname, 'folder')`, also of `join` and as a member of `path`.
    fn is_own_path(&self, call: &'a CallExpression<'a>) -> bool {
        let (name, object) = match &call.callee {
            Expression::Identifier(id) => (None, id),
            Expression::StaticMemberExpression(it) => match &it.object {
                Expression::Identifier(id) => (Some(it.property.name.as_str()), id),
                _ => return false,
            },
            _ => return false,
        };
        let is_path = self.import(object).is_some_and(|(imported, import)| {
            matches!(import.source.value.as_str(), "path" | "node:path")
                && matches!(name.unwrap_or(imported), "join" | "resolve")
        });
        let [Argument::Identifier(folder), parts @ ..] = call.arguments.as_slice() else {
            return false;
        };
        let is_text = |part: &Argument| matches!(part, Argument::StringLiteral(_));
        is_path && folder.name == "__dirname" && parts.iter().all(is_text)
    }
}

/// The name of an option, when it is written as such.
fn name_of<'a>(option: &'a ObjectPropertyKind<'a>) -> Option<&'a str> {
    let ObjectPropertyKind::ObjectProperty(it) = option else {
        return None;
    };
    match &it.key {
        PropertyKey::StaticIdentifier(name) => Some(name.name.as_str()),
        PropertyKey::StringLiteral(name) if !it.computed => Some(name.value.as_str()),
        _ => None,
    }
}

/// The name and the property of `name: value`.
fn named<'a>(option: &'a ObjectPropertyKind<'a>) -> Option<(&'a str, &'a ObjectProperty<'a>)> {
    let ObjectPropertyKind::ObjectProperty(it) = option else {
        return None;
    };
    let is_plain = it.kind == PropertyKind::Init && !it.method;
    name_of(option)
        .filter(|_| is_plain)
        .map(|name| (name, &**it))
}

#[cfg(test)]
#[path = "certain_config_tests.rs"]
mod tests;
