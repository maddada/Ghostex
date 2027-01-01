//! Lines added and removed: their colours, their short form, and how Commit shows them.

use gpui::{ParentElement as _, Styled as _, div, px};
use gpui_component::h_flex;

use crate::app::helpers::chrome_color;

/// The project header's "+N" (added lines) and "-N" (removed lines) colours, which the sidebar's
/// link badge and the chat's Links pill take too (link_chips.rs `session_link_badge_color`).
pub(crate) fn project_diff_additions_color() -> gpui::Rgba {
    chrome_color(0x9cc894, 0x2a7a3a)
}

pub(crate) fn project_diff_deletions_color() -> gpui::Rgba {
    chrome_color(0xdca8a4, 0xc43a42)
}

/// CDXC:Titlebar 2026-11-25 DECISION:
/// User: big numbers read the same everywhere: 1000 and up read 7.3k, 10000 and up 13k, in the
/// project header's "+N -N", the header's Commit pill and the header ⋯ menu's Commit row, with no
/// 9999 cap. The chat core's one compact-number formatter (the context-usage numbers use it too).
pub(crate) fn compact_count(value: u64) -> String {
    ghostex_gx_chat_core::menus::context::usage::format_context_tokens(Some(value as f64))
}

/// Lines added in green and removed in red, for everything that belongs to Commit: its row in the
/// header's and a pane's ⋯ menu, its button in the header, and the menu it opens. `write` puts a
/// count in words. A side without lines is left out, and `None` is nothing changed.
///
/// CDXC:Git 2026-12-26 DECISION:
/// User, of the plain grey "+1.3k −184" beside the word Commit in the ⋯ menu: "make commit numbers look better pls", and of six designs they picked "Green and red, on the right" (Q3101): in the menu the numbers stand at the right, just before the row's letter, in the project header's green and red; the Commit button and its menu take the same look. Supersedes the 70% opacity and the hyphen on the Commit button (CDXC:Titlebar 2026-11-16 and 2026-11-25 in render/workarea_header/git_summary.rs).
pub(crate) fn commit_lines(
    added: u64,
    removed: u64,
    text_size: f32,
    write: fn(u64) -> String,
) -> Option<gpui::Div> {
    let side = |sign, lines, color: gpui::Rgba| {
        (lines > 0).then(|| {
            div()
                .text_color(color)
                .child(format!("{sign}{}", write(lines)))
        })
    };
    (added + removed > 0).then(|| {
        h_flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(text_size * 0.5))
            .text_size(px(text_size))
            .font_weight(gpui::FontWeight::MEDIUM)
            .children(side("+", added, project_diff_additions_color()))
            .children(side("\u{2212}", removed, project_diff_deletions_color()))
    })
}
