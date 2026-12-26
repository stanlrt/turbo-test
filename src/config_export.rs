//! The `test` options of a Vitest / Vite config file, read from its syntax tree: the config is
//! not run. The default export is followed through object literals, names with one definition that
//! is never changed, `defineConfig` / `defineProject` / `mergeConfig` and functions whose only
//! `return` is their last statement. Any other part is a `Gap`: what it can set is unknown.

use crate::config_reach::Reach;
use crate::config_value::is_scalar;
use oxc_ast::ast::{
    Argument, ArrayExpressionElement, AssignmentExpression, BindingIdentifier, BindingPattern,
    CallExpression, ExportDefaultDeclarationKind, Expression, Function, FunctionBody,
    IdentifierReference, LogicalOperator, ModuleExportName, ObjectExpression, ObjectPattern,
    ObjectProperty, ObjectPropertyKind, PropertyKey, PropertyKind, ReturnStatement, Statement,
    UnaryOperator, VariableDeclarator,
};
use oxc_ast::{ast::Program, AstKind};
use oxc_ast_visit::Visit;
use oxc_semantic::{NodeId, ScopeFlags, Semantic, SymbolId};
use oxc_span::{GetSpan, Span};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// How many parts are read for one setting (a value may name itself).
const STEPS: usize = 500;

#[derive(Clone, Copy)]
pub enum Node<'a> {
    Value(&'a Expression<'a>),
    Function(&'a Function<'a>),
}

/// A part of the config that is not followed.
#[derive(Clone, Copy)]
pub struct Gap {
    /// It comes from another module, so nothing in this file says what it sets.
    pub imported: bool,
    pub at: u32,
}

impl Gap {
    pub fn at(span: Span) -> Self {
        unfollowed(span)
    }

    pub fn unfollowed(node: Node) -> Self {
        unfollowed(node_span(node))
    }

    /// Where the gap is in the config `text` of the file `path`, and why it is one.
    pub fn why(&self, text: &str, path: &Path) -> String {
        let why = match self.imported {
            true => "comes from another module, which this runner does not read",
            false => "is code that this runner does not follow (it parses the config and does not run it)",
        };
        format!("{} {why}", place(text, path, self.at))
    }
}

/// `file:line:column` of an offset.
pub fn place(text: &str, path: &Path, at: u32) -> String {
    let before = &text[..at as usize];
    let line = before.matches('\n').count() + 1;
    let column = before.chars().rev().take_while(|c| *c != '\n').count() + 1;
    let file = path.file_name().unwrap_or_default().to_string_lossy();
    format!("{file}:{line}:{column}")
}

/// What is known of one property: its values in the order they are merged, and the gap that may
/// set it too. Neither: the property is absent.
#[derive(Clone, Default)]
pub struct Slot<'a> {
    pub values: Vec<Node<'a>>,
    pub gap: Option<Gap>,
    /// The gap is merged after the last value.
    pub gap_is_last: bool,
}

impl<'a> Slot<'a> {
    fn value(value: &'a Expression<'a>) -> Self {
        Slot {
            values: vec![Node::Value(value)],
            ..Slot::default()
        }
    }

    fn gap(gap: Gap) -> Self {
        Slot {
            gap: Some(gap),
            gap_is_last: true,
            ..Slot::default()
        }
    }

    /// `{ ...self, ...next }`. An unknown part after a value leaves nothing known.
    fn replaced_by(self, next: Self) -> Self {
        let Some(gap) = next.gap.filter(|_| next.values.is_empty()) else {
            return if next.values.is_empty() { self } else { next };
        };
        let imported = gap.imported && self.values.is_empty();
        let own = Slot::gap(Gap { imported, ..gap });
        let before = self.gap.map(Slot::gap).unwrap_or_default();
        before.merged_with(own)
    }

    /// `mergeConfig(self, next)`. A gap of this file counts more than an imported one.
    fn merged_with(mut self, next: Self) -> Self {
        if next.gap.is_some() || !next.values.is_empty() {
            self.gap_is_last = next.gap_is_last;
        }
        self.gap = match (self.gap, next.gap) {
            (Some(own), Some(next)) if own.imported && !next.imported => Some(next),
            (own, next) => own.or(next),
        };
        self.values.extend(next.values);
        self
    }
}

