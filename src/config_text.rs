//! The options of an exported config as text again: names, spreads, `mergeConfig` and functions are
//! followed as `config_export` does, and what is left is one object literal. The readers that look for
//! an option by its name then find that of `test`, not one of a helper or of a plugin.
//! `include` and `exclude` are read here too: one that is not known must not hide tests.

use crate::config_export::{is_undefined, Config, Gap, Node};
use crate::config_value::Known;
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    ArrayExpressionElement, Expression, ObjectExpression, ObjectPropertyKind, Program, Statement,
};
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::{GetSpan, SourceType, Span};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The code of an element of a list, and its value when it is a string.
pub type Item = (String, Option<String>);
pub type Fields = Vec<(String, Part)>;

/// An option of a config: only lists and objects are merged.
#[derive(Clone, Debug)]
pub enum Part {
    /// Source text.
    Code(String),
    List(Vec<Item>),
    Object(Fields),
}

impl Part {
    pub fn render(&self) -> String {
        match self {
            Part::Code(code) => code.clone(),
            Part::List(items) => {
                let items: Vec<&str> = items.iter().map(|item| item.0.as_str()).collect();
                format!("[{}]", items.join(", "))
            }
            Part::Object(fields) => {
                let fields = fields.iter();
                let fields = fields.map(|(key, part)| format!("{}: {}", name(key), part.render()));
                format!("{{ {} }}", fields.collect::<Vec<_>>().join(", "))
            }
        }
    }

    pub fn items(self) -> Vec<Item> {
        match self {
            Part::List(items) => items,
            Part::Code(ref code) => vec![(code.clone(), quoted(code))],
            Part::Object(_) => vec![(self.render(), None)],
        }
    }

    pub fn is_absent(&self) -> bool {
        matches!(self, Part::Code(code) if matches!(code.as_str(), "undefined" | "null" | "void 0"))
    }

    /// Vite's `mergeConfig` of one option.
    fn merged_with(self, next: Part) -> Part {
        match (self, next) {
            (own, next) if next.is_absent() => own,
            (own, next) if own.is_absent() => next,
            (Part::Object(own), Part::Object(next)) => Part::Object(merged(own, next)),
            (own, next) if matches!(own, Part::List(_)) || matches!(next, Part::List(_)) => {
                Part::List([own.items(), next.items()].concat())
            }
            (_, next) => next,
        }
    }
}

/// A key as it stands before a `:`.
fn name(key: &str) -> String {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '$');
    match key.chars().all(is_plain) && !key.is_empty() {
        true => key.to_string(),
        false => serde_json::json!(key).to_string(),
    }
}

/// The value of the code of a string literal without escapes.
pub fn quoted(code: &str) -> Option<String> {
    let quote = code
        .chars()
        .next()
        .filter(|c| matches!(c, '\'' | '"' | '`'))?;
    let value = code.strip_prefix(quote)?.strip_suffix(quote)?;
    (!value.contains(['\\', '$'])).then(|| value.to_string())
}

pub fn merged(own: Fields, next: Fields) -> Fields {
    next.into_iter().fold(own, |mut fields, (key, part)| {
        match fields.iter_mut().find(|field| field.0 == key) {
            Some(field) => field.1 = field.1.clone().merged_with(part),
            None => fields.push((key, part)),
        }
        fields
    })
}

/// `{ ...fields, key: part }`
pub fn set(fields: &mut Fields, key: String, part: Part) {
    fields.retain(|field| field.0 != key);
    fields.push((key, part));
}

pub fn take(fields: &mut Fields, key: &str) -> Option<Part> {
    let at = fields.iter().position(|field| field.0 == key)?;
    Some(fields.remove(at).1).filter(|part| !part.is_absent())
}

pub struct Flat<'s, 'a> {
    pub config: Config<'s, 'a>,
    pub text: &'a str,
    pub path: &'s Path,
}

