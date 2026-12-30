//! Place probes in Vite's JavaScript without reprinting it. A probe covers a span of
//! the *input* text. The place to increment it is often different (a function's body,
//! a switch label's first statement, the inside of an if arm).
use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{walk, Visit};
use oxc_parser::{ParseOptions, Parser};
use oxc_span::{GetSpan, SourceType, Span};

pub(super) struct Probe {
    pub span: Span,
    pub function: Option<String>,
}

pub(super) struct Edit {
    pub at: u32,
    pub text: String,
    close: bool,
}

pub(super) struct Probes {
    name: String,
    chain_end: u32,
    guard: bool,
    empty_arguments: bool,
    pub slots: Vec<Probe>,
    pub edits: Vec<Edit>,
    pub decisions: Vec<Decision>,
}

pub(super) struct Decision {
    pub total: usize,
    pub then: usize,
    pub sample: usize,
}

pub(super) fn collect(code: &str) -> Option<Probes> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, code, SourceType::mjs())
        .with_options(ParseOptions {
            allow_return_outside_function: true,
            ..Default::default()
        })
        .parse();
    if !parsed.errors.is_empty() || parsed.panicked {
        return None;
    }
    let mut probes = Probes {
        name: binding_name(code, &parsed.program),
        chain_end: 0,
        guard: false,
        empty_arguments: false,
        slots: Vec::new(),
        edits: Vec::new(),
        decisions: Vec::new(),
    };
    probes.statement(Span::new(0, code.len() as u32), 0);
    probes.slots[0].function = Some(String::new());
    probes.visit_program(&parsed.program);
    Some(probes)
}

/// Avoid changing name resolution, including identifiers spelled with an escape.
/// Most modules need just one substring search.
fn binding_name(code: &str, program: &Program<'_>) -> String {
    let mut name = "$c".to_owned();
    while code.contains(&name) {
        name.push('$');
    }
    if code.contains("\\u") {
        let mut names = EscapedNames(name);
        names.visit_program(program);
        name = names.0;
    }
    name
}

struct EscapedNames(String);

impl EscapedNames {
    fn avoid(&mut self, id: &str) {
        while id.starts_with(&self.0) {
            self.0.push('$');
        }
    }
}

impl<'a> Visit<'a> for EscapedNames {
    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        self.avoid(&id.name);
    }

    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        self.avoid(&id.name);
    }
}

impl Probes {
    pub fn factory(&self) -> String {
        let name = &self.name;
        if !self.guard && !self.empty_arguments {
            return format!("{name}=>async ");
        }
        // Helpers live outside the user's bindings. A private empty iterator
        // avoids passing an extra argument or consulting Array.prototype.
        let mut params = name.clone();
        if self.guard {
            params.push_str(&format!(
                ",{name}g=(i,x)=>(x===null||x===void 0||{name}[i]++,x)"
            ));
        }
        if self.empty_arguments {
            params.push_str(&format!(",{name}e="));
            params.push_str("{done:true,[Symbol.iterator](){return this},next(){return this}}");
        }
        format!("({params})=>async ")
    }

    fn probe(&mut self, span: Span) -> usize {
        let index = self.slots.len();
        self.slots.push(Probe {
            span,
            function: None,
        });
        index
    }

    fn insert(&mut self, at: u32, text: String) {
        self.edits.push(Edit {
            at,
            text,
            close: false,
        });
    }

    fn wrap(&mut self, span: Span, open: String, close: &str) {
        self.insert(span.start, open);
        self.edits.push(Edit {
            at: span.end,
            text: close.to_owned(),
            close: true,
        });
    }

    fn statement(&mut self, span: Span, at: u32) -> usize {
        let id = self.probe(span);
        self.insert(at, format!(";{}[{id}]++;", self.name));
        id
    }

    fn expression(&mut self, span: Span, at: Span) -> usize {
        let id = self.probe(span);
        self.wrap(at, format!("({}[{id}]++,", self.name), ")");
        id
    }

    /// Keep the first unit after the base in the enclosing range. In
    /// `if (ok) e?.close()` the reader samples the arm at the question
    /// mark, even when the nullish check skips the rest of the chain.
    fn optional_suffix(&self, base_end: u32) -> Span {
        Span::new(base_end + 1, self.chain_end)
    }