/// The tag settings of one `test`.
#[derive(Default)]
pub struct TestTags<'a> {
    pub tags: Slot<'a>,
    pub filter: Slot<'a>,
    pub strict: Slot<'a>,
}

pub struct Config<'s, 'a> {
    semantic: &'s Semantic<'a>,
    steps: Cell<usize>,
    /// The answers of `is_changed`: the projects of a config ask the same.
    changed: RefCell<HashMap<SymbolId, bool>>,
    reach: OnceCell<Reach>,
}

impl<'s, 'a> Config<'s, 'a> {
    pub fn new(semantic: &'s Semantic<'a>) -> Self {
        Config {
            semantic,
            steps: Cell::new(STEPS),
            changed: RefCell::default(),
            reach: OnceCell::new(),
        }
    }

    /// The settings of the exported config, and those of each of its projects.
    pub fn tests(&self, program: &'a Program<'a>) -> (TestTags<'a>, Vec<TestTags<'a>>) {
        let root = self.exported_config(program);
        let slot = self.setting(root, "projects");
        let lists = slot.values.into_iter().map(|list| self.projects_of(list));
        let known = lists.flatten().map(|project| self.test_tags(project));
        let unknown = slot.gap.map(|gap| self.unknown_projects(gap));
        let projects = known.chain(unknown).collect();
        (self.test_tags(root), projects)
    }

