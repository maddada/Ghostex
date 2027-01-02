//! A Unified sidebar card: the project and the status on top, the title, then the branch, the pull
//! request and the agent.

use crate::app::native_sidebar::project_tile::project_icon_element;
use crate::app::native_sidebar::sessions::name_with_id;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Hsla, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px, rgb,
};
use gpui_component::tooltip::ManagedTooltipExt as _;
use gpui_component::{ElementExt as _, h_flex};
use serde_json::{Value, json};

use ghostex_gx_core::SessionRow;
use ghostex_gx_core::unified_sidebar::{UnifiedBranchLine, UnifiedStatus};

use super::model::UnifiedCard;
use super::pinned_drag::{PINNED_TARGET, pinned_scope};
use crate::GhostexGpuiApp;
use crate::app::helpers::chrome_color;
use crate::app::native_sidebar::appearance::SidebarAppearance;
use crate::app::native_sidebar::drag::{SidebarDrag, SidebarDragPreview, SidebarDropTarget as _};
use crate::app::native_sidebar::drag_source::SidebarDragSource as _;
use crate::app::native_sidebar::drop_lines::LineRow;
use crate::app::native_sidebar::focus_order::SidebarStopPlace;
use crate::app::native_sidebar::row_drag::{RowDragIdentity, RowDragPreview};
use crate::app::native_sidebar::status::{self, FAILED_COLOR, QUESTION_COLOR, WORKING_COLOR};
use crate::app::native_sidebar::status_tooltips::{DotMeaning, activity_words, question_words};

pub(super) fn now_ms() -> i64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

/// `38s`, `4m 12s`, `1h 5m`: how long the agent has worked.
pub(super) fn elapsed_label(ms: i64) -> String {
    let seconds = (ms / 1000).max(0);
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m {}s", seconds / 60, seconds % 60),
        _ => format!("{}h {}m", seconds / 3600, (seconds % 3600) / 60),
    }
}

/// The icon and colour of a status word, in the classic row's status colours.
pub(super) fn status_look(
    status: UnifiedStatus,
    appearance: &SidebarAppearance,
) -> (&'static str, Hsla) {
    match status {
        UnifiedStatus::Approval => ("titlebar/alert-triangle.svg", rgb(FAILED_COLOR).into()),
        UnifiedStatus::Question => ("titlebar/help-circle.svg", rgb(QUESTION_COLOR).into()),
        UnifiedStatus::Failed => ("titlebar/alert-circle.svg", rgb(FAILED_COLOR).into()),
        UnifiedStatus::Working => ("titlebar/circle-dashed.svg", rgb(WORKING_COLOR).into()),
        UnifiedStatus::Waiting => ("titlebar/circle-dot.svg", appearance.muted),
        UnifiedStatus::Done => (
            "titlebar/circle-check.svg",
            chrome_color(0x95d7f6, 0x2f8fd0).into(),
        ),
    }
}

/// The status dot and, while the agent works, its timer. While the card's hover buttons show
/// (`beside_buttons`) only the dot stays.
///
/// CDXC:Sidebar 2026-10-30 DECISION:
/// User (Q786): a Unified card shows its status in Ghostex's status colours, with a live timer while the agent works.
///
/// CDXC:Sidebar 2026-11-04 DECISION:
/// User: "Please don't say Working or Question or Done for the threads in the sidebar, should just show the icon", and "we should make the indicator dots stay in 1 place please instead of moving around when the time keeps changing". The status word is gone; the dot sits on the card's right edge, where a Project sidebar row draws its dot, and the timer grows leftward from it, so the dot never moves as the seconds tick. The word stays the slot's accessible label.
pub(super) fn status_slot(
    app: &GhostexGpuiApp,
    card: &UnifiedCard,
    beside_buttons: bool,
    appearance: &SidebarAppearance,
    now: i64,
    cx: &gpui::App,
) -> Option<AnyElement> {
    let optimistic_pings = status::OptimisticSidebarPings::get(&card.session.session_id, cx);
    let status = match (card.status, optimistic_pings) {
        (Some(UnifiedStatus::Question), Some(0)) => {
            if card.row.model_selection_failed || card.row.program_status_failed || card.row.stuck {
                Some(UnifiedStatus::Failed)
            } else if card.row.activity == "working" {
                Some(UnifiedStatus::Working)
            } else if card.row.activity == "attention" {
                Some(UnifiedStatus::Done)
            } else if card.row.has_background_work {
                Some(UnifiedStatus::Waiting)
            } else {
                None
            }
        }
        (Some(UnifiedStatus::Approval), _) => Some(UnifiedStatus::Approval),
        (_, Some(count)) if count > 0 && !card.row.is_worker() && !card.row.muted => {
            Some(UnifiedStatus::Question)
        }
        (other, _) => other,
    }?;
    let scale = appearance.scale;
    let (_, color) = status_look(status, appearance);
    let timer = (status == UnifiedStatus::Working)
        .then(|| card.row.timing.working_started_ms)
        .flatten()
        .map(|started| elapsed_label(now - started));
    /*
    CDXC:Sidebar 2026-11-04 DECISION:
    User (Q1230): the Unified card shows the classic row's static status dots ("use the same icons we have for the non-unified sidebar pls"). The working icon used to spin, and each of its frames rebuilt and laid out the whole sidebar thirty times a second while any agent worked: most of the app's CPU in a profile (issues-1027/macos-perf). The live timer has its own once-a-second tick (list.rs).
    */
    let row = &card.row;
    let quota_badge = status::quota_countdown_badge(
        row.quota_resets_at.as_deref(),
        row.quota_wait_state.as_deref(),
        scale,
    );
    // Calm amber clock + countdown alone once the user clicked Wait / Wait for reset or Dismiss (red dot cleared).
    if status == UnifiedStatus::Waiting && row.quota_wait_state.as_deref() == Some("waiting") {
        if let Some(badge) = quota_badge {
            if beside_buttons {
                return None;
            }
            return Some(
                h_flex()
                    .id("unified-card-status")
                    .aria_label("Waiting for quota reset")
                    .flex_shrink_0()
                    .child(badge)
                    .into_any_element(),
            );
        }
    }
    let (dot, words) = match status {
        UnifiedStatus::Approval => (
            status::approval_indicator(scale),
            DotMeaning::Approval.words(),
        ),
        UnifiedStatus::Question => (
            status::question_indicator(
                &row.activity,
                scale,
                status::session_row_ring(appearance, false, false, None, false),
            ),
            question_words(&row.activity),
        ),
        _ => {
            let failed = row.model_selection_failed || row.program_status_failed || row.stuck;
            (
                status::activity_indicator(&row.activity, row.has_background_work, failed, scale)?,
                activity_words(
                    &row.activity,
                    row.attention_needs_input,
                    row.has_background_work,
                    failed,
                )?,
            )
        }
    };
    let glyph = app.dot_with_tooltip(
        format!("unified-card-dot-{}", card.session.session_id),
        dot,
        words,
        appearance,
        cx,
    );
    if beside_buttons {
        return Some(glyph);
    }
    Some(
        h_flex()
            .id("unified-card-status")
            .aria_label(status.label())
            .flex_shrink_0()
            .gap(px(4.0 * scale))
            .text_size(px(12.5 * scale))
            .text_color(color)
            .children(quota_badge.filter(|_| status == UnifiedStatus::Failed))
            .children(timer.map(|timer| div().opacity(0.85).child(timer)))
            .child(glyph)
            .into_any_element(),
    )
}