/// Read the config `text` (the file at `path`).
pub fn with_flat<T>(
    text: &str,
    path: &Path,
    read: impl for<'s, 'a> FnOnce(&Flat<'s, 'a>, &'a Program<'a>) -> T,
) -> Result<T, String> {
    let allocator = Allocator::default();
    let source_type = SourceType::from_path(path).unwrap_or_default();
    let parsed = Parser::new(&allocator, text, source_type).parse();
    if let Some(error) = parsed.errors.first() {
        return Err(format!("could not parse the config: {error}"));
    }
    let program = allocator.alloc(parsed.program);
    let semantic = SemanticBuilder::new().build(program).semantic;
    let flat = Flat {
        config: Config::new(&semantic),
        text,
        path,
    };
    Ok(read(&flat, program))
}

/// A config that was read before, and its settings.
type Settings = (String, Arc<str>);

/// The config `text` (the file at `path`) for the readers that look for an option by its name, with
/// the options of `test` first; `text` itself when a part of it is not followed.
pub fn settings(text: &str, path: &Path) -> Arc<str> {
    static KNOWN: Mutex<Option<HashMap<PathBuf, Settings>>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(|error| error.into_inner());
    let known = known.get_or_insert_with(HashMap::new);
    if let Some((of, settings)) = known.get(path) {
        if of == text {
            return settings.clone();
        }
    }
    let settings = with_flat(text, path, |flat, program| flat.settings(program));
    let settings = settings.ok().flatten();
    let settings: Arc<str> = settings.unwrap_or_else(|| text.to_string()).into();
    known.insert(path.to_path_buf(), (text.to_string(), settings.clone()));
    settings
}

/// `test.include` and `test.exclude`; `None` is Vitest's default.
#[derive(Debug, Default, PartialEq)]
pub struct Globs {
    pub include: Option<Vec<String>>,
    pub exclude: Option<Vec<String>>,
    /// What the run says at its end.
    pub note: Option<String>,
}

const VITE_READS: &str = "Set TURBO_VITE_MODULES=1: Vite then runs the config";

/// Read the [`Globs`] of the config `text` (the file at `path`). An `include` that is not known stops
/// the run. With an `exclude` that is not known, too much runs and not too little: the default ones
/// and those that are known apply.
pub fn globs(text: &str, path: &Path) -> Result<Globs, String> {
    let globs = with_flat(text, path, |flat, program| {
        let root = flat.config.readable_config(program);
        let unread = |gap: Gap| {
            let why = gap.why(text, path);
            format!("cannot read test.include from the config, so tests could be missed: {why}. {VITE_READS}")
        };
        Ok(Globs {
            include: flat.include(root).map_err(unread)?,
            exclude: flat.exclude(root),
            note: flat.unread_module(root),
        })
    });
    globs.unwrap_or_else(|error| match text.contains("include") {
        true => Err(error),
        false => Ok(Globs::default()),
    })
}

type Root<'a> = Result<Node<'a>, Gap>;

