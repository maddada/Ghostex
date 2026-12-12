//! Chief's row under the Spaces bar: the flower, "Chief", its status dot, and with computers
//! combined a "+N" that unfolds the other computers' Chief rows. A click opens its chat (on first
//! open it asks which agent runs it), and its menu has New Chat, Change Agent, Goal & Instructions,
//! Memory and Disable Extension.
//!
//! CDXC:Chief 2026-11-08 DECISION:
//! User (Q1734, Q1735, Q1740, Q1743, Q1747): "own row but under spaces bar please (stays static while switching space)", with the Ghostex flower; "ask which agent on first open"; the menu's Close is "Disable Extension", which turns the extension off (hides the row, stops the agent, keeps its chat and memory); with computers combined "this computer's row plus a count", whose "+N" unfolds the other computers' Chief rows the way a coordinator's threads fold.
//! CDXC:Chief 2026-11-08 DECISION:
//! User (Q1911, Q1910, Q1991, Q1993): the row is now the header of the home project (gx-core `home_headers`, drawn by project_header.rs in the project header's place): its click opens Chief's chat, its chevron folds the home's sessions, its menu is Chief's items over the project's own (Move to Space included). With computers combined the homes are one list under this one header, each other computer's chat with its chip (Q1993, gx-core merged.rs). Resting on the row opens its card beside the sidebar (Q1991, window/main_hub_card.rs). The row under the Spaces bar stays only for a computer with no home project (an older gxserver) and in the Unified sidebar. New Chat and Change Agent ask first (`chiefConfirmNewChat`, window/chief_new_chat_modal.rs).
//! SEE-ALSO: packages/gx-core/src/sidebar_view/chief.rs (which rows), server/src/chief/ (the session and `/api/chief`).

use gpui::AppContext as _;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::ElementExt as _;
use gpui_component::tooltip::ManagedTooltipExt as _;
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
    }
}

