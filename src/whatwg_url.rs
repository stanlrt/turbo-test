//! The WHATWG URL parser behind the runtime's `URL`: `__ttUrlParse` and `__ttUrlSet`.
//!
//! The `url` and `idna` crates read the hosts (UTS#46, IPv4, IPv6, forbidden code points).
//! The rest is the standard's state machine written out here, because the crate departs from it,
//! and from Node, on `file:` paths, drive letters, slash runs and opaque paths: it lists some
//! sixty web-platform-tests cases as expected failures. tests/data/url-whatwg has those cases.
//!
//! `#` ends every state of the standard's parser and `?` every state before the query, so the
//! fragment and the query are split off first and each step below reads a plain `&str`.

use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, CONTROLS};
use std::borrow::Cow;
use url::Host;

// https://url.spec.whatwg.org/#percent-encoded-bytes
const FRAGMENT: &AsciiSet = &CONTROLS.add(b' ').add(b'"').add(b'<').add(b'>').add(b'`');
const QUERY: &AsciiSet = &CONTROLS.add(b' ').add(b'"').add(b'#').add(b'<').add(b'>');
const SPECIAL_QUERY: &AsciiSet = &QUERY.add(b'\'');
const PATH: &AsciiSet = &QUERY.add(b'?').add(b'^').add(b'`').add(b'{').add(b'}');
const USERINFO: &AsciiSet = &PATH
    .add(b'/')
    .add(b':')
    .add(b';')
    .add(b'=')
    .add(b'@')
    .add(b'[')
    .add(b'\\')
    .add(b']')
    .add(b'|');

/// A URL record. `path` is the serialized path: empty, or every segment behind its `/`.
#[derive(Clone, Default)]
struct Record {
    scheme: String,
    username: String,
    password: String,
    host: Option<String>,
    port: Option<u16>,
    path: String,
    opaque: bool,
    query: Option<String>,
    fragment: Option<String>,
}

/// The href, then the offsets runtime.js slices its parts at, in the order of the serialization:
/// the ends of the scheme (with `:`), of the `//`, of the username, the start and end of the
/// host, the end of the port, the start and end of the path, the end of the query.
struct Serialized {
    href: String,
    offsets: [usize; 9],
}

fn encode(text: &str, set: &'static AsciiSet) -> String {
    utf8_percent_encode(text, set).to_string()
}

fn default_port(scheme: &str) -> Option<u16> {
    match scheme {
        "http" | "ws" => Some(80),
        "https" | "wss" => Some(443),
        "ftp" => Some(21),
        _ => None,
    }
}

fn is_special(scheme: &str) -> bool {
    scheme == "file" || default_port(scheme).is_some()
}

fn without_tabs_and_newlines(text: &str) -> Cow<'_, str> {
    let dropped = ['\t', '\n', '\r'];
    if text.contains(dropped) {
        Cow::Owned(text.replace(dropped, ""))
    } else {
        Cow::Borrowed(text)
    }
}

fn split_at_mark(text: &str, mark: char) -> (&str, Option<&str>) {
    match text.split_once(mark) {
        Some((head, tail)) => (head, Some(tail)),
        None => (text, None),
    }
}

/// The lower-cased scheme and what follows its `:`.
fn split_scheme(text: &str) -> Option<(String, &str)> {
    let end = text.find(|c: char| !c.is_ascii_alphanumeric() && !"+-.".contains(c))?;
    let rest = text[end..].strip_prefix(':')?;
    let scheme = text[..end].to_ascii_lowercase();
    scheme
        .starts_with(|c: char| c.is_ascii_alphabetic())
        .then_some((scheme, rest))
}

/// The host and what follows the first `:` outside of brackets.
fn split_port(text: &str) -> (&str, Option<&str>) {
    let mut bracketed = false;
    let colon = text.find(|c: char| {
        match c {
            '[' => bracketed = true,
            ']' => bracketed = false,
            _ => {}
        }
        c == ':' && !bracketed
    });
    match colon {
        Some(at) => (&text[..at], Some(&text[at + 1..])),
        None => (text, None),
    }
}

/// The host of a special URL. Unlike the url crate, and as the standard and Node do it, an ASCII
/// domain is only lower-cased: `xn--test.com` is a host although its label is not Punycode.
fn parse_domain(name: &str) -> Option<String> {
    if name.starts_with('[') {
        return Some(Host::parse(name).ok()?.to_string());
    }
    let ascii = ascii_domain(name)?;
    // decoded once already, and not an address that was escaped
    if ascii.contains(['%', '[']) {
        return None;
    }
    // without the prefix the crate has no label to refuse; an address never has one
    match Host::parse(&ascii.replace("xn--", "--")).ok()? {
        Host::Domain(_) => Some(ascii),
        address => Some(address.to_string()),
    }
}

