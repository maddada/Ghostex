//! Chief's row under the Spaces bar: the flower, "Chief", its status dot, and with computers
//! combined a "+N" that unfolds the other computers' Chief rows. A click opens its chat (on first
//! open it asks which agent runs it), and its menu has New Chat, Change Agent, Goal & Instructions,
//! Memory and Disable Extension.
//!
//! CDXC:Chief 2026-11-08 DECISION:
//! User (Q1734, Q1735, Q1740, Q1743, Q1747): "own row but under spaces bar please (stays static while switching space)", with the Ghostex flower; "ask which agent on first open"; the menu's Close is "Disable Extension", which turns the extension off (hides the row, stops the agent, keeps its chat and memory); with computers combined "this computer's row plus a count", whose "+N" unfolds the other computers' Chief rows the way a coordinator's threads fold.
//! CDXC:Chief 2026-11-08 DECISION:
//! User (Q1911, Q1910, Q1991, Q1993): the row is now the header of the home project (gx-core `home_headers`, drawn by project_header.rs in the project header's place): its click opens Chief's chat, its chevron folds the home's sessions, its menu is Chief's items over the project's own (Move to Space included). With computers combined the homes are one list under this one header, each other computer's chat with its chip (Q1993, gx-core merged.rs). Resting on the row opens its card beside the sidebar (Q1991, window/main_hub_card.rs). The row under the Spaces bar stays only for a computer with no home project (an older gxserver) and in the Unified sidebar. New Chat asks first (window/chief_new_chat_modal.rs); Change Agent keeps the chat (`change_native_sidebar_chief_agent`).
//! Since 2026-12-28 (Q3448 B, the DECISION at `one_ghostex_ai_row` in gx-core chief.rs) the home project has no header: its one session row stands there, drawn like any chat with the flower (rows.rs, sessions.rs), and the other computers' Ghostex AI open from the pill above the chat box (native_chat/where_pill.rs).
//! SEE-ALSO: packages/gx-core/src/sidebar_view/chief.rs (which rows), server/src/chief/ (the session and `/api/chief`).

use gpui::AppContext as _;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::ElementExt as _;
use serde_json::{Value, json};

use super::actions::NativeSidebarAction;
use super::appearance::SidebarAppearance;
use super::chief_row_view::{
    ChiefFold, ChiefRowColors, chief_block, chief_header_row, chief_other_row, chief_row_shown,
};
use super::focus_order::SidebarStopPlace;
use super::model::{NativeSidebarChief, NativeSidebarSnapshot};
use crate::GhostexGpuiApp;
use crate::app::helpers::*;

/// gx-core's Chief row as the renderer reads it.
pub(crate) fn native_chief(view: &ghostex_gx_core::ChiefRowView) -> NativeSidebarChief {
    let row = &view.row;
    let key = row.key.as_ref();
    NativeSidebarChief {
        machine_id: view.machine_id.clone(),
        machine_label: view.machine_label.clone(),
        is_local: view.is_local,
        project_id: key.map(|key| key.project_id.clone()).unwrap_or_default(),
        session_id: key.map(|key| key.session_id.clone()).unwrap_or_default(),
        sidebar_session_id: row.sidebar_session_id.clone(),
        activity: row.activity.clone(),
        has_question: row.has_question(),
        awaiting_approval: row.awaiting_approval,
        has_background_work: row.has_background_work,
        failed: row.model_selection_failed || row.program_status_failed || row.stuck,
        lifecycle_state: row.lifecycle_state.clone(),
        is_focused: view.is_focused,
    }
}

/// gx-core's home header as the renderer reads it.
pub(crate) fn native_home(
    view: &ghostex_gx_core::HomeHeaderView,
) -> super::model::NativeSidebarHome {
    super::model::NativeSidebarHome {
        group_id: view.group_id.clone(),
        machine_id: view.machine_id.clone(),
        machine_label: view.machine_label.clone(),
        machine_short_label: view.machine_short_label.clone(),
        chief: view.chief.as_ref().map(native_chief),
        elsewhere_dot: view.elsewhere_dot,
    }
}

/// The Chief of Staff card's key for the row under the Spaces bar (a home header's is its group id).
const STATIC_ROW_KEY: &str = "chief-row";

/// The status dot a Chief row draws and what it says, the same dots and order as a session card's.
fn chief_status(
    chief: &NativeSidebarChief,
    scale: f32,
    cx: &gpui::App,
) -> Option<(AnyElement, String)> {
    use super::status::{
        OptimisticSidebarPings, activity_indicator, approval_indicator, question_indicator,
    };
    use super::status_tooltips::{DotMeaning, activity_words, question_words};
    if chief.awaiting_approval {
        return Some((approval_indicator(scale), DotMeaning::Approval.words()));
    }
    if chief.failed {
        return activity_indicator(&chief.activity, false, true, scale)
            .zip(Some(DotMeaning::Stuck.words()));
    }
    let has_question = OptimisticSidebarPings::get(&chief.sidebar_session_id, cx)
        .map_or(chief.has_question, |count| count > 0);
    if has_question {
        return Some((
            question_indicator(&chief.activity, scale, titlebar_background()),
            question_words(&chief.activity),
        ));
    }
    activity_indicator(&chief.activity, chief.has_background_work, false, scale).zip(
        activity_words(&chief.activity, false, chief.has_background_work, false),
    )
}

fn chief_command(op: &str, machine_id: &str) -> Value {
    json!({ "type": "chief", "op": op, "machineId": machine_id })
}

impl GhostexGpuiApp {
    fn chief_dot(
        &self,
        chief: &NativeSidebarChief,
        appearance: &SidebarAppearance,
        cx: &gpui::App,
    ) -> Option<AnyElement> {
        let (dot, words) = chief_status(chief, appearance.scale, cx)?;
        Some(self.dot_with_tooltip(
            format!("native-sidebar-chief-dot-{}", chief.machine_id),
            dot,
            words,
            appearance,
            cx,
        ))
    }

