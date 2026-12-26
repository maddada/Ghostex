use super::{appearance::SidebarAppearance, model::NativeSidebarGroup};
use crate::app::helpers::chrome_color;
use gpui::prelude::FluentBuilder;
use gpui::{AnyElement, IntoElement, ParentElement, Styled, div, px};
use gpui_component::h_flex;
use serde_json::Value;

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

/// The opacity the project header draws its diff numbers at (the 2026-09-22 decision below).
pub(crate) const PROJECT_DIFF_OPACITY: f32 = 0.7;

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

/// The flags of a project header's overlapping status dots: working, attention, background work,
/// question, approval.
fn header_status_flags(group: &NativeSidebarGroup) -> [bool; 5] {
    let any = |key: &str| group.summary[key].as_u64().unwrap_or_default() > 0;
    [
        any("workingCount"),
        any("attentionCount"),
        any("backgroundWorkCount"),
        any("questionCount"),
        any("approvalCount"),
    ]
}

/// A collapsed project header draws its sessions' status dots in place of its diff numbers.
fn collapsed_header_shows_status(group: &NativeSidebarGroup) -> bool {
    group.collapsed && header_status_flags(group).contains(&true)
}

/// The "+N -N" a project header draws, `None` when it draws none (hidden by setting, nothing
/// changed, or a project with no diff numbers at all).
fn header_diff_stats<'a>(
    group: &'a NativeSidebarGroup,
    hud: &Value,
) -> Option<(&'a Value, u64, u64)> {
    if hud["settings"]["hideProjectHeaderDiffStats"] == true {
        return None;
    }
    let stats = group
        .project_context
        .as_ref()?
        .get("editor")?
        .get("diffStats")?;
    let additions = stats["additions"].as_u64().unwrap_or_default();
    let deletions = stats["deletions"].as_u64().unwrap_or_default();
    if additions == 0 && deletions == 0 {
        return None;
    }
    Some((stats, additions, deletions))
}

/// The project header draws its "+N -N" right now (the same test `project_status` makes). The
/// header's Commit button keeps its plain label while this holds (CDXC:Titlebar 2026-11-16 in
/// render/workarea_header/action_buttons.rs).
pub(crate) fn project_header_shows_diff_stats(group: &NativeSidebarGroup, hud: &Value) -> bool {
    !collapsed_header_shows_status(group) && header_diff_stats(group, hud).is_some()
}

/// What a project header draws at its right edge: a collapsed project's status dots, else its
/// "+N -N". `ring` is the colour the header sits on, the dots' 1px ring.
///
/// CDXC:Sidebar 2026-12-03 DECISION:
/// User, of a collapsed project header's "dot 1 dot 1 dot 1": "pls make the dots on the right here look like they do here [a coordinator row]. no need to show numbers etc". A collapsed project header draws the coordinator row's overlapping stack (`status::folded_status_indicator`: same size, ring and most-urgent-in-front order, grey shell dot only while nothing works), with no counts. A collapsed project with awake sessions but no dot (the old grey number alone) now shows its "+N -N" like an expanded one. The phone's project rows are unchanged.
pub(crate) fn project_status(
    group: &NativeSidebarGroup,
    hud: &Value,
    appearance: &SidebarAppearance,
    ring: gpui::Hsla,
) -> Option<AnyElement> {
    let scale = appearance.scale;
    if collapsed_header_shows_status(group) {
        let [working, attention, background_work, question, approval] = header_status_flags(group);
        return Some(super::status::folded_status_indicator(
            working,
            attention,
            background_work,
            question,
            approval,
            scale,
            ring,
        ));
    }
    let (stats, additions, deletions) = header_diff_stats(group, hud)?;
    // CDXC:Theming 2026-09-22 DECISION: User: make the text have 70% opacity.
    // This supersedes the earlier same-day instruction not to use opacity on these numbers. The theme colors stay solid underneath.
    // SEE-ALSO: packages/core-ui/styles/groups.css (deleted 2026-11-06) `.group-project-diff-stats`, packages/core-ui/styles/sidebar-light.css (deleted 2026-11-06).
    let additions_color = project_diff_additions_color();
    let deletions_color = project_diff_deletions_color();
    Some(
        h_flex()
            .flex_shrink_0()
            .gap(px(8.0 * scale))
            .text_size(px(13.55 * scale))
            .opacity(PROJECT_DIFF_OPACITY)
            .when(
                hud["settings"]["showProjectEditorDiffFileCount"] == true,
                |row| {
                    row.child(
                        div().text_color(chrome_color(0x8aa0b8, 0x3b7cc4)).child(
                            stats["files"]
                                .as_u64()
                                .unwrap_or_default()
                                .min(99)
                                .to_string(),
                        ),
                    )
                },
            )
            .child(
                div()
                    .text_color(additions_color)
                    .child(format!("+{}", compact_count(additions))),
            )
            .child(
                div()
                    .text_color(deletions_color)
                    .child(format!("-{}", compact_count(deletions))),
            )
            .into_any_element(),
    )
}
