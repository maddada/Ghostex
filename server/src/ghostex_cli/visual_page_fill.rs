//! The page colour check `ghostex show` and `ghostex visual check` run on a page's source: a v2
//! page (`<meta name="ghostex-page" content="v2">`) that gives `html`, `:root` or `body` a
//! background is told that Ghostex doesn't show it, and to put the colour on a card or panel.
//!
//! CDXC:SessionChat 2026-12-04 DECISION:
//! User picked "A. Artwork always shows" (Q398): on a v2 page Ghostex ignores a page-wide background, so the reader's artwork, wallpaper, dusk or dawn always shows behind the page (server/src/visual_pages/theme.rs). The page guide already says to leave `html` and `body` transparent; this check tells the agent who did it anyway, without refusing the page. Read from the source, so it needs no browser; a value it can't tell is clear counts as a colour, since the warning is only advice.

use std::path::Path;

/// The warnings for a page file's page-wide colours, or none when the file can't be read (the
/// check itself says so) or it is not a v2 page.
pub(crate) fn page_warnings(path: &Path) -> Vec<String> {
    let Ok(html) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    fill_warnings(&html)
}

/// One warning per rule or `style` attribute that colours the whole page of a v2 page.
fn fill_warnings(html: &str) -> Vec<String> {
    let html = without_builtin_block(html);
    if !is_v2(&html) {
        return Vec::new();
    }
    let mut found = Vec::new();
    for css in page_styles(&html) {
        for (selector, declarations) in rules(&strip_comments(&css)) {
            let targets = selector
                .split(',')
                .map(str::trim)
                .filter(|part| targets_page(part))
                .collect::<Vec<_>>();
            if targets.is_empty() {
                continue;
            }
            for value in painted_backgrounds(&declarations) {
                found.push(format!("`{} {{ {value} }}`", targets.join(", ")));
            }
        }
    }
    for tag in ["html", "body"] {
        if let Some(style) = open_tag(&html, tag).and_then(|tag| attr(tag, "style")) {
            for value in painted_backgrounds(&style) {
                found.push(format!("`<{tag} style=\"{value}\">`"));
            }
        }
    }
    found.dedup();
    found
        .into_iter()
        .map(|what| {
            format!(
                "{what} colours the whole page. Ghostex doesn't show a page-wide colour on a Ghostex page: the reader's artwork or wallpaper shows behind it instead. Remove it, and put the colour on a card or panel (`.gx-card`, or your own box with `background: var(--gx-card)`)."
            )
        })
        .collect()
}

/// The page without the built-in block a published copy carries (visual_pages/builtin.rs).
fn without_builtin_block(html: &str) -> String {
    match (
        html.find("<!--gx-builtin-->"),
        html.find("<!--/gx-builtin-->"),
    ) {
        (Some(start), Some(end)) if end > start => {
            format!(
                "{}{}",
                &html[..start],
                &html[end + "<!--/gx-builtin-->".len()..]
            )
        }
        _ => html.to_string(),
    }
}

/// Whether the page carries the v2 marker, read the way the kit reads it (trimmed, any case).
fn is_v2(html: &str) -> bool {
    tags(html, "meta").any(|tag| {
        attr(tag, "name").is_some_and(|name| name.trim().eq_ignore_ascii_case("ghostex-page"))
            && attr(tag, "content").is_some_and(|value| value.trim().eq_ignore_ascii_case("v2"))
    })
}

/// The text of every `<style>` element the page wrote itself (not Ghostex's theme or kit).
fn page_styles(html: &str) -> Vec<String> {
    let lower = html.to_ascii_lowercase();
    let mut styles = Vec::new();
    let mut at = 0;
    while let Some(found) = lower[at..].find("<style") {
        let start = at + found;
        let Some(open_end) = lower[start..].find('>').map(|end| start + end + 1) else {
            break;
        };
        let Some(close) = lower[open_end..].find("</style").map(|end| open_end + end) else {
            break;
        };
        let id = attr(&html[start..open_end], "id").unwrap_or_default();
        if !id.starts_with("ghostex-") {
            styles.push(html[open_end..close].to_string());
        }
        at = close;
    }
    styles
}

/// Every opening `<name …>` tag in `html`.
fn tags<'a>(html: &'a str, name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    let lower = html.to_ascii_lowercase();
    let needle = format!("<{name}");
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(offset) = lower[at..].find(&needle) {
        let start = at + offset;
        let after = lower.as_bytes().get(start + needle.len()).copied();
        let end = lower[start..].find('>').map(|end| start + end + 1);
        match end {
            Some(end) if matches!(after, Some(b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'/')) => {
                found.push((start, end));
                at = end;
            }
            Some(_) => at = start + needle.len(),
            None => break,
        }
    }
    found.into_iter().map(move |(start, end)| &html[start..end])
}

