use super::drag::SidebarDrag;
use super::drag::SidebarDropTarget;
use super::drag_source::SidebarDragSource;
use super::drop_lines::LineRow;
use super::session_list::{SESSION_HEIGHT, SESSION_INSET_X, SESSION_SPACING, session_card_height};
use super::status_tooltips::DotMeaning;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::h_flex;
use gpui_component::tooltip::ManagedTooltipExt as _;
use serde_json::{Value, json};

use super::{
    appearance::SidebarAppearance,
    model::{NativeSidebarGroup, NativeSidebarSession},
};
use crate::GhostexGpuiApp;
use crate::app::helpers::*;

/// Which list draws a session row (`render_native_sidebar_session`).
///
/// CDXC:Sidebar 2026-11-11 WHY: a Unified card's threads are drawn with the Project list's row, but the Unified sidebar reorders only pinned cards (CDXC:Sidebar 2026-11-05 in unified/cards.rs), so a thread row there takes no session drop (`moveSession` would change project groups behind the user's back) and its own drag only splits the Agents panes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionRowPlace {
    ProjectList,
    UnifiedThread,
}

/// The name reserves the full first line so a wrapped ID cannot cover the controls, even with an empty title.
pub(crate) fn name_with_id(
    name: impl IntoElement,
    id: Option<gpui::Div>,
    gap: gpui::Pixels,
) -> AnyElement {
    let Some(id) = id else {
        return name.into_any_element();
    };
    let slot = h_flex().flex_1().min_w_0().h_full().child(name);
    h_flex()
        .flex_1()
        .flex_basis(px(0.0))
        .min_w_0()
        .h_full()
        .flex_wrap()
        .content_start()
        .overflow_hidden()
        .gap(gap)
        .child(slot)
        .child(id)
        .into_any_element()
}