    /// Chief's row (and the other computers' rows while unfolded), or `None` in Bots mode.
    pub(crate) fn render_native_sidebar_chief(
        &self,
        snapshot: &NativeSidebarSnapshot,
        appearance: &SidebarAppearance,
        unified: bool,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        if !chief_row_shown(snapshot.bots_mode || snapshot.gbots_mode) {
            return None;
        }
        // A computer with a home draws its Chief as the home's header in the list; the Unified
        // sidebar, which has no project headers of this kind, keeps the row.
        let homed = |machine_id: &str| {
            !unified
                && snapshot
                    .machines_with_home
                    .iter()
                    .any(|homed| homed == machine_id)
        };
        // Without a home project it stands where the home would (gx-core home_space.rs).
        let on_all_spaces =
            snapshot.hud["settings"]["chiefShowOnAllSpaces"].as_bool() == Some(true);
        let elsewhere = !unified
            && !on_all_spaces
            && snapshot
                .spaces
                .iter()
                .any(|space| space.selected && space.id != ghostex_gx_core::HOME_SPACE_ID);
        if homed(snapshot.selected_machine_id.as_str()) || elsewhere {
            return None;
        }
        let scale = appearance.scale;
        // The selected computer's Chief is the main row (this computer's); the others fold under it.
        let selected = snapshot.selected_machine_id.as_str();
        let local = snapshot
            .chiefs
            .iter()
            .find(|chief| chief.machine_id == selected);
        let others: Vec<&NativeSidebarChief> = snapshot
            .chiefs
            .iter()
            .filter(|chief| chief.machine_id != selected && !homed(&chief.machine_id))
            .collect();
        let expanded = self.native_sidebar.chief_others_expanded && !others.is_empty();
        let fold = match (others.is_empty(), expanded) {
            (true, _) => ChiefFold::Single,
            (false, false) => ChiefFold::Folded,
            (false, true) => ChiefFold::Unfolded,
        };
        let owner = self.native_sidebar.chief_row_bounds.clone();
        let menu_owner = owner.clone();
        let colors = ChiefRowColors {
            muted: appearance.muted,
            hover: appearance.session_hover,
            selected_fill: appearance.selected,
        };
        let focused = local.is_some_and(|chief| chief.is_focused);
        let main = chief_header_row(
            super::chief_row_view::CHIEF_LABEL,
            scale,
            colors,
            fold,
            focused,
            local.is_none(),
            focused.then(|| super::decorations::selected_outline(appearance)),
            local.and_then(|chief| self.chief_dot(chief, appearance, cx)),
        )
        .on_prepaint(super::menus::record_menu_owner(&owner))
        .on_prepaint(self.main_hub_card_row_probe(STATIC_ROW_KEY))
        // Resting on the row opens Chief of Staff's card beside the sidebar.
        .on_hover({
            let owner = owner.clone();
            cx.listener(move |app, hovered: &bool, _, cx| {
                let top = owner.get().map(|bounds| bounds.top().as_f32());
                app.hover_main_hub_row(STATIC_ROW_KEY.to_string(), top, *hovered, cx);
            })
        })
        .on_any_mouse_down(cx.listener(|app, _, _, cx| app.dismiss_main_hub_card(cx)))
        // The fold chevron is its own hit area: a click anywhere else on the row opens the chat.
        .when(fold != ChiefFold::Single, |row| {
            row.child(
                div()
                    .id("native-sidebar-chief-fold")
                    .role(gpui::Role::Button)
                    .aria_label(if expanded {
                        "Fold Ghostex AI on the other computers"
                    } else {
                        "Show Ghostex AI on the other computers"
                    })
                    .absolute()
                    .left_0()
                    .top_0()
                    .h_full()
                    .w(px(20.0 * scale))
                    .on_click(cx.listener(|app, _, _, cx| {
                        cx.stop_propagation();
                        app.note_native_sidebar_opening(false);
                        app.native_sidebar.chief_others_expanded =
                            !app.native_sidebar.chief_others_expanded;
                        cx.notify();
                    }))
                    .map(|fold| {
                        self.sidebar_focus_stop(
                            fold,
                            "chief:fold",
                            SidebarStopPlace::Fixed,
                            appearance,
                            cx,
                        )
                    }),
            )
        })
        .on_click(cx.listener(|app, _, window, cx| {
            cx.stop_propagation();
            app.handle_native_sidebar_action(
                &NativeSidebarAction {
                    command: json!({ "type": "chief", "op": "open" }),
                },
                window,
                cx,
            );
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |app, event: &gpui::MouseDownEvent, window, cx| {
                cx.stop_propagation();
                let items = app.native_sidebar_chief_menu(None, cx);
                Self::show_native_sidebar_menu_hung(
                    &items,
                    menu_owner.get(),
                    None,
                    Some(("chief".to_owned(), Some(event.position))),
                    event.position,
                    scale,
                    window,
                    cx,
                );
            }),
        );
        // The Chief of Staff block sits above the list (selectors.rs, unified header), so it never scrolls.
        let main = self.sidebar_focus_stop(main, "chief", SidebarStopPlace::Fixed, appearance, cx);
        let other_rows = others.into_iter().filter(|_| expanded).map(|chief| {
            let command = json!({
                "type": "chief",
                "op": "focusOther",
                "sidebarSessionId": chief.sidebar_session_id,
            });
            chief_other_row(
                format!("native-sidebar-chief-{}", chief.machine_id),
                scale,
                colors,
                &chief.machine_label,
                chief.is_focused,
                chief
                    .is_focused
                    .then(|| super::decorations::selected_outline(appearance)),
                self.chief_dot(chief, appearance, cx),
            )
            .on_click(cx.listener(move |app, _, window, cx| {
                cx.stop_propagation();
                app.handle_native_sidebar_action(
                    &NativeSidebarAction {
                        command: command.clone(),
                    },
                    window,
                    cx,
                );
            }))
            .map(|row| {
                self.sidebar_focus_stop(
                    row,
                    format!("chief:{}", chief.machine_id),
                    SidebarStopPlace::Fixed,
                    appearance,
                    cx,
                )
            })
        });
        Some(
            {
                let insets = self.native_sidebar_side_insets(scale);
                chief_block(scale, insets.left, insets.right)
            }
            .child(main)
            .children(other_rows)
            .into_any_element(),
        )
    }

    /// The pointer entered (`hovered`) or left a Chief of Staff row whose top in the window is `top`:
    /// after the tooltip delay its card opens beside the sidebar (window/main_hub_card.rs on the
    /// desktop, web_host/main_hub_card.rs on the web), and it closes when the pointer leaves.
    pub(crate) fn hover_main_hub_row(
        &mut self,
        key: String,
        top: Option<f32>,
        hovered: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if !hovered {
            if self.native_sidebar.main_hub_card_pending.as_deref() == Some(key.as_str()) {
                self.native_sidebar.main_hub_card_pending = None;
            }
            if self
                .native_sidebar
                .main_hub_card_open
                .as_ref()
                .is_some_and(|(open, _)| *open == key)
            {
                self.close_main_hub_card(cx);
            }
            return;
        }
        let Some(top) = top else {
            return;
        };
        if self.native_sidebar.main_hub_card_pending.as_deref() == Some(key.as_str()) {
            return;
        }
        self.native_sidebar.main_hub_card_pending = Some(key.clone());
        let delay = self.configured_tooltip_delay();
        cx.spawn(async move |app, cx| {
            cx.background_executor().timer(delay).await;
            let _ = app.update(cx, |app, cx| {
                let still_here =
                    app.native_sidebar.main_hub_card_pending.as_deref() == Some(key.as_str());
                if still_here
                    && app.native_sidebar.menu.is_none()
                    && !cx.has_active_drag()
                    && !app.floating_sidebar_shown()
                {
                    app.open_main_hub_card(key, top, cx);
                }
            });
        })
        .detach();
    }

    /// A prepaint callback for the Main Hub row `key`: while that row's card is open, it reports
    /// the row as still under the pointer at the place the card opened, so the card stays up
    /// (window/main_hub_card.rs). A scroll, the row going away or a hover-out that never came
    /// leaves it unreported, and the card closes.
    pub(crate) fn main_hub_card_row_probe(
        &self,
        key: &str,
    ) -> impl FnOnce(gpui::Bounds<gpui::Pixels>, &mut gpui::Window, &mut gpui::App) + 'static {
        let opened_at = self
            .native_sidebar
            .main_hub_card_open
            .as_ref()
            .filter(|(open, _)| open == key)
            .map(|(_, top)| *top);
        let row = self.native_sidebar.main_hub_card_row.clone();
        move |bounds, window, _| {
            if let Some(top) = opened_at
                && (bounds.top().as_f32() - top).abs() < 1.0
                && bounds.contains(&window.mouse_position())
            {
                row.set(true);
            }
        }
    }