    /// Projects may have settings of their own only where the file names `projects`.
    fn unknown_projects(&self, gap: Gap) -> TestTags<'a> {
        if self.sets("projects", &Slot::default()) {
            return self.test_tags(Err(gap));
        }
        TestTags {
            tags: Slot::gap(gap),
            ..TestTags::default()
        }
    }

    fn test_tags(&self, config: Result<Node<'a>, Gap>) -> TestTags<'a> {
        TestTags {
            tags: self.setting(config, "tags"),
            filter: self.setting(config, "tagsFilter"),
            strict: self.setting(config, "strictTags"),
        }
    }

    /// The config that the file exports.
    pub fn exported_config(&self, program: &'a Program<'a>) -> Result<Node<'a>, Gap> {
        self.exported(program).and_then(|node| self.config(node))
    }

    /// The same, or the config that a function of another module gets: `defineAppConfig({ test })`.
    pub fn readable_config(&self, program: &'a Program<'a>) -> Result<Node<'a>, Gap> {
        let config = self.exported_config(program)?;
        Ok(self.wrapped(config).unwrap_or(config))
    }

    fn wrapped(&self, config: Node<'a>) -> Option<Node<'a>> {
        let Node::Value(Expression::CallExpression(call)) = config else {
            return None;
        };
        let callee = self.settle(Node::Value(&call.callee));
        let is_foreign = callee.is_err_and(|gap| gap.imported);
        if self.config_arguments(call).is_some() || !is_foreign {
            return None;
        }
        let argument = call.arguments.first()?.as_expression()?;
        let config = self.config(Node::Value(argument)).ok()?;
        let has_test = !self.property(config, "test").values.is_empty();
        has_test.then_some(config)
    }

    /// The module that the name at the offset `at` is imported from.
    pub fn module_at(&self, at: u32) -> Option<&'a str> {
        let nodes = self.semantic.nodes().iter();
        let mut names = nodes.filter_map(|node| match node.kind() {
            AstKind::IdentifierReference(id) if id.span.start == at => self.symbol(id),
            _ => None,
        });
        Some(self.module_name(names.next()?, None)?.1)
    }

    /// The configs that make up what `call` returns, in the order they are merged.
    pub fn configs_of(&self, call: &'a CallExpression<'a>) -> Result<Vec<Node<'a>>, Gap> {
        let Some(count) = self.config_arguments(call) else {
            return self.returned(call).map(|value| vec![Node::Value(value)]);
        };
        let configs = call.arguments.iter().take(count);
        let config = |it: &'a Argument<'a>| it.as_expression().ok_or(unfollowed(it.span()));
        configs.map(|it| config(it).map(Node::Value)).collect()
    }

    /// `test.<key>` of a config; `key` can be a path (`sequence.hooks`).
    pub fn setting(&self, config: Result<Node<'a>, Gap>, key: &str) -> Slot<'a> {
        self.steps.set(STEPS);
        match config {
            Ok(config) => {
                let test = self.property(config, "test");
                key.split('.')
                    .fold(test, |slot, key| self.nested(slot, key))
            }
            Err(gap) => Slot::gap(gap),
        }
    }

    fn projects_of(&self, list: Node<'a>) -> Vec<Result<Node<'a>, Gap>> {
        let list = match self.settle(list) {
            Ok(Node::Value(Expression::ArrayExpression(list))) => list,
            Ok(node) if is_undefined(node) => return Vec::new(),
            Ok(node) => return vec![Err(unfollowed(node_span(node)))],
            Err(gap) => return vec![Err(gap)],
        };
        let projects = list.elements.iter();
        projects.map(|element| self.project(element)).collect()
    }

    fn project(&self, element: &'a ArrayExpressionElement<'a>) -> Result<Node<'a>, Gap> {
        self.steps.set(STEPS);
        let project = element
            .as_expression()
            .map(Expression::get_inner_expression);
        match project {
            // a path: the project has a config file of its own
            Some(Expression::StringLiteral(path)) => Err(imported(path.span)),
            Some(project) => self.config(Node::Value(project)),
            None => Err(unfollowed(element.span())),
        }
    }

    /// The expression or function that `node` names.
    pub fn settle(&self, node: Node<'a>) -> Result<Node<'a>, Gap> {
        let Node::Value(value) = node else {
            return Ok(node);
        };
        let value = value.get_inner_expression();
        match value {
            Expression::Identifier(id) if !is_undefined(node) || self.symbol(id).is_some() => {
                self.count_step(id.span)?;
                self.settle(self.definition(id)?)
            }
            Expression::ConditionalExpression(_) | Expression::LogicalExpression(_) => {
                self.count_step(value.span())?;
                let part = self.decided(value).map(Node::Value);
                part.map_or(Ok(Node::Value(value)), |part| self.settle(part))
            }
            _ => Ok(Node::Value(value)),
        }
    }

    /// What a `const` is set to.
    pub fn constant(&self, value: &'a Expression<'a>) -> Option<&'a Expression<'a>> {
        let Expression::Identifier(id) = value.get_inner_expression() else {
            return None;
        };
        self.count_step(id.span).ok()?;
        let declaration = self.semantic.scoping().symbol_declaration(self.symbol(id)?);
        match self.semantic.nodes().kind(declaration) {
            AstKind::VariableDeclarator(it)
                if it.kind.is_const() && it.id.is_binding_identifier() =>
            {
                it.init.as_ref()
            }
            _ => None,
        }
    }

    fn count_step(&self, at: Span) -> Result<(), Gap> {
        let left = self.steps.get().checked_sub(1);
        self.steps.set(left.ok_or(unfollowed(at))?);
        Ok(())
    }

    /// The one definition of a name that the file never changes.
    fn definition(&self, id: &IdentifierReference<'a>) -> Result<Node<'a>, Gap> {
        let symbol = self.symbol(id).ok_or(unfollowed(id.span))?;
        let scoping = self.semantic.scoping();
        let kind = self
            .semantic
            .nodes()
            .kind(scoping.symbol_declaration(symbol));
        let node = match kind {
            AstKind::ImportSpecifier(_)
            | AstKind::ImportDefaultSpecifier(_)
            | AstKind::ImportNamespaceSpecifier(_) => return Err(imported(id.span)),
            AstKind::VariableDeclarator(variable) if self.is_set_before(variable, id) => {
                variable.init.as_ref().map(Node::Value)
            }
            AstKind::Function(function) => Some(Node::Function(function)),
            _ => None,
        };
        let single = scoping.symbol_redeclarations(symbol).is_empty();
        node.filter(|_| single && !self.is_changed(symbol))
            .ok_or(unfollowed(id.span))
    }

    /// Whether the name `id` has the value of `variable`. A `var` is `undefined` until its line
    /// runs: that is certain only of a statement of the file or function itself, before the use,
    /// which is not in a function that can be called earlier.
    fn is_set_before(
        &self,
        variable: &VariableDeclarator<'a>,
        id: &IdentifierReference<'a>,
    ) -> bool {
        if !variable.kind.is_var() {
            return variable.id.is_binding_identifier();
        }
        let nodes = self.semantic.nodes();
        let direct = matches!(
            nodes.ancestor_kinds(variable.node_id.get()).nth(1),
            Some(
                AstKind::Program(_) | AstKind::FunctionBody(_) | AstKind::ExportNamedDeclaration(_)
            )
        );
        let hoisted = nodes.ancestor_kinds(id.node_id.get()).any(|parent| {
            matches!(parent, AstKind::Function(function) if function.is_declaration()
                && !function.span.contains_inclusive(variable.span))
        });
        let before = variable.span.end <= id.span.start;
        variable.id.is_binding_identifier() && direct && before && !hoisted
    }

    pub fn symbol(&self, id: &IdentifierReference<'a>) -> Option<SymbolId> {
        let scoping = self.semantic.scoping();
        scoping.get_reference(id.reference_id.get()?).symbol_id()
    }

    /// Whether the file does anything with the value of the name but read it into the config, or
    /// into another name that it only reads.
    fn is_changed(&self, symbol: SymbolId) -> bool {
        let known = self.changed.borrow().get(&symbol).copied();
        known.unwrap_or_else(|| {
            let changed = self.find_change(symbol);
            self.changed.borrow_mut().insert(symbol, changed);
            changed
        })
    }

    fn find_change(&self, symbol: SymbolId) -> bool {
        let mut seen = HashSet::from([symbol]);
        let mut next = vec![symbol];
        while let Some(name) = next.pop() {
            let Some(holders) = self.holders(name) else {
                return true;
            };
            next.extend(holders.into_iter().filter(|name| seen.insert(*name)));
        }
        false
    }

    /// The other names that get the value of `symbol`; `None` when it may be changed.
    fn holders(&self, symbol: SymbolId) -> Option<Vec<SymbolId>> {
        let mut names = Vec::new();
        for reference in self.semantic.scoping().get_resolved_references(symbol) {
            match self.usage(reference.node_id()) {
                _ if reference.is_write() => return None,
                Usage::Read => {}
                Usage::Name(name) => names.push(name),
                Usage::Other => return None,
            }
        }
        Some(names)
    }

    /// Where the value of the reference `node` goes.
    fn usage(&self, node: NodeId) -> Usage {
        let nodes = self.semantic.nodes();
        let mut span = nodes.kind(node).span();
        let mut returned = false;
        for parent in nodes.ancestor_kinds(node) {
            returned &= !is_function(parent);
            if !returned && !self.passes_on(parent, span) {
                match parent {
                    AstKind::ReturnStatement(_) | AstKind::ExpressionStatement(_) => {
                        returned = true
                    }
                    _ => return self.end_usage(parent, span),
                }
            }
            span = parent.span();
        }
        Usage::Read
    }

    /// Whether the value of `parent` has the one at `span`, or a part of it.
    fn passes_on(&self, parent: AstKind<'a>, span: Span) -> bool {
        match parent {
            AstKind::StaticMemberExpression(member) => member.object.span() == span,
            AstKind::ComputedMemberExpression(member) => member.object.span() == span,
            AstKind::ObjectProperty(property) => property.value.span() == span,
            AstKind::CallExpression(call) => self.call_passes_on(call, span),
            AstKind::Function(function) => !function.is_declaration(),
            _ => is_wrapper(parent),
        }
    }

    /// Of the arguments, only those of a config helper; of the called, not a method: it can
    /// change its object.
    fn call_passes_on(&self, call: &'a CallExpression<'a>, span: Span) -> bool {
        if call.callee.span() == span {
            return call
                .callee
                .get_inner_expression()
                .as_member_expression()
                .is_none();
        }
        self.config_arguments(call).is_some()
    }

    fn end_usage(&self, parent: AstKind<'a>, span: Span) -> Usage {
        let name = |id: Option<&BindingIdentifier>| {
            id.map_or(Usage::Other, |id| Usage::Name(id.symbol_id()))
        };
        match parent {
            AstKind::ExportDefaultDeclaration(_) | AstKind::ExportSpecifier(_) => Usage::Read,
            AstKind::VariableDeclarator(variable) => name(variable.id.get_binding_identifier()),
            // (one without a name is the default export)
            AstKind::Function(function) if function.id.is_some() => name(function.id.as_ref()),
            AstKind::Function(_) => Usage::Read,
            AstKind::AssignmentExpression(it) if self.is_exported_by(it, span) => Usage::Read,
            _ => Usage::Other,
        }
    }

    /// Whether the assignment sets `module.exports` to the value at `span`.
    fn is_exported_by(&self, assignment: &AssignmentExpression, span: Span) -> bool {
        let target = assignment.left.span();
        let target = target.source_text(self.semantic.source_text());
        assignment.right.span() == span && target == "module.exports"
    }

    /// What a config is: a function stands for what it returns.
    pub fn config(&self, node: Node<'a>) -> Result<Node<'a>, Gap> {
        let node = self.settle(node)?;
        match returned_by(node) {
            Some((value, _)) => value.map(Node::Value).ok_or(unfollowed(node_span(node))),
            None => Ok(node),
        }
    }

    /// The property `key` of the object that `node` is.
    fn property(&self, node: Node<'a>, key: &str) -> Slot<'a> {
        let settled = self
            .count_step(node_span(node))
            .and_then(|()| self.settle(node));
        match settled {
            Err(gap) => Slot::gap(gap),
            Ok(Node::Value(Expression::ObjectExpression(object))) => self.in_object(object, key),
            Ok(Node::Value(Expression::CallExpression(call))) => self.in_call(call, key),
            // (the spread of a scalar, as of an unset variable, takes nothing from it)
            Ok(node) if self.is_scalar(node) => Slot::default(),
            Ok(Node::Value(Expression::StaticMemberExpression(member))) => {
                let object = self.property(Node::Value(&member.object), &member.property.name);
                self.nested(object, key)
            }
            Ok(node) => match self.parts_have(node, key) {
                true => Slot::gap(unfollowed(node_span(node))),
                false => Slot::default(),
            },
        }
    }

    fn is_scalar(&self, node: Node<'a>) -> bool {
        match node {
            Node::Value(value) => self.known(value).is_some_and(|it| is_scalar(&it)),
            Node::Function(_) => false,
        }
    }

    /// Whether `node`, which is not followed, may have the property `key`: a choice between objects
    /// without it has not.
    fn parts_have(&self, node: Node<'a>, key: &str) -> bool {
        let has = |part: &'a Expression<'a>| {
            let slot = self.property(Node::Value(part), key);
            slot.gap.is_some() || !slot.values.is_empty()
        };
        match node {
            Node::Value(Expression::ConditionalExpression(it)) => {
                has(&it.consequent) || has(&it.alternate)
            }
            // (`a && b` that is not `b` is a falsy `a`)
            Node::Value(Expression::LogicalExpression(it)) => {
                has(&it.right) || it.operator != LogicalOperator::And && has(&it.left)
            }
            _ => true,
        }
    }

    /// The property `key` of the object that a slot holds.
    fn nested(&self, slot: Slot<'a>, key: &str) -> Slot<'a> {
        let gap = slot.gap.map(Slot::gap).unwrap_or_default();
        let (before, after) = match slot.gap_is_last {
            true => (Slot::default(), gap),
            false => (gap, Slot::default()),
        };
        let values = slot
            .values
            .into_iter()
            .map(|value| self.property(value, key));
        values.fold(before, Slot::merged_with).merged_with(after)
    }

    fn in_object(&self, object: &'a ObjectExpression<'a>, key: &str) -> Slot<'a> {
        let parts = object.properties.iter().map(|property| match property {
            ObjectPropertyKind::SpreadProperty(spread) => {
                self.property(Node::Value(&spread.argument), key)
            }
            ObjectPropertyKind::ObjectProperty(property) => in_property(property, key),
        });
        parts.fold(Slot::default(), Slot::replaced_by)
    }

    fn in_call(&self, call: &'a CallExpression<'a>, key: &str) -> Slot<'a> {
        if let Some(count) = self.config_arguments(call) {
            let configs = call.arguments.iter().take(count);
            let slots = configs.map(|argument| self.in_argument(argument, key));
            return slots.fold(Slot::default(), Slot::merged_with);
        }
        match self.returned(call) {
            Ok(value) => self.property(Node::Value(value), key),
            Err(gap) => Slot::gap(gap),
        }
    }

    fn returned(&self, call: &'a CallExpression<'a>) -> Result<&'a Expression<'a>, Gap> {
        let unknown = unfollowed(call.span);
        let function = self.settle(Node::Value(&call.callee));
        // (what is passed to an imported function is of this file)
        let function = function.map_err(|gap| match call.arguments.is_empty() {
            true => gap,
            false => unknown,
        })?;
        let returned = returned_by(function).filter(|(_, is_async)| !is_async);
        returned.and_then(|(value, _)| value).ok_or(unknown)
    }

    fn in_argument(&self, argument: &'a Argument<'a>, key: &str) -> Slot<'a> {
        let config = argument.as_expression().map(Node::Value);
        let config = config.ok_or(unfollowed(argument.span()));
        match config.and_then(|config| self.config(config)) {
            Ok(config) => self.property(config, key),
            Err(gap) => Slot::gap(gap),
        }
    }

    /// How many arguments of a `defineConfig(…)`, `defineProject(…)` or `mergeConfig(…)` of Vite or
    /// Vitest are configs.
    fn config_arguments(&self, call: &'a CallExpression<'a>) -> Option<usize> {
        match self.helper_name(call.callee.get_inner_expression())? {
            "defineConfig" | "defineProject" => Some(1),
            "mergeConfig" => Some(2),
            _ => None,
        }
    }

    /// The name in Vite or Vitest of a called function; a name that nothing defines is its own.
    fn helper_name(&self, callee: &'a Expression<'a>) -> Option<&'a str> {
        if let Expression::Identifier(id) = callee {
            if self.symbol(id).is_none() {
                return Some(id.name.as_str());
            }
        }
        let (name, module) = self.import_of(callee)?;
        name.filter(|_| matches!(module, "vite" | "vitest/config"))
    }

    /// The name and the module of what `value` is imported or required from: a name, or a member of
    /// a module; without a name it is the module itself.
    pub fn import_of(&self, value: &'a Expression<'a>) -> Option<(Option<&'a str>, &'a str)> {
        match value {
            Expression::Identifier(id) => self.module_name(self.symbol(id)?, None),
            Expression::StaticMemberExpression(member) => {
                let Expression::Identifier(id) = &member.object else {
                    return None;
                };
                self.module_name(self.symbol(id)?, Some(member.property.name.as_str()))
            }
            _ => None,
        }
    }

    fn module_name(
        &self,
        symbol: SymbolId,
        member: Option<&'a str>,
    ) -> Option<(Option<&'a str>, &'a str)> {
        let (nodes, scoping) = (self.semantic.nodes(), self.semantic.scoping());
        let declaration = scoping.symbol_declaration(symbol);
        let (name, module) = match (nodes.kind(declaration), nodes.parent_kind(declaration)) {
            (AstKind::ImportSpecifier(specifier), AstKind::ImportDeclaration(import)) => {
                let ModuleExportName::IdentifierName(name) = &specifier.imported else {
                    return None;
                };
                (Some(name.name.as_str()), import.source.value.as_str())
            }
            (_, AstKind::ImportDeclaration(import)) => (member, import.source.value.as_str()),
            (AstKind::VariableDeclarator(variable), _) => required(variable, symbol, member)?,
            _ => return None,
        };
        Some((name, module))
    }

    /// The default export, or the `x` of the only `module.exports = x`.
    fn exported(&self, program: &'a Program<'a>) -> Result<Node<'a>, Gap> {
        for statement in &program.body {
            match statement {
                Statement::ExportDefaultDeclaration(export) => {
                    return default_export(&export.declaration).ok_or(unfollowed(export.span));
                }
                Statement::ExportNamedDeclaration(export) => {
                    let mut names = export.specifiers.iter();
                    let default = names.find(|name| name.exported.name() == "default");
                    match default.map(|name| &name.local) {
                        Some(ModuleExportName::IdentifierReference(id)) => {
                            return self.definition(id);
                        }
                        Some(_) => return Err(imported(export.span)),
                        None => {}
                    }
                }
                _ => {}
            }
        }
        self.module_exports().ok_or(unfollowed(program.span))
    }

    fn module_exports(&self) -> Option<Node<'a>> {
        let nodes = self.semantic.nodes();
        let mut exported = None;
        let mut other_uses = 0;
        for node in nodes.iter() {
            let kind = node.kind();
            if is_reference_to(kind, "exports") {
                return None;
            }
            if is_reference_to(kind, "module") {
                other_uses += 1;
            }
            let AstKind::AssignmentExpression(it) = kind else {
                continue;
            };
            if let Some(config) = self.set_by(node.id(), it) {
                exported = config.or(exported);
                other_uses -= 1;
            }
        }
        exported.filter(|_| other_uses == 0)
    }

    /// The config that the statement `module.exports = …` of the file sets; `Some(None)` for
    /// `module.exports.other = …`, which sets no part of it.
    fn set_by(
        &self,
        node: NodeId,
        assignment: &'a AssignmentExpression<'a>,
    ) -> Option<Option<Node<'a>>> {
        let target = assignment.left.span();
        let target = target.source_text(self.semantic.source_text());
        let statement = self.semantic.nodes().ancestor_kinds(node).nth(1);
        if target == "module.exports" && matches!(statement, Some(AstKind::Program(_))) {
            return Some(Some(Node::Value(&assignment.right)));
        }
        is_other_export(target).then_some(None)
    }

    /// Whether anything that the file exports has the option `key`, of `test` or by itself.
    pub fn exports_set(&self, key: &str) -> bool {
        let nodes = self.semantic.nodes().iter();
        let exports = nodes.filter_map(|node| match node.kind() {
            AstKind::ExportDefaultDeclaration(it) => Some(it.span),
            AstKind::ExportNamedDeclaration(it) => Some(it.span),
            AstKind::AssignmentExpression(it) => Some(it.span),
            _ => None,
        });
        Reach::of(self.semantic, exports, "test").sets(key, &[])
    }

    /// Whether the config has the option at the path `key` of `test`: a gap may then change it.
    pub fn sets(&self, key: &str, slot: &Slot<'a>) -> bool {
        !slot.values.is_empty() || self.adds(key, slot)
    }

    /// Whether the code of the config has the option in another place than the values of `slot`.
    pub fn adds(&self, key: &str, slot: &Slot<'a>) -> bool {
        let reach = self.reach.get_or_init(|| {
            let exports = self.semantic.nodes().iter().filter_map(|node| {
                let is_export = match node.kind() {
                    AstKind::ExportDefaultDeclaration(_) => true,
                    AstKind::ExportSpecifier(it) => it.exported.name() == "default",
                    AstKind::AssignmentExpression(it) => {
                        let target = it.left.span().source_text(self.semantic.source_text());
                        target.starts_with("module.exports") || target.starts_with("exports.")
                    }
                    _ => false,
                };
                is_export.then(|| node.kind().span())
            });
            Reach::of(self.semantic, exports, "")
        });
        let known: Vec<Span> = slot.values.iter().map(|it| node_span(*it)).collect();
        reach.sets(key, &known)
    }
}

