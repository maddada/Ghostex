//! Which page layout a published page was written for. A page written from today's
//! ghostex-visuals skeleton carries `<meta name="ghostex-page" content="v2">`; a page without it was
//! written for the first layout (an older copy of the skill, or none), unless it is laid out with
//! the template's own containers (`<gx-page>` or `<gx-questions>`), which only today's guide teaches.
//!
//! CDXC:SessionChat 2026-10-27 DECISION:
//! User, on pages made before the v2 template: "i dont care about old pages … i dont want code to fix old ones just need future created ones to be good", but tell the reader when an opened page is missing "something that indicates whether if this inline html is v2", and "mention it again to his sessions". So nothing repairs a v1 page: serve.rs hands the page `oldLayout` and the page API (theme.rs) shows a one-line notice above it until the reader dismisses it (notice.rs), and `ghostex show` tells the publishing agent when the file it publishes lacks the marker (ghostex_cli/show.rs).
//!
//! CDXC:SessionChat 2026-12-06 DECISION:
//! User picked "Apply modern theme rules when the page marker is forgotten" (Q644): a page that already uses Ghostex's standard page layout but forgot the marker is treated as modern (artwork shows through, the theme works) instead of showing the "older guide" notice. [`is_modern_page`] counts `<gx-page>` / `<gx-questions>` as the marker, and builtin.rs `with_current_block` adds the marker to such a page as it is served, so the theme's CSS, the kit and every reader (old phones included) see a v2 page. Narrows the 2026-10-27 decision above to pages with neither the marker nor the template's containers.
//! SEE-ALSO: server/src/ghostex_cli/visual_guide.md (the skeleton that writes the marker), kit.rs (the theme rules only v2 pages get).

/// The marker's `name`.
pub(crate) const PAGE_VERSION_META_NAME: &str = "ghostex-page";
/// The marker's `content` for today's layout.
pub(crate) const PAGE_VERSION_CURRENT: &str = "v2";
/// The tag the skill's skeleton writes, for messages.
pub(crate) const PAGE_VERSION_META_TAG: &str = "<meta name=\"ghostex-page\" content=\"v2\">";

/// Whether the page carries `<meta name="ghostex-page" content="v2">` (any letter case, any
/// attribute order, single, double or no quotes).
pub(crate) fn is_current_layout(html: &str) -> bool {
    for start in tag_ends(html, "<meta") {
        if !html[start..].starts_with(|c: char| c.is_ascii_whitespace() || c == '/') {
            continue;
        }
        let end = html[start..]
            .find('>')
            .map_or(html.len(), |end| start + end);
        let tag = html[start..end].to_ascii_lowercase();
        if attribute(&tag, "name").as_deref() == Some(PAGE_VERSION_META_NAME)
            && attribute(&tag, "content").as_deref() == Some(PAGE_VERSION_CURRENT)
        {
            return true;
        }
    }
    false
}

/// Where each `opening` (lowercase ASCII, starting with `<`) in `html` ends, in any letter case.
/// Only the `<` are visited, so a page of inline pictures (base64, which has none) is not copied
/// or lowercased whole: that took 75 ms a check on an 8 MB page, twice per open.
fn tag_ends<'a>(html: &'a str, opening: &'a str) -> impl Iterator<Item = usize> + 'a {
    html.match_indices('<').filter_map(move |(at, _)| {
        html.as_bytes()
            .get(at..at + opening.len())
            .filter(|bytes| bytes.eq_ignore_ascii_case(opening.as_bytes()))
            .map(|_| at + opening.len())
    })
}

/// `html` with any injected `<!--gx-builtin-->...<!--/gx-builtin-->` block removed so layout
/// detection reads only the author's own HTML, never Ghostex's kit CSS or script.
fn without_builtin_block(html: &str) -> std::borrow::Cow<'_, str> {
    let Some(first) = html.find(super::builtin::BUILTIN_START) else {
        return std::borrow::Cow::Borrowed(html);
    };
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    let mut offset = first;
    loop {
        out.push_str(&rest[..offset]);
        let after_start = &rest[offset + super::builtin::BUILTIN_START.len()..];
        let Some(end_rel) = after_start.find(super::builtin::BUILTIN_END) else {
            out.push_str(&rest[offset..]);
            return std::borrow::Cow::Owned(out);
        };
        rest = &after_start[end_rel + super::builtin::BUILTIN_END.len()..];
        let Some(next) = rest.find(super::builtin::BUILTIN_START) else {
            out.push_str(rest);
            return std::borrow::Cow::Owned(out);
        };
        offset = next;
    }
}

