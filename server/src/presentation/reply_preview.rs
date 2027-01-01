//! Plain-text excerpt of an agent's final reply for desktop completion notifications
//! (`attention.replyPreview`, GitHub #1609).
//!
//! Input is the reply's raw Markdown as the agent wrote it. It is parsed with the same `markdown`
//! crate the chat transcript uses (`ParseOptions::gfm()`), stripped of Markdown syntax and
//! non-prose metadata blocks (`visual`/`questions` specs, raw HTML, frontmatter), kept to a few
//! clean lines, and truncated with an ellipsis (`…`) when longer than a notification banner can
//! comfortably show.

use markdown::mdast::Node;
use markdown::ParseOptions;

/// Maximum number of lines kept in a completion notification preview.
const MAX_PREVIEW_LINES: usize = 4;
/// Maximum Unicode scalar values kept in a completion notification preview (including `…`).
const MAX_PREVIEW_CHARS: usize = 240;
/// Lookback window when pulling a truncation cut back to a word boundary.
const WORD_BREAK_LOOKBACK_CHARS: usize = 28;

/// Turns a raw Markdown reply into a short plain-text excerpt suitable for a desktop notification
/// body, or `None` if no readable text remains.
pub(crate) fn format_reply_preview(raw: &str) -> Option<String> {
    let cleaned = ghostex_gx_chat_core::transcript::page_change::preview_line(
        &ghostex_gx_chat_core::session::appended_notes::without_added_notes(raw),
    );
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut options = ParseOptions::gfm();
    options.constructs.math_flow = true;
    options.constructs.frontmatter = true;

    let mut lines = Vec::new();
    match markdown::to_mdast(trimmed, &options) {
        Ok(tree) => collect_blocks(children(&tree), &mut lines),
        Err(_) => push_normalized_lines(trimmed, &mut lines),
    }

    if lines.is_empty() {
        return None;
    }

    let truncated_lines = lines.len() > MAX_PREVIEW_LINES;
    let joined = lines
        .into_iter()
        .take(MAX_PREVIEW_LINES)
        .collect::<Vec<_>>()
        .join("\n");

    let preview = cap_preview_chars(&joined, truncated_lines);
    let preview = preview.trim();
    (!preview.is_empty()).then(|| preview.to_string())
}

fn children(node: &Node) -> &[Node] {
    node.children().map(Vec::as_slice).unwrap_or(&[])
}

fn collect_blocks(nodes: &[Node], out: &mut Vec<String>) {
    for node in nodes {
        collect_block(node, out);
    }
}

fn collect_block(node: &Node, out: &mut Vec<String>) {
    match node {
        Node::Paragraph(paragraph) => {
            let text = collect_inline(&paragraph.children);
            push_normalized_lines(&text, out);
        }
        Node::Heading(heading) => {
            let text = collect_inline(&heading.children);
            push_normalized_lines(&text, out);
        }
        Node::List(list) => {
            let mut next_index = list.start.unwrap_or(1);
            for item in &list.children {
                let prefix = if list.ordered {
                    let label = format!("{next_index}. ");
                    next_index = next_index.saturating_add(1);
                    label
                } else {
                    "- ".to_string()
                };
                collect_list_item(item, &prefix, out);
            }
        }
        Node::ListItem(item) => {
            collect_list_item_inner(item, "- ", out);
        }
        Node::Blockquote(quote) => {
            let start = out.len();
            collect_blocks(&quote.children, out);
            if let Some(first) = out.get_mut(start) {
                if let Some(rest) = strip_github_alert(first) {
                    if rest.is_empty() {
                        out.remove(start);
                    } else {
                        *first = rest;
                    }
                }
            }
        }
        Node::Code(code) => {
            let lang = code
                .lang
                .as_deref()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            // Internal Ghostex UI blocks carry JSON payloads, never readable prose for a banner.
            if matches!(lang.as_str(), "questions" | "visual") {
                return;
            }
            push_normalized_lines(&code.value, out);
        }
        Node::Math(math) => {
            push_normalized_lines(&math.value, out);
        }
        Node::Table(table) => {
            for row in &table.children {
                if let Node::TableRow(table_row) = row {
                    let cells: Vec<String> = table_row
                        .children
                        .iter()
                        .filter_map(|cell| {
                            if let Node::TableCell(table_cell) = cell {
                                let text = collapse_inline_whitespace(&collect_inline(
                                    &table_cell.children,
                                ));
                                (!text.is_empty()).then_some(text)
                            } else {
                                None
                            }
                        })
                        .collect();
                    if !cells.is_empty() {
                        out.push(cells.join(" | "));
                    }
                }
            }
        }
        Node::ThematicBreak(_)
        | Node::Html(_)
        | Node::FootnoteDefinition(_)
        | Node::Definition(_)
        | Node::Yaml(_)
        | Node::Toml(_) => {}
        other => collect_blocks(children(other), out),
    }
}