/// A card's padding, the gap between its lines and the lines' heights, before the zoom.
const CARD_PADDING_Y: f32 = 7.0;
const CARD_LINE_GAP: f32 = 3.0;
const CARD_PROJECT_LINE: f32 = 18.0;
/// The sidebar's text at GPUI's default line height, which is what the title line comes to.
const CARD_TITLE_LINE: f32 =
    crate::app::native_sidebar::appearance::SIDEBAR_TEXT_SIZE * std::f32::consts::GOLDEN_RATIO;
const CARD_META_LINE: f32 = 17.0;
/// The space under a card, before the next one.
const CARD_GAP: f32 = 2.0;

/// Whether project icons show, as the Project sidebar's headers follow it.
pub(super) fn show_project_icons(hud: &Value) -> bool {
    hud["settings"]["showProjectIcons"].as_bool() != Some(false)
}

/// Whether a card draws its last active time, as the Project sidebar's rows follow
/// `hideLastActiveTimeOnSessionCards` (native_sidebar/sessions.rs).
pub(super) fn show_last_active_time(hud: &Value) -> bool {
    hud["settings"]["hideLastActiveTimeOnSessionCards"].as_bool() != Some(true)
}

/// Without an age the ID takes the end of the row, not a gap before an empty label.
pub(super) fn card_age(
    card: &UnifiedCard,
    hud: &Value,
    now: i64,
    scale: f32,
    has_id: bool,
) -> Option<AnyElement> {
    let age = card
        .row
        .last_interaction_label(now.max(0) as u64)
        .filter(|_| show_last_active_time(hud))
        .unwrap_or_default();
    (!has_id || !age.is_empty()).then(|| {
        crate::app::native_sidebar::sessions::session_time_label(age, false, scale)
            .flex_shrink_0()
            .into_any_element()
    })
}

/*
CDXC:Sidebar 2026-12-10 DECISION:
Issue #1548 (W282): an opt-in One-line cards setting (`unifiedOneLineCards`, off by default) draws each Unified card as the Settings preview does: the agent icon, the title, then the computer icon, pull request and status or time on one line. The project and branch lines are left out (the card's tooltip still names both); the three-line card of CDXC:Sidebar 2026-11-05 stays the default.
*/
pub(super) fn one_line_cards(hud: &Value) -> bool {
    hud["settings"]["unifiedOneLineCards"].as_bool() == Some(true)
}

/// The project's icon, or its repository's first letter on a tile when it has none.
///
/// CDXC:Sidebar 2026-10-30 DECISION:
/// User: "please make sure we make the icons of projects show up in the unified sidebar". A card's tile is the icon the Project sidebar's project header shows (the one set for the project, else the one found in its folder), on every machine; a repository whose projects have one on any machine shows it on all its cards. The letter tile stays for a repository with no icon, and for every card while Show project icons is off.
pub(super) fn repo_tile(
    card: &UnifiedCard,
    appearance: &SidebarAppearance,
    show_icon: bool,
    dim: bool,
) -> AnyElement {
    let tile = project_icon_element(
        card.repo_icon.as_ref().filter(|_| show_icon),
        &card.repo_label,
        appearance.light,
        appearance.scale,
    );
    if dim {
        div().opacity(0.5).child(tile).into_any_element()
    } else {
        tile
    }
}

/// [`repo_tile`] beside the project's name: none at all while the open Space shows its first
/// project's icon. A slim shelf row has no name, so it keeps its tile.
pub(super) fn named_repo_tile(
    card: &UnifiedCard,
    appearance: &SidebarAppearance,
    hud: &Value,
) -> Option<AnyElement> {
    (!card.hide_project_icon).then(|| repo_tile(card, appearance, show_project_icons(hud), false))
}

