//! CDXC:SessionChat 2026-12-13 WHY:
//! Codex cites generated PDFs and source documents with a directive, often outside the
//! project. Use the ordinary file link so desktop, phone and Files and links agree on the
//! path and the host still makes its normal permission and file-opening decisions.

use std::ops::Range;

pub(super) const OPEN: &str = ":codex-file-citation{";

/// Read exactly one path and one purpose, in either order. Backslashes in a Windows
/// path are separators, not string escapes like newline or tab.
fn citation_path(attributes: &str) -> Option<&str> {
    let mut rest = attributes.trim_matches([' ', '\t']);
    let mut path = None;
    let mut purpose = None;
    while !rest.is_empty() {
        let (key, value) = rest.split_once("=\"")?;
        let (value, tail) = value.split_once('"')?;
        match key {
            "path" if path.is_none() => path = Some(value),
            "purpose" if purpose.is_none() => purpose = Some(value),
            _ => return None,
        }
        if !tail.is_empty() && !tail.starts_with([' ', '\t']) {
            return None;
        }
        rest = tail.trim_start_matches([' ', '\t']);
    }
    matches!(purpose?, "output" | "source").then_some(path?)
}

fn file_link(path: &str) -> Option<String> {
    let drive = crate::transcript::links::is_windows_drive_path(path);
    let normalized;
    let path = if drive {
        normalized = path.replace("\\\\", "/").replace('\\', "/");
        normalized.as_str()
    } else {
        path
    };
    // Only rooted local paths. No scheme, UNC/device name, traversal, editor position,
    // character reference or percent escape that could change the destination on parsing.
    let rooted = if drive { &path[2..] } else { path };
    let relative = rooted.strip_prefix('/')?;
    if relative.contains(['\\', ':', '?', '#', '<', '>', '|', '*', '`', '{', '}', '%'])
        || (relative.contains('&') && relative.contains(';'))
        || relative.chars().any(char::is_control)
        || relative
            .split('/')
            .any(|part| part.is_empty() || part.trim() != part || matches!(part, "." | ".."))
    {
        return None;
    }
    Some(super::file_link(path, path.rsplit('/').next()?))
}

/// Only plain text nodes are offered here. Delimiters are checked against the full
/// source so an escaped or explicitly quoted example stays literal even at a node edge.
pub(super) fn edits(
    markdown: &str,
    span: Range<usize>,
) -> impl Iterator<Item = (Range<usize>, String)> + '_ {
    markdown[span.clone()]
        .match_indices(OPEN)
        .filter_map(move |(offset, _)| {
            let start = span.start + offset;
            let from = start + OPEN.len();
            let rest = &markdown[from..span.end];
            let close = rest.find(['}', '{', '\r', '\n'])?;
            if rest.as_bytes()[close] != b'}' {
                return None;
            }
            let end = from + close + 1;
            let attributes = &rest[..close];
            // Otherwise the phone's Markdown parser autolinks an HTTP address even
            // inside a quoted attribute. Escaping its colon preserves the visible text.
            if attributes.contains("://") {
                return Some((from..from + close, attributes.replace("://", "\\://")));
            }
            let before = markdown[..start].chars().next_back();
            let after = markdown[end..].chars().next();
            if before.is_some_and(|c| !c.is_whitespace() && c != '(')
                || after.is_some_and(|c| !c.is_whitespace() && !".,;:!?)".contains(c))
            {
                return None;
            }
            let path = citation_path(attributes)?;
            Some((start..end, file_link(path)?))
        })
}
