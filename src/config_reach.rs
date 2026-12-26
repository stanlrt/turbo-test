//! Which options the code of a config can set: the properties in what the file exports, in the
//! definitions of the names used there, and in the statements that do something with those names.
//! Each has its path, so `build.lib.dir` is not `test.dir`.

use oxc_ast::ast::{Expression, IdentifierReference, PropertyKey};
use oxc_ast::AstKind;
use oxc_semantic::{NodeId, Semantic, SymbolId};
use oxc_span::{GetSpan, Span};
use std::collections::HashSet;

/// A property, or a member that a statement uses.
struct Setting {
    /// Its path in the config (`test.sequence.hooks`).
    path: String,
    /// The path starts at the parameter of a function: what is before it is not known.
    is_open: bool,
    /// Where its value is.
    value: Span,
}

impl Setting {
    /// Whether it is the option at the path `key` (`test.dir`), of the config or of a config in it.
    fn is(&self, key: &str) -> bool {
        ends_with(&self.path, key) || self.is_open && ends_with(key, &self.path)
    }
}

/// Whether the last names of `path` are those of `end`.
fn ends_with(path: &str, end: &str) -> bool {
    let before = path.strip_suffix(end);
    before.is_some_and(|before| before.is_empty() || before.ends_with('.'))
}

/// `path` without the names at its start that are those of `select`, and what is left of `select`. When
/// they differ, `path` is not in the selected part: it stays as it is.
fn selected(path: &str, select: &str) -> (String, String) {
    let (mut names, mut wanted) = (path.split('.').peekable(), select.split('.').peekable());
    while names.peek().is_some() && names.peek() == wanted.peek() {
        names.next();
        wanted.next();
    }
    let rest = |names: Vec<&str>| names.join(".");
    match (rest(names.collect()), rest(wanted.collect())) {
        (names, wanted) if names.is_empty() || wanted.is_empty() => (names, wanted),
        _ => (path.to_string(), String::new()),
    }
}

/// A string that may name an option, and the path of the option that it is in:
/// `test: { ['dir']: … }`, `test: JSON.parse('{ "dir": … }')`.
struct Text {
    level: Setting,
    text: String,
}

impl Text {
    fn names(&self, key: &str) -> bool {
        let (parent, name) = key.rsplit_once('.').unwrap_or(("", key));
        let is_named = self.text == name || self.text.contains(&format!("\"{name}\""));
        is_named && self.level.is(parent)
    }
}

/// `a.b` of `a` and `b`; one of them can be empty.
fn joined(path: &str, name: &str) -> String {
    match path.is_empty() || name.is_empty() {
        true => format!("{path}{name}"),
        false => format!("{path}.{name}"),
    }
}

#[derive(Default)]
pub struct Reach {
    options: Vec<Setting>,
    texts: Vec<Text>,
}

/// The longest path of an option that is asked for is `projects.test.sequence.hooks` in `test`. Names
/// that refer to each other make longer ones without an end.
const DEPTH: usize = 6;

/// A part of the file that the config uses.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Region {
    start: u32,
    end: u32,
    /// The path of the option that it is the value of; empty for the config itself.
    level: String,
    /// The part of its value that is used: `unit` of `...shared.unit`.
    select: String,
    is_statement: bool,
}

impl Region {
    fn new(span: Span, (level, select): (String, String), is_statement: bool) -> Self {
        Region {
            start: span.start,
            end: span.end,
            level,
            select,
            is_statement,
        }
    }

    fn has(&self, span: Span) -> bool {
        self.start <= span.start && span.end <= self.end
    }
}

impl Reach {
    /// What the code at `exported` reaches. It is the value of the option `level`; empty for a config.
    pub fn of(semantic: &Semantic, exported: impl Iterator<Item = Span>, level: &str) -> Self {
        let mut reach = Reach::default();
        let mut next: Vec<Region> = exported
            .map(|span| Region::new(span, (level.to_string(), String::new()), false))
            .collect();
        let mut seen = HashSet::new();
        while let Some(region) = next.pop() {
            if seen.insert(region.clone()) {
                Finder { semantic, region }.find(&mut reach, &mut next);
            }
        }
        reach
    }

    /// Whether anything but the values at `known` is the option at the path `key` of `test`.
    pub fn sets(&self, key: &str, known: &[Span]) -> bool {
        let key = format!("test.{key}");
        let mut options = self.options.iter();
        options.any(|option| option.is(&key) && !known.contains(&option.value))
            || self.texts.iter().any(|text| text.names(&key))
    }
}

struct Finder<'s, 'a> {
    semantic: &'s Semantic<'a>,
    region: Region,
}

