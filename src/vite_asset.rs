//! vite's asset imports as vitest 4.1.12 serves them (turbo-test#148): `?raw` is the file's text,
//! `?url` and a file of a known asset type its root-relative URL (`/@fs/<path>` outside the
//! root) with the rest of the query, and a small `.svg` (under vite's 4096-byte inline limit,
//! no `#` in the id, no `?no-inline`) vite's `data:` URL. The module's `default` is that string.

use std::path::Path;

/// vite's KNOWN_ASSET_TYPES (`jpe?g`, `woff2?` spelled out).
const KNOWN: &[&str] = &[
    "apng",
    "bmp",
    "png",
    "jpg",
    "jpeg",
    "jfif",
    "pjpeg",
    "pjp",
    "gif",
    "svg",
    "ico",
    "webp",
    "avif",
    "cur",
    "jxl",
    "mp4",
    "webm",
    "ogg",
    "mp3",
    "wav",
    "flac",
    "aac",
    "opus",
    "mov",
    "m4a",
    "vtt",
    "woff",
    "woff2",
    "eot",
    "ttf",
    "otf",
    "webmanifest",
    "pdf",
    "txt",
];

/// vite's `assetsInlineLimit` default.
const INLINE_LIMIT: usize = 4096;

fn split(id: &str) -> (&str, Option<&str>) {
    // a Windows verbatim prefix (`\\?\C:\...`) is part of the path, not a query
    let skip = if id.starts_with(r"\\?\") { 4 } else { 0 };
    match id[skip..].find('?') {
        Some(i) => (&id[..skip + i], Some(&id[skip + i + 1..])),
        None => (id, None),
    }
}

fn has_flag(query: Option<&str>, flag: &str) -> bool {
    query.is_some_and(|q| q.split('&').any(|t| t == flag))
}

fn known(file: &str) -> bool {
    Path::new(file)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| KNOWN.contains(&e.to_ascii_lowercase().as_str()))
}

const STYLES: &[&str] = &[
    "css", "scss", "sass", "less", "styl", "stylus", "pcss", "postcss",
];

/// A stylesheet asked for as text (`./a.css?inline`).
fn inline_style(file: &str, query: Option<&str>) -> bool {
    let extension = Path::new(file).extension().and_then(|e| e.to_str());
    has_flag(query, "inline") && extension.is_some_and(|e| STYLES.contains(&e))
}

/// Whether the module id `id` (a path, maybe with `?query`) is one of vite's asset imports.
pub fn is_asset_id(id: &Path) -> bool {
    let id = id.to_string_lossy();
    let (file, query) = split(&id);
    has_flag(query, "raw") || has_flag(query, "url") || known(file) || inline_style(file, query)
}

/// The `default` string of the asset import `id`, `root` the vitest root; `None` when `id` is
/// not one (or the file cannot be read).
pub fn value(id: &Path, root: &Path) -> Option<String> {
    let id = id.to_string_lossy();
    let (file, query) = split(&id);
    if has_flag(query, "raw") {
        return raw_text(file);
    }
    if inline_style(file, query) && !has_flag(query, "url") {
        // vitest does not process stylesheets unless `test.css` asks for it: the text is empty
        return Some(String::new());
    }
    if !has_flag(query, "url") && !known(file) {
        return None;
    }
    asset_url(&id, file, query, root)
}

fn asset_url(id: &str, file: &str, query: Option<&str>, root: &Path) -> Option<String> {
    if let Some(inline) = try_inline_svg(id, file, query) {
        return Some(inline);
    }
    if has_flag(query, "inline") {
        return data_url(file);
    }
    let rest = url_query_tail(query);
    let path = url_path_for(file, root);
    Some(format!("{path}{rest}"))
}

/// The file's text (vite's `?raw`); `None` when it cannot be read.
fn raw_text(file: &str) -> Option<String> {
    let bytes = std::fs::read(crate::coverage::native_path(file)).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// vite's `?inline` form: the file's bytes as a base64 `data:` URL of its mime type. `None` when
/// the file cannot be read.
fn data_url(file: &str) -> Option<String> {
    use base64::Engine;
    let bytes = std::fs::read(crate::coverage::native_path(file)).ok()?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
    Some(format!("data:{};base64,{b64}", mime(file)))
}

/// The mime type vite (mrmime) gives a file of one of its known asset types.
fn mime(file: &str) -> &'static str {
    let ext = Path::new(file)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    MIMES
        .iter()
        .find(|(e, _)| *e == ext)
        .map_or("application/octet-stream", |(_, m)| m)
}

