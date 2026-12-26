//! Vitest's test tags, read from the config: `test.tags` (the tag definitions),
//! `test.tagsFilter` and `test.strictTags` of the exported config and of its inline
//! `test.projects`. The config is parsed (oxc), not evaluated. What cannot be read is a fault,
//! never a guess: unread definitions and an unread `strictTags` fail the tests that have a tag
//! which is not among the known ones, an unread `tagsFilter` stops the run.

use crate::config_export::{is_undefined, node_span, place, Config, Gap, Node, Slot, TestTags};
use oxc_allocator::Allocator;
use oxc_ast::ast::{Expression, ObjectExpression, ObjectPropertyKind, UnaryOperator};
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::{GetSpan, SourceType};
use std::path::Path;

/// The keys of a tag definition: Vitest's `TestTagDefinition` (every test option but `tags` and
/// `shuffle`, plus `name`, `description` and `priority`). The runtime applies each of them to
/// the tests that carry the tag; no other key is accepted.
const TEXT_KEYS: [&str; 2] = ["name", "description"];
const NUMBER_KEYS: [&str; 4] = ["priority", "timeout", "retry", "repeats"];
const FLAG_KEYS: [&str; 5] = ["concurrent", "skip", "only", "todo", "fails"];

const FILTER_NOT_ARRAY: &str =
    "test.tagsFilter must be an array of expression strings (a plain string is an error in Vitest)";

/// What the config says about tags.
#[derive(Debug, Default, PartialEq)]
pub struct TagsConfig {
    /// `test.tags` as a JSON array, when there are any.
    pub definitions: Option<String>,
    /// Why there may be definitions that are not in `definitions`.
    pub fault: Option<String>,
    /// `test.tagsFilter`: the expressions.
    pub filter: Vec<String>,
    /// Why `filter` may not be the one that applies.
    pub filter_fault: Option<String>,
    /// `test.strictTags: false`.
    pub strict_off: bool,
    /// Why `strict_off` may not be what applies.
    pub strict_fault: Option<String>,
}

/// Read the tag settings of the config `text` (the file at `path`). An error is one that Vitest
/// has too.
pub fn read(text: &str, path: &Path) -> Result<TagsConfig, String> {
    let allocator = Allocator::default();
    let source_type = SourceType::from_path(path).unwrap_or_default();
    let parsed = Parser::new(&allocator, text, source_type).parse();
    if let Some(error) = parsed.errors.first() {
        let mentions_tags = ["tags", "tagsFilter", "strictTags"]
            .iter()
            .any(|key| text.contains(key));
        let message = format!("could not parse the config to read its tags: {error}");
        return if mentions_tags {
            Err(message)
        } else {
            Ok(TagsConfig::default())
        };
    }
    let program = allocator.alloc(parsed.program);
    let semantic = SemanticBuilder::new().build(program).semantic;
    let reader = Reader {
        config: Config::new(&semantic),
        text,
        path,
    };
    let (root, projects) = reader.config.tests(program);
    reader.settings(&root, &projects)
}

struct Reader<'s, 'a> {
    config: Config<'s, 'a>,
    text: &'a str,
    path: &'s Path,
}