fn ascii_domain(name: &str) -> Option<String> {
    let domain = percent_decode_str(name).decode_utf8_lossy();
    if domain.is_ascii() {
        Some(domain.to_ascii_lowercase())
    } else {
        labels_to_ascii(&domain)
    }
}

/// Each label by itself, as Node does: a right-to-left label sets no rules for its neighbours, so
/// `1.\u{5d0}` is a host.
fn labels_to_ascii(domain: &str) -> Option<String> {
    let labels: Result<Vec<_>, _> = domain
        .split(['.', '\u{3002}', '\u{ff0e}', '\u{ff61}'])
        .map(|label| idna::domain_to_ascii_cow(label.as_bytes(), idna::AsciiDenyList::URL))
        .collect();
    Some(labels.ok()?.join("."))
}

fn is_drive_letter(segment: &str) -> bool {
    matches!(segment.as_bytes(), [letter, b':' | b'|'] if letter.is_ascii_alphabetic())
}

fn is_normalized_drive_letter(segment: &str) -> bool {
    is_drive_letter(segment) && segment.ends_with(':')
}

fn starts_with_drive_letter(path: &str) -> bool {
    is_drive_letter(path.split(['/', '\\']).next().unwrap_or_default())
}

/// 1 for a single-dot segment, 2 for a double-dot one (`%2e` is a dot), 0 for any other.
fn dots(segment: &str) -> usize {
    if segment.len() > "%2e%2e".len() || !segment.starts_with(['.', '%']) {
        return 0;
    }
    match segment.to_ascii_lowercase().replace("%2e", ".").as_str() {
        "." => 1,
        ".." => 2,
        _ => 0,
    }
}

fn write_part(href: &mut String, mark: char, part: Option<&str>) {
    if let Some(part) = part {
        href.push(mark);
        href.push_str(part);
    }
}

/// https://url.spec.whatwg.org/#concept-basic-url-parser without a state override
fn parse(input: &str, base: Option<&Record>) -> Option<Record> {
    let input = without_tabs_and_newlines(input.trim_matches(|c| c <= ' '));
    let (input, fragment) = split_at_mark(&input, '#');
    let (head, query) = split_at_mark(input, '?');
    let fragment_only = query.is_none() && head.is_empty() && fragment.is_some();
    let mut url = parse_head(head, base, fragment_only)?;
    if let Some(query) = query {
        url.query = Some(encode(query, url.query_set()));
    }
    url.fragment = fragment.map(|fragment| encode(fragment, FRAGMENT));
    url.keep_trailing_space();
    Some(url)
}

fn parse_head(head: &str, base: Option<&Record>, fragment_only: bool) -> Option<Record> {
    match split_scheme(head) {
        Some((scheme, rest)) => Record::with_scheme(scheme).read(rest, base),
        None if fragment_only => base.cloned(),
        None => base.filter(|base| !base.opaque)?.resolve(head),
    }
}

impl Record {
    fn with_scheme(scheme: String) -> Self {
        Record {
            scheme,
            ..Record::default()
        }
    }

    fn is_file(&self) -> bool {
        self.scheme == "file"
    }

    fn is_special(&self) -> bool {
        is_special(&self.scheme)
    }

