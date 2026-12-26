//! The patterns of `include` and `exclude` as Vitest matches them (picomatch with `dot: true`):
//! each becomes a regular expression for a path with `/`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

type Compiled = Result<Rc<fancy_regex::Regex>, String>;

/// Whether `pattern` matches the whole of `path`, or is the same text (`src/(g)/x.ts`). One that is
/// not known matches nothing: see [`fault`].
pub fn matches(pattern: &str, path: &str) -> bool {
    let is_match = |regex: Rc<fancy_regex::Regex>| regex.is_match(path).unwrap_or(false);
    compiled(pattern).is_ok_and(|regex| pattern == path || is_match(regex))
}

/// Why `pattern` cannot be matched, if it cannot.
pub fn fault(pattern: &str) -> Option<String> {
    compiled(pattern).err()
}

/// `pattern` for paths from the folder `base`, as Vitest's walk takes it: without `./`, a `/` at the
/// end and the folder itself.
pub fn normalized(pattern: &str, base: &str) -> Result<String, String> {
    let inside = |rest: &str| rest.starts_with('/').then(|| rest.to_string());
    let relative = match pattern.starts_with('/') {
        true => pattern.strip_prefix(base).and_then(inside),
        false => Some(pattern.to_string()),
    };
    let outside = || format!("`{pattern}` leads out of the folder {base}");
    let relative = relative.ok_or_else(outside)?;
    let mut parts: Vec<&str> = Vec::new();
    for part in relative
        .split('/')
        .filter(|part| !matches!(*part, "" | "."))
    {
        match part {
            ".." => drop(parts.pop().ok_or_else(outside)?),
            part => parts.push(part),
        }
    }
    Ok(parts.join("/"))
}

/// `include` and `exclude` for paths from the folder `base`: a pattern `!x` of `include` excludes `x`,
/// one of `exclude` means nothing. A pattern that is not known stops the run.
pub fn of_walk(
    include: Option<Vec<String>>,
    exclude: Vec<String>,
    base: &Path,
) -> Result<(Option<Vec<String>>, Vec<String>), String> {
    let base = base.to_string_lossy().replace('\\', "/");
    let known = |key: &str, glob: &str| {
        let glob = normalized(glob, &base);
        let glob = glob.and_then(|glob| fault(&glob).map_or(Ok(glob), Err));
        glob.map_err(|why| format!("cannot match test.{key} of the config: {why}. {WAY_OUT}"))
    };
    let all = |key: &str, globs: Vec<&str>| -> Result<Vec<String>, String> {
        let globs = globs.into_iter().filter(|glob| !glob.is_empty());
        globs.map(|glob| known(key, glob)).collect()
    };
    let globs = include.iter().flatten();
    let (minus, plus): (Vec<&str>, Vec<&str>) = globs
        .map(String::as_str)
        .partition(|glob| negated(glob).is_some());
    let included = all("include", plus)?;
    let minus = minus.into_iter().filter_map(negated).collect();
    // (outside the folder there is nothing to exclude)
    let inside = |glob: &&str| negated(glob).is_none() && normalized(glob, &base).is_ok();
    let exclude = exclude.iter().map(String::as_str).filter(inside).collect();
    let excluded = [all("include", minus)?, all("exclude", exclude)?].concat();
    Ok((include.map(|_| included), excluded))
}

const WAY_OUT: &str = "Set TURBO_VITE_MODULES=1: Vitest then looks for the tests";

/// `x` of `!x`, but not of `!(x)`.
fn negated(glob: &str) -> Option<&str> {
    glob.strip_prefix('!').filter(|rest| !rest.starts_with('('))
}

fn compiled(pattern: &str) -> Compiled {
    thread_local! {
        static KNOWN: RefCell<HashMap<String, Compiled>> = RefCell::default();
    }
    let known = KNOWN.with(|known| known.borrow().get(pattern).cloned());
    known.unwrap_or_else(|| {
        let made = compile(pattern);
        KNOWN.with(|known| known.borrow_mut().insert(pattern.to_string(), made.clone()));
        made
    })
}