impl<'a> Reader<'_, 'a> {
    fn settings(
        &self,
        root: &TestTags<'a>,
        projects: &[TestTags<'a>],
    ) -> Result<TagsConfig, String> {
        let mut config = TagsConfig::default();
        let mut lists = Vec::new();
        for test in [root].into_iter().chain(projects) {
            let list = self.definitions(&test.tags, &mut config.fault)?;
            lists.push(list);
        }
        config.definitions = share(lists, &mut config.fault);
        self.filter(&root.filter, &mut config)?;
        self.strict(&root.strict, &mut config);
        for project in projects {
            self.project(project, &mut config);
        }
        Ok(config)
    }

    fn place(&self, at: u32) -> String {
        place(self.text, self.path, at)
    }

    fn unseen(&self, gap: Gap) -> String {
        gap.why(self.text, self.path)
    }

    /// `why` with the place of `node`.
    fn at(&self, node: Node<'a>, why: &str) -> String {
        format!("{} {why}", self.place(node_span(node).start))
    }

    /// The definitions of a `test.tags` that can be read; `fault` says why there may be more.
    fn definitions(
        &self,
        slot: &Slot<'a>,
        fault: &mut Option<String>,
    ) -> Result<Vec<serde_json::Value>, String> {
        let lists = slot.values.iter().map(|value| self.definition_list(*value));
        let gap = slot.gap.map(|gap| Err(self.unseen(gap)));
        readable(lists.flatten().chain(gap), fault)
    }

    fn definition_list(&self, value: Node<'a>) -> Vec<Result<serde_json::Value, String>> {
        let list = match self.config.settle(value) {
            Ok(Node::Value(Expression::ArrayExpression(list))) => list,
            Ok(node) if is_undefined(node) => return Vec::new(),
            Ok(node) => {
                let why = unsupported_definitions("not an array literal");
                return vec![Err(self.at(node, &why))];
            }
            Err(gap) => return vec![Err(self.unseen(gap))],
        };
        let defs = list.elements.iter().enumerate().map(|(index, element)| {
            let node = element.as_expression().map(Node::Value);
            let place = self.place(element.span().start);
            let def = self.definition(index, node);
            def.map_err(|why| format!("{place} {why}"))
        });
        defs.collect()
    }

    /// One tag definition (`{ name: 'slow', timeout: 30000 }`) as JSON.
    fn definition(
        &self,
        index: usize,
        node: Option<Node<'a>>,
    ) -> Result<serde_json::Value, String> {
        let node = node.and_then(|node| self.config.settle(node).ok());
        let Some(Node::Value(Expression::ObjectExpression(object))) = node else {
            return Err(unsupported_definitions(
                "a tag definition must be an object literal",
            ));
        };
        let tag = tag_label(index, object);
        let mut raw = serde_json::Map::new();
        for property in &object.properties {
            definition_property(&mut raw, property, self.text, &tag)?;
        }
        tag_definition(index, &raw.into())
    }

    /// Why a gap may set `key`: one of this file only when the file names the setting.
    fn may_set(&self, slot: &Slot, key: &'static str) -> Option<String> {
        let gap = slot
            .gap
            .filter(|gap| !gap.imported && self.config.names(key))?;
        Some(self.unseen(gap))
    }

    /// `test.tagsFilter`: an array of expression strings, as Vitest requires (a string is an
    /// error there).
    fn filter(&self, slot: &Slot<'a>, config: &mut TagsConfig) -> Result<(), String> {
        config.filter_fault = self.may_set(slot, "tagsFilter");
        for value in &slot.values {
            match self.expressions(*value)? {
                Ok(filter) => config.filter.extend(filter),
                Err(why) => config.filter_fault = Some(why),
            }
        }
        Ok(())
    }

    /// The expressions of one `tagsFilter`, or why they are not known.
    fn expressions(&self, value: Node<'a>) -> Result<Result<Vec<String>, String>, String> {
        let node = match self.config.settle(value) {
            Err(gap) => return Ok(Err(self.unseen(gap))),
            Ok(node) if is_undefined(node) => return Ok(Ok(Vec::new())),
            Ok(node) => node,
        };
        if matches!(node, Node::Value(value) if string_value(value).is_some()) {
            return Err(FILTER_NOT_ARRAY.to_string());
        }
        Ok(strings(node).ok_or_else(|| self.at(node, "is not an array of string literals")))
    }

    /// `test.strictTags`: the last value counts.
    fn strict(&self, slot: &Slot<'a>, config: &mut TagsConfig) {
        let values = slot.values.iter().map(|value| self.config.settle(*value));
        let last = values.filter(|value| !value.is_ok_and(is_undefined)).last();
        match last {
            Some(Ok(Node::Value(Expression::BooleanLiteral(strict)))) => {
                config.strict_off = !strict.value;
                let later = slot.gap.filter(|_| slot.gap_is_last);
                config.strict_fault = later.map(|gap| self.unseen(gap));
            }
            Some(Ok(node)) => {
                config.strict_fault = Some(self.at(node, "is not true or false"));
            }
            Some(Err(gap)) => config.strict_fault = Some(self.unseen(gap)),
            None => config.strict_fault = self.may_set(slot, "strictTags"),
        }
    }

    /// The filter and the strictness hold for the whole run: a project cannot have its own.
    fn project(&self, project: &TestTags<'a>, config: &mut TagsConfig) {
        for (slot, key, fault) in [
            (&project.filter, "tagsFilter", &mut config.filter_fault),
            (&project.strict, "strictTags", &mut config.strict_fault),
        ] {
            let own = slot.values.first().map(|value| {
                let why = format!("is of one project, and this runner has one {key} for all");
                self.at(*value, &why)
            });
            if let Some(why) = own.or_else(|| self.may_set(slot, key)) {
                note(fault, why);
            }
        }
    }
}

