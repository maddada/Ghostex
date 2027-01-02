//! A coordinator's tree in the sidebar: indented thread rows with a tree line, the icon and badge on
//! the coordinator row, and its "N older threads" row. Visual only; the row itself stays the click,
//! drag and menu target.
//!
//! SEE-ALSO: packages/gx-core/src/sidebar_view/threads.rs (the order, depth, passing lines and which
//! threads are older), apps/desktop/src/app/gx_store/sidebar_snapshot.rs (`threadDepth`,
//! `threadLast`, `threadPassingLines`, `coordinatorThreads`).

use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div, px, rgb,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};

use super::{
    appearance::SidebarAppearance,
    model::{NativeSidebarGroup, NativeSidebarSession},
    section_rows::SectionPart,
};
use crate::GhostexGpuiApp;
use crate::app::helpers::*;

/// Indent per tree level; one agent icon plus the row gap, so a thread's icon sits under its
/// coordinator's title.
pub(crate) const THREAD_INDENT: f32 = 16.0;
/// The coordinator marker and its thread count.
const COORDINATOR_ICON: &str = "titlebar/users-group.svg";
/// The coordinator's mark: a three-point outline crown, a 24 px line icon with the 2 px round
/// stroke of the Tabler set beside it, so one drawing reads at every size from 12 px up.
pub(crate) const COORDINATOR_ROW_ICON: &str =
    ghostex_gx_core::protocol::coordinator_icon::COORDINATOR_ICON_PATH;
/// Chief of Staff's row keeps the filled crown coordinators wore before the captain's hat.
const CHIEF_ROW_ICON: &str = "titlebar/crown-filled.svg";
const COORDINATOR_COLOR_DARK: u32 = 0xffffff;
const COORDINATOR_COLOR_LIGHT: u32 = 0x000000;
/// A main coordinator's gold: the starred model's star in the chat's model menu
/// (native_chat/option_menu/model_menu/style.rs), bright on dark glass and deeper on light.
pub(crate) const MAIN_COORDINATOR_GOLD_DARK: u32 = 0xfbbf24;
pub(crate) const MAIN_COORDINATOR_GOLD_LIGHT: u32 = 0xd97706;

pub(crate) fn thread_depth(session: &NativeSidebarSession) -> f32 {
    session
        .details
        .get("threadDepth")
        .and_then(Value::as_u64)
        .unwrap_or(0) as f32
}

fn tree_line_color() -> gpui::Rgba {
    chrome_color(0x4a4a4a, 0xc8c8c8)
}

/// Where the tree line of a level runs, unscaled: under the middle of the 15px icon of a row one
/// level up, which starts at the row's 5px inset.
fn tree_line_x(level: f32) -> f32 {
    5.0 + 7.0 + (level - 1.0) * THREAD_INDENT
}

/// The tree lines beside a thread row. Its own: from the top of the row down to the icon (the last
/// thread) or through the row (a thread with siblings below it), then across to the icon. And the
/// lines of the outer levels that run on past it. `card_height` is this row's card, unscaled, and
/// `anchor` where the icon its line hangs under sits.
/// Where a thread row's tree line starts: the distance, unscaled, from the centre of the icon it
/// hangs under down to the row's top. Under a sidebar row that is [`TreeAnchor::below_row`]; the
/// first thread under a Unified card hangs under the card's hat instead (unified/threads.rs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TreeAnchor {
    pub(crate) icon_to_top: f32,
}

impl TreeAnchor {
    /// Under a session row of `height` (unscaled) drawn right above: a work-mode card is taller,
    /// but its icon still sits centred in its first `SESSION_HEIGHT`.
    pub(crate) fn below_row(height: f32) -> Self {
        Self {
            icon_to_top: height + super::session_list::SESSION_SPACING
                - super::session_list::SESSION_HEIGHT / 2.0,
        }
    }
}