/// Whether New Chat and Change Agent ask first (`chiefConfirmNewChat`, on by default).
fn confirm_new_chat_on() -> bool {
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    settings
        .object()
        .get(CONFIRM_NEW_CHAT_SETTING)
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

const CONFIRM_NEW_CHAT_SETTING: &str = "chiefConfirmNewChat";
const SHOW_ON_ALL_SPACES_SETTING: &str = "chiefShowOnAllSpaces";

/// The Chief of Staff card's key for the row under the Spaces bar (a home header's is its group id).
const STATIC_ROW_KEY: &str = "chief-row";

/// The status dot a Chief row draws, the same dots and order as a session card's.
pub(crate) fn chief_status(chief: &NativeSidebarChief, scale: f32) -> Option<AnyElement> {
    use super::status::{activity_indicator, approval_indicator, question_indicator};
    if chief.awaiting_approval {
        return Some(approval_indicator(scale));
    }
    if chief.failed {
        return activity_indicator(&chief.activity, false, true, scale);
    }
    if chief.has_question {
        return Some(question_indicator(
            &chief.activity,
            scale,
            titlebar_background(),
        ));
    }
    activity_indicator(&chief.activity, chief.has_background_work, false, scale)
}

fn chief_command(op: &str, machine_id: &str) -> Value {
    json!({ "type": "chief", "op": op, "machineId": machine_id })
}

impl GhostexGpuiApp {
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
        if homed(snapshot.selected_machine_id.as_str()) {
            return None;
        }
        let scale = appearance.scale;
        // The selected computer's Chief is the main row (this computer's with computers combined,
        // the tab's own with Separate by machine); the others fold under it.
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
            local.and_then(|chief| chief_status(chief, scale)),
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
                let items = app.native_sidebar_chief_menu(None);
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
                chief_status(chief, scale),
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

    /// The "Start here" row at the top of a home group whose computer has no Chief of Staff yet:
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
        // CDXC:Chief 2026-11-27 DECISION: User (Q5287 B): under the Ghostex AI header each computer's
        // row reads the computer's name, this one before its first open too. Its short name
        // (CDXC:RemoteMachines 2026-12-05 in gx-core computer_short_names.rs), the full name on hover.
        let label = home.machine_short_label.clone();
        let tooltip = format!(
            "{} on {}",
            super::chief_row_view::CHIEF_NAME,
            home.machine_label
        );
        let tooltip_span = self.native_sidebar_tooltip_span(scale);
        let machine_icon = self
            .sidebar_machine_icon_asset(&home.machine_id)
            .unwrap_or("titlebar/device-desktop.svg");
        Some(
            gpui_component::h_flex()
                .id(format!(
                    "native-sidebar-chief-placeholder-{}",
                    home.machine_id
                ))
                .role(gpui::Role::Button)
                .aria_label(format!(
                    "{} on {label}: start here",
                    super::chief_row_view::CHIEF_NAME
                ))
                .h(px(34.0 * scale))
                .mx(px(3.0 * scale))
                .pl(px(8.0 * scale))
                .pr(px(8.0 * scale))
                .gap(px(8.0 * scale))
                .rounded(px(super::appearance::SIDEBAR_ROW_RADIUS * scale))
                .cursor_pointer()
                .hover(|row| row.bg(appearance.session_hover))
                .child(titlebar_svg_icon(
                    machine_icon,
                    13.0 * scale,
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
                        .child(label.clone())
                        .managed_discrete_tooltip_with_placement(
                            tooltip_span.placement(),
                            appearance.tooltip_delay,
                            move |window, cx| {
                                super::tooltips::sidebar_tooltip(
                                    tooltip.clone(),
                                    tooltip_span,
                                    scale,
                                    window,
                                    cx,
                                )
                            },
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(13.0 * scale))
                        .text_color(appearance.muted)
                        .child(ghostex_i18n::tr("Start here")),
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
                    // Main Hub's placeholder row sits in the list, under its project header (rows.rs).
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

    /// Main Hub's own items over the home project's menu: where it shows, whether New Chat asks,
    /// the secret folders, and Start Chief of Staff before its first open.
    ///
    /// CDXC:Chief 2026-11-08 DECISION:
    /// User: "Please don't make Main Hub a thread AND a project header ... Let's just always pin 1 thread to the top of Main Hub called Chief of Staff, and we can have general sessions there too". Main Hub's header is only the home project's: a click folds it, its menu is the project's with Main Hub's settings on top, and its card stays. Chief of Staff is a session row pinned first under it whose own menu has New Chat, Change Agent and its editors (`native_sidebar_session_menu_with_chief`); before the first open a "Pick an agent" row stands in its place (rows.rs). Supersedes the header that opened Chief's chat.
    pub(crate) fn native_sidebar_home_menu(&self, machine_id: &str) -> Value {
        let mut items = Vec::new();
        if self.native_sidebar_chief_of(machine_id).is_none() {
            items.push(json!({ "label": format!("Start {}", super::chief_row_view::CHIEF_NAME), "icon": "plus", "command": chief_command("open", machine_id) }));
        }
        // The first GBot has no GBots heading to add it from yet (native_sidebar/gbots_rows.rs).
        if machine_id == ghostex_gx_core::LOCAL_MACHINE_ID && super::gbots_rows::gbots_on() {
            items.push(json!({ "label": "New GBot…", "icon": "robot", "command": { "type": "gbots", "op": "newGbot" } }));
        }
        // The settings are this computer's; another computer's home is drawn in its own entry
        // only when this one has none.
        if machine_id == ghostex_gx_core::LOCAL_MACHINE_ID {
            let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
            let settings = settings.object();
            let on = |key: &str, default: bool| {
                settings
                    .get(key)
                    .and_then(Value::as_bool)
                    .unwrap_or(default)
            };
            items.push(json!({
                "label": "Show on All Spaces",
                "icon": "stack",
                "checked": on(SHOW_ON_ALL_SPACES_SETTING, false),
                "command": { "type": "chief", "op": "toggleSetting", "key": SHOW_ON_ALL_SPACES_SETTING },
            }));
            items.push(json!({
                "label": "Ask Before New Chat",
                "icon": "help-circle",
                "checked": on(CONFIRM_NEW_CHAT_SETTING, true),
                "command": { "type": "chief", "op": "toggleSetting", "key": CONFIRM_NEW_CHAT_SETTING },
            }));
            if cfg!(not(ghostex_web)) {
                items.push(json!({ "label": "Folders Agents Can't Read…", "icon": "lock", "command": chief_command("homeSettings", machine_id) }));
            }
        }
        json!(items)
    }

    /// A session row's menu, with Chief of Staff's own items first when the row is a Chief.
    pub(crate) fn native_sidebar_session_menu_with_chief(
        &self,
        session: &super::model::NativeSidebarSession,
        menu: &Value,
    ) -> Value {
        if !session.is_chief {
            return menu.clone();
        }
        let machine = ghostex_gx_core::SessionKey::parse_sidebar_session_id(&session.session_id)
            .map(|key| {
                key.machine
                    .remote_id()
                    .unwrap_or(ghostex_gx_core::LOCAL_MACHINE_ID)
                    .to_string()
            })
            .unwrap_or_else(|| ghostex_gx_core::LOCAL_MACHINE_ID.to_string());
        let mut items = self
            .native_sidebar_chief_menu(Some(&machine))
            .as_array()
            .cloned()
            .unwrap_or_default();
        items.push(json!({ "separator": true }));
        items.extend(menu.as_array().cloned().unwrap_or_default());
        Value::Array(items)
    }

    /// The row's right-click menu, for `machine_id`'s Chief (the selected computer's when `None`).
    /// Change Agent's agents come from the last `/api/chief` status this app read
    /// (`chief_agents`).
    pub(crate) fn native_sidebar_chief_menu(&self, machine_id: Option<&str>) -> Value {
        let machine = machine_id
            .map(str::to_string)
            .unwrap_or_else(|| self.native_sidebar_selected_machine());
        let current = self
            .native_sidebar
            .chief_agent_id
            .clone()
            .unwrap_or_default();
        let agents: Vec<Value> = self
            .native_sidebar
            .chief_agents
            .iter()
            .map(|(agent_id, name)| {
                json!({
                    "label": name,
                    "checked": *agent_id == current,
                    "command": { "type": "chief", "op": "setAgent", "agentId": agent_id, "machineId": machine },
                })
            })
            .collect();
        let has_chief = self.native_sidebar_chief_of(&machine).is_some();
        let mut items = vec![
            json!({ "label": "New Chat", "icon": "plus", "disabled": !has_chief, "command": chief_command("newChat", &machine) }),
        ];
        if agents.is_empty() {
            items.push(json!({ "label": "Change Agent", "icon": "robot", "disabled": true }));
        } else {
            items.push(json!({ "label": "Change Agent", "icon": "robot", "disabled": !has_chief, "children": agents }));
        }
        items.push(json!({ "label": "Earlier Chats…", "icon": "history", "command": chief_command("earlier", &machine) }));
        items.push(json!({ "label": "Goal & Instructions…", "icon": "target", "disabled": !has_chief, "command": chief_command("goal", &machine) }));
        items.push(json!({ "label": "Memory…", "icon": "brain", "disabled": !has_chief, "command": chief_command("memory", &machine) }));
        json!(items)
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
                Some(chief) => {
                    self.focus_native_sidebar_chief(&chief.sidebar_session_id, cx);
                    self.refresh_native_sidebar_chief_status(&machine, None, cx);
                }
                None => self.refresh_native_sidebar_chief_status(&machine, Some(window), cx),
            },
            "focusOther" => {
                if let Some(id) = command.get("sidebarSessionId").and_then(Value::as_str) {
                    self.focus_native_sidebar_chief(id, cx);
                }
            }
            op @ ("pickAgent" | "setAgent" | "newChat") => {
                let op = if op == "pickAgent" { "open" } else { op };
                let mut params = json!({ "op": op });
                if let Some(agent_id) = command.get("agentId").and_then(Value::as_str) {
                    params["agentId"] = json!(agent_id);
                }
                if op != "open" && confirm_new_chat_on() {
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
            "toggleSetting" => {
                if let Some(key @ (SHOW_ON_ALL_SPACES_SETTING | CONFIRM_NEW_CHAT_SETTING)) =
                    command.get("key").and_then(Value::as_str)
                {
                    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
                    let default = key == CONFIRM_NEW_CHAT_SETTING;
                    let current = settings
                        .object()
                        .get(key)
                        .and_then(Value::as_bool)
                        .unwrap_or(default);
                    self.save_native_sidebar_chief_setting(key, !current, cx);
                }
            }
            "homeSettings" => {
                #[cfg(not(ghostex_web))]
                self.open_gpui_settings_tab("agents", Some(window), cx);
            }
            _ => {}
        }
    }

    /// The machine tab the sidebar shows (`local` with the computers combined).
    fn native_sidebar_selected_machine(&self) -> String {
        self.native_sidebar
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot.selected_machine_id.clone())
            .filter(|machine| !machine.is_empty())
            .unwrap_or_else(|| ghostex_gx_core::LOCAL_MACHINE_ID.to_string())
    }

    /// `machine_id`'s Chief.
    fn native_sidebar_chief_of(&self, machine_id: &str) -> Option<NativeSidebarChief> {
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
    fn native_sidebar_chief_target(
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
    fn native_sidebar_chief_row_id(machine_id: &str, project_id: &str, session_id: &str) -> String {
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

    /// New Chat and Change Agent ask first while `chiefConfirmNewChat` is on: the dialog's
    /// "Don't ask again" turns it off.
    fn ask_before_native_sidebar_chief_new_chat(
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
            if let ChiefNewChatModalCommand::Start { dont_ask_again } = command {
                if dont_ask_again {
                    app.save_native_sidebar_chief_confirm(false, cx);
                }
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

    /// Saves `chiefConfirmNewChat` the way Settings does.
    fn save_native_sidebar_chief_confirm(&mut self, ask: bool, cx: &mut gpui::Context<Self>) {
        self.save_native_sidebar_chief_setting(CONFIRM_NEW_CHAT_SETTING, ask, cx);
    }

    /// Saves one of Main Hub's switches the way Settings does.
    fn save_native_sidebar_chief_setting(
        &mut self,
        key: &str,
        on: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        #[cfg(not(ghostex_web))]
        {
            let mut patch = serde_json::Map::new();
            patch.insert(key.to_string(), json!(on));
            self.handle_gpui_app_modal_update_settings_patch_message(
                &json!({
                    "patch": patch,
                    "source": "sidebar:chief",
                    "type": "updateSettingsPatch",
                }),
                cx,
            );
        }
        #[cfg(ghostex_web)]
        {
            let _ = (key, on, cx);
        }
    }

    fn chief_target_or_toast(
        &mut self,
        machine_id: &str,
        cx: &mut gpui::Context<Self>,
    ) -> Option<Option<crate::app::model::GpuiRemoteGxserverRequestTarget>> {
        match self.native_sidebar_chief_target(machine_id) {
            Ok(target) => Some(target),
            Err(()) => {
                self.dispatch_gpui_app_modal_toast(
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
    fn focus_native_sidebar_chief(
        &mut self,
        sidebar_session_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        self.dispatch_native_sidebar_ui(
            json!({ "type": "selectSession", "sessionId": sidebar_session_id, "mode": "focus" }),
            cx,
        );
        #[cfg(not(ghostex_web))]
        {
            let _ = self.react_to_native_sidebar_session_click(sidebar_session_id, cx);
        }
    }

    /// Reads `/api/chief` status: the agents Chief can run on (for Change Agent) and its current
    /// agent. With `pick`, Chief has no session yet and the agent picker opens from its row.
    fn refresh_native_sidebar_chief_status(
        &mut self,
        machine_id: &str,
        pick: Option<&mut gpui::Window>,
        cx: &mut gpui::Context<Self>,
    ) {
        let machine = machine_id.to_string();
        let remember = |app: &mut Self, status: &Value| {
            app.native_sidebar.chief_agents = status["agents"]
                .as_array()
                .map(|rows| {
                    rows.iter()
                        .filter_map(|row| {
                            let id = row["agentId"].as_str()?;
                            let name = row["name"].as_str().unwrap_or(id);
                            Some((id.to_string(), name.to_string()))
                        })
                        .collect()
                })
                .unwrap_or_default();
            app.native_sidebar.chief_agent_id =
                status["chief"]["agentId"].as_str().map(str::to_string);
        };
        let Some(target) = self.chief_target_or_toast(machine_id, cx) else {
            return;
        };
        let Some(window) = pick else {
            cx.spawn(async move |this, cx| {
                let status =
                    crate::app::gx_store::gx_rpc(target, "/api/chief", json!({ "op": "status" }))
                        .await;
                if let Ok(status) = status {
                    let _ = this.update(cx, |app, _| remember(app, &status));
                }
            })
            .detach();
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
                        app.dispatch_gpui_app_modal_toast(
                            "warning",
                            "Ghostex AI isn't available",
                            &error.message,
                            cx,
                        );
                        return;
                    }
                };
                remember(app, &status);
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
                items.extend(app.native_sidebar.chief_agents.iter().map(|(agent_id, name)| {
                    json!({
                        "label": name,
                        "command": { "type": "chief", "op": "pickAgent", "agentId": agent_id, "machineId": machine },
                    })
                }));
                if items.len() == 1 {
                    app.dispatch_gpui_app_modal_toast(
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

    /// Earlier Chats: reads Ghostex AI's earlier chats from `/api/chief` status and lists them under
    /// its row, newest first; a click opens one (waking it). The last row opens Main Hub's History,
    /// where closed chats are.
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
        let machine = machine_id.to_string();
        let owner = self.native_sidebar.chief_row_bounds.clone();
        let history_group = self.native_sidebar.snapshot.as_ref().and_then(|snapshot| {
            snapshot
                .home_headers
                .iter()
                .find(|home| home.machine_id == machine)
                .map(|home| home.group_id.clone())
        });
        cx.spawn_in(window, async move |this, cx| {
            let status =
                crate::app::gx_store::gx_rpc(target, "/api/chief", json!({ "op": "status" })).await;
            let _ = this.update_in(cx, |app, window, cx| {
                let status = match status {
                    Ok(status) => status,
                    Err(error) => {
                        app.dispatch_gpui_app_modal_toast(
                            "warning",
                            "Earlier chats didn't load",
                            &error.message,
                            cx,
                        );
                        return;
                    }
                };
                let chats = status["earlierChats"].as_array().cloned().unwrap_or_default();
                let mut items = vec![json!({ "label": "Earlier chats", "disabled": true })];
                if chats.is_empty() {
                    items.push(json!({ "label": "No earlier chats yet", "disabled": true }));
                }
                items.extend(chats.iter().filter_map(|chat| {
                    let row_id = Self::native_sidebar_chief_row_id(
                        &machine,
                        chat["projectId"].as_str()?,
                        chat["sessionId"].as_str()?,
                    );
                    Some(json!({
                        "label": chat["title"].as_str().unwrap_or(super::chief_row_view::CHIEF_LABEL),
                        "icon": "message-circle",
                        "command": { "type": "chief", "op": "focusOther", "sidebarSessionId": row_id, "machineId": machine },
                    }))
                }));
                if let Some(group_id) = history_group.as_ref() {
                    items.push(json!({ "separator": true }));
                    items.push(json!({
                        "label": "History",
                        "icon": "history",
                        "command": { "type": "projectAction", "action": "history", "groupId": group_id },
                    }));
                }
                let position = owner
                    .get()
                    .map(|bounds| bounds.bottom_left())
                    .unwrap_or_default();
                let scale = app
                    .native_sidebar
                    .snapshot
                    .as_ref()
                    .map(|snapshot| SidebarAppearance::from_hud(&snapshot.hud, window).scale)
                    .unwrap_or(1.0);
                Self::show_native_sidebar_menu_hung(
                    &json!(items),
                    owner.get(),
                    None,
                    Some(("chief-earlier".to_owned(), None)),
                    position,
                    scale,
                    window,
                    cx,
                );
            });
        })
        .detach();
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
                if matches!(op, "newChat" | "setAgent" | "open") {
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
                        .or_else(|| self.native_sidebar.chief_agent_id.clone())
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
        cx.spawn(async move |this, cx| {
            let answer = crate::app::gx_store::gx_rpc(target, "/api/chief", params).await;
            let _ = this.update(cx, |app, cx| match answer {
                Ok(result) => {
                    let chief = &result["chief"];
                    if let Some(agent_id) = chief["agentId"].as_str() {
                        app.native_sidebar.chief_agent_id = Some(agent_id.to_string());
                    }
                    let Some((project_id, session_id)) =
                        chief["projectId"].as_str().zip(chief["sessionId"].as_str())
                    else {
                        if let Some(group_id) = staged_group_id.as_deref() {
                            app.cancel_agent_launch_placeholder_for_group(Some(group_id), cx);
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
                            app.cancel_agent_launch_placeholder_for_group(Some(group_id), cx);
                        }
                        let row_id =
                            Self::native_sidebar_chief_row_id(&machine, project_id, session_id);
                        app.focus_native_sidebar_chief(&row_id, cx);
                    } else if machine.is_empty() || machine == ghostex_gx_core::LOCAL_MACHINE_ID {
                        if app.discard_created_session_if_placeholder_closed_by_user(
                            None, project_id, session_id, cx,
                        ) {
                            return;
                        }
                        app.gx_store_focus_created_session(
                            project_id,
                            session_id,
                            false,
                            Some("chat"),
                            cx,
                        );
                    } else {
                        if app.discard_created_session_if_placeholder_closed_by_user(
                            Some(&machine),
                            project_id,
                            session_id,
                            cx,
                        ) {
                            return;
                        }
                        app.adopt_remote_agent_launch_placeholder(
                            &machine, project_id, session_id, cx,
                        );
                        let session = ghostex_gx_core::SessionKey::remote(
                            machine.clone(),
                            project_id.to_string(),
                            session_id.to_string(),
                        );
                        let payload = ghostex_gx_core::open_remote_session_terminal(
                            &session.to_sidebar_session_id(),
                            false,
                            Some("chat"),
                        );
                        app.receive_sidebar_native_project_path_action_payload(
                            &payload.to_string(),
                            cx,
                        );
                    }
                }
                Err(error) => {
                    if let Some(group_id) = staged_group_id.as_deref() {
                        app.cancel_agent_launch_placeholder_for_group(Some(group_id), cx);
                    }
                    app.dispatch_gpui_app_modal_toast(
                        "warning",
                        "Ghostex AI didn't start",
                        &error.message,
                        cx,
                    );
                }
            });
        })
        .detach();
    }
}