/// The definitions that could be read, with Vitest's checks; `fault` says why not all could.
fn readable(
    all: impl Iterator<Item = Result<serde_json::Value, String>>,
    fault: &mut Option<String>,
) -> Result<Vec<serde_json::Value>, String> {
    let mut defs = Vec::new();
    for def in all {
        match def {
            Ok(def) => defs.push(def),
            Err(why) => note(fault, why),
        }
    }
    check_names(&defs)?;
    Ok(defs)
}

/// Keep the first reason.
fn note(fault: &mut Option<String>, why: String) {
    fault.get_or_insert(why);
}

/// Vitest gives every project the tags of the others. The definitions apply to the whole run
/// here: a tag with different ones is left out, with a fault.
fn share(lists: Vec<Vec<serde_json::Value>>, fault: &mut Option<String>) -> Option<String> {
    let mut shared: Vec<serde_json::Value> = Vec::new();
    let mut different = Vec::new();
    for tag in lists.into_iter().flatten() {
        match shared.iter().find(|known| known["name"] == tag["name"]) {
            None => shared.push(tag),
            Some(known) if *known == tag => {}
            Some(_) => different.push(tag["name"].clone()),
        }
    }
    if let Some(name) = different.first() {
        note(fault, format!("the projects define the tag {name} differently, and this runner has one definition for all"));
    }
    shared.retain(|tag| !different.contains(&tag["name"]));
    (!shared.is_empty()).then(|| serde_json::Value::Array(shared).to_string())
}

/// The strings of an array literal.
fn strings(node: Node) -> Option<Vec<String>> {
    let Node::Value(Expression::ArrayExpression(list)) = node else {
        return None;
    };
    let strings = list.elements.iter();
    strings
        .map(|element| element.as_expression().and_then(string_value))
        .collect()
}

/// The value of a string literal, or of a template literal without substitutions.
pub(crate) fn string_value(expr: &Expression) -> Option<String> {
    match expr.get_inner_expression() {
        Expression::StringLiteral(s) => Some(s.value.to_string()),
        Expression::TemplateLiteral(t) if t.expressions.is_empty() => t
            .quasis
            .first()?
            .value
            .cooked
            .as_ref()
            .map(|c| c.to_string()),
        _ => None,
    }
}

/// A literal of the config as JSON: strings (templates without substitutions too), numbers,
/// `Infinity` (the string "Infinity": JSON has none), booleans, `null`, and arrays and objects of
/// those.
pub(crate) fn literal_json(expr: &Expression) -> Option<serde_json::Value> {
    match expr.get_inner_expression() {
        Expression::ArrayExpression(list) => list
            .elements
            .iter()
            .map(|element| element.as_expression().and_then(literal_json))
            .collect::<Option<Vec<_>>>()
            .map(Into::into),
        Expression::ObjectExpression(object) => object_json(object),
        other => scalar_json(other),
    }
}