/// `module.exports.other`: neither the config nor its `test`.
fn is_other_export(target: &str) -> bool {
    let name = target.strip_prefix("module.exports.");
    let name = name.and_then(|rest| rest.split(['.', '[', ' ']).next());
    name.is_some_and(|name| !matches!(name, "test" | "default"))
}

fn unfollowed(at: Span) -> Gap {
    Gap {
        imported: false,
        at: at.start,
    }
}

fn imported(at: Span) -> Gap {
    Gap {
        imported: true,
        at: at.start,
    }
}

pub fn node_span(node: Node) -> Span {
    match node {
        Node::Value(value) => value.span(),
        Node::Function(function) => function.span,
    }
}

/// `undefined` or `void 0`.
pub fn is_undefined(node: Node) -> bool {
    match node {
        Node::Value(Expression::Identifier(id)) => id.name == "undefined",
        Node::Value(Expression::UnaryExpression(u)) => u.operator == UnaryOperator::Void,
        _ => false,
    }
}

/// What `property` says of the property `key` of its object.
fn in_property<'a>(property: &'a ObjectProperty<'a>, key: &str) -> Slot<'a> {
    let name = property.key.static_name();
    if name
        .as_deref()
        .is_some_and(|name| name != key && name != "__proto__")
    {
        return Slot::default();
    }
    let is_value = property.kind == PropertyKind::Init && !property.method;
    if is_value && name.as_deref() == Some(key) {
        return Slot::value(&property.value);
    }
    Slot::gap(unfollowed(property.span))
}