fn collect_list_item(node: &Node, prefix: &str, out: &mut Vec<String>) {
    if let Node::ListItem(item) = node {
        collect_list_item_inner(item, prefix, out);
    } else {
        collect_block(node, out);
    }
}

fn collect_list_item_inner(item: &markdown::mdast::ListItem, prefix: &str, out: &mut Vec<String>) {
    let mut inner = Vec::new();
    collect_blocks(&item.children, &mut inner);
    if let Some(first) = inner.first_mut() {
        *first = format!("{prefix}{first}");
    }
    out.extend(inner);
}

fn collect_inline(nodes: &[Node]) -> String {
    let mut out = String::new();
    for node in nodes {
        collect_inline_node(node, &mut out);
    }
    out
}

fn collect_inline_node(node: &Node, out: &mut String) {
    match node {
        Node::Text(text) => out.push_str(&text.value),
        Node::InlineCode(code) => out.push_str(&code.value),
        Node::InlineMath(math) => out.push_str(&math.value),
        Node::Link(link) => {
            let label = collect_inline(&link.children);
            let cleaned = collapse_inline_whitespace(&label);
            if !cleaned.is_empty() {
                out.push_str(&label);
            } else if !link.url.trim().is_empty() {
                out.push_str(link.url.trim());
            }
        }
        Node::LinkReference(link) => {
            out.push_str(&collect_inline(&link.children));
        }
        Node::Image(image) => {
            let alt = image.alt.trim();
            if !alt.is_empty() {
                out.push_str(alt);
            }
        }
        Node::ImageReference(image) => {
            let alt = image.alt.trim();
            if !alt.is_empty() {
                out.push_str(alt);
            }
        }
        Node::Break(_) => out.push('\n'),
        Node::Html(_) | Node::FootnoteReference(_) => {}
        other => {
            for child in children(other) {
                collect_inline_node(child, out);
            }
        }
    }
}

fn strip_github_alert(line: &str) -> Option<String> {
    let rest = line.strip_prefix("[!")?;
    let close = rest.find(']')?;
    let label = match rest[..close].to_ascii_lowercase().as_str() {
        "note" => "Note",
        "tip" => "Tip",
        "important" => "Important",
        "warning" => "Warning",
        "caution" => "Caution",
        _ => return None,
    };
    let body = rest[close + 1..].trim();
    Some(if body.is_empty() {
        format!("{label}:")
    } else {
        format!("{label}: {body}")
    })
}

fn push_normalized_lines(text: &str, out: &mut Vec<String>) {
    for raw_line in text.lines() {
        let cleaned = normalize_line(raw_line);
        if !cleaned.is_empty() {
            out.push(cleaned);
        }
    }
}