    /// What separates the segments of this URL's path.
    fn slashes(&self) -> &'static [char] {
        if self.is_special() {
            &['/', '\\']
        } else {
            &['/']
        }
    }

    fn query_set(&self) -> &'static AsciiSet {
        if self.is_special() {
            SPECIAL_QUERY
        } else {
            QUERY
        }
    }

    fn has_credentials(&self) -> bool {
        !self.username.is_empty() || !self.password.is_empty()
    }

    /// Credentials and a port need a host, and a `file:` URL never has them.
    fn takes_credentials_or_port(&self) -> bool {
        !self.is_file() && self.host.as_deref().is_some_and(|host| !host.is_empty())
    }

    /// What follows the scheme.
    fn read(mut self, rest: &str, base: Option<&Record>) -> Option<Self> {
        let base = base.filter(|base| base.scheme == self.scheme);
        if self.is_file() {
            return self.read_file(rest, base);
        }
        if self.is_special() {
            let authority = rest.trim_start_matches(self.slashes());
            return match base {
                Some(base) if !rest.starts_with("//") => base.resolve(rest),
                _ => self.read_authority(authority),
            };
        }
        if let Some(authority) = rest.strip_prefix("//") {
            return self.read_authority(authority);
        }
        self.opaque = !rest.starts_with('/');
        if self.opaque {
            self.path = encode(rest, CONTROLS);
        } else {
            self.read_path(rest);
        }
        Some(self)
    }

    /// A reference without a scheme of its own, against `self` as the base.
    fn resolve(&self, reference: &str) -> Option<Self> {
        if self.is_file() {
            return Record::with_scheme(self.scheme.clone()).read_file(reference, Some(self));
        }
        let slashes = self.slashes();
        let after_slash = reference.strip_prefix(slashes);
        if let Some(authority) = after_slash.and_then(|rest| rest.strip_prefix(slashes)) {
            let url = Record::with_scheme(self.scheme.clone());
            return url.read_authority(if self.is_special() {
                authority.trim_start_matches(slashes)
            } else {
                authority
            });
        }
        let mut url = self.clone();
        if reference.is_empty() {
            return Some(url);
        }
        url.query = None;
        if after_slash.is_some() {
            url.path.clear();
        } else {
            url.shorten_path();
        }
        url.read_segments(after_slash.unwrap_or(reference));
        Some(url)
    }

    /// `user:password@host:port` and the path after it.
    fn read_authority(mut self, rest: &str) -> Option<Self> {
        let (authority, path) = rest.split_at(rest.find(self.slashes()).unwrap_or(rest.len()));
        let host_and_port = match authority.rsplit_once('@') {
            Some((_, "")) => return None,
            Some((credentials, host_and_port)) => {
                let (username, password) = split_at_mark(credentials, ':');
                self.username = encode(username, USERINFO);
                self.password = encode(password.unwrap_or_default(), USERINFO);
                host_and_port
            }
            None => authority,
        };
        let (host, port) = split_port(host_and_port);
        if host.is_empty() && (port.is_some() || self.is_special()) {
            return None;
        }
        self.host = Some(self.parse_host(host)?);
        self.port = self.parse_port(port.unwrap_or_default())?;
        self.read_path(path);
        Some(self)
    }

    fn parse_host(&self, name: &str) -> Option<String> {
        if name.is_empty() {
            return Some(String::new());
        }
        let host = if self.is_special() {
            parse_domain(name)?
        } else {
            Host::parse_opaque(name).ok()?.to_string()
        };
        Some(if self.is_file() && host == "localhost" {
            String::new()
        } else {
            host
        })
    }

    /// The port `digits` name: none for no digits or the scheme's default port.
    fn parse_port(&self, digits: &str) -> Option<Option<u16>> {
        if digits.is_empty() {
            return Some(None);
        }
        if !digits.bytes().all(|digit| digit.is_ascii_digit()) {
            return None;
        }
        let port = digits.parse().ok()?;
        Some((default_port(&self.scheme) != Some(port)).then_some(port))
    }

    fn read_file(mut self, rest: &str, base: Option<&Record>) -> Option<Self> {
        self.host = Some(String::new());
        let Some(after_slash) = rest.strip_prefix(self.slashes()) else {
            self.read_file_reference(rest, base);
            return Some(self);
        };
        if let Some(authority) = after_slash.strip_prefix(self.slashes()) {
            return self.read_file_authority(authority);
        }
        if let Some(base) = base {
            self.host.clone_from(&base.host);
            let drive = base.path.split('/').nth(1).unwrap_or_default();
            if is_normalized_drive_letter(drive) && !starts_with_drive_letter(after_slash) {
                self.path = format!("/{drive}");
            }
        }
        self.read_segments(after_slash);
        Some(self)
    }

    /// A `file:` reference that does not start with a slash.
    fn read_file_reference(&mut self, reference: &str, base: Option<&Record>) {
        if let Some(base) = base {
            self.host.clone_from(&base.host);
            self.path.clone_from(&base.path);
            if reference.is_empty() {
                self.query.clone_from(&base.query);
                return;
            }
            if starts_with_drive_letter(reference) {
                self.path.clear();
            } else {
                self.shorten_path();
            }
        }
        self.read_segments(reference);
    }

    fn read_file_authority(mut self, rest: &str) -> Option<Self> {
        let (host, path) = rest.split_at(rest.find(self.slashes()).unwrap_or(rest.len()));
        if is_drive_letter(host) {
            self.read_segments(rest);
        } else {
            self.host = Some(self.parse_host(host)?);
            self.read_path(path);
        }
        Some(self)
    }

    /// A path with its leading slash. Only a special URL gets one it does not have.
    fn read_path(&mut self, path: &str) {
        if self.is_special() || !path.is_empty() {
            self.read_segments(path.strip_prefix(self.slashes()).unwrap_or(path));
        }
    }

    fn read_segments(&mut self, path: &str) {
        let mut segments = path.split(self.slashes()).peekable();
        while let Some(segment) = segments.next() {
            self.push_segment(segment, segments.peek().is_none());
        }
    }

    fn push_segment(&mut self, segment: &str, last: bool) {
        let dots = dots(segment);
        if dots == 2 {
            self.shorten_path();
        }
        if dots > 0 {
            self.path.push_str(if last { "/" } else { "" });
            return;
        }
        let is_drive = self.is_file() && self.path.is_empty() && is_drive_letter(segment);
        self.path.push('/');
        if is_drive {
            self.path.push_str(&segment[..1]);
            self.path.push(':');
        } else {
            self.path.extend(utf8_percent_encode(segment, PATH));
        }
    }

    fn shorten_path(&mut self) {
        let only_drive = self.is_file()
            && self
                .path
                .strip_prefix('/')
                .is_some_and(is_normalized_drive_letter);
        if !only_drive {
            self.path.truncate(self.path.rfind('/').unwrap_or(0));
        }
    }

    /// The space before a query or fragment is escaped: without them the end would be trimmed.
    fn keep_trailing_space(&mut self) {
        let is_last = self.query.is_none() && self.fragment.is_none();
        if self.opaque && !is_last && self.path.ends_with(' ') {
            self.path.pop();
            self.path.push_str("%20");
        }
    }

    fn serialize(&self) -> Serialized {
        let mut href = String::with_capacity(self.scheme.len() + self.path.len() + 64);
        let mut offsets = [0; 9];
        href.push_str(&self.scheme);
        href.push(':');
        offsets[0] = href.len();
        self.write_authority(&mut href, &mut offsets);
        offsets[6] = href.len();
        href.push_str(&self.path);
        offsets[7] = href.len();
        write_part(&mut href, '?', self.query.as_deref());
        offsets[8] = href.len();
        write_part(&mut href, '#', self.fragment.as_deref());
        Serialized { href, offsets }
    }

    fn write_authority(&self, href: &mut String, offsets: &mut [usize; 9]) {
        let Some(host) = &self.host else {
            offsets[1..6].fill(href.len());
            // a path of `//x` would read as a host
            if !self.opaque && self.path.starts_with("//") {
                href.push_str("/.");
            }
            return;
        };
        href.push_str("//");
        offsets[1] = href.len();
        href.push_str(&self.username);
        offsets[2] = href.len();
        if !self.password.is_empty() {
            href.push(':');
            href.push_str(&self.password);
        }
        if self.has_credentials() {
            href.push('@');
        }
        offsets[3] = href.len();
        href.push_str(host);
        offsets[4] = href.len();
        if let Some(port) = self.port {
            href.push(':');
            href.push_str(&port.to_string());
        }
        offsets[5] = href.len();
    }

    // The setters: https://url.spec.whatwg.org/#api. `None` leaves the URL as it was.

    fn set_protocol(&mut self, value: &str) -> Option<()> {
        let text = without_tabs_and_newlines(value).into_owned() + ":";
        let (scheme, _) = split_scheme(&text)?;
        if !self.can_change_protocol(&scheme) {
            return None;
        }
        self.port = self.port.filter(|_| self.port != default_port(&scheme));
        self.scheme = scheme;
        Some(())
    }

    fn can_change_protocol(&self, scheme: &str) -> bool {
        let gains_file = scheme == "file" && (self.has_credentials() || self.port.is_some());
        let lacks_host = self.is_file() && self.host.as_deref() == Some("");
        is_special(scheme) == self.is_special() && !gains_file && !lacks_host
    }

    fn set_username(&mut self, value: &str) -> Option<()> {
        self.takes_credentials_or_port()
            .then(|| self.username = encode(value, USERINFO))
    }

    fn set_password(&mut self, value: &str) -> Option<()> {
        self.takes_credentials_or_port()
            .then(|| self.password = encode(value, USERINFO))
    }

    fn set_host(&mut self, value: &str) -> Option<()> {
        let value = without_tabs_and_newlines(value);
        let port = self.set_host_name(&value)?;
        // the host stays when its port is not one
        self.set_leading_port(port.unwrap_or_default());
        Some(())
    }

    fn set_hostname(&mut self, value: &str) -> Option<()> {
        let value = without_tabs_and_newlines(value);
        self.set_host_name(&value)?.is_none().then_some(())
    }

    /// Takes the host in `value` and returns the text of the port behind it.
    fn set_host_name<'v>(&mut self, value: &'v str) -> Option<Option<&'v str>> {
        if self.opaque {
            return None;
        }
        let end = value.find(self.slashes()).unwrap_or(value.len());
        let value = value[..end].split(['?', '#']).next().unwrap_or_default();
        let (host, port) = if self.is_file() {
            (value, None)
        } else {
            split_port(value)
        };
        if host.is_empty() && self.needs_host(port) {
            return None;
        }
        self.host = Some(self.parse_host(host)?);
        Some(port)
    }

    fn needs_host(&self, new_port: Option<&str>) -> bool {
        let special = self.is_special() && !self.is_file();
        special || new_port.is_some() || self.has_credentials() || self.port.is_some()
    }

    fn set_port(&mut self, value: &str) -> Option<()> {
        if !self.takes_credentials_or_port() {
            return None;
        }
        if value.is_empty() {
            self.port = None;
            return Some(());
        }
        self.set_leading_port(&without_tabs_and_newlines(value))
    }

    fn set_leading_port(&mut self, value: &str) -> Option<()> {
        let end = value.find(|c: char| !c.is_ascii_digit());
        let digits = &value[..end.unwrap_or(value.len())];
        if !digits.is_empty() {
            self.port = self.parse_port(digits)?;
        }
        Some(())
    }

    fn set_pathname(&mut self, value: &str) -> Option<()> {
        if self.opaque {
            return None;
        }
        self.path.clear();
        let value = without_tabs_and_newlines(value);
        if value.is_empty() && self.host.is_none() {
            self.path.push('/');
        } else {
            self.read_path(&value);
        }
        Some(())
    }

    fn set_search(&mut self, value: &str) -> Option<()> {
        let set = self.query_set();
        self.query = Self::marked_part(value, '?', set);
        Some(())
    }

    fn set_hash(&mut self, value: &str) -> Option<()> {
        self.fragment = Self::marked_part(value, '#', FRAGMENT);
        Some(())
    }

    fn marked_part(value: &str, mark: char, set: &'static AsciiSet) -> Option<String> {
        let part = value.strip_prefix(mark).unwrap_or(value);
        (!value.is_empty()).then(|| encode(&without_tabs_and_newlines(part), set))
    }
}

