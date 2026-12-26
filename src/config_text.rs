//! What a literal config (`certain_config`) says: `test` as JSON, and the config as text again, where
//! the readers that look for an option by its name find that of `test`, not one of a plugin.

use crate::certain_config::{name_of, named, with_reader, Reader};
use oxc_ast::ast::{
    ArrayExpressionElement, Expression, ObjectExpression, ObjectPropertyKind, Program, Statement,
    UnaryOperator,
};
use oxc_span::GetSpan;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Vitest's default `test.include`.
pub const DEFAULT_INCLUDE: &str = "**/*.{test,spec}.?(c|m)[jt]s?(x)";
/// Vitest's default `test.exclude`.
pub const DEFAULT_EXCLUDE: [&str; 2] = ["**/node_modules/**", "**/.git/**"];

/// Options that have names inside which `test` has too.
const HAS_OWN_NAMES: [&str; 4] = ["benchmark", "browser", "coverage", "typecheck"];

/// What a config says.
struct Known {
    text: String,
    settings: Arc<str>,
    test: Arc<Value>,
}

/// The config `text` (the file at `path`), read once.
fn known<T>(text: &str, path: &Path, get: impl Fn(&Known) -> T) -> T {
    static KNOWN: Mutex<Option<HashMap<PathBuf, Known>>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(|error| error.into_inner());
    let known = known.get_or_insert_with(HashMap::new);
    if let Some(config) = known.get(path).filter(|config| config.text == text) {
        return get(config);
    }
    let read = with_reader(
        text,
        |reader, program| (reader.settings(program), reader.test_json(program)),
        path,
    );
    let (settings, test) = read.unwrap_or_default();
    let config = Known {
        text: text.to_string(),
        settings: settings.map_or_else(|| text.into(), Into::into),
        test: Arc::new(test.unwrap_or_default()),
    };
    let found = get(&config);
    known.insert(path.to_path_buf(), config);
    found
}

/// The config `text` (the file at `path`) for the readers that look for an option by its name, with
/// the options of `test` first; `text` itself when it is no object.
pub fn settings(text: &str, path: &Path) -> Arc<str> {
    known(text, path, |config| config.settings.clone())
}

/// `test` of the config `text` (the file at `path`) as JSON, as the Vite host writes it. An option
/// that is no literal is left out.
pub fn test(text: &str, path: &Path) -> Arc<Value> {
    known(text, path, |config| config.test.clone())
}

/// The strings of a list.
pub fn texts(list: &Value) -> Option<Vec<String>> {
    let texts = list.as_array()?.iter();
    texts.map(|it| it.as_str().map(String::from)).collect()
}