const MIMES: &[(&str, &str)] = &[
    ("apng", "image/apng"),
    ("bmp", "image/bmp"),
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("jfif", "image/jpeg"),
    ("pjpeg", "image/jpeg"),
    ("pjp", "image/jpeg"),
    ("gif", "image/gif"),
    ("svg", "image/svg+xml"),
    ("ico", "image/x-icon"),
    ("webp", "image/webp"),
    ("avif", "image/avif"),
    ("jxl", "image/jxl"),
    ("mp4", "video/mp4"),
    ("webm", "video/webm"),
    ("ogg", "audio/ogg"),
    ("mp3", "audio/mpeg"),
    ("wav", "audio/wav"),
    ("flac", "audio/flac"),
    ("aac", "audio/aac"),
    ("opus", "audio/ogg"),
    ("mov", "video/quicktime"),
    ("m4a", "audio/mp4"),
    ("vtt", "text/vtt"),
    ("woff", "font/woff"),
    ("woff2", "font/woff2"),
    ("eot", "application/vnd.ms-fontobject"),
    ("ttf", "font/ttf"),
    ("otf", "font/otf"),
    ("webmanifest", "application/manifest+json"),
    ("pdf", "application/pdf"),
    ("txt", "text/plain"),
];

/// A `.svg` file imported without `?no-inline`/`#fragment` is inlined as a `data:` URL when it is
/// small enough and not a git-lfs pointer. `None` for any other case (including read errors).
fn try_inline_svg(id: &str, file: &str, query: Option<&str>) -> Option<String> {
    if !file.ends_with(".svg") || has_flag(query, "no-inline") || id.contains('#') {
        return None;
    }
    let content = std::fs::read(crate::coverage::native_path(file)).ok()?;
    if content.len() < INLINE_LIMIT && !content.starts_with(b"version https://git-lfs.github.com") {
        return Some(svg_data_url(&content));
    }
    None
}

/// The query string to append to the asset URL, with vite's own `url` flag dropped. Empty when
/// nothing remains.
fn url_query_tail(query: Option<&str>) -> String {
    let rest: Vec<&str> = query
        .map(|q| q.split('&').filter(|t| *t != "url").collect())
        .unwrap_or_default();
    if rest.is_empty() {
        String::new()
    } else {
        format!("?{}", rest.join("&"))
    }
}

/// `file` as vite serves it: root-relative when it is inside `root`, else via vite's `/@fs/`
/// prefix (`/@fs/C:/x` on Windows).
fn url_path_for(file: &str, root: &Path) -> String {
    match crate::coverage::native_path(file).strip_prefix(root) {
        Ok(rel) => format!("/{}", crate::coverage::slash_path(rel)),
        Err(_) => {
            let abs = crate::coverage::slash_path(Path::new(file));
            format!("/@fs/{}", abs.trim_start_matches('/'))
        }
    }
}

/// vite's svgToDataURL.
fn svg_data_url(content: &[u8]) -> String {
    use base64::Engine;
    let s = String::from_utf8_lossy(content);
    if s.contains("<text") || s.contains("<foreignObject") || nested_quotes(&s) {
        let b64 = base64::engine::general_purpose::STANDARD.encode(content);
        return format!("data:image/svg+xml;base64,{b64}");
    }
    let joined = svg_strip_between_tags(s.trim());
    svg_percent_encode(&joined)
}

/// Collapse `>\s+<` to `><` (vite's whitespace-between-tags pass) while keeping text content
/// intact.
fn svg_strip_between_tags(trimmed: &str) -> String {
    let mut joined = String::new();
    let mut chars = trimmed.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        joined.push(c);
        if c == '>' {
            let rest = &trimmed[i + 1..];
            let ws = rest.len() - rest.trim_start().len();
            if ws > 0 && rest[ws..].starts_with('<') {
                while chars.peek().is_some_and(|(j, _)| *j < i + 1 + ws) {
                    chars.next();
                }
            }
        }
    }
    joined
}

/// vite's svg-to-`data:` encoder on the whitespace-collapsed SVG: runs of whitespace collapse to a
/// single `%20`, `"` becomes `'`, and the markup-significant bytes `%`, `#`, `<`, `>` are
/// percent-escaped.
fn svg_percent_encode(joined: &str) -> String {
    let mut out = String::from("data:image/svg+xml,");
    let mut in_ws = false;
    for c in joined.chars() {
        if c.is_whitespace() {
            if !in_ws {
                out.push_str("%20");
            }
            in_ws = true;
            continue;
        }
        in_ws = false;
        match c {
            '"' => out.push('\''),
            '%' => out.push_str("%25"),
            '#' => out.push_str("%23"),
            '<' => out.push_str("%3c"),
            '>' => out.push_str("%3e"),
            c => out.push(c),
        }
    }
    out
}

/// vite's nestedQuotesRE: `"[^"']*'[^"]*"|'[^'"]*"[^']*'`.
fn nested_quotes(s: &str) -> bool {
    let b = s.as_bytes();
    let pair = |open: u8, inner: u8| {
        (0..b.len()).any(|i| {
            if b[i] != open {
                return false;
            }
            // open, then no open/inner, then inner, then no open, then open
            let mut j = i + 1;
            while j < b.len() && b[j] != open && b[j] != inner {
                j += 1;
            }
            if j >= b.len() || b[j] != inner {
                return false;
            }
            b[j + 1..].contains(&open)
        })
    };
    pair(b'"', b'\'') || pair(b'\'', b'"')
}

#[cfg(test)]
#[path = "vite_asset_tests.rs"]
mod tests;