/// An object literal as JSON, when every property is a plain `key: literal`.
fn object_json(object: &ObjectExpression) -> Option<serde_json::Value> {
    let mut map = serde_json::Map::new();
    for property in &object.properties {
        let ObjectPropertyKind::ObjectProperty(p) = property else {
            return None;
        };
        if p.shorthand || p.method {
            return None;
        }
        map.insert(p.key.static_name()?.to_string(), literal_json(&p.value)?);
    }
    Some(map.into())
}

/// A string, number, boolean or `null` literal as JSON.
fn scalar_json(expr: &Expression) -> Option<serde_json::Value> {
    match expr {
        Expression::BooleanLiteral(b) => Some(b.value.into()),
        Expression::NullLiteral(_) => Some(serde_json::Value::Null),
        other => string_value(other)
            .map(Into::into)
            .or_else(|| number_json(other)),
    }
}

/// A numeric literal (`30000`, `600_000`, `-1`) or `Infinity`.
fn number_json(expr: &Expression) -> Option<serde_json::Value> {
    match expr {
        Expression::NumericLiteral(n) => serde_json::Number::from_f64(n.value).map(Into::into),
        Expression::Identifier(id) if id.name == "Infinity" => Some("Infinity".into()),
        Expression::UnaryExpression(u) if u.operator == UnaryOperator::UnaryNegation => {
            negated(&number_json(u.argument.get_inner_expression())?)
        }
        _ => None,
    }
}

/// `-n` of a JSON number.
fn negated(number: &serde_json::Value) -> Option<serde_json::Value> {
    serde_json::Number::from_f64(-number.as_f64()?).map(Into::into)
}

/// What the option `key` of a tag definition must be, as words; `None` for a key that is not one.
fn expected(key: &str) -> Option<&'static str> {
    match key {
        _ if TEXT_KEYS.contains(&key) => Some("a string"),
        _ if NUMBER_KEYS.contains(&key) => Some("a number"),
        _ if FLAG_KEYS.contains(&key) => Some("true or false"),
        "meta" => Some("an object"),
        _ => None,
    }
}

/// Whether `value` is what option `key` takes (`expected` says in words).
fn fits(key: &str, value: &serde_json::Value) -> bool {
    match key {
        _ if TEXT_KEYS.contains(&key) => value.is_string(),
        "meta" => value.is_object(),
        "retry" => value.is_number(),
        _ if NUMBER_KEYS.contains(&key) => value.is_number() || value == "Infinity",
        _ => value.is_boolean(),
    }
}

/// Whether option `key` of tag `tag` is one Vitest takes in a tag definition, with a fitting value.
fn check_option(tag: &str, key: &str, value: &serde_json::Value) -> Result<(), String> {
    let Some(want) = expected(key) else {
        return Err(format!("test.tags: tag `{tag}` option `{key}` is not an option this runner applies to tagged tests; remove it"));
    };
    if fits(key, value) {
        return Ok(());
    }
    Err(format!(
        "test.tags: tag `{tag}` option `{key}` must be {want}, not {value}"
    ))
}

/// One tag definition, as JSON, checked: it needs a string `name`, and every option must be
/// one Vitest takes in a tag definition with a value of its type. This is the single check of
/// the definitions the runtime applies, whether the config was parsed or already resolved
/// (`index` names an unnamed tag).
pub fn tag_definition(index: usize, raw: &serde_json::Value) -> Result<serde_json::Value, String> {
    let Some(object) = raw.as_object() else {
        return Err(unsupported_definitions(
            "a tag definition must be an object literal",
        ));
    };
    let tag = object
        .get("name")
        .and_then(serde_json::Value::as_str)
        .map_or_else(|| format!("#{}", index + 1), str::to_string);
    for (key, value) in object {
        check_option(&tag, key, value)?;
    }
    if object.contains_key("name") {
        return Ok(raw.clone());
    }
    Err(format!(
        "test.tags: tag {tag} needs a `name` string literal"
    ))
}

