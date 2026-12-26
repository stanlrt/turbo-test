//! Values of a config that need nothing but literals, variables of the environment and paths: the
//! config is not run.

use crate::config_export::{is_undefined, Config, Node};
use crate::tags_config::literal_json;
use oxc_ast::ast::{
    ArrayExpression, ArrayExpressionElement, BinaryExpression, BinaryOperator, CallExpression,
    Expression, LogicalExpression, LogicalOperator, NewExpression, ObjectExpression,
    ObjectProperty, ObjectPropertyKind, TemplateLiteral, UnaryOperator,
};
use serde_json::Value;
use std::path::Path;

/// A value; `None` is `undefined`.
pub type Known = Option<Value>;

pub fn is_true(value: &Known) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(it)) => *it,
        Some(Value::Number(it)) => it.as_f64() != Some(0.0),
        Some(Value::String(it)) => !it.is_empty(),
        Some(_) => true,
    }
}

/// A variable of the environment as a config sees it: Vitest sets some of them itself.
fn variable(name: &str) -> Known {
    let set = std::env::var_os(name).map(|value| value.to_string_lossy().into_owned());
    let value = match name {
        "VITEST" | "TEST" => Some("true".to_string()),
        "NODE_ENV" => set.or(Some("test".to_string())),
        _ => set,
    };
    value.map(Value::from)
}

/// `join` and `dirname` of `node:path`.
fn made_path(name: &str, parts: Vec<String>) -> Option<String> {
    let mut parts = parts.into_iter();
    let first = parts.next()?;
    // (an absolute path after the first is not a new start)
    let inside = |part: String| part.trim_start_matches('/').to_string();
    match name {
        "join" => Some(parts.fold(first, |folder, part| joined(folder, inside(part)))),
        "dirname" => Some(Path::new(&first).parent()?.to_string_lossy().into_owned()),
        _ => None,
    }
}

pub fn is_scalar(value: &Known) -> bool {
    !matches!(value, Some(Value::Array(_) | Value::Object(_)))
}

fn joined(folder: String, part: String) -> String {
    let path = Path::new(&folder).join(part);
    path.to_string_lossy().into_owned()
}

