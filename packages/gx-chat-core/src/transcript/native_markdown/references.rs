//! Apply file, command, issue and colour edits from one parse of the message.

use super::{composer_image_references, file_link, is_quoted_alert};
use crate::transcript::file_paths::{bare_file_paths, resolve_inline_code_file_path};
use crate::transcript::file_position::file_position_suffix;
use crate::transcript::jsstr::{utf16_len, utf16_take};
use markdown::mdast::Node;
use markdown::ParseOptions;

struct Edit {
    start: usize,
    end: usize,
    priority: u8,
    text: String,
}

fn collect_edits(
    nodes: &[Node],
    bare: bool,
    mentions: &[String],
    commands: bool,
    citations: bool,
    markdown: &str,
    image_references: &[(usize, usize)],
    edits: &mut Vec<Edit>,
    unwrapped_run_link: &mut bool,
) {
    for node in nodes {
        if let Node::Link(link) = node {
            // Only this pass writes `ghostex-run:` links (below); one the author wrote becomes its
            // own text, so no renderer draws a run chip for a command the reader cannot see.
            if is_run_link_destination(&link.url) {
                if let Some(position) = node.position() {
                    let text = match (
                        link.children.first().and_then(Node::position),
                        link.children.last().and_then(Node::position),
                    ) {
                        (Some(first), Some(last)) => {
                            markdown[first.start.offset..last.end.offset].to_string()
                        }
                        _ => String::new(),
                    };
                    *unwrapped_run_link = true;
                    edits.push(Edit {
                        start: position.start.offset,
                        end: position.end.offset,
                        priority: 0,
                        text,
                    });
                }
            }
            continue;
        }
        if let Node::Definition(definition) = node {
            if is_run_link_destination(&definition.url) {
                if let Some(position) = node.position() {
                    edits.push(Edit {
                        start: position.start.offset,
                        end: position.end.offset,
                        priority: 0,
                        text: String::new(),
                    });
                }
            }
            continue;
        }
        if matches!(node, Node::LinkReference(_)) {
            continue;
        }
        if matches!(node, Node::Code(_) | Node::Html(_)) {
            continue;
        }
        let span = node
            .position()
            .map(|position| (position.start.offset, position.end.offset));
        if let Node::InlineCode(code) = node {
            let Some((start, end)) = span else {
                continue;
            };
            let Some(reference) = resolve_inline_code_file_path(&code.value) else {
                // A command keeps its code look: the span, backticks and all, becomes the text of a
                // link the renderers draw as the span with its Copy and Paste in terminal buttons
                // (`run_command.rs`).
                if let Some(href) = commands
                    .then(|| crate::transcript::run_command::inline_command_href(&code.value))
                    .flatten()
                {
                    edits.push(Edit {
                        start,
                        end,
                        priority: 0,
                        text: format!("[{}]({href})", &markdown[start..end]),
                    });
                }
                continue;
            };
            let target = format!(
                "{}{}",
                reference.path,
                file_position_suffix(reference.position.as_ref())
            );
            // The whole span including its backticks becomes the link, so the pill reads as the
            // path React's chip shows rather than as quoted code.
            edits.push(Edit {
                start,
                end,
                priority: 0,
                text: file_link(&target, &target),
            });
            continue;
        }
        if let Some(children) = node.children() {
            // `markdown.slice(start ?? 0, 60)` in the TypeScript: an end index, not a length, so a
            // blockquote past offset 60 tests the empty string. Reproduced rather than corrected.
            let quoted_alert = matches!(node, Node::Blockquote(_)) && {
                // `markdown.slice(start ?? 0, 60)`: an END index in UTF-16 code units, not a
                // length, so a blockquote past offset 60 tests the empty string. The bound is
                // taken in code units here rather than in bytes, because `&markdown[start..60]`
                // panics whenever byte 60 falls inside a character.
                let start = span.map_or(0, |(start, _)| start).min(markdown.len());
                let before = markdown.get(..start).map_or(0, utf16_len);
                let head = match 60usize.checked_sub(before) {
                    Some(units) => utf16_take(markdown.get(start..).unwrap_or(""), units),
                    None => "",
                };
                is_quoted_alert(head)
            };
            collect_edits(
                children,
                bare && !quoted_alert,
                mentions,
                commands,
                citations && !matches!(node, Node::Blockquote(_)),
                markdown,
                image_references,
                edits,
                unwrapped_run_link,
            );
            continue;
        }
        let Some((start, end)) = span else {
            continue;
        };
        if !matches!(node, Node::Text(_)) {
            continue;
        }
        // Scanned against the source rather than the node's value: an escape in the text would
        // otherwise shift every offset after it.
        let source = &markdown[start..end];
        if citations {
            for (range, text) in super::citations::edits(markdown, start..end) {
                edits.push(Edit {
                    start: range.start,
                    end: range.end,
                    priority: 0,
                    text,
                });
            }
        }
        if !bare {
            continue;
        }
        for found in bare_file_paths(source) {
            // An `@` mention is a pill only when gxserver found it on disk (the SessionChat
            // 2026-10-28 DECISION in server/src/session_chat_mention_paths.rs); an npm scope or a
            // handle stays text.
            if found.mention && !mentions.contains(&found.path) {
                continue;
            }
            let from = start + found.start;
            let to = start + found.end;
            if image_references
                .iter()
                .any(|(reference_start, reference_end)| {
                    from < *reference_end && to > *reference_start
                })
            {
                continue;
            }
            edits.push(Edit {
                start: from,
                end: to,
                priority: 0,
                text: file_link(&found.path, &found.path),
            });
        }
    }
}

