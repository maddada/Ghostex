//! The words on a row: titles, who asked, and Markdown cut short.

use super::*;

/// A description's Markdown kept compact for a row (`ask_markdown`): every line break kept as a
/// break, a heading as a bold line at the text's size, a table row and a picture as their plain
/// text. Lists, emphasis, code and links stay as written.
pub(super) fn compact_markdown(words: &str) -> String {
    // Each line, and whether it is code (a fence or inside one), which keeps its plain break.
    let mut out: Vec<(String, bool)> = Vec::new();
    let mut fenced = false;
    for line in words.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            fenced = !fenced;
            out.push((line.to_string(), true));
            continue;
        }
        if fenced {
            out.push((line.to_string(), true));
            continue;
        }
        let heading = trimmed.trim_start_matches('#');
        let line = if trimmed.starts_with('#') && heading.starts_with(' ') {
            format!("**{}**", heading.trim())
        } else if trimmed.starts_with('|') {
            // A table's row as its words; its rule line goes.
            let cells: Vec<&str> = trimmed
                .trim_matches('|')
                .split('|')
                .map(str::trim)
                .filter(|cell| !cell.is_empty())
                .collect();
            if cells
                .iter()
                .all(|cell| cell.chars().all(|c| matches!(c, '-' | ':' | ' ')))
            {
                continue;
            }
            cells.join(" \u{b7} ")
        } else {
            plain_pictures(line)
        };
        out.push((line, false));
    }
    // A single line break is kept as a break, not joined into the line before it.
    let mut text = String::new();
    for (index, (line, code)) in out.iter().enumerate() {
        text.push_str(line);
        if let Some((next, _)) = out.get(index + 1) {
            let plain_break = *code || line.trim().is_empty() || next.trim().is_empty();
            text.push_str(if plain_break { "\n" } else { "  \n" });
        }
    }
    text
}

/// `![alt](src)` as its alt words, so a description never draws a picture.
fn plain_pictures(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(start) = rest.find("![") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find("](").and_then(|close| {
            after[close + 2..]
                .find(')')
                .map(|end| (close, close + 2 + end))
        }) {
            Some((close, end)) => {
                out.push_str(&after[..close]);
                rest = &after[end + 1..];
            }
            None => {
                out.push_str("![");
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// A list row's title, with a session name's dotted underline when the row opens its card.
pub(super) fn list_title(
    row: &Value,
    key: &str,
    index: usize,
    clickable: bool,
    body: gpui::Hsla,
    p: &ChatAppearance,
) -> AnyElement {
    div()
        .relative()
        .min_w_0()
        .whitespace_normal()
        .text_color(body)
        // Masked in Broadcast mode (CDXC:ScreenshotMode 2026-12-16 in app/screenshot_mode.rs).
        .child(crate::app::screenshot_mode::masked_string(text(
            row, "title",
        )))
        .when(clickable, |title| {
            title.child(super::inter_agent_message::session_name_underline(
                format!("work-moving-underline:{key}:{index}"),
                0.0,
                0.0,
                p.card_muted,
                p.scale,
            ))
        })
        .into_any_element()
}

/// Who has a line of work, as a quiet line under its title: the icon and the name ("Claude ×2",
/// GitHub, You, Coordinator).
///
/// CDXC:Coordinators 2026-11-10 DECISION:
/// User, of the table's Who column: "The who part doesn't matter in this, just put it under Item's
/// title". The table keeps Item, Where it stands and Age; the rows show the same line.
pub(super) fn who_line(who: &Value, p: &ChatAppearance) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(6.0 * p.scale))
        .text_color(p.muted)
        .child(who_icon(who, p))
        .child(div().min_w_0().truncate().child(text(who, "label")))
        .into_any_element()
}

/// Who has a line of work, as an icon: the thread's agent logo, GitHub's mark, the user, the
/// coordinator's crown, or a clock for something else outside.
fn who_icon(who: &Value, p: &ChatAppearance) -> AnyElement {
    let agent = text(who, "agentIcon");
    let (path, color) = match text(who, "kind").as_str() {
        "thread" if !agent.is_empty() => (
            format!("agent-icons/{agent}.svg"),
            super::new_session_welcome::brand_logo_color(&agent, p),
        ),
        "thread" => ("titlebar/robot.svg".to_string(), p.muted),
        "github" => ("titlebar/brand-github.svg".to_string(), p.muted),
        "you" => (
            "titlebar/user.svg".to_string(),
            gpui::rgb(crate::app::native_sidebar::status::QUESTION_COLOR).into(),
        ),
        "coordinator" => (
            ghostex_gx_core::protocol::coordinator_icon::COORDINATOR_ICON_PATH.to_string(),
            p.muted,
        ),
        _ => ("titlebar/clock.svg".to_string(), p.muted),
    };
    svg()
        .path(path)
        .size(px(14.0 * p.scale))
        .flex_shrink_0()
        .text_color(color)
        .into_any_element()
}

pub(super) fn chip_icon(kind: &str) -> &'static str {
    match kind {
        "thread" => "titlebar/robot.svg",
        // The coordinator's crown (native_sidebar/threads.rs `coordinator_icon`).
        "coordinator" => ghostex_gx_core::protocol::coordinator_icon::COORDINATOR_ICON_PATH,
        "steps" => "titlebar/checklist.svg",
        "item" => "titlebar/stack.svg",
        "question" => "titlebar/help-circle.svg",
        "usageLimit" => "titlebar/clock.svg",
        "link" => "titlebar/link.svg",
        "file" => "titlebar/file-text.svg",
        _ => "titlebar/clock.svg",
    }
}

/// The real text of a row's command, for Copy and Paste: Broadcast mode masks `command` in the
/// chat core and keeps the real one beside it as `copyCommand` (only while it is masked).
pub(super) fn command_to_copy(row: &Value) -> String {
    let real = text(
        row,
        ghostex_gx_chat_core::transcript::screen_mask::COPY_COMMAND_KEY,
    );
    if real.is_empty() {
        text(row, "command")
    } else {
        real
    }
}