fn compile(pattern: &str) -> Compiled {
    let body = Parser::new(pattern).sequence();
    let regex = body.and_then(|body| {
        fancy_regex::Regex::new(&format!("(?s)^(?:{body})$")).map_err(|error| error.to_string())
    });
    regex
        .map(Rc::new)
        .map_err(|why| format!("`{pattern}`: {why}"))
}

struct Parser {
    chars: Vec<char>,
    at: usize,
    /// How many groups are open.
    depth: usize,
}

const EXTENDED: &str = "?*+@!";

impl Parser {
    fn new(pattern: &str) -> Self {
        Parser {
            chars: pattern.chars().collect(),
            at: 0,
            depth: 0,
        }
    }

    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.at + ahead).copied()
    }

    /// Up to the end, or in a group up to what ends the alternative.
    fn sequence(&mut self) -> Result<String, String> {
        let mut out = String::new();
        while let Some(c) = self.peek(0) {
            if self.depth > 0 && matches!(c, ',' | '|' | '}' | ')') {
                break;
            }
            out.push_str(&self.token(c)?);
        }
        // `a/**` is `a` too, but not in a group
        let folder = out.strip_suffix(GLOBSTAR_END).filter(|_| self.depth == 0);
        let folder = folder.and_then(|it| it.strip_suffix('/'));
        Ok(folder.map(|it| format!("{it}(?:/.*)?")).unwrap_or(out))
    }

    fn token(&mut self, c: char) -> Result<String, String> {
        if EXTENDED.contains(c) && self.peek(1) == Some('(') && self.closes(self.at + 1, '(', ')') {
            return self.extended(c);
        }
        match c {
            '*' => Ok(self.star()),
            '(' if self.closes(self.at, '(', ')') => self.alternatives(')').map(any_of),
            '{' if self.closes(self.at, '{', '}') => self.braces(),
            '[' => self.class(),
            _ => Ok(self.literal(c)),
        }
    }

    fn literal(&mut self, c: char) -> String {
        self.at += 1;
        match c {
            '?' => "[^/]".into(),
            '\\' => {
                let escaped = self.peek(0);
                self.at += usize::from(escaped.is_some());
                escape(escaped.unwrap_or('\\'))
            }
            c => escape(c),
        }
    }

    /// Whether the group that `open` starts at `from` has an end.
    fn closes(&self, from: usize, open: char, close: char) -> bool {
        let mut depth = 0;
        let mut escaped = false;
        for &c in &self.chars[from..] {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                c if c == open => depth += 1,
                c if c == close => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                return true;
            }
        }
        false
    }

    fn is_edge(c: Option<char>) -> bool {
        matches!(c, None | Some('/' | ',' | '|' | '{' | '}' | '(' | ')'))
    }

    fn star(&mut self) -> String {
        let before = self.at.checked_sub(1).map(|at| self.chars[at]);
        let mut stars = 0;
        while self.peek(0) == Some('*') && !(stars > 0 && self.peek(1) == Some('(')) {
            stars += 1;
            self.at += 1;
        }
        let is_segment = Self::is_edge(before) && Self::is_edge(self.peek(0));
        match (is_segment, stars) {
            (true, 2..) if self.peek(0) == Some('/') => {
                self.at += 1;
                "(?:[^/]+/)*".into()
            }
            (true, 2..) => GLOBSTAR_END.into(),
            (true, _) => "[^/]+".into(),
            _ => "[^/]*".into(),
        }
    }

    fn alternatives(&mut self, close: char) -> Result<Vec<String>, String> {
        self.at += 1;
        self.depth += 1;
        let mut all = vec![self.sequence()?];
        while let Some(c) = self.peek(0).filter(|c| *c != close) {
            let is_separator = c == if close == '}' { ',' } else { '|' };
            if is_separator {
                self.at += 1;
                all.push(self.sequence()?);
            } else {
                self.at += 1;
                let more = escape(c) + &self.sequence()?;
                all.last_mut().expect("the first").push_str(&more);
            }
        }
        self.at += 1;
        self.depth -= 1;
        Ok(all)
    }

    fn extended(&mut self, kind: char) -> Result<String, String> {
        let start = self.at + 2;
        self.at += 1;
        let group = any_of(self.alternatives(')')?);
        let inside: String = self.chars[start..self.at - 1].iter().collect();
        match kind {
            '@' => Ok(group),
            '!' if inside.contains('/') => Err(format!(
                "`!({inside})`, with a `/` inside, is not supported"
            )),
            '!' => Ok(format!("(?!{group}{})[^/]*", self.after_negation(&inside)?)),
            times => Ok(format!("{group}{times}")),
        }
    }

    /// What must follow the text that `!(inside)` refuses. (picomatch looks at the end of the pattern,
    /// and at a file extension after `!(*…)`; before anything else the text is refused as a beginning.)
    fn after_negation(&self, inside: &str) -> Result<String, String> {
        let rest: String = self.chars[self.at..].iter().collect();
        if rest.chars().all(|c| c == ')') {
            return Ok("$".into());
        }
        let extension = rest.strip_prefix('.').unwrap_or_default();
        let is_extension = !extension.is_empty() && !extension.contains(['\\', '/', '.']);
        if !is_extension || !inside.contains('*') {
            return Ok(String::new());
        }
        Parser::new(&rest).sequence()
    }

    fn braces(&mut self) -> Result<String, String> {
        let start = self.at + 1;
        let all = self.alternatives('}')?;
        let text: String = self.chars[start..self.at - 1].iter().collect();
        if all.len() > 1 {
            return Ok(any_of(all));
        }
        let Some((from, to)) = text.split_once("..") else {
            return Ok(format!("\\{{{}\\}}", all[0]));
        };
        let end = |end: &str| {
            let mut chars = end.chars();
            chars
                .next()
                .filter(|c| c.is_ascii_alphanumeric() && chars.next().is_none())
        };
        match (end(from), end(to)) {
            (Some(from), Some(to)) if from <= to => Ok(format!("[{from}-{to}]")),
            _ => Err(format!("the range `{{{text}}}` is not supported")),
        }
    }

    /// `[a-z]`, or a literal `[` without its end. `[ab]` is also the text `[ab]`, as in picomatch.
    fn class(&mut self) -> Result<String, String> {
        let from = self.at + 1;
        let negated = matches!(self.chars.get(from), Some('!' | '^'));
        let first = from + usize::from(negated);
        let end = (first + 1..self.chars.len()).find(|&at| self.chars[at] == ']');
        let Some(end) = end else {
            return Ok(self.literal('['));
        };
        let inside: String = self.chars[first..end].iter().collect();
        if inside.contains("[:") {
            return Err("a class like `[[:alpha:]]` is not supported".into());
        }
        self.at = end + 1;
        let set = inside.replace('\\', r"\\").replace('[', r"\[");
        if negated {
            return Ok(format!("[^/{set}]"));
        }
        let is_plain =
            !inside.contains(['-', '*', '+', '?', '.', '^', '$', '{', '}', '(', '|', ')']);
        let text: String = inside.chars().map(escape).collect();
        Ok(match is_plain {
            true => format!(r"(?:\[{text}\]|[{set}])"),
            false => format!("[{set}]"),
        })
    }
}

/// `**` that ends a pattern or an alternative.
const GLOBSTAR_END: &str = ".*";

fn any_of(all: Vec<String>) -> String {
    format!("(?:{})", all.join("|"))
}

fn escape(c: char) -> String {
    fancy_regex::escape(&c.to_string()).into_owned()
}

#[cfg(test)]
#[path = "glob_pattern_tests.rs"]
mod tests;