/// A link destination in the run-command family (`ghostex-run:` and the hover bar's
/// `ghostex-run-copy:`/`ghostex-run-paste:`), whatever its case.
///
/// CDXC:SessionChat 2026-10-25 WHY:
/// The renderers draw a run chip with Copy and Paste in terminal for any `ghostex-run:` link, so an agent reply could write `[`npm test`](ghostex-run:<other command>%0D)` and have Paste type a hidden command and press Enter (security audit 2026-10-25). Links the author wrote with these destinations are reduced to their text here; only the inline commands this pass recognises become run links, and `run_command::command_from_href` refuses any line break or control character.
fn is_run_link_destination(url: &str) -> bool {
    url.trim_start()
        .get(..RUN_LINK_FAMILY.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(RUN_LINK_FAMILY))
}

const RUN_LINK_FAMILY: &str = "ghostex-run";

/// Whether the text mentions a run-command destination, which only an author-written link would.
/// A numeric character reference (`ghostex&#45;run:`) or a backslash escape (`ghostex\-run:`) spells
/// the scheme only once the parser decodes it, so their raw forms count too (security review
/// 2026-11-05): the check below then sees the decoded destination.
pub(super) fn has_run_link_evidence(markdown: &str) -> bool {
    let bytes = markdown.as_bytes();
    bytes
        .windows(RUN_LINK_FAMILY.len())
        .any(|window| window.eq_ignore_ascii_case(RUN_LINK_FAMILY.as_bytes()))
        || bytes
            .windows(b"ghostex".len())
            .any(|window| window.eq_ignore_ascii_case(b"ghostex"))
        || markdown.contains("&#")
}

/// Applies non-overlapping source edits in a single O(L) forward pass.
fn apply_edits(markdown: &str, mut edits: Vec<Edit>) -> String {
    if edits.is_empty() {
        return markdown.to_string();
    }
    edits.sort_by_key(|edit| (edit.start, edit.priority));
    let extra: usize = edits
        .iter()
        .map(|edit| {
            edit.text
                .len()
                .saturating_sub(edit.end.saturating_sub(edit.start))
        })
        .sum();
    let mut out = String::with_capacity(markdown.len() + extra);
    let mut copied = 0usize;
    for edit in edits {
        if edit.start < copied || edit.end > markdown.len() || edit.start > edit.end {
            continue;
        }
        out.push_str(&markdown[copied..edit.start]);
        out.push_str(&edit.text);
        copied = edit.end;
    }
    out.push_str(&markdown[copied..]);
    out
}

