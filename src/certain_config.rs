//! Whether a Vitest config means only what its text says. `test` must be a literal: no condition, no
//! call and no spread of an object. Everything else is a doubt, and the project's own Vitest is asked
//! (`launcher::ask_vitest`). There is no guess here: a form that is not listed is a doubt. What a
//! plugin of another module does to `test` in its hooks is not seen.

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, ArrayExpressionElement, AssignmentExpression, CallExpression, Expression,
    IdentifierReference, ImportDeclaration, ObjectExpression, ObjectProperty, ObjectPropertyKind,
    Program, PropertyKey, PropertyKind, Statement, UnaryOperator,
};
use oxc_ast::AstKind;
use oxc_parser::Parser;
use oxc_semantic::{Semantic, SemanticBuilder};
use oxc_span::{GetSpan, SourceType, Span};
use std::collections::HashSet;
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
    let found = with_reader(
        text,
        |reader, program| {
            let mut found = Vec::new();
            match reader.root(&program.body) {
                Some(config) => {
                    reader.config(config, &mut found);
                    found.extend(reader.hook().map(|at| (String::new(), at)));
                }
                None => found.push((String::new(), exported_at(&program.body))),
            }
            found
        },
        path,
    );
    let found = found.unwrap_or_else(|| vec![(String::new(), Span::default())]);
    let doubt = |(setting, at): (String, Span)| Doubt {
        setting,
        place: place(text, path, at.start),
    };
    found.into_iter().map(doubt).collect()
}

/// `file:line:column` of an offset.
pub fn place(text: &str, path: &Path, at: u32) -> String {
    let before = &text[..at as usize];
    let line = before.matches('\n').count() + 1;
    let column = before.chars().rev().take_while(|c| *c != '\n').count() + 1;
    let file = path.file_name().unwrap_or_default().to_string_lossy();
    format!("{file}:{line}:{column}")
}

/// Read the config `text` (the file at `path`); `None` when it does not parse.
pub fn with_reader<T>(
    text: &str,
    read: impl for<'s, 'a> FnOnce(&Reader<'s, 'a>, &'a Program<'a>) -> T,
    path: &Path,
) -> Option<T> {
    let allocator = Allocator::default();
    let source_type = SourceType::from_path(path).unwrap_or_default();
    let parsed = Parser::new(&allocator, text, source_type).parse();
    if !parsed.errors.is_empty() {
        return None;
    }
    let program = allocator.alloc(parsed.program);
    let semantic = SemanticBuilder::new().build(program).semantic;
    let reader = Reader {
        semantic: &semantic,
        text,
        path,
    };
    Some(read(&reader, program))
}

type Found = Vec<(String, Span)>;

pub struct Reader<'s, 'a> {
    semantic: &'s Semantic<'a>,
    text: &'a str,
    path: &'s Path,
}

/// The value of `export default …`, else of `module.exports = …`.
fn exported<'a>(body: &'a [Statement<'a>]) -> Option<&'a Expression<'a>> {
    let export = body.iter().find_map(|statement| match statement {
        Statement::ExportDefaultDeclaration(it) => Some(it.declaration.as_expression()),
        _ => None,
    });
    export.unwrap_or_else(|| body.iter().find_map(common_export))
}

fn common_export<'a>(statement: &'a Statement<'a>) -> Option<&'a Expression<'a>> {
    let Statement::ExpressionStatement(statement) = statement else {
        return None;
    };
    let Expression::AssignmentExpression(it) = &statement.expression else {
        return None;
    };
    let target = it.left.as_member_expression()?;
    let is_module = target.object().is_specific_id("module");
    let is_export = is_module && target.static_property_name() == Some("exports");
    (is_export && it.operator.is_assign()).then_some(&it.right)
}

fn exported_at(body: &[Statement]) -> Span {
    exported(body).map(GetSpan::span).unwrap_or_default()
}