/// The first opening `<name …>` tag in `html`.
fn open_tag<'a>(html: &'a str, name: &'a str) -> Option<&'a str> {
    tags(html, name).next()
}

/// An attribute's value in an opening tag, quoted or not.
fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut at = 0;
    while let Some(offset) = lower[at..].find(name) {
        let start = at + offset;
        at = start + name.len();
        let before_ok = start > 0 && bytes[start - 1].is_ascii_whitespace();
        let rest = lower[at..].trim_start();
        if !before_ok || !rest.starts_with('=') {
            continue;
        }
        let value_start = tag.len() - rest.len() + 1;
        let value = tag[value_start..].trim_start();
        return Some(match value.chars().next() {
            Some(quote @ ('"' | '\'')) => value[1..].split(quote).next().unwrap_or("").to_string(),
            _ => value
                .split(|c: char| c.is_whitespace() || c == '>')
                .next()
                .unwrap_or("")
                .to_string(),
        });
    }
    None
}

/// CSS without its comments.
fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        rest = match rest[start + 2..].find("*/") {
            Some(end) => &rest[start + 2 + end + 2..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}

/// Every style rule's selector and declarations, at any depth (inside `@media` and the like).
fn rules(css: &str) -> Vec<(String, String)> {
    let mut rules = Vec::new();
    // Per open block: where its prelude starts and whether a block opened inside it.
    let mut stack: Vec<(String, usize, bool)> = Vec::new();
    let mut prelude_start = 0;
    for (index, ch) in css.char_indices() {
        match ch {
            '{' => {
                if let Some(parent) = stack.last_mut() {
                    parent.2 = true;
                }
                stack.push((
                    css[prelude_start..index].trim().to_string(),
                    index + 1,
                    false,
                ));
                prelude_start = index + 1;
            }
            '}' => {
                if let Some((prelude, body_start, nested)) = stack.pop() {
                    if !nested && !prelude.starts_with('@') {
                        rules.push((prelude, css[body_start..index].to_string()));
                    }
                }
                prelude_start = index + 1;
            }
            ';' if stack.last().is_none_or(|block| block.2) => prelude_start = index + 1,
            _ => {}
        }
    }
    rules
}

/// Whether a selector styles the page itself: its last compound is `html`, `:root` or `body`.
fn targets_page(selector: &str) -> bool {
    let mut depth = 0;
    let mut last_start = 0;
    for (index, ch) in selector.char_indices() {
        match ch {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            ' ' | '>' | '+' | '~' if depth == 0 => last_start = index + 1,
            _ => {}
        }
    }
    let compound = selector[last_start..].trim().to_ascii_lowercase();
    if compound.starts_with(":root") {
        return true;
    }
    let element = compound
        .split(['[', ':', '.', '#'])
        .next()
        .unwrap_or_default();
    element == "html" || element == "body"
}

/// The `background…` declarations that paint something, as written.
fn painted_backgrounds(declarations: &str) -> Vec<String> {
    declarations
        .split(';')
        .filter_map(|declaration| {
            let (property, value) = declaration.split_once(':')?;
            let property = property.trim().to_ascii_lowercase();
            if !matches!(
                property.as_str(),
                "background" | "background-color" | "background-image"
            ) {
                return None;
            }
            let value = value.trim();
            let plain = value
                .to_ascii_lowercase()
                .replace("!important", "")
                .trim()
                .to_string();
            (!is_clear(&plain)).then(|| format!("{property}: {value}"))
        })
        .collect()
}

/// Whether a background value paints nothing.
fn is_clear(value: &str) -> bool {
    if matches!(
        value,
        "" | "none" | "transparent" | "initial" | "inherit" | "unset" | "revert" | "revert-layer"
    ) {
        return true;
    }
    if let Some(hex) = value.strip_prefix('#') {
        return (hex.len() == 4 && hex.ends_with('0')) || (hex.len() == 8 && hex.ends_with("00"));
    }
    // rgba(…, 0), hsla(…, 0) and the space form `… / 0)`.
    let Some(inner) = value
        .strip_suffix(')')
        .and_then(|value| value.split_once('(').map(|(_, inner)| inner))
    else {
        return false;
    };
    let alpha = if let Some((_, alpha)) = inner.rsplit_once('/') {
        alpha
    } else {
        let parts = inner.split(',').collect::<Vec<_>>();
        if parts.len() != 4 {
            return false;
        }
        parts[3]
    };
    alpha
        .trim()
        .trim_end_matches('%')
        .parse::<f64>()
        .is_ok_and(|alpha| alpha == 0.0)
}
