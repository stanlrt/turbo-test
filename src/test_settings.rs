//! Settings of `test` whose silent loss would change which tests run or how: they are read from the
//! config's syntax tree, and one that cannot be read stops the run.

use crate::config_export::{is_undefined, Config, Gap, Node, Slot};
use crate::tags_config::{literal_json, string_value};
use oxc_allocator::Allocator;
use oxc_ast::ast::{Expression, UnaryOperator};
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::{GetSpan, SourceType};
use std::path::Path;

pub const RETRY_OPTIONS: &str = "this runner has no delay and no condition for test.retry, only a count. Pass --retry on the command line instead";

#[derive(Debug, Default, PartialEq)]
pub struct Settings {
    pub allow_only: Option<bool>,
    /// The source and the flags of `testNamePattern`.
    pub name_pattern: Option<(String, String)>,
    pub retry: Option<u64>,
}

/// Read the settings of the config `text` (the file at `path`), but not those that the command line
/// has (`given`).
pub fn read(text: &str, path: &Path, given: impl Fn(&str) -> bool) -> Result<Settings, String> {
    let named = |key: &&str| -> bool { text.contains(*key) };
    if !["allowOnly", "testNamePattern", "retry"].iter().any(named) {
        return Ok(Settings::default());
    }
    let settings = with_reader(text, path, |reader| reader.settings(given));
    settings.unwrap_or_else(
        |error| match ["allowOnly", "testNamePattern"].iter().any(named) {
            true => Err(error),
            false => Ok(Settings::default()),
        },
    )
}

/// Whether `test.globals` is `false`; a value that cannot be read is not.
pub fn globals_off(text: &str, path: &Path) -> bool {
    let is_off = |reader: &Reader| {
        let value = reader.value("globals");
        matches!(value, Ok(Some(Expression::BooleanLiteral(it))) if !it.value)
    };
    text.contains("globals") && with_reader(text, path, is_off).unwrap_or(false)
}

fn with_reader<T>(text: &str, path: &Path, read: impl FnOnce(&Reader) -> T) -> Result<T, String> {
    let allocator = Allocator::default();
    let source_type = SourceType::from_path(path).unwrap_or_default();
    let parsed = Parser::new(&allocator, text, source_type).parse();
    if let Some(error) = parsed.errors.first() {
        return Err(format!("could not parse the config: {error}"));
    }
    let program = allocator.alloc(parsed.program);
    let semantic = SemanticBuilder::new().build(program).semantic;
    let config = Config::new(&semantic);
    let reader = Reader {
        root: config.exported_config(program),
        config,
        text,
        path,
    };
    Ok(read(&reader))
}

struct Reader<'s, 'a> {
    config: Config<'s, 'a>,
    root: Result<Node<'a>, Gap>,
    text: &'a str,
    path: &'s Path,
}