    /// A nullish base skips everything through the end of this chain,
    /// including any following non-optional calls, keys and arguments.
    /// Count the base once and return it unchanged, leaving the reference
    /// (including a private member or a delete target) to the engine.
    fn optional_member(&mut self, base: &Expression<'_>, optional: bool) {
        if optional {
            let id = self.probe(self.optional_suffix(base.span().end));
            self.guard = true;
            self.wrap(base.span(), format!("({}g({id},", self.name), "))");
        }
    }

    fn optional_arguments(&mut self, call: &CallExpression<'_>, start: u32) {
        // Wrapping the callee would lose the receiver of obj.method?.().
        // Argument evaluation happens only after the nullish check.
        let tail = self.optional_suffix(start);
        match call.arguments.first() {
            Some(Argument::SpreadElement(spread)) => {
                self.expression(tail, spread.argument.span());
            }
            Some(first) => {
                self.expression(tail, first.span());
            }
            None => {
                let id = self.probe(tail);
                self.empty_arguments = true;
                let args = format!("...({0}[{id}]++,{0}e)", self.name);
                self.insert(call.span.end - 1, args);
            }
        }
    }

    fn operand(&mut self, expr: &Expression<'_>) {
        match expr.without_parentheses() {
            // A function has its own range, counted when called.
            inner if inner.is_function() => {}
            // A comma expression would remove the inferred name in fields and
            // defaults. A static block runs exactly once per class evaluation.
            Expression::ClassExpression(class) => {
                let id = self.probe(expr.span());
                self.insert(
                    class.body.span.start + 1,
                    format!("static{{{}[{id}]++;}}", self.name),
                );
            }
            _ => {
                self.expression(expr.span(), expr.span());
            }
        }
    }

    fn arm(&mut self, body: &Statement<'_>) -> usize {
        let span = body.span();
        if matches!(body, Statement::BlockStatement(_)) {
            self.statement(span, span.start + 1)
        } else {
            let id = self.probe(span);
            self.wrap(span, format!("{{{}[{id}]++;", self.name), "}");
            id
        }
    }

    fn body(&mut self, span: Span, body: &FunctionBody<'_>) -> usize {
        let at = body
            .directives
            .last()
            .map_or(body.span.start + 1, |d| d.span.end);
        self.statement(span, at)
    }

    fn method_key(&mut self, key: &PropertyKey<'_>, computed: bool) {
        // Computing a property name and entering the method are independent.
        if computed {
            if let Some(expr) = key.as_expression() {
                self.operand(expr);
            }
        }
    }

    fn method_range(&mut self, index: usize, key: &PropertyKey<'_>, start: u32, prefix: &str) {
        let slot = &mut self.slots[index];
        slot.span.start = start;
        if let (Some(name), Some(key)) = (&mut slot.function, key.static_name()) {
            if name.is_empty() {
                *name = format!("{prefix}{key}");
            }
        }
    }

    fn name_expression(&mut self, first: usize, value: &Expression<'_>, name: &str) {
        let expr = value.without_parentheses();
        if !expr.is_function() {
            return;
        }
        let slot = self.slots[first..]
            .iter_mut()
            .find(|p| p.span == expr.span());
        if let Some(inferred) = slot.and_then(|p| p.function.as_mut()) {
            if inferred.is_empty() {
                *inferred = name.to_owned();
            }
        }
    }

    pub fn ordered_edits(&self) -> Vec<&Edit> {
        // Parent probes precede their children. At a shared boundary, close the
        // innermost first, then open in visitation order.
        let mut edits: Vec<_> = self.edits.iter().enumerate().collect();
        edits.sort_unstable_by_key(|(index, e)| {
            (
                e.at,
                !e.close,
                if e.close { usize::MAX - index } else { *index },
            )
        });
        edits.into_iter().map(|(_, edit)| edit).collect()
    }
}

impl<'a> Visit<'a> for Probes {
    fn visit_chain_expression(&mut self, node: &ChainExpression<'a>) {
        let outer = std::mem::replace(&mut self.chain_end, node.span.end);
        walk::walk_chain_expression(self, node);
        self.chain_end = outer;
    }

    fn visit_static_member_expression(&mut self, node: &StaticMemberExpression<'a>) {
        self.optional_member(&node.object, node.optional);
        walk::walk_static_member_expression(self, node);
    }