impl<'a> Finder<'_, 'a> {
    fn find(&self, reach: &mut Reach, next: &mut Vec<Region>) {
        let options = &mut reach.options;
        let nodes = self.semantic.nodes().iter();
        for node in nodes.filter(|node| self.region.has(node.kind().span())) {
            match node.kind() {
                AstKind::ObjectProperty(it) => {
                    options.extend(self.property(node.id(), &it.key, it.value.span()));
                }
                AstKind::PropertyDefinition(it) => {
                    let value = it.value.as_ref().map(GetSpan::span);
                    options.extend(self.property(node.id(), &it.key, value.unwrap_or(it.span)));
                }
                AstKind::StaticMemberExpression(it) if self.is_used(node.id(), it.span) => {
                    let (path, is_open) = self.member_path(&it.object);
                    options.push(Setting {
                        path: joined(&path, &it.property.name),
                        is_open,
                        value: it.span,
                    });
                }
                AstKind::StringLiteral(it) => reach.texts.push(Text {
                    level: Setting {
                        path: self.level(node.id()).0,
                        is_open: self.region.is_statement,
                        value: it.span,
                    },
                    text: it.value.to_string(),
                }),
                AstKind::IdentifierReference(id) => self.follow(node.id(), id, next),
                _ => {}
            }
        }
    }

    fn property(&self, node: NodeId, key: &PropertyKey<'a>, value: Span) -> Option<Setting> {
        Some(Setting {
            path: joined(&self.level(node).0, &key.static_name()?),
            // `Object.assign(config.test, { dir })`
            is_open: self.region.is_statement,
            value,
        })
    }

    /// The path of the option that the node is in, and the part of the node that is used.
    fn level(&self, node: NodeId) -> (String, String) {
        let above = self.semantic.nodes().ancestor_kinds(node);
        let above = above.take_while(|it| self.region.has(it.span()));
        let at = self.semantic.nodes().kind(node).span();
        let (mut path, mut select) = (String::new(), String::new());
        for above in above {
            match above {
                AstKind::StaticMemberExpression(it) if it.object.span().contains_inclusive(at) => {
                    let name = it.property.name.as_str();
                    match path.is_empty() {
                        true => select = joined(&select, name),
                        false => path = selected(&path, name).0,
                    }
                }
                above => path = joined(&self.name_in(above, at).unwrap_or_default(), &path),
            }
        }
        let (path, rest) = selected(&path, &self.region.select);
        (joined(&self.region.level, &path), joined(&select, &rest))
    }

    /// The name that `parent` gives to its part at `at`.
    fn name_in(&self, parent: AstKind<'a>, at: Span) -> Option<String> {
        match parent {
            AstKind::ObjectProperty(it) => it.key.static_name().map(|name| name.to_string()),
            AstKind::PropertyDefinition(it) => it.key.static_name().map(|name| name.to_string()),
            // what `config.test = …` sets
            AstKind::AssignmentExpression(it) if it.right.span().contains_inclusive(at) => {
                let member = it.left.as_member_expression()?;
                let name = member.static_property_name()?;
                Some(joined(&self.member_path(member.object()).0, name))
            }
            _ => None,
        }
    }

    /// Whether the member at `span` is assigned, or is in a statement: that may change it.
    fn is_used(&self, node: NodeId, span: Span) -> bool {
        let parent = self.semantic.nodes().parent_kind(node);
        self.region.is_statement
            || matches!(parent, AstKind::AssignmentExpression(it) if it.left.span() == span)
    }

    /// `a.b` of `config.a['b']`, and whether that starts at a parameter.
    fn member_path(&self, value: &Expression<'a>) -> (String, bool) {
        let value = value.get_inner_expression();
        if let Expression::Identifier(id) = value {
            let path = match self.is_parameter(id) || id.name == "module" {
                true => String::new(),
                false => self.region.level.clone(),
            };
            return (path, self.is_parameter(id));
        }
        let Some(member) = value.as_member_expression() else {
            return (String::new(), true);
        };
        let (path, is_open) = self.member_path(member.object());
        let name = member.static_property_name().unwrap_or("*");
        let is_module =
            matches!(member.object(), Expression::Identifier(id) if id.name == "module");
        (joined(&path, if is_module { "" } else { name }), is_open)
    }

    fn symbol(&self, id: &IdentifierReference<'a>) -> Option<SymbolId> {
        let scoping = self.semantic.scoping();
        scoping.get_reference(id.reference_id.get()?).symbol_id()
    }

    fn declaration(&self, symbol: SymbolId) -> AstKind<'a> {
        let declaration = self.semantic.scoping().symbol_declaration(symbol);
        self.semantic.nodes().kind(declaration)
    }

    fn is_parameter(&self, id: &IdentifierReference<'a>) -> bool {
        let declaration = self.symbol(id).map(|symbol| self.declaration(symbol));
        matches!(declaration, Some(AstKind::FormalParameter(_)))
    }

    /// Go on with the definition of a name, and with the statements that use it.
    fn follow(&self, node: NodeId, id: &IdentifierReference<'a>, next: &mut Vec<Region>) {
        let Some(symbol) = self.symbol(id) else {
            return;
        };
        let level = self.level(node);
        let is_deep = |path: &str| path.split('.').count() > DEPTH;
        if is_deep(&level.0) || is_deep(&level.1) {
            return;
        }
        let definition = match self.declaration(symbol) {
            AstKind::VariableDeclarator(it) => it.init.as_ref().map(GetSpan::span),
            AstKind::Function(it) => Some(it.span),
            AstKind::Class(it) => Some(it.span),
            _ => None,
        };
        next.extend(definition.map(|span| Region::new(span, level.clone(), false)));
        for reference in self.semantic.scoping().get_resolved_references(symbol) {
            let mut above = self.semantic.nodes().ancestor_kinds(reference.node_id());
            let statement = above.find_map(|above| match above {
                AstKind::ExpressionStatement(it) => Some(it.span),
                _ => None,
            });
            next.extend(statement.map(|span| Region::new(span, level.clone(), true)));
        }
    }
}