    /// A press on the row: the chat or the menu takes over, so the card goes and stays gone until
    /// the pointer comes back.
    pub(crate) fn dismiss_main_hub_card(&mut self, cx: &mut gpui::Context<Self>) {
        self.native_sidebar.main_hub_card_pending = None;
        if self.native_sidebar.main_hub_card_open.is_some() {
            self.close_main_hub_card(cx);
        }
    }

    /// The "Ask anything" row at the top of a home group whose computer has no Chief of Staff yet:
    /// a click starts it on the default agent (an older computer asks which agent), then its real
    /// row takes this place.
    pub(crate) fn render_native_sidebar_chief_placeholder(
        &self,
        group: &super::model::NativeSidebarGroup,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let snapshot = self.native_sidebar.snapshot.as_ref()?;
        let home = snapshot
            .home_headers
            .iter()
            .find(|home| home.group_id == group.group_id)?;
        if home.chief.is_some() || !chief_row_shown(snapshot.bots_mode || snapshot.gbots_mode) {
            return None;
        }
        let scale = appearance.scale;
        let command = chief_command("open", &home.machine_id);
        let menu_machine = home.machine_id.clone();
        Some(
            gpui_component::h_flex()
                .id(format!(
                    "native-sidebar-chief-placeholder-{}",
                    home.machine_id
                ))
                .role(gpui::Role::Button)
                .aria_label(format!(
                    "{}: ask anything",
                    super::chief_row_view::HOME_LABEL
                ))
                .h(px(30.0 * scale))
                .mx(px(3.0 * scale))
                .pl(px(4.0 * scale))
                .pr(px(6.0 * scale))
                .gap(px(10.0 * scale))
                .rounded(px(super::appearance::SIDEBAR_ROW_RADIUS * scale))
                .cursor_pointer()
                .hover(|row| row.bg(appearance.session_hover))
                .child(super::chief_row_view::flower(
                    16.0 * scale,
                    appearance.muted,
                ))
                .child(
                    div()
                        .id(format!(
                            "native-sidebar-chief-placeholder-title-{}",
                            home.machine_id
                        ))
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(gpui::FontWeight::LIGHT)
                        .child(super::chief_row_view::HOME_LABEL),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(12.0 * scale))
                        .text_color(appearance.muted)
                        .child(ghostex_i18n::tr("Ask anything")),
                )
                .children(home.elsewhere_dot.map(|status| {
                    self.dot_with_tooltip(
                        format!("native-sidebar-chief-dot-{}", home.machine_id),
                        super::status::elsewhere_indicator(status, scale),
                        super::status_tooltips::elsewhere_tooltip(status),
                        appearance,
                        cx,
                    )
                }))
                .on_click(cx.listener(move |app, _, window, cx| {
                    cx.stop_propagation();
                    app.handle_native_sidebar_action(
                        &NativeSidebarAction {
                            command: command.clone(),
                        },
                        window,
                        cx,
                    );
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |app, event: &gpui::MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        let items = app.native_sidebar_chief_menu(Some(&menu_machine), cx);
                        Self::show_native_sidebar_context_menu(
                            &items,
                            app.native_sidebar.chief_row_bounds.get(),
                            event.position,
                            scale,
                            window,
                            cx,
                        );
                    }),
                )
                .map(|row| {
                    // The placeholder sits in the list, in the row's place (rows.rs).
                    self.sidebar_focus_stop(
                        row,
                        "chief:pick-agent",
                        SidebarStopPlace::List,
                        appearance,
                        cx,
                    )
                })
                .into_any_element(),
        )
    }

    /// Ghostex AI's row with the card that explains it, beside the sidebar while the pointer rests on
    /// it, and the place its pick-an-agent menu and Earlier Chats hang from.
    pub(super) fn with_main_hub_card(
        &self,
        group_id: &str,
        row: gpui::Div,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let bounds = self.native_sidebar.chief_row_bounds.clone();
        let key = group_id.to_string();
        div()
            .id(format!("native-sidebar-ghostex-ai-{group_id}"))
            .w_full()
            .flex_shrink_0()
            .on_prepaint(super::menus::record_menu_owner(&bounds))
            .on_prepaint(self.main_hub_card_row_probe(&key))
            .on_hover(cx.listener(move |app, hovered: &bool, _, cx| {
                let top = bounds.get().map(|bounds| bounds.top().as_f32());
                app.hover_main_hub_row(key.clone(), top, *hovered, cx);
            }))
            .on_any_mouse_down(cx.listener(|app, _, _, cx| app.dismiss_main_hub_card(cx)))
            .child(row)
            .into_any_element()
    }

    /// The row's right-click menu, for `machine_id`'s Chief (the selected computer's when `None`).
    /// Opening it reads Change Agent's list again (chief_agents.rs).
    pub(crate) fn native_sidebar_chief_menu(
        &mut self,
        machine_id: Option<&str>,
        cx: &mut gpui::Context<Self>,
    ) -> Value {
        let machine = machine_id
            .map(str::to_string)
            .unwrap_or_else(|| self.native_sidebar_selected_machine());
        let chief = self.native_sidebar_chief_of(&machine);
        let has_chief = chief.is_some();
        self.load_native_sidebar_chief_agents(&machine, cx);
        if let Some(chief) = chief {
            self.gx_store_prefetch_coordinator_details_for_row(&chief.sidebar_session_id, cx);
        }
        Value::Array(self.native_sidebar_chief_menu_rows(&machine, has_chief))
    }

    /// Chief's own menu rows, over the session menu's when its row is a session row.
    pub(super) fn native_sidebar_chief_menu_rows(
        &self,
        machine: &str,
        has_chief: bool,
    ) -> Vec<Value> {
        let mut items = vec![
            json!({ "label": "New Chat", "icon": "plus", "disabled": !has_chief, "command": chief_command("newChat", machine) }),
        ];
        items.push(self.native_sidebar_chief_agents_row(machine, has_chief));
        items.push(json!({ "label": "Earlier Chats…", "icon": "history", "command": chief_command("earlier", machine) }));
        items.push(json!({ "label": "Goal & Instructions…", "icon": "target", "disabled": !has_chief, "command": chief_command("goal", machine) }));
        items.push(json!({ "label": "Memory…", "icon": "brain", "disabled": !has_chief, "command": chief_command("memory", machine) }));
        items.extend(self.native_sidebar_chief_mute_row(machine));
        items
    }

    /// Mute or Unmute of the project Ghostex AI's chats are in, which the Inbox can mute too.
    fn native_sidebar_chief_mute_row(&self, machine: &str) -> Option<Value> {
        let machine = match machine {
            ghostex_gx_core::LOCAL_MACHINE_ID => ghostex_gx_core::MachineId::Local,
            remote => ghostex_gx_core::MachineId::Remote(remote.to_string()),
        };
        let loaded = self.gx_store.core.presentation().loaded(&machine)?;
        let mutes = machine.is_local()
            || (loaded.capabilities.as_ref()).is_some_and(|capabilities| capabilities.mutes);
        let home = loaded.projects().iter().find(|project| project.is_home)?;
        // One muted with its Space is unmuted there.
        if !mutes || home.muted_by_space {
            return None;
        }
        let group = ghostex_gx_core::ProjectKey {
            machine,
            project_id: home.project_id.clone(),
        };
        let (label, icon) = match home.muted {
            true => ("Unmute", "bell"),
            false => ("Mute", "bell-off"),
        };
        Some(json!({
            "label": label,
            "icon": icon,
            "command": {
                "type": "setProjectMuted",
                "groupId": group.to_sidebar_group_id(),
                "muted": !home.muted,
            },
        }))
    }

    /// Runs `{ type: "chief", op, machineId?, ... }` from Chief's row, its home header and their
    /// menus. `machineId` names the computer whose Chief it is (the selected one when absent).
    pub(crate) fn run_native_sidebar_chief_command(
        &mut self,
        command: &Value,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let machine = command
            .get("machineId")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| self.native_sidebar_selected_machine());
        let chief = self.native_sidebar_chief_of(&machine);
        match command
            .get("op")
            .and_then(Value::as_str)
            .unwrap_or_default()
        {
            "open" => match chief {
                Some(chief) => self.focus_native_sidebar_chief(&chief.sidebar_session_id, cx),
                None => self.start_native_sidebar_chief(&machine, window, cx),
            },
            "loadAgents" => self.load_native_sidebar_chief_agents(&machine, cx),
            "focusOther" => {
                if let Some(id) = command.get("sidebarSessionId").and_then(Value::as_str) {
                    self.focus_native_sidebar_chief(id, cx);
                }
            }
            // A closed one comes back as a new session (`/api/restorePreviousSession`).
            "restoreEarlier" => {
                let id = command.get("sidebarSessionId").and_then(Value::as_str);
                if let Some(key) =
                    id.and_then(ghostex_gx_core::SessionKey::parse_sidebar_session_id)
                {
                    let history_id = ghostex_gx_core::session_history_id(&key);
                    #[cfg(not(ghostex_web))]
                    self.restore_previous_session_from_history(history_id, cx);
                    #[cfg(ghostex_web)]
                    self.web_restore_previous_session_from_history(history_id, None, None, cx);
                }
            }
            op @ ("pickAgent" | "setAgent" | "newChat") => {
                let op = if op == "pickAgent" { "open" } else { op };
                let mut params = json!({ "op": op });
                if let Some(agent_id) = command.get("agentId").and_then(Value::as_str) {
                    params["agentId"] = json!(agent_id);
                }
                if op == "setAgent" {
                    self.change_native_sidebar_chief_agent(machine, params, cx);
                } else if op != "open" {
                    self.ask_before_native_sidebar_chief_new_chat(machine, params, cx);
                } else {
                    self.change_native_sidebar_chief(&machine, params, cx);
                }
            }
            action @ ("goal" | "memory") => {
                if let Some(chief) = chief {
                    self.dispatch_native_sidebar_command(
                        json!({
                            "type": "coordinatorSessionAction",
                            "sessionId": chief.sidebar_session_id,
                            "action": action,
                        }),
                        cx,
                    );
                }
            }
            "earlier" => self.show_native_sidebar_chief_earlier(&machine, window, cx),
            _ => {}
        }
    }

    /// The computer whose Ghostex AI the sidebar's one row is, else the machine tab it shows
    /// (`local` with the computers combined).
    pub(crate) fn native_sidebar_selected_machine(&self) -> String {
        self.native_sidebar
            .snapshot
            .as_ref()
            .map(|snapshot| match snapshot.home_headers.first() {
                Some(home) => home.machine_id.clone(),
                None => snapshot.selected_machine_id.clone(),
            })
            .filter(|machine| !machine.is_empty())
            .unwrap_or_else(|| ghostex_gx_core::LOCAL_MACHINE_ID.to_string())
    }

    /// `machine_id`'s Chief.
    pub(crate) fn native_sidebar_chief_of(&self, machine_id: &str) -> Option<NativeSidebarChief> {
        let snapshot = self.native_sidebar.snapshot.as_ref()?;
        snapshot
            .chiefs
            .iter()
            .chain(
                snapshot
                    .home_headers
                    .iter()
                    .filter_map(|home| home.chief.as_ref()),
            )
            .find(|chief| chief.machine_id == machine_id)
            .cloned()
    }

    /// Where `/api/chief` goes: `None` for this computer, the tunnel of a remote one. `Err` when
    /// that computer is not connected.
    pub(crate) fn native_sidebar_chief_target(
        &self,
        machine_id: &str,
    ) -> Result<Option<crate::app::model::GpuiRemoteGxserverRequestTarget>, ()> {
        if machine_id.is_empty() || machine_id == ghostex_gx_core::LOCAL_MACHINE_ID {
            return Ok(None);
        }
        self.gpui_remote_gxserver_request_target(machine_id)
            .map(Some)
            .ok_or(())
    }

    /// The sidebar id of session `project_id`/`session_id` on `machine_id`.
    pub(crate) fn native_sidebar_chief_row_id(
        machine_id: &str,
        project_id: &str,
        session_id: &str,
    ) -> String {
        let machine = if machine_id.is_empty() || machine_id == ghostex_gx_core::LOCAL_MACHINE_ID {
            ghostex_gx_core::MachineId::Local
        } else {
            ghostex_gx_core::MachineId::Remote(machine_id.to_string())
        };
        ghostex_gx_core::SessionKey {
            machine,
            project_id: project_id.to_string(),
            session_id: session_id.to_string(),
        }
        .to_sidebar_session_id()
    }

    /// Change Agent: the same chat goes on with the picked agent, and Ghostex asks first only while
    /// its agent is working (CDXC:SessionChat 2026-12-24 in server/src/joined_chat/role.rs). A
    /// computer whose Ghostex is older, or an agent with no chat view, takes a new chat, which
    /// asks first.
    pub(super) fn change_native_sidebar_chief_agent(
        &mut self,
        machine: String,
        mut params: Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let in_place = self
            .native_sidebar
            .chief_agents
            .get(&machine)
            .is_some_and(|known| known.in_place);
        if in_place {
            params["stopWorking"] = json!(false);
            self.change_native_sidebar_chief(&machine, params, cx);
        } else {
            self.ask_before_native_sidebar_chief_new_chat(machine, params, cx);
        }
    }

    /// The question a refused Change Agent turns into. Whether it asked one.
    fn ask_after_native_sidebar_chief_refusal(
        &mut self,
        machine: &str,
        mut params: Value,
        code: Option<&str>,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        match code {
            Some("agentWorking") if params["stopWorking"] == false => {
                params["stopWorking"] = json!(true);
                let machine = machine.to_string();
                let label = super::chief_row_view::CHIEF_NAME;
                self.gx_store_confirm_in_app(
                    ghostex_gx_core::CloseConfirmation {
                        title: format!("{label} is still working"),
                        message: "Changing its agent stops it. Anything it was in the middle of stays unfinished."
                            .to_string(),
                        confirm_label: "Stop and switch".to_string(),
                    },
                    Box::new(move |app, cx| app.change_native_sidebar_chief(&machine, params, cx)),
                    cx,
                );
                true
            }
            Some("agentNeedsNewChat") => {
                params["newChat"] = json!(true);
                self.ask_before_native_sidebar_chief_new_chat(machine.to_string(), params, cx);
                true
            }
            _ => false,
        }
    }

    /// New Chat always asks first (CDXC:Chief 2026-12-14 in window/chief_new_chat_modal.rs), and so
    /// does a Change Agent that takes a new chat.
    pub(super) fn ask_before_native_sidebar_chief_new_chat(
        &mut self,
        machine: String,
        params: Value,
        cx: &mut gpui::Context<Self>,
    ) {
        use crate::app::model::GpuiAppModalKind;
        use crate::app::window::{
            CHIEF_NEW_CHAT_MODAL_INITIAL_HEIGHT, CHIEF_NEW_CHAT_MODAL_WIDTH,
            ChiefNewChatModalCommand, GpuiChiefNewChatModalWindow,
        };
        let label = super::chief_row_view::CHIEF_NAME;
        let (title, message, confirm) = if params["op"] == "setAgent" {
            (
                format!("Move {label} to another agent?"),
                format!(
                    "A new chat starts on that agent. This chat stays under {label} as an earlier chat, and its goal, memory and threads carry over."
                ),
                "Change Agent".to_string(),
            )
        } else {
            (
                format!("Start a new chat with {label}?"),
                format!(
                    "This chat stays under {label} as an earlier chat. Its goal, memory and threads carry over to the new one."
                ),
                "New Chat".to_string(),
            )
        };
        let palette = self.gpui_native_dialog_palette();
        let host = self.native_app_modal_host(cx, move |app, command, cx| {
            app.release_native_app_modal_window(GpuiAppModalKind::ChiefNewChat, cx);
            if let ChiefNewChatModalCommand::Start = command {
                app.change_native_sidebar_chief(&machine, params.clone(), cx);
            }
            cx.notify();
        });
        self.open_native_app_modal(
            GpuiAppModalKind::ChiefNewChat,
            CHIEF_NEW_CHAT_MODAL_WIDTH,
            CHIEF_NEW_CHAT_MODAL_INITIAL_HEIGHT,
            move |window, cx| {
                cx.new(|cx| {
                    GpuiChiefNewChatModalWindow::new(
                        palette, host, title, message, confirm, window, cx,
                    )
                })
            },
            cx,
        );
    }

    pub(super) fn chief_target_or_toast(
        &mut self,
        machine_id: &str,
        cx: &mut gpui::Context<Self>,
    ) -> Option<Option<crate::app::model::GpuiRemoteGxserverRequestTarget>> {
        match self.native_sidebar_chief_target(machine_id) {
            Ok(target) => Some(target),
            Err(()) => {
                self.dispatch_gpui_sidebar_toast(
                    "warning",
                    "That computer is not connected",
                    "",
                    cx,
                );
                None
            }
        }
    }

    /// Opens a Chief's chat like a click on its session card would.
    pub(crate) fn focus_native_sidebar_chief(
        &mut self,
        sidebar_session_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        self.note_row_click(sidebar_session_id, false);
        self.dispatch_native_sidebar_ui(
            json!({ "type": "selectSession", "sessionId": sidebar_session_id, "mode": "focus" }),
            cx,
        );
        #[cfg(not(ghostex_web))]
        {
            let _ = self.react_to_native_sidebar_session_click(sidebar_session_id, cx);
        }
    }

    /// Chief's first open on `machine_id`: on its default agent, or the one the user picks from its
    /// row on a computer that names none.
    fn start_native_sidebar_chief(
        &mut self,
        machine_id: &str,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let machine = machine_id.to_string();
        let Some(target) = self.chief_target_or_toast(machine_id, cx) else {
            return;
        };
        let owner = self.native_sidebar.chief_row_bounds.clone();
        cx.spawn_in(window, async move |this, cx| {
            let status =
                crate::app::gx_store::gx_rpc(target, "/api/chief", json!({ "op": "status" })).await;
            let _ = this.update_in(cx, |app, window, cx| {
                let status = match status {
                    Ok(status) => status,
                    Err(error) => {
                        app.dispatch_gpui_sidebar_toast(
                            "warning",
                            "Ghostex AI isn't available",
                            &error.message,
                            cx,
                        );
                        return;
                    }
                };
                app.remember_native_sidebar_chief_status(&machine, &status);
                // Opened from another window or the phone meanwhile: just open it.
                if let (Some(project_id), Some(session_id)) = (
                    status["chief"]["projectId"].as_str(),
                    status["chief"]["sessionId"].as_str(),
                ) {
                    let row_id = Self::native_sidebar_chief_row_id(&machine, project_id, session_id);
                    app.focus_native_sidebar_chief(&row_id, cx);
                    return;
                }
                // CDXC:Chief 2026-11-21 DECISION (server/src/chief/model.rs): Chief of Staff starts
                // on the user's default agent, with no question. A computer whose gxserver predates
                // that names no `defaultAgentId`, and keeps the agent question.
                if let Some(agent_id) = status["defaultAgentId"].as_str() {
                    app.change_native_sidebar_chief(
                        &machine,
                        json!({ "op": "open", "agentId": agent_id }),
                        cx,
                    );
                    return;
                }
                let mut items = vec![json!({ "label": "Which agent runs Ghostex AI?", "disabled": true })];
                items.extend(
                    app.native_sidebar
                        .chief_agents
                        .get(&machine)
                        .into_iter()
                        .flat_map(|known| &known.agents)
                        .map(|agent| {
                            json!({
                                "label": agent.name,
                                "command": { "type": "chief", "op": "pickAgent", "agentId": agent.agent_id, "machineId": machine },
                            })
                        }),
                );
                if items.len() == 1 {
                    app.dispatch_gpui_sidebar_toast(
                        "warning",
                        "No agent can run Ghostex AI",
                        "Set up Claude, Codex or another coordinator agent in Settings > Agents first.",
                        cx,
                    );
                    return;
                }
                let position = owner
                    .get()
                    .map(|bounds| bounds.bottom_left())
                    .unwrap_or_default();
                let scale = app
                    .native_sidebar
                    .snapshot
                    .as_ref()
                    .map(|snapshot| super::appearance::SidebarAppearance::from_hud(&snapshot.hud, window).scale)
                    .unwrap_or(1.0);
                Self::show_native_sidebar_menu_hung(
                    &json!(items),
                    owner.get(),
                    None,
                    Some(("chief-pick".to_owned(), None)),
                    position,
                    scale,
                    window,
                    cx,
                );
            });
        })
        .detach();
    }

    /// Earlier Chats' rows from what is known now: every connected computer's past Ghostex AI
    /// chats in one list, newest first, each with its computer's name while there is more than one
    /// (the user's decision is in server/src/chief/session.rs `past_chats`).
    fn chief_earlier_menu_items(&self, machine: &str) -> Vec<Value> {
        let computers = self.chief_computers(machine);
        let several = computers.len() > 1;
        let mut chats: Vec<_> = computers
            .iter()
            .filter_map(|(id, label)| {
                let known = self.native_sidebar.chief_agents.get(id)?;
                let chats = known.earlier_chats.as_deref()?;
                Some(chats.iter().map(move |chat| (id, label, chat)))
            })
            .flatten()
            .collect();
        chats.sort_by(|a, b| b.2.last_active_at.cmp(&a.2.last_active_at));
        let mut items = vec![json!({ "label": "Earlier chats", "disabled": true })];
        if chats.is_empty() {
            items.push(json!({ "label": "No earlier chats yet", "disabled": true }));
        }
        items.extend(chats.into_iter().map(|(id, label, chat)| {
            let mut row = json!({
                "label": chat.title,
                "icon": "message-circle",
                "command": {
                    "type": "chief",
                    "op": if chat.closed { "restoreEarlier" } else { "focusOther" },
                    "sidebarSessionId":
                        Self::native_sidebar_chief_row_id(id, &chat.project_id, &chat.session_id),
                    "machineId": id,
                },
            });
            if several {
                row["detail"] = json!(label);
                row["twoLineRow"] = json!(true);
            }
            row
        }));
        let history_group = self.native_sidebar.snapshot.as_ref().and_then(|snapshot| {
            let mut homes = snapshot.home_headers.iter();
            homes.find(|home| home.machine_id == machine)
        });
        if let Some(home) = history_group {
            items.push(json!({ "separator": true }));
            items.push(json!({
                "label": "History",
                "icon": "history",
                "command": { "type": "projectAction", "action": "history", "groupId": home.group_id },
            }));
        }
        items
    }

    /// `machine`, then the other connected computers, each with its name: whose past chats Earlier
    /// Chats lists.
    fn chief_computers(&self, machine: &str) -> Vec<(String, String)> {
        let mut computers: Vec<(String, String)> =
            crate::app::gx_chat::session_directory::ghostex_ai_computers()
                .into_iter()
                .filter(|computer| !computer.offline)
                .map(|computer| (computer.machine_id, computer.name))
                .collect();
        // `machine` leads, and is alone while no other computer has a Ghostex AI.
        if computers.len() < 2 {
            computers.clear();
        }
        match computers.iter().position(|(id, _)| id == machine) {
            Some(at) => computers[..=at].rotate_right(1),
            None => computers.insert(0, (machine.to_string(), String::new())),
        }
        computers
    }

    /// Earlier Chats: shows what is known from `/api/chief` status right away (read when the menu
    /// opened), and quietly fills in what each computer answers.
    ///
    /// CDXC:Chief 2026-11-22 WHY: the earlier chats New Chat keeps (server/src/chief/session.rs
    /// `earlier_chats`) were listed nowhere of their own, so the user could not find them among
    /// Main Hub's other sleeping sessions.
    fn show_native_sidebar_chief_earlier(
        &mut self,
        machine_id: &str,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(target) = self.chief_target_or_toast(machine_id, cx) else {
            return;
        };
        let trigger = format!("chief-earlier:{machine_id}");
        let known = self.native_sidebar.chief_agents.get(machine_id);
        if known.is_some_and(|known| known.earlier_chats.is_some()) {
            self.open_native_sidebar_chief_earlier(machine_id, &trigger, window, cx);
        }
        // A computer that isn't connected keeps what it said last.
        let others = self.chief_computers(machine_id);
        let others = others.into_iter().skip(1).filter_map(|(id, _)| {
            let target = self.native_sidebar_chief_target(&id).ok()?;
            Some((id, target))
        });
        let asked: Vec<_> = std::iter::once((machine_id.to_string(), target))
            .chain(others)
            .collect();
        for (asked, target) in asked {
            let (machine, trigger) = (machine_id.to_string(), trigger.clone());
            cx.spawn_in(window, async move |this, cx| {
                let status =
                    crate::app::gx_store::gx_rpc(target, "/api/chief", json!({ "op": "status" }))
                        .await;
                let _ = this.update_in(cx, |app, window, cx| {
                    let own = asked == machine;
                    let opened = app.native_sidebar.chief_agents.get(&machine);
                    let opened = opened.is_some_and(|known| known.earlier_chats.is_some());
                    match status {
                        Ok(status) => app.remember_native_sidebar_chief_status(&asked, &status),
                        Err(error) => {
                            if own && !opened {
                                app.dispatch_gpui_sidebar_toast(
                                    "warning",
                                    "Earlier chats didn't load",
                                    &error.message,
                                    cx,
                                );
                            }
                            return;
                        }
                    }
                    if own && !opened {
                        app.open_native_sidebar_chief_earlier(&machine, &trigger, window, cx);
                        return;
                    }
                    let items = app.chief_earlier_menu_items(&machine);
                    if let Some(panel) = app
                        .native_sidebar
                        .menu
                        .as_mut()
                        .filter(|menu| menu.opened_by(&trigger))
                        .and_then(|menu| menu.panels.first_mut())
                        && panel.items != items
                    {
                        panel.replace_items(items);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    fn open_native_sidebar_chief_earlier(
        &mut self,
        machine: &str,
        trigger: &str,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let owner = self.native_sidebar.chief_row_bounds.get();
        let scale = self
            .native_sidebar
            .snapshot
            .as_ref()
            .map(|snapshot| SidebarAppearance::from_hud(&snapshot.hud, window).scale)
            .unwrap_or(1.0);
        Self::show_native_sidebar_menu_hung(
            &json!(self.chief_earlier_menu_items(machine)),
            owner,
            None,
            Some((trigger.to_string(), None)),
            owner.map(|bounds| bounds.bottom_left()).unwrap_or_default(),
            scale,
            window,
            cx,
        );
    }

    /// Opens Ask Ghostex AI with the theme-design request Settings > Themes' AI card sends; gxserver
    /// writes it for the agent this computer has (server/src/chief/theme_design.rs).
    pub(crate) fn open_chief_design_theme(&mut self, cx: &mut gpui::Context<Self>) {
        let machine = ghostex_gx_core::LOCAL_MACHINE_ID.to_string();
        self.change_native_sidebar_chief(&machine, json!({ "op": "designTheme" }), cx);
    }

    /// `open` (first open with the picked agent), `newChat`, `setAgent`, `prompt` or `designTheme`,
    /// then opens the chat.
    fn change_native_sidebar_chief(
        &mut self,
        machine_id: &str,
        params: Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(target) = self.chief_target_or_toast(machine_id, cx) else {
            return;
        };
        let machine = machine_id.to_string();
        let staged_group_id = {
            #[cfg(not(ghostex_web))]
            {
                let op = params.get("op").and_then(Value::as_str).unwrap_or_default();
                // Change Agent on the open chat makes no new one.
                let same_chat = params.get("stopWorking").is_some() && params["newChat"] != true;
                if matches!(op, "newChat" | "setAgent" | "open") && !same_chat {
                    let project_key = self
                        .native_sidebar
                        .snapshot
                        .as_ref()
                        .and_then(|snapshot| {
                            snapshot
                                .home_headers
                                .iter()
                                .find(|home| home.machine_id == machine)
                                .and_then(|home| {
                                    ghostex_gx_core::ProjectKey::parse_sidebar_group_id(
                                        &home.group_id,
                                    )
                                })
                                // The one row can be another computer's than its group.
                                .filter(|key| {
                                    key.machine
                                        .remote_id()
                                        .unwrap_or(ghostex_gx_core::LOCAL_MACHINE_ID)
                                        == machine
                                })
                        })
                        .or_else(|| {
                            self.native_sidebar_chief_of(&machine).and_then(|chief| {
                                ghostex_gx_core::SessionKey::parse_sidebar_session_id(
                                    &chief.sidebar_session_id,
                                )
                                .map(|session| session.project_key())
                            })
                        });
                    let agent_id = params
                        .get("agentId")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .or_else(|| {
                            self.native_sidebar
                                .chief_agents
                                .get(&machine)
                                .and_then(|known| known.current.clone())
                        })
                        .or_else(|| {
                            self.gx_store
                                .runtime_facts
                                .hud()
                                .and_then(|hud| hud["defaultAgentId"].as_str())
                                .map(str::to_string)
                        })
                        .unwrap_or_else(|| "claude".to_string());
                    if let Some(project_key) = project_key {
                        let group_id = project_key.to_sidebar_group_id();
                        self.stage_agent_launch_placeholder_for_project(
                            project_key,
                            &agent_id,
                            None,
                            true,
                            cx,
                        );
                        Some(group_id)
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
            #[cfg(ghostex_web)]
            {
                None::<String>
            }
        };
        let failed = if params["op"] == "setAgent" {
            "The agent didn't change"
        } else {
            "Ghostex AI didn't start"
        };
        let asked = self.gx_store_asked_from();
        cx.spawn(async move |this, cx| {
            // A chat that changes its agent answers once the new one is up.
            let answer = crate::app::gx_store::gx_rpc_with_timeout(
                target,
                "/api/chief",
                params.clone(),
                std::time::Duration::from_secs(90),
            )
            .await;
            let _ = this.update(cx, |app, cx| match answer {
                Ok(result) => {
                    let chief = &result["chief"];
                    if let Some(agent_id) = chief["agentId"].as_str() {
                        app.native_sidebar
                            .chief_agents
                            .entry(machine.clone())
                            .or_default()
                            .current = Some(agent_id.to_string());
                    }
                    let Some((project_id, session_id)) =
                        chief["projectId"].as_str().zip(chief["sessionId"].as_str())
                    else {
                        if let Some(group_id) = staged_group_id.as_deref() {
                            app.cancel_agent_launch_placeholder_for_group(None, Some(group_id), cx);
                        }
                        return;
                    };
                    // CDXC:Chief 2026-11-22 WHY: a chat gxserver just made (first open, New Chat,
                    // Change Agent) opens the way every other create does, straight in Chat. A
                    // row click only switched to Chat once the agent had booted, so the user saw
                    // the terminal first, with the home folder's trust question Ghostex answers for
                    // Ask Ghostex AI (chief/presentation.rs), and that late switch moved the held
                    // first message out of the agent's box into the chat box.
                    let created = matches!(result["status"].as_str(), Some("created" | "replaced"));
                    if !created {
                        if let Some(group_id) = staged_group_id.as_deref() {
                            app.cancel_agent_launch_placeholder_for_group(None, Some(group_id), cx);
                        }
                        let row_id =
                            Self::native_sidebar_chief_row_id(&machine, project_id, session_id);
                        app.focus_native_sidebar_chief(&row_id, cx);
                    } else if machine.is_empty() || machine == ghostex_gx_core::LOCAL_MACHINE_ID {
                        if app.discard_created_session_if_placeholder_closed_by_user(
                            None, project_id, session_id, None, cx,
                        ) {
                            return;
                        }
                        let session = ghostex_gx_core::SessionKey::local(project_id, session_id);
                        app.claim_agent_launch_placeholder(&session, None, cx);
                        app.gx_store_open_created_session(
                            &asked,
                            &session,
                            false,
                            Some("chat"),
                            cx,
                        );
                    } else {
                        if app.discard_created_session_if_placeholder_closed_by_user(
                            Some(&machine),
                            project_id,
                            session_id,
                            None,
                            cx,
                        ) {
                            return;
                        }
                        let session = ghostex_gx_core::SessionKey::remote(
                            machine.clone(),
                            project_id.to_string(),
                            session_id.to_string(),
                        );
                        app.claim_agent_launch_placeholder(&session, None, cx);
                        app.gx_store_open_created_session(
                            &asked,
                            &session,
                            false,
                            Some("chat"),
                            cx,
                        );
                    }
                }
                Err(error) => {
                    if let Some(group_id) = staged_group_id.as_deref() {
                        app.cancel_agent_launch_placeholder_for_group(None, Some(group_id), cx);
                    }
                    if app.ask_after_native_sidebar_chief_refusal(
                        &machine,
                        params,
                        error.code.as_deref(),
                        cx,
                    ) {
                        return;
                    }
                    app.dispatch_gpui_sidebar_toast("warning", failed, &error.message, cx);
                }
            });
        })
        .detach();
    }
}