impl<'a> Flat<'_, 'a> {
    fn settings(&self, program: &'a Program<'a>) -> Option<String> {
        let config = self.config.readable_config(program).ok()?;
        let mut config = self.fields(config).ok()?;
        let test = match take(&mut config, "test") {
            Some(Part::Object(test)) => test,
            None => Fields::new(),
            Some(_) => return None,
        };
        Some(self.rendered(program, test, config))
    }

    /// The strings of `test.<key>`, with the gap that can set it too or the element that is not known.
    fn strings(&self, root: Root<'a>, key: &str) -> (Option<Vec<String>>, Option<Gap>) {
        let slot = self.config.setting(root, key);
        // (all lists are merged: a gap before the known one adds to it)
        let is_set = slot.gap_is_last && !slot.values.is_empty();
        let may_set = |gap: &Gap| !gap.imported && (is_set || self.config.adds(key, &slot));
        let mut gap = slot.gap.filter(may_set);
        let mut all: Option<Part> = None;
        for node in &slot.values {
            let Node::Value(value) = node else {
                gap = Some(Gap::unfollowed(*node));
                continue;
            };
            let part = self.part(value);
            all = Some(match all {
                Some(all) => all.merged_with(part),
                None => part,
            });
        }
        let items = all.filter(|all| !all.is_absent()).map(Part::items);
        let is_known = items.iter().flatten().all(|item| item.1.is_some());
        let last = slot.values.last().filter(|_| !is_known);
        let gap = gap.or(last.map(|node| Gap::unfollowed(*node)));
        (
            items.map(|it| it.into_iter().filter_map(|item| item.1).collect()),
            gap,
        )
    }

    fn include(&self, root: Root<'a>) -> Result<Option<Vec<String>>, Gap> {
        match self.strings(root, "include") {
            (_, Some(gap)) => Err(gap),
            (include, None) => Ok(include),
        }
    }

    fn exclude(&self, root: Root<'a>) -> Option<Vec<String>> {
        match self.strings(root, "exclude") {
            (known, Some(_)) => {
                let default = DEFAULT_EXCLUDE.map(String::from).into_iter();
                Some(default.chain(known.into_iter().flatten()).collect())
            }
            (exclude, None) => exclude,
        }
    }

    /// A warning about a module that may have a `test.include` which is not seen.
    fn unread_module(&self, root: Root<'a>) -> Option<String> {
        let gap = self.config.setting(root, "include").gap?;
        let module = self.config.module_at(gap.at)?;
        let is_quiet = ["vite", "vitest", "node:"]
            .iter()
            .any(|it| module.starts_with(it));
        let has_none = module.starts_with('.') && self.has_no_include(module);
        (!is_quiet && !has_none).then(|| format!("turbo-test: warning: the config takes options from `{module}`, which this runner does not read. Tests that only a test.include there names are missing. {VITE_READS}"))
    }

    fn has_no_include(&self, module: &str) -> bool {
        let base = self.path.with_file_name(module);
        let endings = [
            "",
            ".ts",
            ".mts",
            ".js",
            ".mjs",
            ".cjs",
            "/index.ts",
            "/index.js",
        ];
        let files = endings.iter().map(|ending| {
            let mut file = base.clone().into_os_string();
            file.push(ending);
            PathBuf::from(file)
        });
        let mut texts = files.filter_map(|file| Some((std::fs::read_to_string(&file).ok()?, file)));
        texts.next().is_some_and(|(text, file)| {
            let sets = with_flat(&text, &file, |flat, _| flat.config.exports_set("include"));
            sets == Ok(false)
        })
    }

    /// A config with the options `test` and `rest`.
    pub fn rendered(&self, program: &Program<'a>, test: Fields, rest: Fields) -> String {
        let mut test = test;
        // what a helper makes has names of its own, and an object can have those of `test`
        test.retain(|(key, part)| {
            !(matches!(part, Part::Code(_)) && HAS_OWN_NAMES.contains(&key.as_str()))
        });
        test.sort_by_key(|(key, part)| match part {
            Part::Object(_) => 1 + usize::from(HAS_OWN_NAMES.contains(&key.as_str())),
            _ => 0,
        });
        let config = [vec![("test".to_string(), Part::Object(test))], rest].concat();
        let imports = self.imports(program);
        format!(
            "{imports}export default {}\n",
            Part::Object(config).render()
        )
    }

    /// The import statements: which plugins a config has depends on them.
    fn imports(&self, program: &Program<'a>) -> String {
        let imports = program.body.iter();
        let imports = imports.filter(|it| matches!(it, Statement::ImportDeclaration(_)));
        imports.map(|it| self.code(it.span()) + "\n").collect()
    }

    fn code(&self, at: Span) -> String {
        at.source_text(self.text).to_string()
    }

    /// The options of the object that a config, or an option, is.
    pub fn fields(&self, node: Node<'a>) -> Result<Fields, Gap> {
        match self.config.config(node)? {
            Node::Value(Expression::ObjectExpression(object)) => self.in_object(object),
            Node::Value(Expression::CallExpression(call)) => {
                let configs = self.config.configs_of(call)?.into_iter();
                let configs: Result<Vec<_>, _> = configs.map(|it| self.fields(it)).collect();
                Ok(configs?.into_iter().fold(Fields::new(), merged))
            }
            node if is_undefined(node) => Ok(Fields::new()),
            node => Err(Gap::unfollowed(node)),
        }
    }

    fn in_object(&self, object: &'a ObjectExpression<'a>) -> Result<Fields, Gap> {
        let mut fields = Fields::new();
        for property in &object.properties {
            match property {
                ObjectPropertyKind::SpreadProperty(spread) => {
                    for (key, part) in self.fields(Node::Value(&spread.argument))? {
                        set(&mut fields, key, part);
                    }
                }
                ObjectPropertyKind::ObjectProperty(it) => {
                    let key = it.key.static_name().filter(|_| !it.kind.is_accessor());
                    let key = key.ok_or(Gap::at(it.span))?;
                    let part = match it.method {
                        true => Part::Code(format!("function {}", self.code(it.value.span()))),
                        false => self.part(&it.value),
                    };
                    set(&mut fields, key.to_string(), part);
                }
            }
        }
        Ok(fields)
    }

    pub fn part(&self, value: &'a Expression<'a>) -> Part {
        let code = || Part::Code(self.code(value.span()));
        match self.config.settle(Node::Value(value)) {
            Ok(Node::Value(Expression::ArrayExpression(list))) => {
                let mut items = Vec::new();
                let elements = list.elements.iter();
                elements.for_each(|it| self.item(it, &mut items));
                Part::List(items)
            }
            Ok(Node::Value(Expression::ObjectExpression(object))) => {
                self.in_object(object).map_or_else(|_| code(), Part::Object)
            }
            Ok(Node::Value(value)) => self.scalar(value),
            _ => self.scalar(value),
        }
    }

    fn scalar(&self, value: &'a Expression<'a>) -> Part {
        let text = self.code(value.span());
        let known = self.config.known(value).and_then(code_of);
        defaults(&text).unwrap_or(Part::Code(known.unwrap_or(text)))
    }

    fn item(&self, item: &'a ArrayExpressionElement<'a>, items: &mut Vec<Item>) {
        let spread = match item {
            ArrayExpressionElement::SpreadElement(spread) => Some(self.part(&spread.argument)),
            _ => None,
        };
        if let Some(Part::List(spread)) = spread {
            return items.extend(spread);
        }
        let known = item.as_expression().and_then(|it| self.config.known(it));
        items.push(match known {
            Some(Some(serde_json::Value::String(it))) => {
                (serde_json::json!(it).to_string(), Some(it))
            }
            known => {
                let code = known.and_then(code_of);
                (code.unwrap_or_else(|| self.code(item.span())), None)
            }
        });
    }
}