impl<'a> Reader<'_, 'a> {
    fn settings(&self, given: impl Fn(&str) -> bool) -> Result<Settings, String> {
        let mut settings = Settings::default();
        if !given("allowOnly") {
            settings.allow_only = self.allow_only()?;
        }
        if !given("testNamePattern") {
            settings.name_pattern = self.name_pattern()?;
        }
        if !given("retry") {
            settings.retry = self.retry()?;
        }
        Ok(settings)
    }

    /// The value of `test.<key>`; `None` when nothing in the file sets it.
    fn value(&self, key: &'static str) -> Result<Option<&'a Expression<'a>>, Gap> {
        let slot = self.config.setting(self.root, key);
        if let Some(gap) = self.may_set(&slot, key) {
            return Err(gap);
        }
        let mut last = None;
        for value in slot.values {
            match self.config.settle(value)? {
                node if is_undefined(node) => {}
                Node::Value(value) => last = Some(value),
                node => return Err(Gap::unfollowed(node)),
            }
        }
        Ok(last)
    }

    /// A gap that can replace the values, when the file names the setting.
    fn may_set(&self, slot: &Slot<'a>, key: &'static str) -> Option<Gap> {
        let decides = slot.values.is_empty() || slot.gap_is_last;
        slot.gap
            .filter(|gap| decides && !gap.imported && self.config.names(key))
    }

    fn unread(&self, gap: Gap, key: &str, flag: &str) -> String {
        let why = gap.why(self.text, self.path);
        format!("cannot read test.{key} from the config: {why}. Pass {flag} on the command line instead")
    }

    /// Whether the config sets `test.<key>` to `undefined`: that replaces Vitest's default, unless
    /// `mergeConfig` gets it, which leaves it out.
    fn is_undefined(&self, key: &'static str) -> bool {
        let slot = self.config.setting(self.root, key);
        let value = slot.values.first().map(|it| self.config.settle(*it));
        let is_only = slot.values.len() == 1 && slot.gap.is_none();
        is_only && matches!(value, Some(Ok(node)) if is_undefined(node))
    }

    fn allow_only(&self) -> Result<Option<bool>, String> {
        let unread = |gap| self.unread(gap, "allowOnly", "--allowOnly or --no-allowOnly");
        let Some(value) = self.value("allowOnly").map_err(unread)? else {
            return Ok(self.is_undefined("allowOnly").then_some(false));
        };
        let known = truth(value, self.text).map(Some);
        known.ok_or_else(|| unread(Gap::unfollowed(Node::Value(value))))
    }

    fn name_pattern(&self) -> Result<Option<(String, String)>, String> {
        let unread = |gap| self.unread(gap, "testNamePattern", "--testNamePattern");
        let Some(value) = self.value("testNamePattern").map_err(unread)? else {
            return Ok(None);
        };
        let known = pattern(value).ok_or_else(|| unread(Gap::unfollowed(Node::Value(value))));
        known.map(|it| Some(it).filter(|(source, _)| !source.is_empty()))
    }

    /// A count that is not a literal is left out: without it a test fails that could pass.
    fn retry(&self) -> Result<Option<u64>, String> {
        let Ok(Some(value)) = self.value("retry") else {
            return Ok(None);
        };
        let Some(retry) = literal_json(value) else {
            return Ok(None);
        };
        let others = retry
            .as_object()
            .is_some_and(|it| it.keys().any(|key| key != "count"));
        if others {
            return Err(RETRY_OPTIONS.to_string());
        }
        let count = retry.as_f64().or(retry["count"].as_f64());
        Ok(count.map(|count| count.max(0.0) as u64))
    }
}

/// Why `source` is not a regular expression.
pub fn pattern_error(source: &str) -> Option<String> {
    let allocator = Allocator::default();
    let options = oxc_regular_expression::Options::default();
    let parser = oxc_regular_expression::LiteralParser::new(&allocator, source, None, options);
    let error = parser.parse().err()?;
    Some(format!("invalid testNamePattern `{source}`: {error}"))
}

/// The source and flags of a regular expression literal, or of a string that Vitest makes one of.
fn pattern(value: &Expression) -> Option<(String, String)> {
    if let Expression::RegExpLiteral(it) = value {
        let source = it.regex.pattern.text.to_string();
        // (one name after another is tested with it: `g` would go on from the last match)
        return Some((source, it.regex.flags.to_string().replace('g', "")));
    }
    string_value(value).map(|source| (source, String::new()))
}

/// The truth of a scalar literal, `undefined`, `process.env.NAME`, `!` before one of these, and
/// `a ? b : c` of them.
fn truth(value: &Expression, text: &str) -> Option<bool> {
    match value.get_inner_expression() {
        Expression::ConditionalExpression(it) => match truth(&it.test, text)? {
            true => truth(&it.consequent, text),
            false => truth(&it.alternate, text),
        },
        Expression::UnaryExpression(it) if it.operator == UnaryOperator::LogicalNot => {
            truth(&it.argument, text).map(|truth| !truth)
        }
        Expression::StaticMemberExpression(it) => {
            let object = it.object.span().source_text(text);
            let value = std::env::var_os(it.property.name.as_str());
            (object == "process.env").then(|| value.is_some_and(|value| !value.is_empty()))
        }
        other => literal_truth(other),
    }
}

fn literal_truth(value: &Expression) -> Option<bool> {
    if is_undefined(Node::Value(value)) {
        return Some(false);
    }
    match literal_json(value)? {
        serde_json::Value::Bool(it) => Some(it),
        serde_json::Value::Null => Some(false),
        serde_json::Value::Number(it) => Some(it.as_f64() != Some(0.0)),
        serde_json::Value::String(it) => Some(!it.is_empty()),
        _ => None,
    }
}

#[cfg(test)]
#[path = "test_settings_tests.rs"]
mod tests;
