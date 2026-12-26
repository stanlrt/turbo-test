//! Vitest's test tags: `test.tags` (the tag definitions), `test.tagsFilter` and `test.strictTags` of
//! each project, as JSON.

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

/// The tag settings of the `test` of each project. An error is one that Vitest has too.
pub fn read<'a>(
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