/// Options that have names inside which `test` has too.
const HAS_OWN_NAMES: [&str; 4] = ["benchmark", "browser", "coverage", "typecheck"];

/// The lists that `vitest/config` exports.
fn defaults(code: &str) -> Option<Part> {
    let globs = match code {
        "configDefaults.include" | "defaultInclude" => vec![DEFAULT_INCLUDE],
        "configDefaults.exclude" | "defaultExclude" => DEFAULT_EXCLUDE.to_vec(),
        _ => return None,
    };
    let globs = globs.into_iter();
    let item = |glob: &str| (serde_json::json!(glob).to_string(), Some(glob.to_string()));
    Some(Part::List(globs.map(item).collect()))
}

/// Vitest's default `test.include`.
pub const DEFAULT_INCLUDE: &str = "**/*.{test,spec}.?(c|m)[jt]s?(x)";
/// Vitest's default `test.exclude`.
pub const DEFAULT_EXCLUDE: [&str; 2] = ["**/node_modules/**", "**/.git/**"];

/// The code of a scalar.
fn code_of(value: Known) -> Option<String> {
    match value {
        None => Some("undefined".into()),
        Some(it) if it.is_array() || it.is_object() => None,
        Some(serde_json::Value::Number(it)) => Some(it.as_f64()?.to_string()),
        Some(it) => Some(it.to_string()),
    }
}

#[cfg(test)]
#[path = "config_text_tests.rs"]
mod tests;