impl GhostexGpuiApp {
    /// CDXC:Sessions 2026-12-29 WHY:
    /// Spelling the ID first would break up the value that Broadcast mode needs to mask.
    pub(crate) fn sidebar_short_id(
        &self,
        row_id: &str,
        hidden: bool,
        label: &mut String,
        appearance: &SidebarAppearance,
    ) -> Option<gpui::Div> {
        let settings = &self.gx_store.sidebar_list.last_inputs.settings;
        if hidden || !settings.show_short_session_ids {
            return None;
        }
        let key = ghostex_gx_core::SessionKey::parse_sidebar_session_id(row_id)?;
        let id = key.short_id()?;
        let text = crate::app::screenshot_mode::mask_for_screen(id);
        label.push(',');
        if text == id {
            for ch in text.chars() {
                label.push(' ');
                label.push(ch);
            }
        } else {
            label.push(' ');
            label.push_str(&text);
        }
        let scale = appearance.scale;
        Some(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .h(px(17.0 * scale))
                .px(px(4.0 * scale))
                .rounded(px(super::appearance::SIDEBAR_ROW_RADIUS * scale))
                .border_1()
                .border_color(appearance.muted.opacity(0.35))
                .text_size(px(11.0 * scale))
                .text_color(appearance.muted)
                .child(text.into_owned()),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_native_sidebar_session(
        &self,
        group: &NativeSidebarGroup,
        session: &std::sync::Arc<NativeSidebarSession>,
        // Where the icon sits that a thread's tree line rises to (the row above's, or a Unified
        // card's hat).
        anchor: super::threads::TreeAnchor,
        // Which list draws the row: only the Project list moves a session by dropping onto it.
        place: SessionRowPlace,
        hud: &Value,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let view = cx.entity().clone();
        // CDXC:SessionSleep 2026-10-25 WHY: a flash stays in the map until another session completes, and its last opacity (1.0) is set after the Dim sleeping sessions fade, so a session that finished a turn and then slept stayed bright; only a running flash counts. The clock is read once, so a frame that draws the flash also asks for the next one, and the flash always ends on a frame drawn without it.
        // CDXC:Sidebar 2026-11-09 WHY: the flash advances on the shared thirty-frames-per-second indicator clock (helpers/indicator_animation.rs) and notifies only the sidebar view that draws it. It asked for every display frame (120 a second on ProMotion) and notified the whole app for its 3 s, so with many agents finishing turns the window redrew at the display rate much of the time; measured in the GPUI web build with a flash running, 60 draws and 155 to 170ms of main thread a second became 30 draws and about 90ms.
        let completion = self
            .native_sidebar
            .completion_flashes
            .get(&session.session_id)
            .map(|start| start.elapsed())
            .filter(|elapsed| elapsed.as_secs_f32() < 3.0)
            .map(super::status::completion_opacity);
        let reveal_id = session.session_id.clone();
        let session_id = session.session_id.clone();
        let group_id = group.group_id.clone();
        let drag_id = session_id.clone();
        let drag_group_id = group_id.clone();
        // Every local row drags: a drop on an Agents pane splits it (session_pane_placement.rs),
        // and the reorder drop line still shows only when the sort mode allows a reorder.
        // CDXC:Sidebar 2026-11-13 WHY:
        // User, of a project whose sessions run on another computer: "I can't drag to move a session between different sections for this project (can't reorder pinned sessions too)". Another machine's session (its project's own group, or a row of a merged project, `machineName`) takes the sidebar drops its own machine can perform: moving between Pinned, Sessions and Parked (pin and park calls go to that machine) and a place among the Pinned rows (`sidebarOrder`, gx-core sidebar_drag/session_drop.rs). Where it stands in the list (with another project, or on a line of its own) is this app's to keep, so it goes there too (session_place.rs). Every other drop of it is refused by the store's plan (a remote row is never moved into another session group, sidebar_drag/session_move.rs and session_handoff.rs), so it draws no line there.
        let unified = place != SessionRowPlace::ProjectList;
        let out_of_reach = group.is_out_of_reach(session);
        let reorders =
            place != SessionRowPlace::UnifiedThread && !session.is_browser() && !out_of_reach;
        // CDXC:RemoteMachines 2026-11-09 DECISION:
        // User: "i can't drag sessions from the sidebar onto the main work area to split it if they are remote machine projects pls fix". A session of another machine's project (its own group, as the Separate-by-machine tabs draw it, or a merged project's row) drags onto the Agents panes like a local one, pinned or not, coordinator or plain session; the sidebar still takes no drop of a row that `reorders` refuses, so it moves nowhere in this computer's list.
        let can_drag = !session.is_browser() && !out_of_reach;
        let selection = match reorders {
            true => self.native_sidebar_drag_selection(session),
            false => Default::default(),
        };
        // Several go under the name of the first, with how many they are.
        let first = selection.first().and_then(|id| {
            let mut groups = self.native_sidebar.listed()?.groups.iter();
            groups.find_map(|group| {
                let mut sessions = group.sessions.iter();
                sessions.find(|session| session.session_id == *id).cloned()
            })
        });
        let first = first.unwrap_or_else(|| session.clone());
        let dragged = SidebarDrag {
            kind: "session",
            preview: super::drag::SidebarDragPreview::Row(super::row_drag::RowDragPreview {
                identity: super::row_drag::RowDragIdentity::Session {
                    session: first.clone(),
                },
                count: selection.len(),
                appearance: appearance.clone(),
                width: px(0.0),
                pointer_x: px(0.0),
            }),
            id: session_id.clone(),
            title: first.title().to_owned(),
            selection,
            scale: appearance.scale,
            refused: Default::default(),
            hint: Default::default(),
            panes_only: !reorders,
        };
        let selected = session
            .details
            .get("isMultiSelected")
            .and_then(Value::as_bool)
            == Some(true);
        let scale = appearance.scale;
        let card_height = session_card_height(session, self.native_session_extra_lines(session));
        // Main Hub's per-computer fold (gx-core `MachineFold`, CDXC:Chief 2026-11-24): this
        // computer's Ask Ghostex AI / Autopilot supervisor row carries a neutral `+N` chip, and
        // unfolded other-computer rows sit indented underneath showing their computer icon & name.
        let machine_fold = session.details.get("machineFold");
        let machine_fold_lead = machine_fold
            .filter(|fold| fold.get("role").and_then(Value::as_str) == Some("lead"))
            .and_then(|fold| {
                Some((
                    fold.get("key")?.as_str()?.to_owned(),
                    fold.get("count")?.as_u64()?,
                    fold.get("expanded").and_then(Value::as_bool) == Some(true),
                    fold.get("containsActive").and_then(Value::as_bool) == Some(true),
                ))
            });
        let machine_fold_child = machine_fold
            .filter(|fold| fold.get("role").and_then(Value::as_str) == Some("child"))
            .and_then(|fold| {
                Some((
                    fold.get("machineLabel")?.as_str()?.to_owned(),
                    fold.get("machineId")?.as_str()?.to_owned(),
                ))
            });
        // The row's left padding before its icon: the card inset plus its depth in a coordinator's
        // tree (plus one level for an unfolded other-computer row under Main Hub's lead row).
        let indent = 5.0
            + (super::threads::thread_depth(session)
                + if machine_fold_child.is_some() {
                    1.0
                } else {
                    0.0
                })
                * super::threads::THREAD_INDENT;
        let hovered = self.native_sidebar.hovered_session.as_deref() == Some(&session_id);
        // CDXC:Sessions 2026-10-28 DECISION: User: "if i disable all buttons for the session card in the sidebar please let the sidebar sessions not change when i hover over one of them". `hovered` alone still draws the row's hover fill; everything hover swaps (time, badges, icon, dimming, the button strip) follows `buttons_shown`, which is false when the strip has no button. The status dots stay (CDXC:SessionStatus 2027-01-02 in status_tooltips.rs).
        // A Unified thread's strip opens and closes with every Unified card's (`unifiedHoverExpand`,
        // CDXC:Sidebar 2026-10-31 in unified/hover.rs), not with the hidden Project group's.
        let (strip_expanded, strip_toggle) = match place {
            SessionRowPlace::ProjectList => (
                group.hover_actions_expanded,
                json!({"type": "toggleHoverActions", "groupId": group.storage_id}),
            ),
            SessionRowPlace::UnifiedThread => (
                self.gx_store.unified_sidebar.saved.strip_expanded,
                json!({"type": "unifiedHoverExpand"}),
            ),
        };
        // What is being done to it now, said where its time is, also under the pointer that asked.
        let work_label = session
            .details
            .get("workLabel")
            .and_then(Value::as_str)
            .map(str::to_string);
        let buttons_shown = hovered
            && work_label.is_none()
            && !super::hover_actions::session_hover_items(session, strip_expanded).is_empty();
        // CDXC:Sidebar 2026-09-19 WHY: sidebar clicks and tab selections must show in the same frame (user decision in gx_store/local_focus.rs). The focused and visible fills of a local session row read the Rust store, which a selection changes in the same frame; the snapshot's flags arrive a sidebar projection later. This supersedes the click-only `optimistic_focus` mark and its 1.5 second timeout of earlier the same day.
        let (focused, visible) = self.gx_store_sidebar_row_focus(
            &session_id,
            session.is_browser(),
            session.is_focused,
            session.is_visible,
        );
        // A folded coordinator (or folded Main Hub per-computer lead) carries the active fill for
        // the focused row it hides.
        let highlighted = focused
            || super::threads::coordinator_holds_active(session)
            || machine_fold_lead
                .as_ref()
                .is_some_and(|(_, _, _, contains_active)| *contains_active);
        let open_behind = !highlighted && self.sidebar_row_open(session);
        let stale = out_of_reach && !session.is_browser();
        // A coordinator's thread drawn here from another computer (`computerName`, threads.rs).
        let borrowed_thread = session.details.get("computerName").is_some();
        let sleeping = session.lifecycle_state.as_deref() == Some("sleeping");
        // CDXC:SessionSleep 2026-09-29 DECISION: User (issue 177): by default a sleeping row dims only its last-active time; Advanced > Dim sleeping sessions fades the whole row, and hovering it brings the row back to full strength so its hover buttons stay readable.
        let dim_sleeping = sleeping
            && !buttons_shown
            && hud["settings"]["dimSleepingSessions"].as_bool() == Some(true);
        // Each computer's named Autopilot supervisor row draws that computer's icon (CDXC:Chief
        // 2026-11-29 at gx-core `order_home_machine_rows`). Ghostex AI's one row has its own flower
        // (CDXC:Chief 2026-12-28 at gx-core `one_ghostex_ai_row`).
        let chief_machine =
            (machine_fold_child.is_none() && session.named_by_computer).then(|| {
                ghostex_gx_core::SessionKey::parse_sidebar_session_id(&session_id)
                    .and_then(|key| key.machine.remote_id().map(str::to_string))
                    .unwrap_or_else(|| ghostex_gx_core::LOCAL_MACHINE_ID.to_string())
            });
        let icon_machine = machine_fold_child
            .as_ref()
            .map(|(_, machine_id)| machine_id.clone())
            .or(chief_machine);
        let icon = if let Some(ref machine_id) = icon_machine {
            let icon = self
                .sidebar_machine_icon_asset(machine_id)
                .unwrap_or(crate::app::window::native_modal_kit::ComputerGlyph::PLAIN);
            let color = if super::computer_mark::computer_offline(session) {
                gpui::rgb(0xff9494).into()
            } else {
                appearance.muted
            };
            icon.element(13.0 * scale, scale, color)
        } else if session.is_chief {
            super::chief_row_view::flower(16.0 * scale, appearance.muted).into_any_element()
        } else {
            super::icons::session_icon(session, hud, appearance, buttons_shown, hovered)
        };
        let clock_fold = super::threads::unified_clock_owns_fold(session);
        let double_click_rename = hud["settings"]["renameSessionOnDoubleClick"].as_bool()
            == Some(true)
            && !session.is_browser();
        let context_id = session_id.clone();
        let close_id = session_id.clone();
        let context_session = session.clone();
        let tooltip_span = self
            .native_sidebar
            .session_card_bounds
            .get(&session_id)
            .map(|card| super::tooltips::SidebarTooltipSpan {
                left: card.left().as_f32(),
                right: card.right().as_f32(),
            })
            .unwrap_or_else(|| self.native_sidebar_tooltip_span(scale));
        // CDXC:Tooltips 2026-09-12 DECISION: User: session-card title tooltips must always show on hover, even when the session name is short and the visible title is not truncated.
        let tooltip = session
            .details
            .get("titleTooltip")
            .and_then(Value::as_str)
            .unwrap_or(session.title())
            .to_owned();
        // Only the failure line is app text. Leave the chat title and paths as written.
        let tooltip = if session.model_selection_failed {
            let (reason, rest) = tooltip.split_once("\n\n").unwrap_or((&tooltip, ""));
            let reason = ghostex_i18n::tr_sent(reason);
            if rest.is_empty() {
                reason
            } else {
                format!("{reason}\n\n{rest}")
            }
        } else {
            tooltip
        };
        // A Claude cloud row says where it runs and its status under its own lines (CDXC:ClaudeCloud in claude_cloud.rs).
        let cloud_lines = super::claude_cloud::claude_cloud_tooltip_lines(session);
        let tooltip = match &cloud_lines {
            Some(lines) => format!("{tooltip}\n\n{lines}"),
            None => tooltip,
        };
        // The computer icon draws no name; the tooltip says it (computer_mark.rs).
        let tooltip = match self.session_computer_name(session) {
            Some(name) => format!("{tooltip}\nOn {name}"),
            None => tooltip,
        };
        // A thread under a coordinator of another project says which project it works in.
        let tooltip = match super::threads::thread_project_label(session) {
            Some(project) => format!("{tooltip}\nIn project {project}"),
            None => tooltip,
        };
        // A worktree session its parent project lists says which worktree (`worktree_badge`).
        let tooltip = match session.details.get("worktree") {
            Some(worktree) => {
                let text = |key: &str| {
                    worktree
                        .get(key)
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_owned()
                };
                let (name, branch) = (text("name"), text("branch"));
                match (name.is_empty(), branch.is_empty()) {
                    (false, false) if name != branch => {
                        format!("{tooltip}\nIn worktree {name} ({branch})")
                    }
                    (false, _) => format!("{tooltip}\nIn worktree {name}"),
                    (true, false) => format!("{tooltip}\nIn worktree {branch}"),
                    (true, true) => tooltip,
                }
            }
            None => tooltip,
        };
        // A coordinator's thread drawn apart from its tree names its coordinator (`thread_apart_mark`).
        let tooltip = match super::threads::thread_apart_tooltip_line(session) {
            Some(line) => format!("{tooltip}\n{line}"),
            None => tooltip,
        };
        let unsent_line = super::decorations::unsent_messages_line(session);
        let tooltip = match &unsent_line {
            Some(line) => format!("{tooltip}\n{line}"),
            None => tooltip,
        };
        // CDXC:Tooltips 2026-10-29 DECISION: User: "please let me disable the tooltip for sessions in the sidebar with a toggle (advanced setting)". `showSidebarSessionTooltips` (on unless saved off) gates only this title tooltip; this one row renderer draws every sidebar session row (project lists, a coordinator's thread rows, the peek), and the Running Agents panel has no session tooltip. Chip, badge, hover-button and project-row tooltips stay.
        let session_tooltips = hud["settings"]["showSidebarSessionTooltips"].as_bool() != Some(false)
                // Resting on Ghostex AI's row opens its card (chief.rs `with_main_hub_card`).
                && !session.is_chief;
        // A worker's row draws no status dot but the yellow working one while its thread works
        // (`worker_working_dot`, CDXC:Coordinators 2026-12-07 in gx-core view.rs
        // `SessionRow::is_worker`): its coordinator's row shows what needs the user.
        // Ghostex AI's one row draws another computer's more urgent dot in place of its own.
        let elsewhere_dot = session.elsewhere_dot;
        let hides_status = session.hides_status || elsewhere_dot.is_some();
        let worker_working_dot = session.hides_status && session.worker_working_dot;
        let optimistic_pings = super::status::OptimisticSidebarPings::get(&session.session_id, cx);
        let server_pending_questions = session
            .details
            .get("pendingQuestionCount")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let server_has_question =
            session.details.get("hasQuestion").and_then(Value::as_bool) == Some(true);
        let effective_pending_questions = optimistic_pings.unwrap_or(server_pending_questions);
        let question =
            !hides_status && optimistic_pings.map_or(server_has_question, |count| count > 0);
        let question_fill = super::status::pending_question_fill(
            &hud["settings"],
            !hides_status && effective_pending_questions > 0,
        );
        let failed = !hides_status
            && (session.model_selection_failed || session.program_status_failed || session.stuck);
        // The red approval dot wins over every other status (CDXC:SessionStatus 2026-10-27 in status.rs).
        let approval = !hides_status && session.awaiting_approval;
        let folded_dots = (!hides_status && !failed && !approval)
            .then(|| {
                super::threads::folded_status_indicator(
                    session,
                    scale,
                    super::status::session_row_ring(
                        appearance,
                        highlighted,
                        visible,
                        question_fill,
                        hovered,
                    ),
                )
            })
            .flatten();
        let question = question && folded_dots.is_none() && !approval;
        // CDXC:Coordinators 2026-11-15 DECISION (issue #618, Q3275): "no bold" (the user dislikes
        // bold text). A coordinator and its threads stand apart by the crown, colour and dimmer
        // thread text: a coordinator's title is the bright ink a selected row's title has, a
        // thread's sits between the row text and the muted ink; a selected or visible row keeps its
        // bright title. Sidebar & Sessions > Session Cards > Bold coordinator title (off by default)
        // bolds the coordinator's title. The phone's SessionRow.tsx does the same.
        let coordinator_title =
            machine_fold_child.is_none() && super::threads::is_coordinator(session);
        let title_color = if visible || highlighted {
            None
        } else if machine_fold_child.is_some() {
            Some(appearance.foreground.blend(appearance.muted.opacity(0.45)))
        } else if coordinator_title {
            Some(gpui::Hsla::from(chrome_color(0xd8d8d8, 0x292929)))
        } else if super::threads::thread_depth(session) > 0.0 {
            Some(appearance.foreground.blend(appearance.muted.opacity(0.55)))
        } else {
            None
        };
        let bold_title = coordinator_title
            && hud["settings"]["sessionsBoldCoordinatorTitle"].as_bool() == Some(true);
        // A computer's name stays (OrcDev: "computer names stay"); a session's title, which a shell
        // or an agent can set to a host or a path, is masked in Broadcast mode
        // (CDXC:ScreenshotMode 2026-12-16 in app/screenshot_mode.rs).
        let display_label = match &machine_fold_child {
            Some((label, _)) => label.clone(),
            None => crate::app::screenshot_mode::masked_string(
                super::gbots_rows::bot_line(session).unwrap_or(session.title()),
            ),
        };
        let mut row_aria_label = match &machine_fold_child {
            Some((label, _)) => format!("{} on {label}", session.title()),
            None => session.title().to_owned(),
        };
        let short_id = self.sidebar_short_id(
            &session.session_id,
            session.is_chief || buttons_shown,
            &mut row_aria_label,
            appearance,
        );
        let timer = session.details.get("timerLabel").and_then(Value::as_str);
        let show_time = hud
            .get("settings")
            .and_then(|settings| settings.get("hideLastActiveTimeOnSessionCards"))
            .and_then(Value::as_bool)
            != Some(true);
        let time = timer
            .or_else(|| {
                session
                    .details
                    .get("lastInteractionLabel")
                    .and_then(Value::as_str)
            })
            .unwrap_or("")
            .to_owned();
        let hide_computer_icon = super::computer_mark::hide_computer_icon_until_hover(hud);
        let merged_offer = super::work_chips::row_merged_offer(session);
        // Ghostex AI's one row names no computer; its tooltip does.
        // CDXC:Chief 2026-11-29 DECISION: User (Q242 "hide"): with several computers, an
        // Autopilot row that already starts with its computer's icon (`icon_machine`) draws no
        // computer icon at its end, so the computer shows once, as on the phone.
        // CDXC:Coordinators 2026-12-07 DECISION:
        // User, of a coordinator's worker rows: "also please show the worker threads OS always here", then "not OS I meant machine icon". A coordinator's thread row always draws its computer's icon (the machine icon, no OS logo or label: the same icon), at rest and while its hover buttons show, whatever Show computer icons only on hover (`hideComputerIconUntilHover`) says. As on every row, the icon shows while the sidebar has more than one computer (this computer's threads included), and a thread from a computer the sidebar does not list keeps the plain computer icon.
        let always_computer_icon = session.is_coordinator_thread;
        // CDXC:RemoteMachines 2026-12-30 DECISION:
        // User, of worker rows whose PR numbers of different widths stood between the computer's icon and the time: "i want the machine logo to be switched with the pr links thing please so the alignment is better". An icon that is always drawn comes last, right before the trailing slot, so the icons line up down the list, as on the phone. One that shows only on hover still comes first among the badges, so nothing shifts when it appears (2026-11-25 below).
        let computer_icon_last = always_computer_icon || !hide_computer_icon;
        let computer_badge = (machine_fold_child.is_none()
            && machine_fold_lead.is_none()
            && icon_machine.is_none()
            && !session.is_chief
            && (!buttons_shown || hide_computer_icon || always_computer_icon))
            .then(|| {
                self.session_computer_badge(
                    session,
                    appearance,
                    !hide_computer_icon || hovered || always_computer_icon,
                )
            })
            .flatten();
        // CDXC:RemoteMachines 2026-11-25 DECISION:
        // User, of a row whose computer icon shows on hover: "please we should swap the machine and the #112 so #112 doesn't shift when i hover" and "same here swap machine icon to be left one pls so workers icon doesnt shift". An icon that shows only on hover comes first among the badges after the title (the links or merge badge, the workers count, the agentbox and cloud badges), and the trailing slot keeps its width whenever the row has a computer to show, drawn or not, so nothing at the right of the row moves when the icon appears on hover. Supersedes the icon's place just before the trailing slot (2026-11-12, status.rs).
        let has_computer_badge = !buttons_shown
            && machine_fold_child.is_none()
            && machine_fold_lead.is_none()
            && icon_machine.is_none()
            && !session.is_chief
            && (computer_badge.is_some()
                || self
                    .session_computer_badge(session, appearance, true)
                    .is_some());
        let (first_computer_badge, last_computer_badge) = if computer_icon_last {
            (None, computer_badge)
        } else {
            (computer_badge, None)
        };
        // Neutral `+N` chip on Main Hub's per-computer lead rows (Ask Ghostex AI, Autopilot
        // supervisor); stays visible on hover so clicking it never misses when hover actions open.
        let machine_fold_chip = machine_fold_lead.map(|(fold_key, count, expanded, _)| {
            let tip = if expanded {
                "Hide other computers".to_string()
            } else if count == 1 {
                "Show 1 other computer".to_string()
            } else {
                format!("Show {count} other computers")
            };
            let chip_id = format!("native-machine-fold-{session_id}");
            let mut chip = div()
                .id(chip_id)
                .role(gpui::Role::Button)
                .aria_label(tip.clone())
                .aria_expanded(expanded)
                .flex_shrink_0()
                .flex()
                .items_center()
                .h(px(17.0 * scale))
                .px(px(5.0 * scale))
                .rounded(px(super::appearance::SIDEBAR_ROW_RADIUS * scale))
                .hover(|chip| chip.bg(chrome_ink().opacity(0.12)))
                .text_size(px(11.0 * scale))
                .text_color(if expanded {
                    appearance.foreground.opacity(0.85)
                } else {
                    appearance.muted
                })
                .cursor_pointer()
                .child(format!("+{count}"))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |app, _, _, cx| {
                    cx.stop_propagation();
                    app.dispatch_native_sidebar_ui(
                        json!({"type": "toggleMachineFold", "key": fold_key}),
                        cx,
                    );
                }));
            if self.native_sidebar.pointer_inside
                && self.native_sidebar.menu.is_none()
                && !cx.has_active_drag()
            {
                chip = chip.managed_discrete_tooltip_with_placement(
                    gpui_component::tooltip::ManagedTooltipPlacement::BelowLeft,
                    appearance.tooltip_delay,
                    move |window, cx| {
                        super::tooltips::sidebar_style_tooltip(tip.clone(), window, cx)
                    },
                );
            }
            chip.into_any_element()
        });
        // What follows the computer's icon: the status dot or the last-active age, then a question,
        // approval or folded dots.
        let mut trailing: Vec<AnyElement> = Vec::new();
        // The row draws one dot, or one stack, at a time.
        let dot = |dot: AnyElement, words: String| {
            self.dot_with_tooltip(
                format!("native-session-dot-{session_id}"),
                dot,
                words,
                appearance,
                cx,
            )
        };
        let quota_waiting = session.quota_wait_state.as_deref() == Some("waiting");
        let quota_badge =
            (!hides_status && !buttons_shown && folded_dots.is_none() && !question && !approval)
                .then(|| {
                    super::status::quota_countdown_badge(
                        session.quota_resets_at.as_deref(),
                        session.quota_wait_state.as_deref(),
                        scale,
                    )
                })
                .flatten();
        if let Some(badge) = quota_badge {
            trailing.push(badge);
        }
        if !hides_status && folded_dots.is_none() && !question && !approval && !quota_waiting {
            trailing.extend(
                super::status::activity_indicator(
                    &session.activity,
                    session.has_background_work,
                    failed,
                    scale,
                )
                .zip(super::status_tooltips::activity_words(
                    &session.activity,
                    session.attention_needs_input,
                    session.has_background_work,
                    failed,
                ))
                .map(|(indicator, words)| dot(indicator, words)),
            );
        }
        let news = session.has_unseen_news
            && !matches!(session.activity.as_str(), "working" | "attention")
            && !session.has_background_work
            && !hides_status
            && !question
            && !approval
            && !failed
            && !quota_waiting
            && timer.is_none()
            && folded_dots.is_none()
            && elsewhere_dot.is_none();
        if news {
            trailing.extend(
                super::status::updates_indicator(scale)
                    .map(|indicator| dot(indicator, DotMeaning::Updates.words())),
            );
        }
        if worker_working_dot {
            trailing.extend(
                super::status::activity_indicator("working", false, false, scale)
                    .map(|indicator| dot(indicator, DotMeaning::Working.words())),
            );
        }
        // CDXC:SessionStatus 2026-09-13 DECISION: User: hide Last Active while the question dot is shown so they do not overlap, including when the session is not working.
        if let Some(work_label) = &work_label {
            trailing.push(session_time_label(work_label.clone(), false, scale).into_any_element());
        } else if !buttons_shown
            && folded_dots.is_none()
            && !question
            && !approval
            && !failed
            && !quota_waiting
            && !worker_working_dot
            && !news
            && elsewhere_dot.is_none()
            && (short_id.is_none() || !time.is_empty())
            && (timer.is_some()
                || (show_time
                    && session.activity != "working"
                    && session.activity != "attention"
                    && !session.has_background_work))
        {
            trailing.push(session_time_label(time.clone(), sleeping, scale).into_any_element());
        }
        if approval {
            trailing.push(dot(
                super::status::approval_indicator(scale),
                DotMeaning::Approval.words(),
            ));
        }
        if let Some(status) = elsewhere_dot {
            trailing.push(dot(
                super::status::elsewhere_indicator(status, scale),
                super::status_tooltips::elsewhere_tooltip(status),
            ));
        }
        if question {
            trailing.push(dot(
                super::status::question_indicator(
                    &session.activity,
                    scale,
                    super::status::session_row_ring(
                        appearance,
                        highlighted,
                        visible,
                        question_fill,
                        hovered,
                    ),
                ),
                super::status_tooltips::question_words(&session.activity),
            ));
        }
        trailing.extend(
            folded_dots
                .zip(super::threads::folded_status_words(session))
                .map(|(dots, words)| dot(dots, words)),
        );
        // What an assistive client or an e2e run reads after the title: the row's state words, which the pixels convey by colour and glyph.
        let a11y_description = [
            session.lifecycle_state.as_deref().unwrap_or(""),
            session.activity.as_str(),
            if session.is_pinned { "pinned" } else { "" },
            if session.is_draft { "draft" } else { "" },
            if cloud_lines.is_some() {
                "runs in Claude's cloud"
            } else {
                ""
            },
            if approval { "waiting for approval" } else { "" },
            if question { "needs an answer" } else { "" },
            if self.row_waiting_for_its_computer() == Some(session_id.as_str()) {
                "opens once its computer is connected"
            } else {
                ""
            },
            elsewhere_dot.map_or("", super::status::elsewhere_words),
            time.as_str(),
        ]
        .into_iter()
        .chain(unsent_line.as_deref())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
        div().on_children_prepainted(move |bounds, window, cx| { if completion.is_some() { crate::app::helpers::request_indicator_frame(crate::app::helpers::INDICATOR_FRAME_INTERVAL, window, cx); }
            if let Some(bounds) = bounds.first() { view.update(cx, |app, cx| { if app.native_sidebar.session_card_bounds.get(&reveal_id) != Some(bounds) { app.native_sidebar.session_card_bounds.insert(reveal_id.clone(), *bounds); } app.reveal_native_session_bounds(&reveal_id, *bounds, scale, window, cx) }); } }).w_full().pb(px(SESSION_SPACING * scale)).px(px(SESSION_INSET_X * scale))
            .child(div()
                .id(format!("native-sidebar-session-{session_id}"))
                .role(gpui::Role::TreeItem)
                .aria_label(row_aria_label)
                .aria_description(a11y_description)
                .aria_selected(focused)
                .relative().h(px(card_height * scale)).w_full().min_w_0().flex().flex_col().rounded(px(super::appearance::SIDEBAR_ROW_RADIUS * scale))
                .cursor_default()
                .when(stale, |row| row.opacity(0.55))
                .when(dim_sleeping && !stale, |row| row.opacity(0.5))
                .when(self.native_sidebar.is_dragging("session", &session_id), |row| row.opacity(0.2))
                .when_some(completion, |row, opacity| row.opacity(opacity))
                .when(visible && !highlighted, |row| row.bg(appearance.visible))
                .when(highlighted, |row| row.bg(appearance.session_selected))
                .when(visible || highlighted, |row| row.text_color(chrome_color(0xd8d8d8, 0x292929)))
                .when(selected, |row| row.child(super::decorations::multi_selected_outline(scale)))
                // CDXC:Sidebar 2026-09-24 DECISION: User: the drop line between session cards is a straight line, not a top or bottom border that bends into the card's rounded corners; it is the same line project and collection rows use, drawn in the gap beside the card.
                .when(cx.has_active_drag(), |row| row.child(self.native_sidebar.drop_lines.note(LineRow::Session(session_id.clone()), scale, 0.0, 0.0)))
                .when(!highlighted && question_fill.is_none(), |row| row.hover(|row| row.bg(appearance.session_hover)))
                .when(highlighted, |row| row.child(super::decorations::session_outline(appearance)))
                .when(open_behind, |row| row.child(self.open_in_flow_dot(&session_id, appearance, cx)))
                .when_some(question_fill, |row, fill| row.bg(fill).hover(move |row| row.bg(fill)))
                .children(super::threads::thread_tree_lines(session, card_height, anchor, appearance))
                .children(self.render_native_session_decorations(session, appearance, cx))
                .when_some(self.native_sidebar.reveal_flash.as_ref().filter(|(id, _)| id == &session.session_id).map(|(_, start)| *start), |row, start| row.child(super::scroll::reveal_flash(start, scale)))
                // Line 1 is the whole card of every row without work links, and the absolute
                // decorations above keep their tops because it starts at the card's top.
                .child(h_flex().h(px(SESSION_HEIGHT * scale)).flex_shrink_0().w_full().min_w_0().pl(px(indent * scale)).pr(px(6.0 * scale)).gap(px(if session.is_chief { 10.0 } else { 6.0 } * scale))
                .child(self.render_native_session_identity(session, icon, hovered, appearance, cx))
                .children(super::threads::thread_apart_mark(session, appearance))
                .child(div().id(format!("native-session-title-{session_id}")).flex_1().min_w_0().h_full().flex().items_center().child(title_with_rename_shake(div().min_w_0().truncate().when_some(title_color, |title, color| title.text_color(color)).when(bold_title, |title| title.font_weight(gpui::FontWeight::SEMIBOLD)).child(display_label), &session_id, session.rename_failed_at.as_deref(), scale)).when(session_tooltips && self.native_sidebar.pointer_inside && self.native_sidebar.menu.is_none() && !cx.has_active_drag(), |row| row.managed_discrete_tooltip_with_placement(tooltip_span.placement(), appearance.tooltip_delay, move |window, cx| super::tooltips::sidebar_tooltip(tooltip.clone(), tooltip_span, scale, window, cx)))
                    .map(|name| name_with_id(name, short_id, px(6.0 * scale))))
                // CDXC:Sidebar 2026-10-29 DECISION: User: "please swap the order of these 2 things (the threads one for orchestrator with the link tag)". The links badge comes before a coordinator's workers badge; the phone's SessionRow.tsx follows.
                // A computer's icon that shows on hover leads the badges, so the badges after it never
                // move (CDXC:RemoteMachines 2026-11-25 above). When hover buttons replace
                // the badges while hideComputerIconUntilHover is on, it still renders before the
                // hover strip so pointing at the row reveals which computer it runs on.
                .children(first_computer_badge)
                // A merged PR the row offers to clean up shows as its merge badge, in the links
                // badge's place (work_chips.rs).
                .when(!buttons_shown, |row| match &merged_offer {
                    Some(offer) => row.child(self.render_merged_pr_badge(offer, tooltip_span, appearance, cx)),
                    None => row.children(self.render_native_session_links_badge(session, appearance)),
                })
                .when(!buttons_shown && !clock_fold, |row| row.children(super::threads::coordinator_badge(session, appearance, (self.native_sidebar.pointer_inside && self.native_sidebar.menu.is_none() && !cx.has_active_drag()).then_some(tooltip_span))))
                // A Unified coordinator whose hat a clock owns folds from its count, idle or hovered too.
                .when(clock_fold, |row| row.children(self.render_unified_crew_count(session, appearance, cx)))
                .when(!buttons_shown, |row| row.children(self.render_voice_call_badge(&session.session_id, appearance)))
                .when(!buttons_shown, |row| row.children(super::agentbox::agentbox_badge(session, appearance, tooltip_span, self.native_sidebar.pointer_inside && self.native_sidebar.menu.is_none() && !cx.has_active_drag())))
                .when(!buttons_shown, |row| row.children(super::cloud_box::cloud_box_badge(session, appearance, tooltip_span, self.native_sidebar.pointer_inside && self.native_sidebar.menu.is_none() && !cx.has_active_drag())))
                .children(last_computer_badge)
                .children(machine_fold_chip)
                .when(buttons_shown, |row| row.child(self.render_native_session_hover_strip(session, strip_expanded, strip_toggle, appearance, cx)))
                .when(!trailing.is_empty() || has_computer_badge, |row| row.child(h_flex().flex_shrink_0().justify_end().gap(px(6.0 * scale)).when(has_computer_badge, |slot| slot.min_w(px(super::status::TRAILING_SLOT_WIDTH * scale))).children(trailing))))
                .children(super::threads::worktree_branch_line(session, indent, appearance))
                .children(self.render_native_session_link_line(session, indent, tooltip_span, appearance, cx))
                .when(can_drag && self.native_sidebar.menu.is_none(), |row| row.sidebar_drag_source(dragged, cx))
                .when(place == SessionRowPlace::ProjectList, |row| row.sidebar_drop_target("session", drag_id, Some(drag_group_id), cx))
                // Files from Finder dropped on the row open the chat with them attached (file_drop.rs).
                .map(|row| self.sidebar_file_drop_target(row, session, stale, scale, cx))
                .on_mouse_down(MouseButton::Middle, |_, window, _| {
                    window.prevent_default();
                })
                .on_aux_click(cx.listener(move |app, event: &gpui::ClickEvent, window, cx| {
                    if !event.is_middle_click() { return; }
                    window.prevent_default();
                    cx.stop_propagation();
                    app.close_native_sidebar_menu(window, cx);
                    app.dispatch_native_sidebar_command(
                        json!({"type": "closeSession", "sessionId": close_id, "closeSource": "sidebarMiddleClick"}),
                        cx,
                    );
                }))
                .on_click(cx.listener(move |app, event: &gpui::ClickEvent, window, cx| {
                    cx.stop_propagation();
                    if event.click_count() == 2 && double_click_rename {
                        app.dispatch_native_sidebar_ui(json!({"type": "sessionAction", "sessionId": session_id, "action": "rename"}), cx);
                        return;
                    }
                    let modifiers = event.modifiers();
                    // Shift and Cmd/Ctrl select along the Project list's order, which a Unified thread is not drawn in; a Unified card ignores them too.
                    if unified && (modifiers.shift || modifiers.platform || modifiers.control) { return; }
                    let mode = if modifiers.shift { "range" } else if modifiers.platform || modifiers.control { "additive" } else { "focus" };
                    // A chat opens with its saved messages, a terminal once its computer is there (app/row_wait.rs).
                    if stale && !(mode == "focus" && app.row_opens_while_away(&session_id)) { return; }
                    // A coordinator's thread nested from another computer this app has not connected to yet: connect, then open it.
                    if mode == "focus" { app.note_row_click(&session_id, modifiers.alt); }
                    if mode == "focus" && borrowed_thread && app.open_borrowed_thread_row_when_connected(&session_id, cx) { return; }
                    // The page Claude's sidebar button opened over the sessions closes first, so the
                    // session shows (CDXC:Extensions 2026-10-25 in app/claude_web/header_buttons.rs).
                    if mode == "focus" { app.close_sidebar_extension_view(window, cx); }
                    app.dispatch_native_sidebar_ui(json!({"type": "selectSession", "sessionId": session_id, "mode": mode}), cx);
                    if mode == "focus" {
                        let pending = ghostex_gx_core::SessionKey::parse_sidebar_session_id(&session_id)
                            .filter(|key| ghostex_gx_core::is_pending_session_id(&key.session_id));
                        if let Some(row) = &pending { app.gx_store_waiting_row_clicked(row); }
                        // Its card, when it could not be started (gx_store/create/failed_start.rs).
                        #[cfg(not(ghostex_web))]
                        if pending.as_ref().is_some_and(|key| app.open_failed_start(key, cx)) {
                            app.reveal_floating_sessions(cx);
                        }
                        if pending.is_none() {
                            let _ = app.react_to_native_sidebar_session_click(&session_id, cx);
                            app.reveal_opened_session(&session_id, cx);
                        }
                    }
                }))
                .on_mouse_down(MouseButton::Right, cx.listener(move |app, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if !selected { app.dispatch_native_sidebar_ui(json!({"type": "selectSession", "mode": "clear", "sessionId": context_id}), cx); }
                    let menu = context_session.details.get("menu").unwrap_or(&Value::Null);
                    Self::show_native_sidebar_context_menu(menu, app.native_sidebar.session_card_bounds.get(&context_id).copied(), event.position, scale, window, cx);
                }))
                .map(|row| self.sidebar_focus_stop(row, super::focus_order::session_stop_key(&session.session_id), super::focus_order::SidebarStopPlace::List, appearance, cx)))
            .into_any_element()
    }
}