pub(crate) fn thread_tree_lines(
    session: &NativeSidebarSession,
    card_height: f32,
    anchor: TreeAnchor,
    appearance: &SidebarAppearance,
) -> impl Iterator<Item = AnyElement> {
    let depth = thread_depth(session);
    let scale = appearance.scale;
    // Only a row at least two levels deep has a level above it with a line of its own.
    let passing = if depth >= 2.0 {
        session
            .details
            .get("threadPassingLines")
            .and_then(Value::as_u64)
            .unwrap_or(0)
    } else {
        0
    };
    // Past the depth limit a row is drawn at its parent's level, so a line passing it at that
    // level is its own line, drawn on through the row.
    let own_level = 1_u64 << depth as u32;
    let own = (depth >= 1.0).then(|| {
        let last = session.details.get("threadLast").and_then(Value::as_bool) == Some(true);
        let through = !last || passing & own_level != 0;
        let color = tree_line_color();
        let height = card_height * scale;
        let mid = super::session_list::SESSION_HEIGHT * scale / 2.0;
        // The line starts right under the icon of the row above.
        let rise = (anchor.icon_to_top - 7.5) * scale;
        div()
            .absolute()
            .top(px(-rise))
            .left(px(tree_line_x(depth) * scale))
            .w(px((THREAD_INDENT - 5.0) * scale))
            .h(if through {
                px(rise + height + super::session_list::SESSION_SPACING * scale)
            } else {
                px(rise + mid)
            })
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(1.0 * scale))
                    .bg(color),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(rise + mid - 0.5 * scale))
                    .w(px((THREAD_INDENT - 6.0) * scale))
                    .h(px(1.0 * scale))
                    .bg(color),
            )
            .into_any_element()
    });
    own.into_iter()
        .chain(passing_lines(passing & !own_level, card_height, scale))
}

/// The pieces of the passing tree lines (gx-core `RowNesting::passing_lines`, one bit per level)
/// beside a row `height` tall, unscaled and without the gap under it.
///
/// CDXC:Coordinators 2026-10-25 WHY:
/// The list builds only the rows on screen (CDXC:Sidebar 2026-09-17 in session_list.rs), and the row a line starts from is often scrolled off while rows it passes are on screen, so each row draws its own piece of every line that passes it. A piece runs from the gap above the row to the bottom of the gap under it: neighbouring pieces overlap by one gap, so they meet whatever pixels the sidebar zoom rounds them to.
fn passing_lines(mut lines: u64, height: f32, scale: f32) -> impl Iterator<Item = AnyElement> {
    let spacing = super::session_list::SESSION_SPACING;
    std::iter::from_fn(move || {
        if lines == 0 {
            return None;
        }
        let level = lines.trailing_zeros();
        lines &= lines - 1;
        Some(
            div()
                .absolute()
                .top(px(-spacing * scale))
                .left(px(tree_line_x(level as f32) * scale))
                .w(px(1.0 * scale))
                .h(px((height + 2.0 * spacing) * scale))
                .bg(tree_line_color())
                .into_any_element(),
        )
    })
}

pub(crate) fn is_coordinator(session: &NativeSidebarSession) -> bool {
    session
        .details
        .get("isCoordinator")
        .and_then(Value::as_bool)
        == Some(true)
}

pub(crate) fn is_coordinator_thread(session: &NativeSidebarSession) -> bool {
    session.is_coordinator_thread
}

/// The mark of a coordinator's thread drawn apart from its coordinator's tree.
const THREAD_APART_ICON: &str = "titlebar/corner-down-right.svg";

/// The coordinator a thread drawn apart from its coordinator's tree belongs to (gx-core
/// `thread_drawn_apart`): its title, empty when that coordinator is not listed. `None` on a
/// nested thread (its tree line says it) and on every other row.
pub(crate) fn thread_apart_coordinator(session: &NativeSidebarSession) -> Option<&str> {
    // A GBot's chat Ghostex AI opened says so with the flower and its tooltip (icons.rs).
    if !is_coordinator_thread(session)
        || thread_depth(session) > 0.0
        || super::gbots_rows::opened_by_ghostex_ai(session)
    {
        return None;
    }
    session.details.get("threadOf").and_then(Value::as_str)
}

/// The line a thread drawn apart adds to its row's title tooltip, which says which coordinator the
/// mark ties it to.
pub(crate) fn thread_apart_tooltip_line(session: &NativeSidebarSession) -> Option<String> {
    let coordinator = thread_apart_coordinator(session)?.trim();
    Some(if coordinator.is_empty() {
        "Thread of a coordinator not in this list".to_string()
    } else {
        format!("Thread of coordinator {coordinator}")
    })
}