/// Whether a card drags onto the Agents panes, as a Project sidebar row does: a session on this
/// computer or on a connected one (CDXC:RemoteMachines 2026-11-09 in native_sidebar/sessions.rs),
/// never a browser tab.
fn drags_to_panes(row: &SessionRow) -> bool {
    !row.is_browser && row.key.is_some()
}

/// Marks a card or a slim row as the open session: its fill, and an outline drawn over it.
///
/// CDXC:Sidebar 2026-10-30 DECISION:
/// User: "when unified sidebar is enabled, when i activate a session in the sidebar then we're kind of shifting the elements in that session card in the sidebar which is bad please don't do this. the contents of that session in the sidebar have to stay static". The active card used to take a real 1px border, which moved everything inside it by that pixel and made it 2px taller, so the cards below moved too. The outline is now the Project sidebar's own overlay (`session_outline`, CDXC:Sidebar 2026-10-25 in decorations.rs), which takes no layout space, so activating a session changes the fill, the outline and the title's brightness and moves nothing.
pub(super) fn mark_active<E: Styled + ParentElement>(row: E, fill: Hsla, outline: AnyElement) -> E {
    row.bg(fill).child(outline)
}

impl GhostexGpuiApp {
    /// The click, right-click, hover and drag a card and a slim row share with the classic row.
    pub(super) fn unified_row_interactions(
        &self,
        row: gpui::Stateful<gpui::Div>,
        card: &UnifiedCard,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        // Files from Finder dropped on a card or slim row open the chat with them attached
        // (native_sidebar/file_drop.rs).
        let row = self.sidebar_file_drop_target(row, &card.session, false, appearance.scale, cx);
        let session_id = card.session.session_id.clone();
        let stop_id = session_id.clone();
        /*
        CDXC:Sidebar 2026-11-05 DECISION:
        User: "please allow me to drag a session card to split like i can for project sidebar". A Unified card or slim row is the Project sidebar row's drag source (`SidebarDrag` of kind "session", drag_source.rs), so the Agents panes take it with the same split and centre zones, refusals and preview (session_pane_placement.rs). Like that row, only a session on this computer drags, and not while a menu is open; it fades while it is dragged. Only pinned cards reorder (pinned_drag.rs), so a release anywhere else in the sidebar does nothing; a plain click still opens the session, since a press only becomes a drag once the pointer moves.
        */
        // A pinned card also drags within its pinned cards (pinned_drag.rs), from any computer.
        let reorders =
            card.session.is_pinned && !card.row.is_browser && self.unified_pinned_reorder_on();
        let draggable = drags_to_panes(&card.row) || reorders;
        let dragged = draggable.then(|| SidebarDrag {
            kind: "session",
            preview: SidebarDragPreview::Row(RowDragPreview {
                identity: RowDragIdentity::Session {
                    session: card.session.clone(),
                },
                appearance: appearance.clone(),
                width: px(0.0),
                pointer_x: px(0.0),
                count: 0,
            }),
            id: session_id.clone(),
            title: card.session.title().to_owned(),
            scale: appearance.scale,
            refused: Default::default(),
            hint: Default::default(),
            // A local card kept the pinned drop it always had (`unified_pinned_drop_command` says
            // whether it takes it); a card of another computer that only drags to panes takes none.
            selection: Default::default(),
            panes_only: !reorders
                && !card
                    .row
                    .key
                    .as_ref()
                    .is_some_and(|key| key.machine.is_local()),
        });
        // The ring a reveal flashes once it has scrolled to the row, as a Project sidebar row
        // draws it (native_sidebar/sessions.rs).
        let flash = self
            .native_sidebar
            .reveal_flash
            .as_ref()
            .filter(|(id, _)| *id == session_id)
            .map(|(_, start)| *start);
        let row = row
            .when_some(flash, |row, start| {
                row.child(crate::app::native_sidebar::scroll::reveal_flash(
                    start,
                    appearance.scale,
                ))
            })
            .when(
                self.native_sidebar.is_dragging("session", &session_id),
                |row| row.opacity(0.2),
            )
            .when_some(
                dragged.filter(|_| self.native_sidebar.menu.is_none()),
                |row, dragged| row.sidebar_drag_source(dragged, cx),
            );
        let hover_id = session_id.clone();
        let menu = card
            .session
            .details
            .get("menu")
            .cloned()
            .unwrap_or(Value::Null);
        let scale = self
            .native_sidebar
            .snapshot
            .as_ref()
            .map(|snapshot| {
                snapshot.hud["agentManagerZoomPercent"]
                    .as_f64()
                    .unwrap_or(100.0) as f32
                    / 100.0
            })
            .unwrap_or(1.0);
        // The menu hangs below the card, as a Project sidebar row's does.
        let owner = crate::app::native_sidebar::menus::MenuOwner::default();
        let record_owner = crate::app::native_sidebar::menus::record_menu_owner(&owner);
        // A card waiting to be scrolled to (a new session in Drafts, gx_store/draft_arrivals.rs)
        // reports where it was drawn, as a Project sidebar row does.
        let reveal = self
            .native_sidebar
            .pending_reveal
            .as_ref()
            .is_some_and(|request| request.session_id == session_id);
        // Where the card was drawn, as a Project sidebar row records it: the links card opens
        // beside it and the hover strip's menus hang under it.
        let view = cx.entity().downgrade();
        let bounds_id = session_id.clone();
        // A card with links or merged worktrees opens the Project sidebar's floating links card on hover.
        let opens_links_card = self.session_opens_links_card(&card.session);
        row.on_prepaint(move |bounds, window, app| {
            record_owner(bounds, window, app);
            let Some(view) = view.upgrade() else {
                return;
            };
            view.update(app, |this, cx| {
                this.native_sidebar.hint_rows.note(&bounds_id, bounds);
                if this.native_sidebar.session_card_bounds.get(&bounds_id) != Some(&bounds) {
                    this.native_sidebar
                        .session_card_bounds
                        .insert(bounds_id.clone(), bounds);
                }
                if reveal {
                    this.reveal_native_session_bounds(&bounds_id, bounds, scale, window, cx)
                }
            });
        })
        .on_hover(cx.listener(move |app, hovered: &bool, _, cx| {
            let current = app.native_sidebar.hovered_session.as_deref() == Some(hover_id.as_str());
            if *hovered && !current {
                app.native_sidebar.hovered_session = Some(hover_id.clone());
                if opens_links_card {
                    app.open_session_links_card_after_delay(hover_id.clone(), cx);
                }
                cx.notify();
            } else if !*hovered && current {
                app.native_sidebar.hovered_session = None;
                cx.notify();
            }
        }))
        .on_click(
            cx.listener(move |app, event: &gpui::ClickEvent, window, cx| {
                cx.stop_propagation();
                let modifiers = event.modifiers();
                if modifiers.shift || modifiers.platform || modifiers.control {
                    return;
                }
                app.close_sidebar_extension_view(window, cx);
                app.note_row_click(&session_id, modifiers.alt);
                app.dispatch_native_sidebar_ui(
                    json!({"type": "selectSession", "sessionId": session_id, "mode": "focus"}),
                    cx,
                );
                let _ = app.react_to_native_sidebar_session_click(&session_id, cx);
                app.reveal_opened_session(&session_id, cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |_, event: &gpui::MouseDownEvent, window, cx| {
                cx.stop_propagation();
                Self::show_native_sidebar_context_menu(
                    &menu,
                    owner.get(),
                    event.position,
                    scale,
                    window,
                    cx,
                );
            }),
        )
        .map(|row| {
            self.sidebar_focus_stop(
                row,
                format!("unified-session:{stop_id}"),
                SidebarStopPlace::List,
                appearance,
                cx,
            )
        })
    }

    /// A card: two lines under a project header, three in the ungrouped list.
    ///
    /// CDXC:Sidebar 2026-10-30 DECISION:
    /// User (Q785, Q789): a Unified row is a three-line card. Line one names the project by its repository, with the status on the right; line two is the title; line three is the branch, the pull request and the agent. Hovering it shows its buttons (hover.rs), since 2027-01-02 left of the status dot.
    ///
    /// CDXC:Sidebar 2026-11-06 DECISION:
    /// User: "please move the name of the pc that has the session to be after the branch name in the 2nd row so it's 2 rows not 3 rows ... i really hate seeing 2 rows for some and 3 rows for some other sessions". The computer's name of a session on another computer no longer sits on a line of its own (or after the repository): it follows the branch on the branch line, "main · WN", on every card, with no branch ("No branch · WN", "Untracked · WN") and in the ungrouped list too. So under a project header every card is two lines and in the ungrouped list every card is three. When the line is tight the branch is cut first, so the name never disappears. It is the computer's short name (CDXC:RemoteMachines 2026-11-06 in gx-core machine_short_names.rs), with the full name in the card's tooltip.
    /// Since 2026-11-12 the name is the computer's icon, on every card while more than one computer is in the sidebar (CDXC:RemoteMachines 2026-11-12 in native_sidebar/computer_mark.rs).
    pub(in crate::app::native_sidebar) fn render_native_unified_card(
        &self,
        card: &UnifiedCard,
        hud: &Value,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let session = &card.session;
        let now = now_ms();
        let hovered = self.native_sidebar.hovered_session.as_deref() == Some(&session.session_id);
        let (focused, _) = self.gx_store_sidebar_row_focus(
            &session.session_id,
            false,
            session.is_focused,
            session.is_visible,
        );
        // A folded card stands in for the focused thread it hides (CDXC:Coordinators 2026-10-22 in
        // gx-core sidebar_view/view.rs): the active fill, and the hollow circle by its crew count.
        let focused = focused || card.crew.as_ref().is_some_and(|crew| crew.contains_active);
        let needs_you = matches!(
            card.status,
            Some(
                UnifiedStatus::Approval
                    | UnifiedStatus::Question
                    | UnifiedStatus::Done
                    | UnifiedStatus::Failed
            )
        );
        // A row that waits on nobody recedes, so the ones that need you stand out.
        let recede = !focused
            && !needs_you
            && matches!(
                card.status,
                None | Some(UnifiedStatus::Working | UnifiedStatus::Waiting)
            );
        // CDXC:Sidebar 2026-10-31 DECISION: User (Q849): under a project header a card drops its project line. With nothing left on that line, its status or time and its hover strip move up beside the title. (The computer's name moved to the branch line, CDXC:Sidebar 2026-11-06 above.)
        let project = crate::app::screenshot_mode::masked_string(card.repo_label.clone());
        let one_line = one_line_cards(hud);
        let title_line_only = card.in_group || one_line;
        // What is being done to the chat now takes the slot, also under the pointer that asked.
        let work = card.row.work_in_progress;
        // The strip of the Unified sidebar, or the status when the user turned every button off.
        let strip = (hovered && work.is_none())
            .then(|| self.render_unified_card_strip(card, appearance, cx))
            .flatten();
        let mut label = session.title().to_owned();
        let mut short_id = self.sidebar_short_id(
            &session.session_id,
            session.is_chief || strip.is_some(),
            &mut label,
            appearance,
        );
        let mut right = if let Some(work) = work {
            Some(
                crate::app::native_sidebar::sessions::session_time_label(
                    work.label(),
                    false,
                    scale,
                )
                .flex_shrink_0()
                .into_any_element(),
            )
        } else {
            let beside_buttons = strip.is_some();
            let dot = super::threads::folded_slot(self, card, beside_buttons, appearance, cx)
                .or_else(|| status_slot(self, card, beside_buttons, appearance, now, cx));
            match (strip, dot) {
                // The dot keeps its place at the card's edge, the buttons stand left of it
                // (CDXC:SessionStatus 2027-01-02 in native_sidebar/status_tooltips.rs).
                (Some(strip), Some(dot)) => Some(
                    h_flex()
                        .h_full()
                        .flex_shrink_0()
                        .gap(px(4.0 * scale))
                        .child(strip)
                        .child(dot)
                        .into_any_element(),
                ),
                (Some(strip), None) => Some(strip),
                (None, Some(dot)) => Some(dot),
                (None, None) => card_age(card, hud, now, scale, short_id.is_some()),
            }
        };
        let pull_request = card
            .row
            .work
            .as_ref()
            .filter(|_| {
                crate::app::native_sidebar::link_chips::session_links_visible(
                    card.row.is_coordinator,
                )
            })
            .and_then(|work| work.pull_request.as_ref())
            .filter(|pull_request| {
                self.native_session_links_display()
                    .shows_card_pull_request(&pull_request.state)
            });
        let pull_request_badge = || {
            pull_request.map(|pull_request| {
                let color: Hsla = match pull_request.state.as_str() {
                    "merged" => chrome_color(0xa371f7, 0x8250df).into(),
                    "closed" => rgb(FAILED_COLOR).into(),
                    "draft" => appearance.muted,
                    _ => chrome_color(0x3fb950, 0x1a7f37).into(),
                };
                let prefix = pull_request
                    .url
                    .as_deref()
                    .and_then(ghostex_gx_protocol::git_provider::detect_provider_from_pr_url)
                    .unwrap_or_default()
                    .terms()
                    .number_prefix;
                h_flex()
                    .flex_shrink_0()
                    .gap(px(2.0 * scale))
                    .text_size(px(12.5 * scale))
                    .text_color(color)
                    .child(
                        gpui::svg()
                            .path("titlebar/git-pull-request.svg")
                            .size(px(12.0 * scale))
                            .text_color(color),
                    )
                    .child(format!("{prefix}{}", pull_request.number))
            })
        };
        let computer_badge = || {
            self.session_computer_badge(
                session,
                appearance,
                !crate::app::native_sidebar::computer_mark::hide_computer_icon_until_hover(hud)
                    || hovered,
            )
        };
        /*
        CDXC:Sidebar 2026-11-04 DECISION:
        User: "for threads on madda folder which doesn't have github it just shows 2 rows (it shouldn't do this, should say something that indicates that it's without source control for that thread, with an icon there too to indicate this (no need for different color tho)". A card whose folder is in no git repository (gx-core unified_sidebar `no_source_control`) keeps its third line, reading "Untracked" (Q1239: "'No source control' is way too long man") beside a crossed-out branch, in the branch line's colour, so every card is the same height.
        */
        // CDXC:Sidebar 2026-11-05 DECISION: every card draws its third line, so every card is three
        // lines high (gx-core `unified_branch_line`): a branch it last showed, or a quiet "No
        // branch", stands in while its branch is not known.
        let (branch_icon, branch_text, placeholder) = match &card.branch_line {
            UnifiedBranchLine::Branch(branch) => ("titlebar/git-branch.svg", branch.clone(), false),
            UnifiedBranchLine::Untracked => (
                "titlebar/git-branch-deleted.svg",
                "Untracked".to_string(),
                false,
            ),
            UnifiedBranchLine::LastKnown(branch) => {
                ("titlebar/git-branch.svg", branch.clone(), true)
            }
            UnifiedBranchLine::Unknown => {
                ("titlebar/git-branch.svg", "No branch".to_string(), true)
            }
        };
        /*
        CDXC:Sidebar 2026-11-05 DECISION:
        User: "the dot that indicates working/status is shifted to the left a bit and not center aligned with the icon below it". The agent icon sits in the status dot's own slot (`status::STATUS_SLOT_WIDTH`, centred), so the card's right column has one fixed width and every dot, a question's overlapped pair included, is centred over the agent icon, whatever the timer to its left says. Since 2026-11-11 a coordinator card's hat sits at the card's start (CDXC:Sidebar 2026-11-11 in gx-core unified_sidebar/tree.rs), so its slot shows the agent's own logo, like every other card.
        */
        let coordinator = crate::app::native_sidebar::threads::is_coordinator(session);
        let from_ghostex_ai = crate::app::native_sidebar::gbots_rows::opened_by_ghostex_ai(session);
        // A GBot's own chat has no crown (icons.rs), and its agent's logo already ends the card, so
        // like a Lead it starts with the fold chevron while it has threads, else with its title.
        let plain_bot_chat =
            crate::app::native_sidebar::gbots_rows::is_gbots_chat(session) && !from_ghostex_ai;
        let crownless_fold = (!coordinator || plain_bot_chat)
            .then(|| crate::app::native_sidebar::threads::coordinator_fold_state(session))
            .flatten();
        let has_identity = (coordinator && !plain_bot_chat) || crownless_fold.is_some();
        let agent = || {
            div()
                .w(px(status::STATUS_SLOT_WIDTH * scale))
                .flex_shrink_0()
                .flex()
                .justify_center()
                .opacity(0.75)
                .child(if coordinator {
                    crate::app::native_sidebar::icons::session_agent_logo(session, hud, appearance)
                } else {
                    let icon = crate::app::native_sidebar::icons::session_icon(
                        session, hud, appearance, false, false,
                    );
                    // One with a mark before its title turns there.
                    match has_identity {
                        true => icon,
                        false => self.icon_or_waiting(session, icon, appearance),
                    }
                })
        };
        let title_color = if needs_you || focused {
            Hsla::from(chrome_color(0xd8d8d8, 0x292929))
        } else {
            appearance.foreground
        };
        let tooltip = [
            Some(session.title().to_owned()),
            Some(card.repo_label.clone()),
            self.session_computer_name(session)
                .map(|name| format!("On {name}")),
            card.row.menu_facts.branch.clone(),
            from_ghostex_ai.then(|| ghostex_i18n::tr("Opened by Ghostex AI").to_string()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n");
        let span = self.native_sidebar_tooltip_span(scale);
        let tooltips = hud["settings"]["showSidebarSessionTooltips"].as_bool() != Some(false)
            && self.native_sidebar.pointer_inside
            && self.native_sidebar.menu.is_none();
        let pin = || {
            gpui::svg()
                .path("titlebar/pin-filled.svg")
                .size(px(13.0 * scale))
                .flex_shrink_0()
                .text_color(appearance.muted)
        };
        let card_row = div()
            .id(format!("native-unified-card-{}", session.session_id))
            .role(gpui::Role::TreeItem)
            .aria_label(label)
            .aria_selected(focused)
            .w_full()
            .flex()
            .flex_col()
            .gap(px(CARD_LINE_GAP * scale))
            .px(px(8.0 * scale))
            .py(px(CARD_PADDING_Y * scale))
            .rounded(px(5.0 * scale))
            .relative()
            .cursor_default()
            .when(!focused, |row| {
                row.hover(|row| row.bg(appearance.session_hover))
            })
            .when(!title_line_only, |column| {
                column.child(
                    h_flex()
                        .h(px(CARD_PROJECT_LINE * scale))
                        .gap(px(6.0 * scale))
                        .when(!card.in_group, |line| {
                            line.children(named_repo_tile(card, appearance, hud))
                        })
                        // CDXC:Sidebar 2026-10-30 DECISION:
                        // User: "make the pin icon not look like this, it should be the other pin icon we're using in the app already". A pinned card shows the filled pin the sidebar's Links list and account usage button use for something pinned (`pin-filled.svg`), at their 13px, not the `pin.svg` outline the user turned down before.
                        .when(session.is_pinned, |line| line.child(pin()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.5 * scale))
                                .font_weight(gpui::FontWeight::NORMAL)
                                .text_color(appearance.muted)
                                .child(project)
                                .map(|name| name_with_id(name, short_id.take(), px(6.0 * scale))),
                        )
                        .children(right.take()),
                )
            })
            .child(
                h_flex()
                    .h(px(CARD_TITLE_LINE * scale))
                    .gap(px(6.0 * scale))
                    // The Project sidebar's hat for coordinators (turns into the fold chevron on
                    // hover), or the fold chevron for a Lead or a GBot's own chat (no crown, and no
                    // duplicate agent icon on multi-line cards).
                    .when(has_identity, |line| {
                        let base_icon =
                            if let Some(collapsed) = crownless_fold.filter(|_| !one_line) {
                                crate::app::native_sidebar::threads::coordinator_fold_chevron(
                                    collapsed, appearance,
                                )
                            } else {
                                crate::app::native_sidebar::icons::session_icon(
                                    session, hud, appearance, false, hovered,
                                )
                            };
                        line.child(self.render_native_session_identity(
                            session, base_icon, hovered, appearance, cx,
                        ))
                    })
                    // A one-line card's agent icon leads its title, as the Settings preview draws it.
                    .when(one_line && !has_identity, |line| {
                        let icon = crate::app::native_sidebar::icons::session_icon(
                            session, hud, appearance, false, hovered,
                        );
                        let icon = self.icon_or_waiting(session, icon, appearance);
                        line.child(div().flex_shrink_0().opacity(0.75).child(icon))
                    })
                    .when(title_line_only && session.is_pinned, |line| {
                        line.child(pin())
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(title_color)
                            // CDXC:Sidebar 2026-10-30 DECISION:
                            // User: "let's please not change the weight of any of the text when i change the currently active session card". Every line keeps the sidebar's own weight whether the card is active, needs you or neither (opening a Done card also clears its Done), so nothing reflows when the selection moves; the active card shows by its background, outline and brighter title, as a Project sidebar row does.
                            .when(recede, |title| title.opacity(0.75))
                            // Bold coordinator title (off by default; CDXC:Coordinators 2026-11-15
                            // in native_sidebar/sessions.rs).
                            .when(
                                coordinator
                                    && hud["settings"]["sessionsBoldCoordinatorTitle"].as_bool()
                                        == Some(true),
                                |title| title.font_weight(gpui::FontWeight::SEMIBOLD),
                            )
                            .child(crate::app::screenshot_mode::masked_string(session.title()))
                            .map(|name| name_with_id(name, short_id.take(), px(6.0 * scale))),
                    )
                    // What the card holds: its crew count (CDXC:Coordinators 2026-11-11 in
                    // native_sidebar/threads.rs).
                    .children(self.render_unified_crew_count(session, appearance, cx))
                    .when(one_line, |line| {
                        line.children(computer_badge())
                            .children(pull_request_badge())
                    })
                    .children(right.take()),
            )
            .when(!one_line, |column| {
                column.child(
                    h_flex()
                        .h(px(CARD_META_LINE * scale))
                        .gap(px(5.0 * scale))
                        .text_size(px(12.5 * scale))
                        .font_weight(gpui::FontWeight::NORMAL)
                        .text_color(appearance.muted)
                        .child(
                            h_flex()
                                .min_w_0()
                                .flex_shrink(1.0)
                                .gap(px(4.0 * scale))
                                .when(placeholder, |line| line.opacity(0.6))
                                .child(
                                    gpui::svg()
                                        .path(branch_icon)
                                        .size(px(12.0 * scale))
                                        .flex_shrink_0()
                                        .text_color(appearance.muted),
                                )
                                .child(div().min_w_0().truncate().child(
                                    crate::app::screenshot_mode::masked_string(branch_text),
                                )),
                        )
                        // Its computer's icon while more than one computer is in the sidebar
                        // (native_sidebar/computer_mark.rs); the card's tooltip names it.
                        .children(computer_badge())
                        // The pull request and the agent stay on the right edge.
                        .child(div().flex_1())
                        .children(pull_request_badge())
                        .child(agent()),
                )
            })
            // The line a pinned drag draws where this card would take it (pinned_drag.rs).
            .when(cx.has_active_drag(), |row| {
                let card = LineRow::UnifiedCard(session.session_id.clone());
                row.child(self.native_sidebar.drop_lines.note(card, scale, 0.0, 0.0))
            })
            .when(focused, |row| {
                mark_active(
                    row,
                    appearance.session_selected,
                    crate::app::native_sidebar::decorations::session_outline(appearance),
                )
            });
        let card_row = self.unified_row_interactions(card_row, card, appearance, cx);
        let card_row = if session.is_pinned && self.unified_pinned_reorder_on() {
            card_row.sidebar_drop_target(
                PINNED_TARGET,
                session.session_id.clone(),
                Some(pinned_scope(card)),
                cx,
            )
        } else {
            card_row
        };
        /*
        CDXC:Sidebar 2026-11-06 WHY:
        A Discord tester: the hover buttons stayed on the first card hovered and did not follow the pointer to the next card until it left the sidebar. The managed tooltip attaches its own `on_hover`, and a GPUI element keeps only one hover listener, so on the card itself it replaced the card's hover tracking (`unified_row_interactions`) as soon as tooltips came on with the pointer inside. The tooltip sits on a wrapper of the card's exact size, so both listeners run.
        */
        // The first thread's tree line rises to the hat on the title line, whatever is above it.
        let hat = crate::app::native_sidebar::threads::TreeAnchor {
            icon_to_top: CARD_TITLE_LINE / 2.0
                + if one_line {
                    0.0
                } else {
                    CARD_LINE_GAP + CARD_META_LINE
                }
                + CARD_PADDING_Y,
        };
        let threads = self.render_unified_thread_lines(card, hat, hud, appearance, cx);
        div()
            .w_full()
            .pb(px(CARD_GAP * scale))
            .px(px(3.0 * scale))
            .child(if tooltips {
                div()
                    .id(format!(
                        "native-unified-card-tooltip-{}",
                        session.session_id
                    ))
                    .w_full()
                    .child(card_row)
                    .managed_discrete_tooltip_with_placement(
                        span.placement(),
                        appearance.tooltip_delay,
                        move |window, cx| {
                            crate::app::native_sidebar::tooltips::sidebar_tooltip(
                                tooltip.clone(),
                                span,
                                scale,
                                window,
                                cx,
                            )
                        },
                    )
                    .into_any_element()
            } else {
                card_row.into_any_element()
            })
            .children(threads)
            .into_any_element()
    }

    fn unified_lines_height(&self, card: &UnifiedCard) -> f32 {
        use crate::app::native_sidebar::session_list::{
            SESSION_HEIGHT, SESSION_SPACING, session_card_height,
        };
        let mut h = 0.0f32;
        for line in &card.lines {
            h += match line {
                super::model::UnifiedCardLine::Thread { card: thread, .. } => {
                    session_card_height(
                        &thread.session,
                        self.native_session_extra_lines(&thread.session),
                    ) + SESSION_SPACING
                }
                super::model::UnifiedCardLine::Older(_) => SESSION_HEIGHT + SESSION_SPACING,
            };
        }
        h
    }

    fn unified_card_height(&self, card: &UnifiedCard, one_line: bool) -> f32 {
        let mut h = 2.0 * CARD_PADDING_Y + CARD_TITLE_LINE + CARD_GAP;
        if !one_line {
            h += CARD_LINE_GAP + CARD_META_LINE;
            if !card.in_group {
                h += CARD_PROJECT_LINE + CARD_LINE_GAP;
            }
        }
        h + self.unified_lines_height(card)
    }

    fn unified_slim_row_height(&self, card: &UnifiedCard) -> f32 {
        35.0 + self.unified_lines_height(card)
    }

    /// Viewport-virtualized list of Unified cards (or slim shelf rows), matching the Project
    /// sidebar's `render_native_session_list` (`session_list.rs`) so offscreen cards are not built,
    /// laid out or prepainted on every scroll or 1-second timer tick.
    pub(super) fn render_native_unified_card_list(
        &self,
        cards: &std::sync::Arc<Vec<UnifiedCard>>,
        slim_shelf: Option<ghostex_gx_core::unified_sidebar::UnifiedShelf>,
        hud: &Value,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        if cards.is_empty() {
            return div().into_any_element();
        }
        if cards.len() <= 10 {
            let mut col = gpui_component::v_flex().w_full();
            for card in cards.iter() {
                col = col.child(match slim_shelf {
                    Some(shelf) => {
                        self.render_native_unified_slim_row(card, shelf, hud, appearance, cx)
                    }
                    None => self.render_native_unified_card(card, hud, appearance, cx),
                });
            }
            return col.into_any_element();
        }
        let scale = appearance.scale;
        let cards_rc = cards.clone();
        let one_line = one_line_cards(hud);
        let heights: std::rc::Rc<[f32]> = cards_rc
            .iter()
            .map(|card| match slim_shelf {
                Some(_) => self.unified_slim_row_height(card),
                None => self.unified_card_height(card, one_line),
            })
            .collect();
        let mut tops = Vec::with_capacity(cards_rc.len() + 1);
        let mut y = 0.0f32;
        for h in heights.iter() {
            tops.push(y);
            y += *h;
        }
        tops.push(y);
        let tops: std::rc::Rc<[f32]> = tops.into();
        let total_height = px(y * scale);
        let appearance = appearance.clone();
        let snapshot = self.native_sidebar.snapshot.clone();
        let view = cx.entity();
        gpui::canvas(
            move |bounds, window, cx| {
                let mask = window.content_mask().bounds.intersect(&bounds);
                let mut built: Vec<(usize, AnyElement)> = view.update(cx, |app, cx| {
                    let Some(snapshot) = snapshot.as_deref() else {
                        return Vec::new();
                    };
                    let hud = &snapshot.hud;
                    if let Some(request) = &app.native_sidebar.pending_reveal
                        && let Some(index) = cards_rc
                            .iter()
                            .position(|card| card.session.session_id == request.session_id)
                    {
                        let id = request.session_id.clone();
                        app.reveal_native_session_bounds(
                            &id,
                            gpui::Bounds::new(
                                bounds.origin + gpui::point(px(0.0), px(tops[index] * scale)),
                                gpui::size(bounds.size.width, px(heights[index] * scale)),
                            ),
                            scale,
                            window,
                            cx,
                        );
                    }
                    let range = if mask.size.width <= px(0.0) || mask.size.height <= px(0.0) {
                        0..0
                    } else {
                        let mask_top = f32::from(mask.top() - bounds.top()) / scale;
                        let mask_bottom = f32::from(mask.bottom() - bounds.top()) / scale;
                        let row_tops = &tops[..cards_rc.len()];
                        let first = row_tops
                            .partition_point(|top| *top <= mask_top)
                            .saturating_sub(1);
                        let end = row_tops.partition_point(|top| *top < mask_bottom);
                        first..end
                    };
                    let mut out = Vec::with_capacity(range.len());
                    for index in range {
                        let elem = match slim_shelf {
                            Some(shelf) => app.render_native_unified_slim_row(
                                &cards_rc[index],
                                shelf,
                                hud,
                                &appearance,
                                cx,
                            ),
                            None => app.render_native_unified_card(
                                &cards_rc[index],
                                hud,
                                &appearance,
                                cx,
                            ),
                        };
                        out.push((index, elem));
                    }
                    out
                });
                for (index, row) in &mut built {
                    row.layout_as_root(
                        gpui::size(
                            gpui::AvailableSpace::Definite(bounds.size.width),
                            gpui::AvailableSpace::Definite(px(heights[*index] * scale)),
                        ),
                        window,
                        cx,
                    );
                    row.prepaint_at(
                        bounds.origin + gpui::point(px(0.0), px(tops[*index] * scale)),
                        window,
                        cx,
                    );
                }
                built
            },
            |_, rows, window, cx| {
                for (_, mut row) in rows {
                    row.paint(window, cx);
                }
            },
        )
        .w_full()
        .h(total_height)
        .flex_shrink_0()
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A row's frame, as the card and the slim row start theirs.
    fn frame() -> gpui::Div {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .px(px(8.0))
            .py(px(7.0))
            .rounded(px(5.0))
            .relative()
    }

    #[test]
    fn a_session_on_any_computer_drags_onto_the_panes() {
        use ghostex_gx_core::{MachineId, SessionKey};
        let row = |key: Option<SessionKey>, is_browser: bool| SessionRow {
            key,
            is_browser,
            ..SessionRow::default()
        };
        assert!(drags_to_panes(&row(
            Some(SessionKey::local("p", "s")),
            false
        )));
        let mut remote = SessionKey::local("p", "s");
        remote.machine = MachineId::Remote("remote-ab12".to_string());
        assert!(drags_to_panes(&row(Some(remote), false)));
        assert!(!drags_to_panes(&row(None, true)));
        assert!(!drags_to_panes(&row(
            Some(SessionKey::local("p", "s")),
            true
        )));
    }

    #[test]
    fn opening_a_session_changes_its_rows_fill_and_no_layout() {
        let mut inactive = frame();
        let mut active = mark_active(
            frame(),
            rgb(0x333333).into(),
            div().absolute().inset_0().into_any_element(),
        );
        assert!(active.style().background.is_some());
        active.style().background = None;
        assert_eq!(inactive.style(), active.style());
    }
}