/// How long the title shakes after a rename the agent never confirmed.
const RENAME_SHAKE_DURATION: std::time::Duration = std::time::Duration::from_millis(480);

/// The row's title, shaken once sideways (like a rejected password field) when gxserver has just
/// given up on the user's rename. The animation is keyed by the failure, so a later failure on the
/// same session shakes again; `ghostex_gx_core::rename_shake_key` holds the rule.
fn title_with_rename_shake(
    title: gpui::Div,
    session_id: &str,
    rename_failed_at: Option<&str>,
    scale: f32,
) -> AnyElement {
    use gpui::AnimationExt as _;
    let now = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default();
    let Some(failed_at) = ghostex_gx_core::rename_shake_key(rename_failed_at, now) else {
        return title.into_any_element();
    };
    title
        .relative()
        .with_animation(
            gpui::ElementId::Name(format!("rename-shake-{session_id}-{failed_at}").into()),
            gpui::Animation::new(RENAME_SHAKE_DURATION),
            move |title, delta| {
                let offset = (delta * std::f32::consts::PI * 6.0).sin() * 5.0 * (1.0 - delta);
                title.left(px(offset * scale))
            },
        )
        .into_any_element()
}

/// A row's trailing time ("5d"), and the count a folded section heading shows at its right end
/// (sections.rs, gbots_rows.rs).
///
/// CDXC:Sidebar 2026-11-21 DECISION:
/// User: the counts next to the section headings (Parked 22, Sessions 17) are the same size and
/// style as the time on a session row, not the heading's larger text.
pub(super) fn session_time_label(
    text: impl Into<gpui::SharedString>,
    sleeping: bool,
    scale: f32,
) -> gpui::Div {
    div()
        .text_size(px(13.55 * scale))
        .text_color(if sleeping {
            chrome_color(0x686868, 0x959595)
        } else {
            chrome_color(0xa6a6a6, 0x424242)
        })
        .child(text.into())
}

/// The count a folded section heading shows at its right end (Sessions 17, Parked 22, GBots):
/// a row's time, in a sleeping row's grey.
///
/// CDXC:Sidebar 2026-11-21 DECISION:
/// User, after the counts took the time's style: they still looked bigger and brighter than the
/// time. Measured at 2x they were the same size (digits 21px tall, 14px wide), but drawn in an
/// awake row's time grey (#A6A6A6) where the time the user compared, a sleeping row's, is #686868.
/// A count stands for folded rows, not a live one, so it takes the dimmer grey, which also sits
/// with the muted heading beside it.
pub(super) fn section_count_label(count: usize, scale: f32) -> gpui::Div {
    session_time_label(count.to_string(), true, scale)
}