/// The small "↳" before the title of a coordinator's thread drawn apart from its tree, in the
/// muted ink of the row's other quiet badges; the row's title tooltip names the coordinator.
///
/// CDXC:Coordinators 2026-11-25 WHY:
/// A coordinator's workers drawn away from it looked exactly like plain sessions, so nothing tied them to their coordinator (gx-core `thread_drawn_apart`). Since the same day's decision in server/src/coordinators/thread_shelves.rs a thread is never parked, pinned or snoozed and always moves under its coordinator when the list shows it, so the mark is left only on a thread whose coordinator the list does not show (closed, or hidden by a Space or filter). The mark sits where a nested thread's tree line ends, so both read as "under a coordinator"; its name goes in the title tooltip like a row's computer and worktree (`render_native_sidebar_session`), so it is not said twice.
pub(crate) fn thread_apart_mark(
    session: &NativeSidebarSession,
    appearance: &SidebarAppearance,
) -> Option<AnyElement> {
    thread_apart_coordinator(session)?;
    let scale = appearance.scale;
    Some(
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .child(titlebar_svg_icon(
                THREAD_APART_ICON,
                12.0 * scale,
                appearance.muted,
            ))
            .into_any_element(),
    )
}

/// The icon a coordinator row draws in place of its agent's logo.
///
/// CDXC:Coordinators 2026-10-01 DECISION:
/// User: "please give coordinator agents a different logo in the sidebar of the app (not the agent's app logo)", a cool SVG instead of the Claude icon, bold enough to read at the row's 13px, drawn white on dark themes and black on light ones the way the Codex logo adapts (user: "make the crown white, not purple"), with the row's usual focus and hover dimming; its threads keep their agent logos, and the crew icon with the thread count stays beside it.
///
/// CDXC:Coordinators 2026-11-10 DECISION:
/// User: "Can we please show a captain hat icon for coordinators instead of crown? but make it same color as we have now", then, of a hand-drawn cap: "this one looks simpler and uglier please fix" and "im licensed to use that image pls use it directly", then "keep the same hat exactly just make it shown from front I mean it will look better for the icon to be symmetrical" (he picked candidate A in Q2172). The mark is our own front-view drawing of his cap (assets/titlebar/coordinator-captain-hat.PROVENANCE.md), in the crown's colours and dimming; at 17 px and below it draws with slightly thicker lines (`captain_hat_asset`). The user asked it "for coordinators", so Chief of Staff (`chief`) keeps the crown. The chat's pills, cards and work chips and the phone draw the same picture.
///
/// CDXC:Coordinators 2026-11-12 DECISION:
/// User: "I wanna do crown icon for coordinator again but i want a different svg", then picked A, the three-point outline crown, in Q2650 (eight crowns drawn as line icons). It replaces the captain's hat on every surface the hat had, desktop, web and phone, in the hat's colours (white on dark, black on light) and the row's dimming. It is one 24 px drawing with the Tabler set's 2 px round stroke, so it needs no thicker copy for small sizes (it lands at 1 px or more from 12 px up). Chief of Staff and GBots department leads keep their filled crown (`crown-filled.svg`), so the two marks stay apart. This supersedes the 2026-11-10 hat; the hat's drawings stay in assets only for its history.
///
/// CDXC:Coordinators 2026-11-12 DECISION:
/// User: "please dont' show Main for main coordinators, instead make the color of their icon gold". A project's main coordinator on its computer (gxserver's `isMainCoordinator`) draws its coordinator icon in gold (`MAIN_COORDINATOR_GOLD_DARK` on dark themes, `MAIN_COORDINATOR_GOLD_LIGHT` on light ones) and no "Main" tag, in the Project and Unified sidebars; every other coordinator keeps white on dark and black on light. Only the colour follows the rule, so it holds for whichever drawing the icon is. This supersedes the 2026-11-10 "Main" tag.
pub(crate) fn coordinator_icon(
    appearance: &SidebarAppearance,
    chief: bool,
    main: bool,
) -> AnyElement {
    // The outline crown fills the row's 15 px icon slot like the agent logos beside it; Chief's
    // filled crown stays 13 px.
    let size = if chief { 13.0 } else { 15.0 } * appearance.scale;
    let color = match (main && !chief, appearance.light) {
        (true, true) => MAIN_COORDINATOR_GOLD_LIGHT,
        (true, false) => MAIN_COORDINATOR_GOLD_DARK,
        (false, true) => COORDINATOR_COLOR_LIGHT,
        (false, false) => COORDINATOR_COLOR_DARK,
    };
    titlebar_svg_icon(
        if chief {
            CHIEF_ROW_ICON
        } else {
            COORDINATOR_ROW_ICON
        },
        size,
        rgb(color).into(),
    )
    .into_any_element()
}

/// The coordinator is its project's main one on its computer (gxserver's `isMainCoordinator`).
pub(crate) fn is_main_coordinator(session: &NativeSidebarSession) -> bool {
    session.details.get("isMainCoordinator") == Some(&Value::Bool(true))
}

/// The size of the row's time text in `sessions.rs`; the badge's icon and count use it so they sit on the time's baseline.
pub(super) const BADGE_TEXT_SIZE: f32 = 13.55;