    fn visit_computed_member_expression(&mut self, node: &ComputedMemberExpression<'a>) {
        self.optional_member(&node.object, node.optional);
        walk::walk_computed_member_expression(self, node);
    }

    fn visit_private_field_expression(&mut self, node: &PrivateFieldExpression<'a>) {
        self.optional_member(&node.object, node.optional);
        walk::walk_private_field_expression(self, node);
    }

    fn visit_call_expression(&mut self, node: &CallExpression<'a>) {
        if node.optional {
            self.optional_arguments(node, node.callee.span().end);
        } else if let Expression::StaticMemberExpression(member) = &node.callee {
            if member.optional {
                // Leave api?.load intact in V8's "is not a function" message.
                // The first argument also witnesses a non-nullish base here.
                self.optional_arguments(node, member.object.span().end);
                self.visit_expression(&member.object);
                self.visit_arguments(&node.arguments);
                return;
            }
        }
        walk::walk_call_expression(self, node);
    }

    fn visit_statements(&mut self, list: &oxc_allocator::Vec<'a, Statement<'a>>) {
        // Only splice statements into lists. Inserting one between a label and its
        // loop or between an if and its body would change control flow.
        for statement in list {
            if !matches!(
                statement,
                Statement::FunctionDeclaration(_) | Statement::EmptyStatement(_)
            ) {
                self.statement(statement.span(), statement.span().start);
            }
            self.visit_statement(statement);
        }
    }

    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        // The report samples a method at the property key, even for "key: function".
        let method = matches!(
            property.value.without_parentheses(),
            Expression::FunctionExpression(_)
        );
        if method {
            self.method_key(&property.key, property.computed);
        }
        self.visit_property_key(&property.key);
        let index = self.slots.len();
        self.visit_expression(&property.value);
        if method {
            let prefix = match property.kind {
                PropertyKind::Get => "get ",
                PropertyKind::Set => "set ",
                PropertyKind::Init => "",
            };
            self.method_range(index, &property.key, property.span.start, prefix);
        } else if let Some(name) = property.key.static_name() {
            self.name_expression(index, &property.value, &name);
        }
    }

    fn visit_method_definition(&mut self, method: &MethodDefinition<'a>) {
        // The AST report samples the function. Per-file source lookups can
        // also land on the method's name, before the opening parenthesis.
        self.method_key(&method.key, method.computed);
        let first = self.slots.len();
        walk::walk_method_definition(self, method);
        let index = self.slots[first..]
            .iter()
            .position(|p| p.function.is_some() && p.span == method.value.span);
        if let Some(index) = index {
            let prefix = match method.kind {
                MethodDefinitionKind::Get => "get ",
                MethodDefinitionKind::Set => "set ",
                _ => "",
            };
            self.method_range(first + index, &method.key, method.span.start, prefix);
        }
    }

    fn visit_function(&mut self, f: &Function<'a>, flags: oxc_semantic::ScopeFlags) {
        if let Some(body) = &f.body {
            let id = self.body(f.span, body);
            self.slots[id].function = Some(
                f.id.as_ref()
                    .map(|v| v.name.to_string())
                    .unwrap_or_default(),
            );
        }
        walk::walk_function(self, f, flags);
    }

    fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
        if let Some(expr) = f.get_expression() {
            let id = self.expression(f.span, expr.span());
            self.slots[id].function = Some(String::new());
            // Oxc models an expression body as a synthetic statement list.
            self.visit_formal_parameters(&f.params);
            self.visit_expression(expr);
        } else {
            let id = self.body(f.span, &f.body);
            self.slots[id].function = Some(String::new());
            walk::walk_arrow_function_expression(self, f);
        }
    }

    fn visit_if_statement(&mut self, node: &IfStatement<'a>) {
        let then = self.arm(&node.consequent);
        if let Some(body) = &node.alternate {
            self.arm(body);
        } else {
            // Count the false path directly. A test that throws or never
            // resumes has made neither choice. Reserve just the "i" so
            // an unbraced enclosing arm can still sample the "f".
            let at = node.span.start;
            let total = self.probe(Span::new(at, at + 1));
            self.decisions.push(Decision {
                total,
                then,
                sample: then,
            });
            let close = format!(")||({}[{total}]++,false))", self.name);
            self.wrap(node.test.span(), "((".into(), &close);
        }
        walk::walk_if_statement(self, node);
    }

    fn visit_variable_declaration(&mut self, node: &VariableDeclaration<'a>) {
        // Each initializer after the first can be skipped by a throw in a
        // previous one. An empty binding pattern introduces no name and
        // leaves anonymous function/class name inference intact, even in for.
        for decl in node.declarations.iter().skip(1) {
            if let Some(value) = &decl.init {
                let at = decl.span;
                match decl.kind {
                    VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing => {
                        self.expression(at, value.span());
                    }
                    _ => {
                        let id = self.probe(at);
                        self.insert(at.start, format!("{{}}={}[{id}]++,", self.name));
                    }
                }
            }
        }
        walk::walk_variable_declaration(self, node);
    }

    fn visit_variable_declarator(&mut self, node: &VariableDeclarator<'a>) {
        let first = self.slots.len();
        walk::walk_variable_declarator(self, node);
        if let (Some(value), Some(name)) = (&node.init, node.id.get_identifier_name()) {
            self.name_expression(first, value, name.as_str());
        }
    }

    fn visit_conditional_expression(&mut self, node: &ConditionalExpression<'a>) {
        self.operand(&node.consequent);
        self.operand(&node.alternate);
        walk::walk_conditional_expression(self, node);
    }

    fn visit_logical_expression(&mut self, node: &LogicalExpression<'a>) {
        self.operand(&node.left);
        self.operand(&node.right);
        walk::walk_logical_expression(self, node);
    }

    fn visit_assignment_expression(&mut self, node: &AssignmentExpression<'a>) {
        if node.operator.is_logical() {
            self.operand(&node.right);
        }
        let first = self.slots.len();
        walk::walk_assignment_expression(self, node);
        if let Some(name) = node.left.get_identifier_name() {
            self.name_expression(first, &node.right, name);
        }
    }

    fn visit_switch_case(&mut self, case: &SwitchCase<'a>) {
        let at = case
            .consequent
            .first()
            .map_or(case.span.end, |s| s.span().start);
        self.statement(case.span, at);
        walk::walk_switch_case(self, case);
    }

    fn visit_for_statement(&mut self, node: &ForStatement<'a>) {
        self.arm(&node.body);
        if let Some(update) = &node.update {
            self.operand(update);
        }
        walk::walk_for_statement(self, node);
    }

    fn visit_for_in_statement(&mut self, node: &ForInStatement<'a>) {
        self.arm(&node.body);
        walk::walk_for_in_statement(self, node);
    }

    fn visit_for_of_statement(&mut self, node: &ForOfStatement<'a>) {
        self.arm(&node.body);
        walk::walk_for_of_statement(self, node);
    }

    fn visit_while_statement(&mut self, node: &WhileStatement<'a>) {
        self.arm(&node.body);
        walk::walk_while_statement(self, node);
    }

    fn visit_do_while_statement(&mut self, node: &DoWhileStatement<'a>) {
        self.arm(&node.body);
        walk::walk_do_while_statement(self, node);
    }

    fn visit_catch_clause(&mut self, node: &CatchClause<'a>) {
        self.statement(node.span, node.body.span.start + 1);
        walk::walk_catch_clause(self, node);
    }

    fn visit_formal_parameter(&mut self, parameter: &FormalParameter<'a>) {
        if let Some(value) = &parameter.initializer {
            self.operand(value);
        }
        walk::walk_formal_parameter(self, parameter);
    }

    fn visit_assignment_pattern(&mut self, node: &AssignmentPattern<'a>) {
        self.operand(&node.right);
        walk::walk_assignment_pattern(self, node);
    }

    fn visit_assignment_target_with_default(&mut self, node: &AssignmentTargetWithDefault<'a>) {
        self.operand(&node.init);
        walk::walk_assignment_target_with_default(self, node);
    }

    fn visit_assignment_target_property_identifier(
        &mut self,
        node: &AssignmentTargetPropertyIdentifier<'a>,
    ) {
        if let Some(value) = &node.init {
            self.operand(value);
        }
        walk::walk_assignment_target_property_identifier(self, node);
    }

    fn visit_property_definition(&mut self, node: &PropertyDefinition<'a>) {
        if let Some(value) = &node.value {
            self.operand(value);
        }
        walk::walk_property_definition(self, node);
    }
}