/// Where the value of a name goes in the end.
enum Usage {
    /// The export of the file.
    Read,
    Name(SymbolId),
    /// Anything else: it may be changed there.
    Other,
}

/// The name and the module of `symbol`, or of its `member`, for `const … = require('module')`.
fn required<'a>(
    variable: &'a VariableDeclarator<'a>,
    symbol: SymbolId,
    member: Option<&'a str>,
) -> Option<(Option<&'a str>, &'a str)> {
    let Some(Expression::CallExpression(call)) = &variable.init else {
        return None;
    };
    let module = call.common_js_require()?.value.as_str();
    let name = match &variable.id {
        BindingPattern::ObjectPattern(names) if member.is_none() => property_of(names, symbol),
        BindingPattern::BindingIdentifier(_) => member,
        _ => None,
    };
    Some((name, module))
}

/// The property that a destructuring puts into the name `symbol`.
fn property_of<'a>(names: &'a ObjectPattern<'a>, symbol: SymbolId) -> Option<&'a str> {
    let mut properties = names.properties.iter();
    let property = properties.find(|property| {
        let name = property.value.get_binding_identifier();
        name.is_some_and(|name| name.symbol_id() == symbol)
    });
    match &property?.key {
        PropertyKey::StaticIdentifier(key) => Some(key.name.as_str()),
        _ => None,
    }
}