/// The coordinator row's marker: the crew icon and its thread count, tinted when a thread waits for
/// approval (red) or works (orange), in that order.
///
/// CDXC:Coordinators 2026-09-30 WHY:
/// A coordinator looks like any other session of its agent otherwise, and its thread rows alone do not say which row they hang from once the list scrolls (or once the tree is folded). What the numbers mean is gx-core's `RowNesting::coordinator_badge`.
///
/// CDXC:Coordinators 2026-10-29 DECISION:
/// User, of an idle coordinator's lone crew icon: "remove this icon when no workers are active pls". The Project sidebar's coordinator row shows the badge only while a thread under it waits for approval or works; an idle coordinator (gx-core's `Idle` tone) draws none there. The phone's SessionRow.tsx follows.
///
/// CDXC:Coordinators 2026-11-11 WHY:
/// A Unified card's threads are folded by default and the hat folds them (the user's 2026-11-11 decision in gx-core `unified_sidebar/tree.rs`), so its crew count always shows there, grey while idle, as the one sign of what a folded card holds; it is information, not a toggle, except while a pending delayed send or close-after-done owns the hat (CDXC:Coordinators 2026-10-06 in decorations.rs), when the count is the fold toggle so the card stays unfoldable (`render_unified_crew_count`; the phone draws its chevron beside the clock and needs no such case). This supersedes the 2026-11-09 WHY that made the count the toggle. The decision above holds for the Project sidebar and for a Unified thread row without a clock.
///
/// CDXC:Coordinators 2026-11-25 WHY:
/// A bare crew icon and number read like a counter of something unnamed, so a user could not tell the coordinator from its workers; the badge's tooltip says what the number counts (`crew_badge_label`).
pub(super) fn coordinator_badge(
    session: &NativeSidebarSession,
    appearance: &SidebarAppearance,
    tooltip: Option<super::tooltips::SidebarTooltipSpan>,
) -> Option<AnyElement> {
    // A coordinator, or a lead with its linked sessions nested under it (gx-core
    // `SessionRow::folds_threads`, CDXC:LeadLinks 2026-11-22).
    let threads = session.details.get("coordinatorThreads")?;
    let count = threads.get("count").and_then(Value::as_u64).unwrap_or(0);
    let tone = match threads.get("tone").and_then(Value::as_str) {
        Some("approval") => ghostex_gx_core::CoordinatorBadgeTone::Approval,
        Some("working") => ghostex_gx_core::CoordinatorBadgeTone::Working,
        _ => return None,
    };
    let badge = crew_badge(count, crew_tint(tone, appearance), appearance);
    Some(with_crew_tooltip(badge, session, appearance, tooltip))
}

/// What a crew count stands for, in words, for its tooltip: how many threads (a lead's linked
/// agents) work or wait for approval, and how to show them while they are folded.
pub(crate) fn crew_badge_label(session: &NativeSidebarSession) -> Option<String> {
    let threads = session.details.get("coordinatorThreads")?;
    let count = threads.get("count").and_then(Value::as_u64).unwrap_or(0);
    let noun = if is_coordinator(session) {
        "thread"
    } else {
        "linked agent"
    };
    let counted = if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    };
    let state = match threads.get("tone").and_then(Value::as_str) {
        Some("approval") => " waiting for your approval",
        Some("working") => " working",
        _ => "",
    };
    let mut label = format!("{counted}{state}");
    if coordinator_fold_state(session) == Some(true) {
        label.push_str("\nFolded: click the arrow at the start of the row to show them");
    }
    Some(label)
}

/// The crew count with its words in the sidebar's tooltip (`crew_badge_label`); `span` is `None`
/// while the sidebar shows no tooltips (pointer outside, a menu open, a drag).
pub(super) fn with_crew_tooltip(
    badge: gpui::Div,
    session: &NativeSidebarSession,
    appearance: &SidebarAppearance,
    span: Option<super::tooltips::SidebarTooltipSpan>,
) -> AnyElement {
    use gpui_component::tooltip::ManagedTooltipExt as _;
    let (Some(span), Some(label)) = (span, crew_badge_label(session)) else {
        return badge.into_any_element();
    };
    let scale = appearance.scale;
    badge
        .id(gpui::SharedString::from(format!(
            "native-session-crew-{}",
            session.session_id
        )))
        .managed_discrete_tooltip_with_placement(
            span.placement(),
            appearance.tooltip_delay,
            move |window, cx| {
                super::tooltips::sidebar_tooltip(label.clone(), span, scale, window, cx)
            },
        )
        .into_any_element()
}