type Setter = fn(&mut Record, &str) -> Option<()>;
const SETTERS: [(&str, Setter); 9] = [
    ("protocol", Record::set_protocol),
    ("username", Record::set_username),
    ("password", Record::set_password),
    ("host", Record::set_host),
    ("hostname", Record::set_hostname),
    ("port", Record::set_port),
    ("pathname", Record::set_pathname),
    ("search", Record::set_search),
    ("hash", Record::set_hash),
];

/// `href` with its `member` set to `value`; none when the setter refuses the value.
fn set_member(href: &str, member: &str, value: &str) -> Option<Record> {
    let (_, setter) = SETTERS.iter().find(|(name, _)| *name == member)?;
    let mut url = parse(href, None)?;
    setter(&mut url, value)?;
    Some(url)
}

fn parse_against(input: &str, base: Option<&str>) -> Option<Record> {
    match base {
        Some(base) => parse(input, Some(&parse(base, None)?)),
        None => parse(input, None),
    }
}

/// `[href, ...offsets]`, or undefined for no URL.
fn return_url(scope: &mut v8::PinScope, url: Option<Record>, mut rv: v8::ReturnValue) {
    let Some(Serialized { href, offsets }) = url.map(|url| url.serialize()) else {
        return;
    };
    // a serialized URL is ASCII
    let href = v8::String::new_from_one_byte(scope, href.as_bytes(), v8::NewStringType::Normal);
    let Some(href) = href else {
        return;
    };
    let mut parts: [v8::Local<v8::Value>; 10] = [href.into(); 10];
    for (part, offset) in parts[1..].iter_mut().zip(offsets) {
        *part = v8::Integer::new_from_unsigned(scope, offset as u32).into();
    }
    rv.set(v8::Array::new_with_elements(scope, &parts).into());
}

/// `__ttUrlParse(input, base)`: `base` is a string or undefined.
pub fn native_url_parse(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    rv: v8::ReturnValue,
) {
    let input = args.get(0).to_rust_string_lossy(scope);
    let base = args.get(1);
    let base = (!base.is_undefined()).then(|| base.to_rust_string_lossy(scope));
    return_url(scope, parse_against(&input, base.as_deref()), rv);
}

/// `__ttUrlSet(href, member, value)`: the URL after the member's setter, undefined when the
/// setter leaves it alone.
pub fn native_url_set(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    rv: v8::ReturnValue,
) {
    let [href, member, value] = [0, 1, 2].map(|index| args.get(index).to_rust_string_lossy(scope));
    return_url(scope, set_member(&href, &member, &value), rv);
}