fn is_reference_to(kind: AstKind, name: &str) -> bool {
    matches!(kind, AstKind::IdentifierReference(id) if id.name == name)
}

fn is_function(kind: AstKind) -> bool {
    matches!(
        kind,
        AstKind::Function(_) | AstKind::ArrowFunctionExpression(_)
    )
}

/// An expression whose value has the values in it.
fn is_wrapper(kind: AstKind) -> bool {
    matches!(
        kind,
        AstKind::TSAsExpression(_)
            | AstKind::TSNonNullExpression(_)
            | AstKind::TSSatisfiesExpression(_)
            | AstKind::ParenthesizedExpression(_)
            | AstKind::ChainExpression(_)
            | AstKind::ConditionalExpression(_)
            | AstKind::LogicalExpression(_)
            | AstKind::AwaitExpression(_)
            | AstKind::SpreadElement(_)
            | AstKind::ObjectExpression(_)
            | AstKind::ArrayExpression(_)
            | AstKind::ArrowFunctionExpression(_)
    )
}

fn default_export<'a>(kind: &'a ExportDefaultDeclarationKind<'a>) -> Option<Node<'a>> {
    match kind {
        ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
            Some(Node::Function(function))
        }
        other => other.as_expression().map(Node::Value),
    }
}

/// What a function returns, when that is one certain value, and whether it is async.
fn returned_by<'a>(node: Node<'a>) -> Option<(Option<&'a Expression<'a>>, bool)> {
    let function = match node {
        Node::Function(function) => function,
        Node::Value(Expression::FunctionExpression(function)) => function,
        Node::Value(Expression::ArrowFunctionExpression(arrow)) => {
            let value = arrow.get_expression().or_else(|| only_return(&arrow.body));
            return Some((value, arrow.r#async));
        }
        Node::Value(_) => return None,
    };
    let body = function.body.as_deref().filter(|_| !function.generator);
    let value = body.and_then(only_return);
    Some((value, function.r#async))
}

/// The value of the only `return`, when it is the last statement.
fn only_return<'a>(body: &'a FunctionBody<'a>) -> Option<&'a Expression<'a>> {
    let mut returns = Returns(0);
    returns.visit_function_body(body);
    match body.statements.last()? {
        Statement::ReturnStatement(end) if returns.0 == 1 => end.argument.as_ref(),
        _ => None,
    }
}

/// Counts the `return`s of a function, those of its nested functions left out.
struct Returns(usize);

impl<'a> Visit<'a> for Returns {
    fn visit_return_statement(&mut self, _: &ReturnStatement<'a>) {
        self.0 += 1;
    }
    fn visit_function(&mut self, _: &Function<'a>, _: ScopeFlags) {}
    fn visit_arrow_function_expression(&mut self, _: &oxc_ast::ast::ArrowFunctionExpression<'a>) {}
}