/// The crew count's colour for a gx-core badge tone; grey while idle (drawn only on a Unified card).
pub(crate) fn crew_tint(
    tone: ghostex_gx_core::CoordinatorBadgeTone,
    appearance: &SidebarAppearance,
) -> gpui::Hsla {
    match tone {
        ghostex_gx_core::CoordinatorBadgeTone::Approval => {
            rgb(super::status::APPROVAL_COLOR).into()
        }
        ghostex_gx_core::CoordinatorBadgeTone::Working => rgb(super::status::WORKING_COLOR).into(),
        ghostex_gx_core::CoordinatorBadgeTone::Idle => appearance.muted,
    }
}

/// The crew icon and its number (none for `0`), in `tint`.
pub(crate) fn crew_badge(
    count: u64,
    tint: gpui::Hsla,
    appearance: &SidebarAppearance,
) -> gpui::Div {
    let scale = appearance.scale;
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(2.0 * scale))
        .child(titlebar_svg_icon(
            COORDINATOR_ICON,
            BADGE_TEXT_SIZE * scale,
            tint,
        ))
        .when(count > 0, |badge| {
            badge.child(
                div()
                    .text_size(px(BADGE_TEXT_SIZE * scale))
                    .text_color(tint)
                    .child(count.to_string()),
            )
        })
}

/// The branch of the worktree a session runs in, on a worktree session its parent project lists
/// (gx-core `sidebar_view/worktree_fold.rs`, `worktree` in the row's details).
pub(crate) fn worktree_branch_label(session: &NativeSidebarSession) -> Option<String> {
    session
        .details
        .get("worktree")
        .and_then(|worktree| worktree.get("label"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|label| !label.is_empty())
        .map(str::to_owned)
}

/// The project a coordinator's thread runs in, when the list draws it under a coordinator of
/// another project (gx-core `sidebar_view/thread_fold.rs`, `threadProject` in the row's details).
pub(crate) fn thread_project_label(session: &NativeSidebarSession) -> Option<String> {
    session
        .details
        .get("threadProject")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|project| !project.is_empty())
        .map(str::to_owned)
}

/// The worktree's branch on its own muted line under the title, so the row stays recognisable
/// among the project's own without taking the title's width.
///
/// CDXC:WorkMode 2026-11-25 DECISION:
/// User picked option D on the sidebar-rows page: "The worktree branch moves under the title (a
/// second line, muted, as in the mockup). The title is no longer squeezed by the branch on line 1."
/// The line sits under the title text like the links line (link_chips.rs) and comes before it; the
/// phone's SessionRow.tsx does the same. This supersedes the branch badge after the title (up to
/// 110px) of 2026-11-06.
///
/// A thread drawn under a coordinator of another project names that project on this line instead,
/// with a folder icon, then its worktree's branch when it has one (`thread_project_label`).
pub(crate) fn worktree_branch_line(
    session: &NativeSidebarSession,
    indent: f32,
    appearance: &SidebarAppearance,
) -> Option<AnyElement> {
    let branch = worktree_branch_label(session);
    let (icon, label) = match thread_project_label(session) {
        Some(project) => (
            "titlebar/folder.svg",
            match branch {
                Some(branch) => format!("{project} · {branch}"),
                None => project,
            },
        ),
        None => ("titlebar/git-branch.svg", branch?),
    };
    let scale = appearance.scale;
    Some(
        h_flex()
            .h(px(super::link_chips::LINK_LINE_HEIGHT * scale))
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            // Under the title: the row's indent, the 15px icon and the 6px gap after it.
            .pl(px((indent + 15.0 + 6.0) * scale))
            .pr(px(6.0 * scale))
            .gap(px(4.0 * scale))
            .child(div().flex_shrink_0().child(titlebar_svg_icon(
                icon,
                11.0 * scale,
                appearance.muted,
            )))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.5 * scale))
                    .text_color(appearance.muted)
                    .child(crate::app::screenshot_mode::masked_string(label)),
            )
            .into_any_element(),
    )
}

/// The "N older threads" row's height, unscaled and without the gap under it.
const OLDER_THREADS_ROW_HEIGHT: f32 = 24.0;