/// Turns the file references written into a message into real Markdown links, which is what the
/// native renderer draws reference pills from.
///
/// CDXC:SessionChat 2026-09-19 SEE-ALSO:
/// resolve_inline_code_file_path in file_paths.rs is the single detection rule: a span that becomes
/// a file chip in React becomes a pill here, and ordinary code such as `cargo check` or
/// `chrome_ink().opacity(0.12)` becomes neither.
pub(super) fn link_file_references(
    markdown: &str,
    bare_paths: bool,
    mentions: &[String],
    commands: bool,
    citations: bool,
) -> String {
    let Ok(tree) = markdown::to_mdast(markdown, &ParseOptions::default()) else {
        return markdown.to_string();
    };
    let image_references = if bare_paths {
        composer_image_references(markdown)
    } else {
        Vec::new()
    };
    let mut edits: Vec<Edit> = Vec::new();
    let mut unwrapped_run_link = false;
    let children = tree.children().map(Vec::as_slice).unwrap_or_default();
    collect_edits(
        children,
        bare_paths,
        mentions,
        commands,
        citations,
        markdown,
        &image_references,
        &mut edits,
        &mut unwrapped_run_link,
    );
    apply_edits(markdown, edits)
}

/// Marks `#123` issue references and `#ff8800` hex colours in a single Markdown parse.
pub(super) fn mark_issues_and_colors(markdown: &str) -> String {
    let issues_wanted = crate::transcript::issue_links::has_bare_issue_evidence(markdown);
    let colors_wanted = crate::transcript::hex_colors::has_color_evidence(markdown);
    if !issues_wanted && !colors_wanted {
        return markdown.to_string();
    }
    let Ok(tree) = markdown::to_mdast(markdown, &ParseOptions::default()) else {
        return markdown.to_string();
    };
    let mut raw_edits = Vec::new();
    if issues_wanted {
        crate::transcript::issue_links::mark_issue_edits_on_tree(&tree, markdown, &mut raw_edits);
    }
    if colors_wanted {
        crate::transcript::hex_colors::color_edits(markdown, &tree, &mut raw_edits);
    }
    if raw_edits.is_empty() {
        return markdown.to_string();
    }
    let edits = raw_edits
        .into_iter()
        .map(|(range, text)| Edit {
            start: range.start,
            end: range.end,
            priority: 1,
            text,
        })
        .collect();
    apply_edits(markdown, edits)
}

/// Fuses file-reference linking, `#123` issue marking, and `#ff8800` hex-colour marking into a
/// single `ParseOptions::default()` Markdown parse.
pub(super) fn link_files_issues_and_colors(
    markdown: &str,
    paths_wanted: bool,
    bare_paths: bool,
    mentions: &[String],
    commands: bool,
    citations: bool,
    issues_wanted: bool,
    colors_wanted: bool,
) -> String {
    let Ok(tree) = markdown::to_mdast(markdown, &ParseOptions::default()) else {
        return markdown.to_string();
    };
    let mut edits: Vec<Edit> = Vec::new();
    let mut unwrapped_run_link = false;
    if paths_wanted {
        let image_references = if bare_paths {
            composer_image_references(markdown)
        } else {
            Vec::new()
        };
        let children = tree.children().map(Vec::as_slice).unwrap_or_default();
        collect_edits(
            children,
            bare_paths,
            mentions,
            commands,
            citations,
            markdown,
            &image_references,
            &mut edits,
            &mut unwrapped_run_link,
        );
    }
    if !unwrapped_run_link && (issues_wanted || colors_wanted) {
        let mut raw_edits = Vec::new();
        if issues_wanted {
            crate::transcript::issue_links::mark_issue_edits_on_tree(
                &tree,
                markdown,
                &mut raw_edits,
            );
        }
        if colors_wanted {
            crate::transcript::hex_colors::color_edits(markdown, &tree, &mut raw_edits);
        }
        edits.extend(raw_edits.into_iter().map(|(range, text)| Edit {
            start: range.start,
            end: range.end,
            priority: 1,
            text,
        }));
    }
    let linked = apply_edits(markdown, edits);
    if unwrapped_run_link && (issues_wanted || colors_wanted) {
        mark_issues_and_colors(&linked)
    } else {
        linked
    }
}