impl<'a> Reader<'_, 'a> {
    fn test_json(&self, program: &'a Program<'a>) -> Option<Value> {
        let options = self.options(self.root(&program.body)?, "test")?;
        Some(self.object(options, true)?.into())
    }

    /// The object that is the option `name`.
    fn options(
        &self,
        config: &'a ObjectExpression<'a>,
        name: &str,
    ) -> Option<&'a ObjectExpression<'a>> {
        let mut options = config.properties.iter().rev().filter_map(named);
        let (_, option) = options.find(|(key, _)| *key == name)?;
        match self.value(&option.value) {
            Expression::ObjectExpression(options) => Some(options),
            _ => None,
        }
    }

    fn json(&self, value: &'a Expression<'a>) -> Option<Value> {
        match self.value(value) {
            Expression::StringLiteral(it) => Some(it.value.as_str().into()),
            Expression::NumericLiteral(it) => Some(number(it.value)),
            Expression::BooleanLiteral(it) => Some(it.value.into()),
            Expression::NullLiteral(_) => Some(Value::Null),
            Expression::TemplateLiteral(it) if it.expressions.is_empty() => {
                Some(it.quasis.first()?.value.cooked.as_ref()?.as_str().into())
            }
            // (one name after another is tested with it: `g` would go on from the last match)
            Expression::RegExpLiteral(it) => Some(json!({
                "source": it.regex.pattern.text.as_str(),
                "flags": it.regex.flags.to_string().replace('g', ""),
            })),
            value => self.json_of_parts(value),
        }
    }

    fn json_of_parts(&self, value: &'a Expression<'a>) -> Option<Value> {
        match value {
            Expression::UnaryExpression(it) if it.operator == UnaryOperator::UnaryNegation => {
                Some(number(-self.json(&it.argument)?.as_f64()?))
            }
            Expression::ArrayExpression(it) => {
                let items = it.elements.iter().map(|item| self.items(item));
                Some(items.collect::<Option<Vec<_>>>()?.concat().into())
            }
            Expression::ObjectExpression(it) => Some(self.object(it, false)?.into()),
            Expression::CallExpression(it) => Some(self.own_path(it)?.into()),
            _ => None,
        }
    }

    /// The options that are literals; with `is_open` the others are left out, also in an option of it.
    fn object(
        &self,
        object: &'a ObjectExpression<'a>,
        is_open: bool,
    ) -> Option<Map<String, Value>> {
        let mut options = Map::new();
        for option in &object.properties {
            let Some((name, option)) = named(option) else {
                match is_open {
                    true => continue,
                    false => return None,
                }
            };
            let value = match self.value(&option.value) {
                Expression::ObjectExpression(it) if is_open => self.partly(it).map(Value::from),
                value => self.json(value),
            };
            match value {
                Some(value) => options.insert(name.to_string(), value),
                None if is_open => None,
                None => return None,
            };
        }
        Some(options)
    }

    fn partly(&self, object: &'a ObjectExpression<'a>) -> Option<Map<String, Value>> {
        let options = object.properties.iter().filter_map(named);
        let options = options.map(|(name, it)| Some((name.to_string(), self.json(&it.value)?)));
        Some(options.flatten().collect())
    }

    fn items(&self, item: &'a ArrayExpressionElement<'a>) -> Option<Vec<Value>> {
        match item {
            ArrayExpressionElement::SpreadElement(it) => {
                let globs = match self.default_list(&it.argument)? {
                    "include" => vec![DEFAULT_INCLUDE],
                    _ => DEFAULT_EXCLUDE.to_vec(),
                };
                Some(globs.into_iter().map(Value::from).collect())
            }
            item => Some(vec![self.json(item.as_expression()?)?]),
        }
    }

    /// The config with the options of `test` first, those that are lists and scalars before the others.
    fn settings(&self, program: &'a Program<'a>) -> Option<String> {
        let config = self.root(&program.body)?;
        let mut test: Vec<_> = match self.options(config, "test") {
            Some(options) => options.properties.iter().collect(),
            None => Vec::new(),
        };
        let has_own_names =
            |it: &&ObjectPropertyKind| name_of(it).is_some_and(|it| HAS_OWN_NAMES.contains(&it));
        let is_object = |it: &&ObjectPropertyKind<'a>| self.text(it).ends_with('}');
        // what is not known has names of its own
        test.retain(|option| !has_own_names(option) || is_object(option));
        test.sort_by_key(|it| usize::from(is_object(it)) + usize::from(has_own_names(it)));
        let test: Vec<String> = test.into_iter().map(|option| self.text(option)).collect();
        let rest = config.properties.iter();
        let rest: String = rest
            .filter(|option| name_of(option) != Some("test"))
            .map(|option| format!(", {}", self.text(option)))
            .collect();
        // which plugins a config has depends on its imports
        let imports = program.body.iter();
        let imports = imports.filter(|it| matches!(it, Statement::ImportDeclaration(_)));
        let imports: String = imports.map(|it| self.code(it.span()) + "\n").collect();
        let test = test.join(", ");
        Some(format!(
            "{imports}export default {{ test: {{ {test} }}{rest} }}\n"
        ))
    }

    /// The code of an option, with the literals instead of their names.
    fn text(&self, option: &'a ObjectPropertyKind<'a>) -> String {
        match named(option) {
            Some((name, it)) => format!("{}: {}", key(name), self.text_of(&it.value)),
            None => self.code(option.span()),
        }
    }

    fn text_of(&self, value: &'a Expression<'a>) -> String {
        let value = self.value(value);
        match value {
            Expression::ObjectExpression(it) => {
                let options: Vec<_> = it.properties.iter().map(|it| self.text(it)).collect();
                format!("{{ {} }}", options.join(", "))
            }
            Expression::ArrayExpression(it) => {
                let items: Vec<_> = it.elements.iter().map(|it| self.text_of_item(it)).collect();
                format!("[{}]", items.join(", "))
            }
            Expression::CallExpression(it) => {
                let path = self.own_path(it).map(|path| json!(path).to_string());
                path.unwrap_or_else(|| self.code(value.span()))
            }
            _ => self.code(value.span()),
        }
    }

    fn text_of_item(&self, item: &'a ArrayExpressionElement<'a>) -> String {
        if let Some(value) = item.as_expression() {
            return self.text_of(value);
        }
        let defaults = self.items(item).map(|items| {
            let items: Vec<_> = items.iter().map(Value::to_string).collect();
            items.join(", ")
        });
        defaults.unwrap_or_else(|| self.code(item.span()))
    }
}

/// A number as JSON has it: `2`, not `2.0`.
fn number(value: f64) -> Value {
    match value.fract() == 0.0 && value.abs() < 9e15 {
        true => (value as i64).into(),
        false => value.into(),
    }
}

/// The name of an option as code.
fn key(name: &str) -> String {
    let is_word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '$');
    match name.starts_with(|c: char| c.is_ascii_digit()) || !name.chars().all(is_word) {
        true => json!(name).to_string(),
        false => name.to_string(),
    }
}

#[cfg(test)]
#[path = "config_text_tests.rs"]
mod tests;