/// An expanded coordinator whose older threads wait behind its "N older threads" row.
#[derive(Clone, Debug)]
pub(crate) struct OlderThreadsRow {
    pub(crate) coordinator: String,
    /// On a Unified sidebar coordinator: the key its older threads are listed under (gx-core
    /// `unified_coordinator_key`), which the row's click toggles instead of the Project list's.
    pub(crate) unified_key: Option<String>,
    pub(crate) depth: f32,
    pub(crate) count: u64,
    pub(crate) shown: bool,
    /// The tree lines that run past the row, toward the coordinator's next sibling or an ancestor's.
    pub(crate) passing_lines: u64,
    /// How many of the `count` older threads are finished: when all are, the row reads "N finished
    /// threads" (gx-core `RowNesting::finished_threads`).
    pub(crate) finished: u64,
    /// The row says subworkers (gx-core `RowNesting::older_are_subworkers`).
    pub(crate) subworkers: bool,
}

impl OlderThreadsRow {
    /// Those of the coordinator a lane's header stands for (gx-core `sidebar_view/lanes.rs`), whose
    /// threads are drawn a level up.
    pub(super) fn of_lane_lead(lead: &ghostex_gx_core::SessionView) -> Option<Self> {
        let nesting = &lead.nesting;
        (nesting.older_threads > 0 && !nesting.collapsed).then(|| Self {
            coordinator: lead.row.sidebar_session_id.clone(),
            unified_key: None,
            depth: -1.0,
            count: u64::from(nesting.older_threads),
            shown: nesting.older_threads_shown,
            passing_lines: 0,
            finished: u64::from(nesting.finished_threads),
            subworkers: nesting.older_are_subworkers,
        })
    }
}

pub(super) fn older_threads_row(session: &NativeSidebarSession) -> Option<OlderThreadsRow> {
    let threads = session.details.get("coordinatorThreads")?;
    let number = |key: &str| threads.get(key).and_then(Value::as_u64).unwrap_or(0);
    let count = number("older");
    if count == 0 || threads.get("collapsed").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    Some(OlderThreadsRow {
        coordinator: session.session_id.clone(),
        unified_key: None,
        depth: thread_depth(session),
        count,
        shown: threads.get("olderShown").and_then(Value::as_bool) == Some(true),
        passing_lines: number("passingLinesBelow"),
        finished: number("finished"),
        subworkers: threads.get("olderAreSubworkers").and_then(Value::as_bool) == Some(true),
    })
}

impl GhostexGpuiApp {
    /// Rows with each expanded coordinator's "N older threads" row after the last row of its tree.
    pub(super) fn render_native_session_rows(
        &self,
        group: &NativeSidebarGroup,
        sessions: Vec<Arc<NativeSidebarSession>>,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let parts = super::section_rows::section_parts(sessions, self);
        self.render_native_section_parts(group, parts, appearance, cx)
    }

    pub(super) fn render_native_section_parts(
        &self,
        group: &NativeSidebarGroup,
        parts: Vec<SectionPart>,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let mut parts: Vec<AnyElement> = parts
            .into_iter()
            .map(|part| match part {
                SectionPart::Rows(run) => {
                    self.render_native_session_list(group, run, appearance, cx)
                }
                SectionPart::OlderThreads(row) => {
                    self.render_older_threads_row(row, appearance, cx)
                }
            })
            .collect();
        if parts.len() == 1 {
            return parts.remove(0);
        }
        v_flex()
            .w_full()
            .flex_shrink_0()
            .children(parts)
            .into_any_element()
    }