/// One `key: value` property of a tag definition, into `raw`; a value that is not a literal is
/// an error naming the tag, the option and the source text.
fn definition_property(
    raw: &mut serde_json::Map<String, serde_json::Value>,
    property: &ObjectPropertyKind,
    source: &str,
    tag: &str,
) -> Result<(), String> {
    let ObjectPropertyKind::ObjectProperty(p) = property else {
        return Err(unsupported_definitions(
            "a tag definition property must be `key: value`",
        ));
    };
    let key = p.key.static_name().filter(|_| !p.shorthand && !p.method);
    let Some(key) = key else {
        return Err(unsupported_definitions(
            "a tag definition property must be `key: value`",
        ));
    };
    if is_undefined(Node::Value(&p.value)) {
        return Ok(());
    }
    let Some(value) = literal_json(&p.value) else {
        let text = &source[p.value.span().start as usize..p.value.span().end as usize];
        return Err(format!("test.tags: tag `{tag}` option `{key}` is `{text}`, which this runner cannot evaluate (it parses the config and does not run it); write a literal value"));
    };
    raw.insert(key.to_string(), value);
    Ok(())
}

/// The `name` of the tag definition `object`, when it is a string literal (for messages).
fn tag_label(index: usize, object: &ObjectExpression) -> String {
    object
        .properties
        .iter()
        .find_map(|property| match property {
            ObjectPropertyKind::ObjectProperty(p)
                if p.key.static_name().as_deref() == Some("name") =>
            {
                string_value(&p.value)
            }
            _ => None,
        })
        .unwrap_or_else(|| format!("#{}", index + 1))
}

/// The error for a `test.tags` of a shape this runner does not read.
pub fn unsupported_definitions(why: &str) -> String {
    format!("test.tags must be an array of object literals ({why}); this runner reads only literal tag definitions")
}

/// Vitest's checks of the names and priorities, with its messages (startup errors there).
fn check_names(defs: &[serde_json::Value]) -> Result<(), String> {
    for (index, def) in defs.iter().enumerate() {
        let name = def["name"].as_str().unwrap_or_default();
        if name.is_empty() {
            return Err(format!(
                "Each tag defined in \"test.tags\" must have a \"name\" property, received: {def}"
            ));
        }
        if defs[..index].iter().any(|before| before["name"] == name) {
            return Err(format!("Tag name \"{name}\" is already defined in \"test.tags\". Tag names must be unique."));
        }
        if let Some(why) = name_fault(name) {
            return Err(format!(
                "Tag name \"{name}\" is invalid. Tag names cannot {why}."
            ));
        }
        if def["priority"].as_f64().is_some_and(|n| n < 0.0) {
            return Err(format!(
                "Tag \"{name}\": priority must be a non-negative number."
            ));
        }
    }
    Ok(())
}