fn normalize_line(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.chars() {
        if ch.is_control() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
            continue;
        }
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

fn collapse_inline_whitespace(raw: &str) -> String {
    normalize_line(raw)
}

fn cap_preview_chars(text: &str, more_lines_follow: bool) -> String {
    let total_chars = text.chars().count();
    let needs_ellipsis = more_lines_follow || total_chars > MAX_PREVIEW_CHARS;
    if !needs_ellipsis {
        return text.to_string();
    }

    let limit = MAX_PREVIEW_CHARS.saturating_sub(1);
    let mut slice = if total_chars > limit {
        let end = text
            .char_indices()
            .nth(limit)
            .map_or(text.len(), |(idx, _)| idx);
        let head = &text[..end];
        trim_to_word_boundary(head)
    } else {
        text
    };

    slice = slice.trim_end();
    // Avoid doubling up trailing ellipsis or trailing punctuation right before `…`.
    while let Some(stripped) = slice
        .strip_suffix('…')
        .or_else(|| slice.strip_suffix("..."))
    {
        slice = stripped.trim_end();
    }
    slice = slice.trim_end_matches([',', ';', ':']);
    slice = slice.trim_end();

    format!("{slice}…")
}

fn trim_to_word_boundary(head: &str) -> &str {
    // Prefer breaking at the last whitespace within a small lookback window so words aren't cut in half.
    let mut seen = 0usize;
    for (idx, ch) in head.char_indices().rev() {
        if ch == ' ' || ch == '\n' {
            let trimmed = head[..idx].trim_end();
            if !trimmed.is_empty() {
                return trimmed;
            }
            break;
        }
        seen += 1;
        if seen >= WORD_BREAK_LOOKBACK_CHARS {
            break;
        }
    }
    head
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_common_markdown_and_keeps_multiple_lines() {
        let input = "\
### Summary

Fixed **login redirect** in [`auth.rs`](file:///Users/madda/app/auth.rs#L42):
- Normalized the `next` query param
- Added *unit tests* for ~~old~~ relative URLs
";
        let preview = format_reply_preview(input).expect("preview");
        assert_eq!(
            preview,
            "Summary\nFixed login redirect in auth.rs:\n- Normalized the next query param\n- Added unit tests for old relative URLs"
        );
    }

    #[test]
    fn truncates_long_multiline_replies_with_ellipsis() {
        let input = "\
Line one of the reply.

Line two of the reply.

Line three of the reply.

Line four of the reply.

Line five should be cut off.
";
        let preview = format_reply_preview(input).expect("preview");
        assert_eq!(
            preview,
            "Line one of the reply.\nLine two of the reply.\nLine three of the reply.\nLine four of the reply.…"
        );
    }

    #[test]
    fn truncates_long_single_paragraph_at_word_boundary_with_ellipsis() {
        let input = "Updated the notification handler so every finished agent turn includes a short plain-text summary of the final reply, trims Markdown formatting cleanly, keeps the project name in the subtitle, and lets macOS hide previews automatically when requested by the user.";
        let preview = format_reply_preview(input).expect("preview");
        assert!(preview.ends_with('…'));
        assert!(preview.chars().count() <= MAX_PREVIEW_CHARS);
        assert!(!preview.contains("…\n"));
        assert!(preview.starts_with("Updated the notification handler"));
    }

    #[test]
    fn skips_internal_visual_and_questions_fences_but_keeps_prose() {
        let input = "\
```visual
{\"page\": {\"title\": \"Report\"}}
```

Published the report and verified all checks pass.
";
        assert_eq!(
            format_reply_preview(input).as_deref(),
            Some("Published the report and verified all checks pass.")
        );

        let only_visual = "```visual\n{\"page\": {}}\n```";
        assert_eq!(format_reply_preview(only_visual), None);
    }

    #[test]
    fn handles_code_only_reply_and_strips_control_chars() {
        let input = "```bash\ncargo test --lib\x00 reply_preview\n```";
        assert_eq!(
            format_reply_preview(input).as_deref(),
            Some("cargo test --lib reply_preview")
        );
    }

    #[test]
    fn strips_marked_handover_markdown_cleanly() {
        let input = "✅ **Done:**\n- Built the notification preview.\n- Verified unit tests.";
        assert_eq!(
            format_reply_preview(input).as_deref(),
            Some("✅ Done:\n- Built the notification preview.\n- Verified unit tests.")
        );
    }

    #[test]
    fn returns_none_for_blank_or_syntax_only_input() {
        assert_eq!(format_reply_preview("   \n\t  "), None);
        assert_eq!(format_reply_preview("---\n\n<!-- hidden -->"), None);
    }

    #[test]
    fn formats_page_change_envelope_cleanly_without_raw_tags() {
        let raw = "<ghostex-page-change page=\"0123456789abcdef0123456789abcdef\" title=\"Pricing options\">\n{\n  \"change\": \"Add annual tier\"\n}\nPublish the new version with: ghostex show <file.html> --replaces 0123456789abcdef0123456789abcdef\n</ghostex-page-change>";
        let preview = format_reply_preview(raw).expect("preview");
        assert!(!preview.contains("<ghostex-page-change"));
        assert!(preview.contains("Add annual tier"));
        assert!(preview.contains("Pricing options"));
    }
}