impl<'a> Config<'_, 'a> {
    /// The value of an expression; `None` when it is not known.
    pub fn known(&self, value: &'a Expression<'a>) -> Option<Known> {
        let value = match self.settle(Node::Value(value)) {
            Ok(Node::Value(value)) => value,
            Ok(_) => return None,
            // (a scalar is not changed, whoever gets it)
            Err(_) => {
                let known = self.known(self.constant(value)?)?;
                return Some(known).filter(is_scalar);
            }
        };
        match value {
            _ if is_undefined(Node::Value(value)) => Some(None),
            Expression::LogicalExpression(_) | Expression::ConditionalExpression(_) => None,
            Expression::UnaryExpression(it) if it.operator == UnaryOperator::LogicalNot => {
                let truth = is_true(&self.known(&it.argument)?);
                Some(Some((!truth).into()))
            }
            Expression::BinaryExpression(it) => self.compared(it),
            Expression::ArrayExpression(it) => self.known_list(it).map(Some),
            Expression::ObjectExpression(it) => self.known_object(it).map(Some),
            Expression::TemplateLiteral(it) => {
                let text = self.template(it, |part| self.known(part).and_then(text_of));
                text.map(|it| Some(it.into()))
            }
            value => match self.variable_name(value) {
                Some(name) => Some(variable(name)),
                None => literal_json(value).map(Some),
            },
        }
    }

    /// The part of `a ? b : c`, `a && b`, `a || b` or `a ?? b` that is its value, when `a` is known.
    pub fn decided(&self, value: &'a Expression<'a>) -> Option<&'a Expression<'a>> {
        match value {
            Expression::ConditionalExpression(it) => match is_true(&self.known(&it.test)?) {
                true => Some(&it.consequent),
                false => Some(&it.alternate),
            },
            Expression::LogicalExpression(it) => {
                let left = self.known(&it.left)?;
                Some(match takes_right(it, &left) {
                    true => &it.right,
                    false => &it.left,
                })
            }
            _ => None,
        }
    }

    fn compared(&self, it: &'a BinaryExpression<'a>) -> Option<Known> {
        let is_loose = matches!(
            it.operator,
            BinaryOperator::Equality | BinaryOperator::Inequality
        );
        let not = match it.operator {
            BinaryOperator::Equality | BinaryOperator::StrictEquality => false,
            BinaryOperator::Inequality | BinaryOperator::StrictInequality => true,
            _ => return None,
        };
        let null_is_undefined = |value: Known| value.filter(|it| !is_loose || !it.is_null());
        let left = null_is_undefined(self.known(&it.left)?);
        let right = null_is_undefined(self.known(&it.right)?);
        // (`==` converts other types, and objects are equal only to themselves)
        let is_converted = |a: &Value, b: &Value| {
            is_loose && std::mem::discriminant(a) != std::mem::discriminant(b)
        };
        let is_object = |it: &Known| matches!(it, Some(Value::Array(_) | Value::Object(_)));
        if is_object(&left)
            || is_object(&right)
            || left
                .as_ref()
                .zip(right.as_ref())
                .is_some_and(|(a, b)| is_converted(a, b))
        {
            return None;
        }
        Some(Some(((left == right) != not).into()))
    }

    fn known_list(&self, list: &'a ArrayExpression<'a>) -> Option<Value> {
        let mut values = Vec::new();
        for element in &list.elements {
            match element {
                ArrayExpressionElement::SpreadElement(it) => {
                    let Some(Value::Array(more)) = self.known(&it.argument)? else {
                        return None;
                    };
                    values.extend(more);
                }
                element => values.push(self.known(element.as_expression()?)?.unwrap_or_default()),
            }
        }
        Some(values.into())
    }

    fn known_object(&self, object: &'a ObjectExpression<'a>) -> Option<Value> {
        let mut values = serde_json::Map::new();
        for property in &object.properties {
            match property {
                ObjectPropertyKind::SpreadProperty(it) => match self.known(&it.argument)? {
                    Some(Value::Object(more)) => values.extend(more),
                    None | Some(Value::Null | Value::Bool(_)) => {}
                    _ => return None,
                },
                ObjectPropertyKind::ObjectProperty(it) => {
                    let (key, value) = self.known_property(it)?;
                    values.remove(&key);
                    values.extend(value.map(|value| (key, value)));
                }
            }
        }
        Some(values.into())
    }

    pub fn known_property(&self, property: &'a ObjectProperty<'a>) -> Option<(String, Known)> {
        let key = property.key.static_name()?.to_string();
        let is_code = property.method || property.kind.is_accessor();
        let value = (!is_code).then(|| self.known(&property.value))?;
        Some((key, value?))
    }

    fn template(
        &self,
        template: &'a TemplateLiteral<'a>,
        text: impl Fn(&'a Expression<'a>) -> Option<String>,
    ) -> Option<String> {
        let mut parts = template.expressions.iter();
        let mut whole = String::new();
        for quasi in &template.quasis {
            whole.push_str(quasi.value.cooked.as_ref()?);
            if let Some(part) = parts.next() {
                whole.push_str(&text(part)?);
            }
        }
        Some(whole)
    }

    /// `NAME` of `process.env.NAME`.
    fn variable_name(&self, value: &'a Expression<'a>) -> Option<&'a str> {
        match value {
            Expression::StaticMemberExpression(it) if self.is_environment(&it.object) => {
                Some(it.property.name.as_str())
            }
            Expression::ComputedMemberExpression(it) if self.is_environment(&it.object) => {
                match &it.expression {
                    Expression::StringLiteral(name) => Some(name.value.as_str()),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Whether `value` is `process.env`.
    pub fn is_environment(&self, value: &'a Expression<'a>) -> bool {
        if self.is_member(value, "process", "env") {
            return true;
        }
        let import = self.import_of(value);
        matches!(import, Some((Some("env"), "process" | "node:process")))
    }

    /// Whether `value` is `object.member`, of an `object` that the file does not define itself.
    fn is_member(&self, value: &'a Expression<'a>, object: &str, member: &str) -> bool {
        let Expression::StaticMemberExpression(it) = value else {
            return false;
        };
        let Expression::Identifier(id) = &it.object else {
            return false;
        };
        let is_global = self.symbol(id).is_none()
            || matches!(
                self.import_of(&it.object),
                Some((_, "process" | "node:process"))
            );
        id.name == object && it.property.name == member && is_global
    }

    /// A path that the config at `config` makes with `node:path` from its own.
    pub fn known_path(&self, value: &'a Expression<'a>, config: &Path) -> Option<String> {
        if let Some(own) = self.own_path(value, config) {
            return Some(own);
        }
        let value = match self.settle(Node::Value(value)) {
            Ok(Node::Value(value)) => value,
            Ok(_) => return None,
            Err(_) => return self.known_path(self.constant(value)?, config),
        };
        match value {
            Expression::CallExpression(it) => self.called_path(it, config),
            Expression::NewExpression(it) => self.url_path(it, config),
            Expression::TemplateLiteral(it) => {
                self.template(it, |part| self.known_path(part, config))
            }
            value => self
                .own_path(value, config)
                .or_else(|| self.known(value).and_then(text_of)),
        }
    }

    /// `__dirname`, `import.meta.dirname` and the like.
    fn own_path(&self, value: &'a Expression<'a>, config: &Path) -> Option<String> {
        let is_folder = match value {
            Expression::Identifier(id) if self.symbol(id).is_none() => match id.name.as_str() {
                "__dirname" => true,
                "__filename" => false,
                _ => return None,
            },
            Expression::StaticMemberExpression(it) => {
                let is_meta = matches!(&it.object, Expression::MetaProperty(_));
                match it.property.name.as_str() {
                    "dirname" if is_meta => true,
                    "filename" | "url" if is_meta => false,
                    _ => return None,
                }
            }
            _ => return None,
        };
        let path = if is_folder { config.parent()? } else { config };
        Some(path.to_string_lossy().into_owned())
    }

    fn called_path(&self, call: &'a CallExpression<'a>, config: &Path) -> Option<String> {
        let callee = call.callee.get_inner_expression();
        let current = || Some(std::env::current_dir().ok()?.to_string_lossy().into_owned());
        if self.is_member(callee, "process", "cwd") {
            return current();
        }
        let (name, module) = self.import_of(callee)?;
        let arguments = call.arguments.iter();
        let parts = arguments.map(|it| self.known_path(it.as_expression()?, config));
        let parts = parts.collect::<Option<Vec<_>>>()?;
        match module.trim_start_matches("node:") {
            "path" if name == Some("resolve") => Some(parts.into_iter().fold(current()?, joined)),
            "path" => made_path(name?, parts),
            "url" if name == Some("fileURLToPath") => parts.into_iter().next(),
            _ => None,
        }
    }

    /// `new URL('./folder', import.meta.url)`
    fn url_path(&self, new: &'a NewExpression<'a>, config: &Path) -> Option<String> {
        let is_url = matches!(&new.callee, Expression::Identifier(id) if id.name == "URL");
        let arguments = new.arguments.iter();
        let parts = arguments.map(|it| self.known_path(it.as_expression()?, config));
        let parts = parts.collect::<Option<Vec<_>>>()?;
        match parts.as_slice() {
            [path, from] if is_url && !path.contains(':') => {
                let folder = Path::new(from).parent()?.to_string_lossy().into_owned();
                Some(joined(folder, path.clone()))
            }
            _ => None,
        }
    }
}

fn takes_right(it: &LogicalExpression, left: &Known) -> bool {
    match it.operator {
        LogicalOperator::And => is_true(left),
        LogicalOperator::Or => !is_true(left),
        LogicalOperator::Coalesce => left.as_ref().is_none_or(Value::is_null),
    }
}

/// What a template literal makes of a value.
fn text_of(value: Known) -> Option<String> {
    match value? {
        Value::String(it) => Some(it),
        Value::Number(it) => Some(it.as_f64()?.to_string()),
        Value::Bool(it) => Some(it.to_string()),
        _ => None,
    }
}

#[cfg(test)]
#[path = "config_value_tests.rs"]
mod tests;