    /// What follows a coordinator's threads: the quiet row that lists its older threads, or tucks
    /// them away again.
    pub(crate) fn render_older_threads_row(
        &self,
        row: OlderThreadsRow,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        // CDXC:WorkMode 2026-11-20 SEE-ALSO: gx-core `is_finished_thread` (the user's decision, Q4286): the row names finished threads when they are all it holds.
        let finished = row.finished == row.count;
        // Plain texts, so each has its translation; a subworker waits here only once finished.
        let label = match (row.subworkers, row.shown, row.count, finished) {
            (true, true, _, _) => "Hide finished subworkers".to_string(),
            (true, false, 1, _) => "1 finished subworker".to_string(),
            (true, false, count, _) => format!("{count} finished subworkers"),
            (false, true, _, true) => "Hide finished threads".to_string(),
            (false, true, _, false) => "Hide older threads".to_string(),
            (false, false, 1, true) => "1 finished thread".to_string(),
            (false, false, count, true) => format!("{count} finished threads"),
            (false, false, 1, false) => "1 older thread".to_string(),
            (false, false, count, false) => format!("{count} older threads"),
        };
        let coordinator = row.coordinator.clone();
        let unified_key = row.unified_key.clone();
        let older = div()
            .id(gpui::SharedString::from(format!(
                "native-sidebar-older-threads-{}",
                row.coordinator
            )))
            .role(gpui::Role::Button)
            .aria_label(label.clone())
            .mx(px(super::session_list::SESSION_INSET_X * scale))
            .mb(px(super::session_list::SESSION_SPACING * scale))
            .h(px(OLDER_THREADS_ROW_HEIGHT * scale))
            // Lines up with the thread titles: a thread row's inset, its 15px icon and the 6px gap
            // after it (`render_native_sidebar_session`).
            .pl(px(
                (5.0 + (row.depth + 1.0) * THREAD_INDENT + 15.0 + 6.0) * scale
            ))
            .flex()
            .items_center()
            .rounded(px(super::appearance::SIDEBAR_ROW_RADIUS * scale))
            .text_size(px(11.5 * scale))
            .text_color(appearance.muted)
            .cursor_pointer()
            .hover(|style| style.bg(appearance.session_hover))
            .children(passing_lines(
                row.passing_lines,
                OLDER_THREADS_ROW_HEIGHT,
                scale,
            ))
            .child(label)
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                match &unified_key {
                    Some(key) => app.gx_store_toggle_unified_coordinator(key, true, cx),
                    None => app.dispatch_native_sidebar_ui(
                        json!({"type": "toggleCoordinatorOlder", "sessionId": coordinator}),
                        cx,
                    ),
                }
            }))
            .map(|older| {
                self.sidebar_focus_stop(
                    older,
                    format!("older-threads:{}", row.coordinator),
                    super::focus_order::SidebarStopPlace::List,
                    appearance,
                    cx,
                )
            })
            .into_any_element();
        older
    }
}

/// The dots a row with threads draws in place of its own (gx-core `RowNesting::team_status`): a
/// coordinator's red dot while a worker under it waits on the user alone, a lead's linked
/// sessions' stack with its own; `None` while there is none, so the row draws its own dot.
///
/// CDXC:Coordinators 2026-12-07 SEE-ALSO: the user's decision on gx-core `SessionRow::is_worker` ("pls show yellow (working) dot for the workers that are running here in the sidebar"): a worker's row draws only its own yellow working dot (sessions.rs `worker_working_dot`), its coordinator the dots above; the phone draws the coordinator's dots the same in apps/mobile/app/src/components/sessions/SessionRow.tsx but no worker dot yet.
pub(crate) fn folded_status_indicator(
    session: &NativeSidebarSession,
    scale: f32,
    ring: gpui::Hsla,
) -> Option<AnyElement> {
    let [working, attention, background_work, question, approval] = folded_status_flags(session)?;
    Some(super::status::folded_status_indicator(
        working,
        attention,
        background_work,
        question,
        approval,
        scale,
        ring,
    ))
}

/// Working, attention, background work, question and approval of [`folded_status_indicator`].
fn folded_status_flags(session: &NativeSidebarSession) -> Option<[bool; 5]> {
    // Folded or open, the same dots (gx-core `RowNesting::team_status`).
    let threads = session.details.get("coordinatorThreads")?;
    let status = threads
        .get("foldedStatus")
        .or_else(|| threads.get("teamStatus"))?;
    Some(
        [
            "working",
            "attention",
            "backgroundWork",
            "question",
            "approval",
        ]
        .map(|name| status.get(name).and_then(Value::as_bool) == Some(true)),
    )
}

/// What the dots of [`folded_status_indicator`] say. The row's own red dot is drawn without them, so
/// a red one here is somebody under it.
pub(crate) fn folded_status_words(session: &NativeSidebarSession) -> Option<String> {
    Some(team_status_words(
        folded_status_flags(session)?,
        is_coordinator(session),
        session.activity == "working",
    ))
}

/// What a row's team dots say: a coordinator's red one is a worker that waits on the user, and its
/// yellow one its workers', unless it works itself.
pub(crate) fn team_status_words(flags: [bool; 5], coordinator: bool, works_itself: bool) -> String {
    use super::status_tooltips::{DotMeaning, stack_words};
    stack_words(
        flags,
        if coordinator {
            DotMeaning::WorkerNeedsYou
        } else {
            DotMeaning::Approval
        },
        if coordinator && !works_itself {
            DotMeaning::WorkersWorking
        } else {
            DotMeaning::Working
        },
    )
}

/// Whether a coordinator's threads can be folded, and if so whether they are folded now.
pub(crate) fn coordinator_fold_state(session: &NativeSidebarSession) -> Option<bool> {
    let threads = session.details.get("coordinatorThreads")?;
    if threads.get("collapsible").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    Some(threads.get("collapsed").and_then(Value::as_bool) == Some(true))
}