/// What a tag name cannot do that `name` does: the filter expressions could not name it.
fn name_fault(name: &str) -> Option<&'static str> {
    if name.contains(char::is_whitespace) {
        return Some("contain spaces");
    }
    if name.contains(['!', '(', ')', '*', '|', '&']) {
        return Some(r#"contain "!", "*", "&", "|", "(", or ")""#);
    }
    ["and", "or", "not"]
        .contains(&name.to_ascii_lowercase().as_str())
        .then_some(r#"be a logical operator like "and", "or", "not""#)
}

/// The tag settings of a resolved config's projects, with the faults of `read`.
pub fn read_resolved<'a>(
    projects: impl Iterator<Item = &'a serde_json::Value> + Clone,
) -> Result<TagsConfig, String> {
    let mut config = TagsConfig::default();
    let mut lists = Vec::new();
    for project in projects.clone() {
        lists.push(resolved_definitions(&project["tags"], &mut config.fault)?);
    }
    config.definitions = share(lists, &mut config.fault);
    let differ = |key: &str| {
        let mut values = projects.clone().map(|project| &project[key]);
        let first = values.next();
        let differs = values.any(|value| Some(value) != first);
        differs.then(|| format!("the projects differ in {key}, and this runner has one for all"))
    };
    config.filter_fault = differ("tagsFilter");
    config.strict_fault = differ("strictTags");
    let first = projects.clone().next().unwrap_or(&serde_json::Value::Null);
    config.filter = resolved_filter(&first["tagsFilter"])?;
    config.strict_off = first["strictTags"] == false;
    Ok(config)
}

fn resolved_definitions(
    tags: &serde_json::Value,
    fault: &mut Option<String>,
) -> Result<Vec<serde_json::Value>, String> {
    if tags.is_null() {
        return Ok(Vec::new());
    }
    let list = tags.as_array();
    let list = list.ok_or_else(|| unsupported_definitions("not an array literal"))?;
    let defs = list.iter().enumerate();
    readable(defs.map(|(index, raw)| tag_definition(index, raw)), fault)
}

fn resolved_filter(filter: &serde_json::Value) -> Result<Vec<String>, String> {
    if filter.is_null() {
        return Ok(Vec::new());
    }
    let list = filter.as_array().ok_or(FILTER_NOT_ARRAY)?;
    let strings = list.iter().map(|item| item.as_str().map(String::from));
    let strings: Option<_> = strings.collect();
    strings.ok_or_else(|| "test.tagsFilter must hold string literals".to_string())
}

/// `\w` of a JavaScript regular expression.
fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Whether there is a `\b` between `before` and `after` (either may be missing).
fn word_boundary(before: Option<char>, after: Option<char>) -> bool {
    before.is_some_and(is_word) != after.is_some_and(is_word)
}

/// Vitest's `([\w\-/]+)\b` after `@module-tag\s+`: the longest run of `[\w\-/]` that ends on a
/// word boundary (the regex gives characters back until one does).
fn tag_run(name: &str) -> Option<&str> {
    let run = name
        .find(|c: char| !(is_word(c) || c == '-' || c == '/'))
        .map_or(name, |end| &name[..end]);
    let mut end = run.len();
    while end > 0 {
        let after = name[end..].chars().next();
        if word_boundary(run[..end].chars().next_back(), after) {
            return Some(&run[..end]);
        }
        end -= run[..end].chars().next_back().map_or(1, char::len_utf8);
    }
    None
}

/// The tag after the `@module-tag` at `at` of `src`, with the offset where the match ends.
fn module_tag_at(src: &str, at: usize) -> Option<(String, usize)> {
    let rest = &src[at + "@module-tag".len()..];
    let name = rest.trim_start();
    if name.len() == rest.len() {
        return None;
    }
    let tag = tag_run(name)?;
    Some((tag.to_string(), src.len() - name.len() + tag.len()))
}

/// The tags a test file declares in its comments, as Vitest finds them: each
/// `(//|*)\s*@module-tag\s+([\w\-/]+)\b` match, searching on after the previous one.
pub fn module_tags(src: &str) -> Vec<String> {
    let mut tags = Vec::new();
    let mut from = 0;
    while let Some(rel) = src[from..].find("@module-tag") {
        let at = from + rel;
        let head = src[from..at].trim_end();
        let found = (head.ends_with("//") || head.ends_with('*'))
            .then(|| module_tag_at(src, at))
            .flatten();
        match found {
            Some((tag, end)) => {
                tags.push(tag);
                from = end;
            }
            None => from = at + 1,
        }
    }
    tags
}

#[cfg(test)]
#[path = "tags_config_tests.rs"]
mod tests;