impl<'a> Reader<'_, 'a> {
    pub fn code(&self, at: Span) -> String {
        at.source_text(self.text).to_string()
    }

    /// Whether nothing else is done with `module` and `exports`.
    fn is_only_export(&self) -> bool {
        let open = self.semantic.scoping().root_unresolved_references();
        let uses = |name: &str| {
            open.iter()
                .filter(|it| *it.0 == name)
                .map(|it| it.1.len())
                .sum::<usize>()
        };
        uses("module") <= 1 && uses("exports") == 0
    }

    /// The object that the file exports, also through `defineConfig`.
    pub fn root(&self, body: &'a [Statement<'a>]) -> Option<&'a ObjectExpression<'a>> {
        let config = self.value(exported(body).filter(|_| self.is_only_export())?);
        let config = match config {
            Expression::CallExpression(call) => self.value(self.defined(call)?),
            config => config,
        };
        match config {
            Expression::ObjectExpression(config) => Some(config),
            _ => None,
        }
    }

    fn config(&self, config: &'a ObjectExpression<'a>, found: &mut Found) {
        for option in &config.properties {
            match named(option) {
                Some(("test", it)) => self.test(&it.value, found),
                Some(("root", it)) => found.push(("root".into(), it.span)),
                // (Vite takes it for the config of a compiled module)
                Some(("default", it)) => found.push((String::new(), it.span)),
                Some(_) => {}
                None => found.push((String::new(), option.span())),
            }
        }
    }

    /// A hook that a plugin in this file has, or may have, and that can change the config.
    fn hook(&self) -> Option<Span> {
        let nodes = self.semantic.nodes().iter();
        nodes.map(|node| node.kind()).find_map(|node| match node {
            AstKind::ObjectProperty(it) if is_hook(it.key.static_name().as_deref()) => {
                (it.method || !self.is_literal(&it.value)).then_some(it.span)
            }
            AstKind::MethodDefinition(it) if is_hook(it.key.static_name().as_deref()) => {
                Some(it.span)
            }
            AstKind::PropertyDefinition(it) if is_hook(it.key.static_name().as_deref()) => {
                Some(it.span)
            }
            AstKind::AssignmentExpression(it) => is_hook(assigned(it)).then_some(it.span),
            _ => None,
        })
    }

    /// The argument of `defineConfig(…)`.
    fn defined(&self, call: &'a CallExpression<'a>) -> Option<&'a Expression<'a>> {
        let (name, module) = self.called(&call.callee)?;
        let is_helper = matches!(name, "defineConfig" | "defineProject")
            && matches!(module, "vite" | "vitest/config");
        let [argument] = call.arguments.as_slice() else {
            return None;
        };
        argument.as_expression().filter(|_| is_helper)
    }

    fn test(&self, test: &'a Expression<'a>, found: &mut Found) {
        let Expression::ObjectExpression(options) = self.value(test) else {
            return found.push((String::new(), test.span()));
        };
        let mut names = HashSet::new();
        for option in &options.properties {
            match named(option) {
                Some((name, it)) if !names.insert(name) => found.push((name.into(), it.span)),
                Some((name @ ("projects" | "root" | "workspace"), it)) => {
                    let name = name.replace("workspace", "projects");
                    found.push((name, it.span));
                }
                Some(("coverage", it)) => self.coverage(&it.value, found),
                Some((name, it)) if self.is_literal(&it.value) && self.is_list(name, it) => {}
                Some((name, it)) => found.push((name.to_string(), it.value.span())),
                None => found.push((name_of(option).unwrap_or_default().into(), option.span())),
            }
        }
    }

    /// Vitest refuses patterns that are no list of texts.
    fn is_list(&self, name: &str, option: &'a ObjectProperty<'a>) -> bool {
        if !matches!(name, "include" | "exclude" | "includeSource") {
            return true;
        }
        let Expression::ArrayExpression(list) = self.value(&option.value) else {
            return false;
        };
        let is_text = |item: &'a ArrayExpressionElement<'a>| {
            let item = item.as_expression().map(|item| self.value(item));
            item.is_none_or(|item| {
                item.is_string_literal()
                    || matches!(
                        item,
                        Expression::TemplateLiteral(_) | Expression::CallExpression(_)
                    )
            })
        };
        list.elements.iter().all(is_text)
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
    pub fn value(&self, value: &'a Expression<'a>) -> &'a Expression<'a> {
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
            Expression::CallExpression(it) => self.own_path(it).is_some(),
            _ => false,
        }
    }

    fn is_item(&self, item: &'a ArrayExpressionElement<'a>) -> bool {
        match item {
            ArrayExpressionElement::SpreadElement(it) => self.default_list(&it.argument).is_some(),
            item => item.as_expression().is_some_and(|it| self.is_literal(it)),
        }
    }

    fn is_object(&self, object: &'a ObjectExpression<'a>) -> bool {
        let mut options = object.properties.iter();
        options.all(|option| named(option).is_some_and(|(_, it)| self.is_literal(&it.value)))
    }

    /// The name of `configDefaults.include` or `configDefaults.exclude`.
    pub fn default_list(&self, value: &'a Expression<'a>) -> Option<&'a str> {
        let Expression::StaticMemberExpression(member) = value else {
            return None;
        };
        let Expression::Identifier(object) = &member.object else {
            return None;
        };
        let (imported, import) = self.import(object)?;
        let is_defaults = imported == "configDefaults" && import.source.value == "vitest/config";
        let name = member.property.name.as_str();
        (is_defaults && matches!(name, "include" | "exclude")).then_some(name)
    }

    /// The name and the module of a function: `join`, or `path.join`.
    fn called(&self, callee: &'a Expression<'a>) -> Option<(&'a str, &'a str)> {
        let (member, object) = match callee {
            Expression::StaticMemberExpression(it) => (Some(it.property.name.as_str()), &it.object),
            callee => (None, callee),
        };
        let Expression::Identifier(object) = object else {
            return None;
        };
        let (imported, import) = self.import(object)?;
        Some((member.unwrap_or(imported), import.source.value.as_str()))
    }

    /// Whether it is Node's `__dirname`, and not a name of the file.
    fn is_own_folder(&self, id: &IdentifierReference<'a>) -> bool {
        let scoping = self.semantic.scoping();
        let reference = id.reference_id.get().map(|it| scoping.get_reference(it));
        id.name == "__dirname" && reference.is_some_and(|it| it.symbol_id().is_none())
    }

    /// The path that `resolve(__dirname, 'folder')` makes, also `join` and as a member of `path`.
    pub fn own_path(&self, call: &'a CallExpression<'a>) -> Option<String> {
        let (name, module) = self.called(&call.callee)?;
        let is_path = matches!(module, "path" | "node:path") && matches!(name, "join" | "resolve");
        let [Argument::Identifier(folder), parts @ ..] = call.arguments.as_slice() else {
            return None;
        };
        let part = |part: &Argument<'a>| match part {
            // (`resolve` starts again at an absolute path, and `join` does not)
            Argument::StringLiteral(it) if !it.value.starts_with('/') => Some(it.value.as_str()),
            _ => None,
        };
        let parts = parts.iter().map(part).collect::<Option<Vec<_>>>()?;
        let own = self.path.parent()?.join(parts.join("/"));
        let own = crate::runner::normalize_path(&own);
        (is_path && self.is_own_folder(folder)).then(|| own.to_string_lossy().into_owned())
    }
}

/// Whether a plugin can change `test` in the hook `name`.
fn is_hook(name: Option<&str>) -> bool {
    let hooks = [
        "config",
        "configEnvironment",
        "configResolved",
        "configureVitest",
    ];
    name.is_some_and(|name| hooks.contains(&name))
}

/// The property that `object.property = …` sets.
fn assigned<'a>(assignment: &'a AssignmentExpression<'a>) -> Option<&'a str> {
    assignment
        .left
        .as_member_expression()?
        .static_property_name()
}

/// The name of an option, when it is written as such.
pub fn name_of<'a>(option: &'a ObjectPropertyKind<'a>) -> Option<&'a str> {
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
pub fn named<'a>(option: &'a ObjectPropertyKind<'a>) -> Option<(&'a str, &'a ObjectProperty<'a>)> {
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