/// Whether the page is laid out with the template's own containers: a `<gx-page>` or
/// `<gx-questions>` start tag (any letter case) in the author's own HTML. Escaped markup in the
/// text (`&lt;gx-page&gt;`) and Ghostex's injected built-in block are ignored.
pub(crate) fn uses_standard_layout(html: &str) -> bool {
    let html = without_builtin_block(html);
    ["<gx-page", "<gx-questions"].iter().any(|tag| {
        tag_ends(&html, tag).any(|end| {
            html[end..]
                .chars()
                .next()
                .is_some_and(|next| next == '>' || next == '/' || next.is_ascii_whitespace())
        })
    })
}

/// Whether the page gets today's layout rules: it carries the v2 marker, or it uses the template's
/// containers and only forgot the marker (CDXC:SessionChat 2026-12-06 DECISION above).
pub(crate) fn is_modern_page(html: &str) -> bool {
    is_current_layout(html) || uses_standard_layout(html)
}

/// An attribute's trimmed value in a start tag's text (already lowercased).
fn attribute(tag: &str, name: &str) -> Option<String> {
    let bytes = tag.as_bytes();
    let mut at = 0;
    while let Some(found) = tag[at..].find(name) {
        let start = at + found;
        at = start + name.len();
        if start > 0 && !(bytes[start - 1].is_ascii_whitespace() || bytes[start - 1] == b'/') {
            continue;
        }
        let rest = tag[at..].trim_start();
        let Some(value) = rest.strip_prefix('=') else {
            continue;
        };
        let value = value.trim_start();
        return Some(match value.chars().next() {
            Some(quote @ ('"' | '\'')) => {
                let inner = &value[1..];
                inner[..inner.find(quote).unwrap_or(inner.len())]
                    .trim()
                    .to_string()
            }
            _ => value
                .split(|c: char| c.is_ascii_whitespace() || c == '/')
                .next()
                .unwrap_or_default()
                .to_string(),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_skeleton_marker_is_current() {
        assert!(is_current_layout(
            "<!doctype html><html><head><meta charset=\"utf-8\"><meta name=\"ghostex-page\" content=\"v2\"></head></html>"
        ));
        assert!(is_current_layout(PAGE_VERSION_META_TAG));
    }

    #[test]
    fn letter_case_quotes_and_attribute_order_do_not_matter() {
        assert!(is_current_layout("<META Content='V2' NAME='Ghostex-Page'>"));
        assert!(is_current_layout("<meta name=ghostex-page content=v2>"));
        assert!(is_current_layout(
            "<meta\n  name = \"ghostex-page\"\n  content = \" v2 \" />"
        ));
    }

    #[test]
    fn a_page_without_the_marker_is_old() {
        assert!(!is_current_layout(
            "<!doctype html><html><head><meta charset=\"utf-8\"><title>x</title></head><body><gx-questions></gx-questions></body></html>"
        ));
        assert!(!is_current_layout(""));
    }

    #[test]
    fn another_version_or_another_meta_is_not_current() {
        assert!(!is_current_layout(
            "<meta name=\"ghostex-page\" content=\"v1\">"
        ));
        assert!(!is_current_layout(
            "<meta name=\"ghostex-page-x\" content=\"v2\">"
        ));
        assert!(!is_current_layout(
            "<meta name=\"description\" content=\"v2\">"
        ));
        assert!(!is_current_layout(
            "<metadata name=\"ghostex-page\" content=\"v2\">"
        ));
        // `data-name` is not `name`.
        assert!(!is_current_layout(
            "<meta data-name=\"ghostex-page\" content=\"v2\">"
        ));
    }

    #[test]
    fn escaped_markup_in_the_text_is_not_the_marker() {
        assert!(!is_current_layout(
            "<pre>&lt;meta name=\"ghostex-page\" content=\"v2\"&gt;</pre>"
        ));
    }
}