/// Whether the focused session of this window is one of the coordinator's threads, at any depth,
/// open or folded (gx-core `RowNesting::holds_active_below`).
pub(crate) fn coordinator_holds_active_below(session: &NativeSidebarSession) -> bool {
    session
        .details
        .get("coordinatorThreads")
        .and_then(|threads| threads.get("activeBelow"))
        .and_then(Value::as_bool)
        == Some(true)
}

/// Whether folding this coordinator's threads must first make it the focused session: they are open,
/// and the focused session of this window is one of them (see `select_coordinator_before_fold`).
pub(crate) fn fold_takes_focus(session: &NativeSidebarSession) -> bool {
    coordinator_fold_state(session) == Some(false)
        && coordinator_holds_active_below(session)
        && !session.is_focused
}

impl crate::GhostexGpuiApp {
    /// Folding a coordinator's threads while the focused session is one of them makes the coordinator
    /// the focused session, as a click on its row does; unfolding, or folding with the focus
    /// elsewhere, changes nothing. Call it just before the fold toggle, when `fold_takes_focus`.
    ///
    /// CDXC:Coordinators 2026-11-19 DECISION:
    /// User: "when i select a worker thread under a certain coordinator then i collapse the coordinator sub threads in the sidebar then please switch to the coordinator thread". Only this window's focus moves; other windows keep their own.
    pub(crate) fn select_coordinator_before_fold(
        &mut self,
        session_id: &str,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.close_sidebar_extension_view(window, cx);
        self.note_row_click(session_id, false);
        self.dispatch_native_sidebar_ui(
            json!({"type": "selectSession", "sessionId": session_id, "mode": "focus"}),
            cx,
        );
        let _ = self.react_to_native_sidebar_session_click(session_id, cx);
        self.reveal_opened_session(session_id, cx);
    }
}

/// A folded coordinator that stands in for the focused thread it hides (gx-core
/// `RowNesting::contains_active_session`).
pub(crate) fn coordinator_holds_active(session: &NativeSidebarSession) -> bool {
    session
        .details
        .get("coordinatorThreads")
        .and_then(|threads| threads.get("containsActive"))
        .and_then(Value::as_bool)
        == Some(true)
}

/// On a Unified sidebar row with threads: the key its fold control toggles (gx-core
/// `unified_coordinator_key`, written by gx_store/unified_sidebar.rs).
pub(crate) fn unified_fold_key(session: &NativeSidebarSession) -> Option<&str> {
    session
        .details
        .get("coordinatorThreads")?
        .get("unifiedKey")?
        .as_str()
}

/// A Unified row with threads whose hat a pending delayed send or close-after-done owns
/// (`coordinator_fold_button` shows no chevron then): its crew count is the fold toggle instead.
pub(crate) fn unified_clock_owns_fold(session: &NativeSidebarSession) -> bool {
    let (delayed, closing) = super::decorations::session_clock_marks(session);
    (delayed || closing)
        && unified_fold_key(session).is_some()
        && coordinator_fold_state(session).is_some()
}

/// The hollow circle a collapsed section heading draws when the focused session is inside it; a
/// coordinator draws it in its crown's spot for a hidden focused thread.
pub(crate) fn contains_active_marker(appearance: &SidebarAppearance) -> AnyElement {
    let scale = appearance.scale;
    div()
        .size(px(9.0 * scale))
        .rounded_full()
        .border(px(1.5 * scale))
        .border_color(chrome_color(0xa3a3a3, 0x858585))
        .into_any_element()
}

/// The fold chevron a hovered coordinator card draws in the crown's spot: pointing right while the
/// threads are folded, down while they are open, like a project's.
///
/// CDXC:Coordinators 2026-10-06 DECISION:
/// User: "Please don't show the chevron here separately, this chevron needs to be shown instead of the coordinator icon when I hover on the coordinator card in the sidebar." The card has no chevron slot of its own; the crown's spot is the one hit area (`render_native_session_identity`) and shows this chevron while the card is hovered. This supersedes the separate chevron beside the crown that `render_coordinator_chevron` drew from 2026-09-30.
pub(crate) fn coordinator_fold_chevron(
    collapsed: bool,
    appearance: &SidebarAppearance,
) -> AnyElement {
    gpui::svg()
        .path(crate::app::consts::COMMAND_ICON_CHEVRON_RIGHT)
        .size(px(14.0 * appearance.scale))
        .text_color(appearance.muted)
        .with_transformation(gpui::Transformation::rotate(gpui::percentage(
            if collapsed { 0.0 } else { 0.25 },
        )))
        .into_any_element()
}
