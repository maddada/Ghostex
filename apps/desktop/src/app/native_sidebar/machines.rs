//! The computers in the sidebar's top row: one icon each, before the Spaces, or one button that
//! lists them when the row is short of room.
//!
//! CDXC:RemoteMachines 2026-11-11 DECISION:
//! User: "I told u to make the machines show as icons next to the spaces but i still dont see that??". The computers and the Spaces share one row: the computers first, as icon tiles without words (this computer's monitor, a remote computer's Windows, Apple or Ubuntu mark where the app knows its system, else the cloud), then a hairline, then the Spaces sharing the rest. The picked computer looks like a picked Space (a line under it since 2026-12-28, space_tabs.rs); each tile's tooltip names it and its state ("Windows · connected"), its right-click menu is the one the tab had, and a remote computer's status dot sits in its tile's top-right corner (since 2026-11-21, status.rs `tile_status_dot`). With only this computer there are no computer tiles. When the row cannot hold every computer and every Space at their narrowest, the computers fold into one button showing the picked computer, which lists them all (each row keeps its menu); after that the Spaces fold into their More tile as before. This supersedes the joined Local | Windows control of the same day and the machine tabs before it.
//! SEE-ALSO: native_sidebar/selectors.rs (the row and its room), remote_conn/app_update.rs (`remote_machine_systems`), unified/header.rs (`unified_filter_row_menu`, which opens a listed computer's menu).

use super::{
    appearance::SidebarAppearance,
    model::{NativeSidebarMachine, NativeSidebarSnapshot},
};
use crate::app::window::native_modal_kit::ComputerGlyph;
use crate::{GhostexGpuiApp, app::helpers::*};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px, rgb,
};
use gpui_component::ElementExt as _;
use gpui_component::tooltip::ManagedTooltipExt as _;
use serde_json::json;
use std::collections::HashMap;

/// A computer tile's face and the gap after it, before the zoom: a Space tile's.
pub(crate) const MACHINE_ICON_SIZE: f32 = 28.0;
pub(crate) const MACHINE_ICON_GAP: f32 = 4.0;
/// The hairline between the computers and the Spaces and the gap after it (the gap before it is
/// the last tile's).
pub(crate) const MACHINE_DIVIDER_ROOM: f32 = 5.0;

/// How much of the row `shown` computer tiles and their hairline take, before the zoom.
pub(crate) fn machine_icons_room(shown: usize) -> f32 {
    shown as f32 * (MACHINE_ICON_SIZE + MACHINE_ICON_GAP) + MACHINE_DIVIDER_ROOM
}

/// A computer's state, in the words its tooltip uses.
fn machine_state_words(machine: &NativeSidebarMachine) -> &'static str {
    if machine.id == ghostex_gx_core::LOCAL_MACHINE_ID {
        return "the computer you're on";
    }
    match machine.state.as_str() {
        ghostex_gx_core::MACHINE_STATE_CONNECTED => "connected",
        "connecting" => "connecting",
        "disconnected" => "not connected",
        state => ghostex_gx_core::machine_state_copy(state).0,
    }
}

impl GhostexGpuiApp {
    /// The computer tiles (or, `folded`, the one button that lists them) for the top row; empty
    /// with only this computer. The Unified sidebar draws none: its filter lists the computers.
    pub(crate) fn render_native_machine_icons(
        &self,
        snapshot: &NativeSidebarSnapshot,
        appearance: &SidebarAppearance,
        folded: bool,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        if snapshot.machines.len() <= 1 {
            return Vec::new();
        }
        let systems = self.remote_machine_systems();
        if folded {
            return vec![self.render_native_machines_button(snapshot, &systems, appearance, cx)];
        }
        snapshot
            .machines
            .iter()
            .map(|machine| {
                self.render_native_machine_icon(snapshot, machine, &systems, appearance, cx)
            })
            .collect()
    }

    /// The drawing a computer wears: its mark (the icon picked for it, gx-core computer_icons.rs),
    /// else this computer's monitor or a remote one's system mark.
    fn native_machine_asset(
        &self,
        machine: &NativeSidebarMachine,
        systems: &HashMap<String, &'static str>,
    ) -> ComputerGlyph {
        if let Some(icon) = self.sidebar_machine_icon_asset(&machine.id) {
            return icon;
        }
        if machine.id == ghostex_gx_core::LOCAL_MACHINE_ID {
            return ComputerGlyph::PLAIN;
        }
        ComputerGlyph::bare(match systems.get(&machine.id).copied() {
            Some("windows") => "titlebar/computers/brand-windows.svg",
            Some("macos") => "titlebar/computers/brand-apple.svg",
            Some("linux") => "titlebar/computers/brand-linux.svg",
            _ => "titlebar/computers/cloud.svg",
        })
    }

    /// The icon a computer shows: a spinner while a remote one connects, else its mark.
    ///
    /// CDXC:RemoteMachines 2026-11-12 SEE-ALSO: the tiles draw the icon picked for each computer
    /// (gx-core computer_icons.rs), which supersedes the monitor and system marks of 2026-11-11 as
    /// the tile's picture; those stay for a computer whose icon is not known yet.
    fn native_machine_icon(
        &self,
        machine: &NativeSidebarMachine,
        systems: &HashMap<String, &'static str>,
        appearance: &SidebarAppearance,
        size: f32,
    ) -> AnyElement {
        let busy = ghostex_gx_core::machine_state_is_busy(&machine.state);
        let local = machine.id == ghostex_gx_core::LOCAL_MACHINE_ID;
        let failed = !local && ghostex_gx_core::machine_state_is_failure(&machine.state);
        let color = if failed {
            rgb(0xff9494).into()
        } else {
            appearance.chrome_icon
        };
        if busy && !local {
            return gpui::svg()
                .path("titlebar/loader2.svg")
                .size(px(size))
                .flex_shrink_0()
                .text_color(color)
                .with_throttled_animation(
                    format!("native-machine-busy-{}", machine.id),
                    std::time::Duration::from_millis(900),
                    |icon, progress| {
                        icon.with_transformation(gpui::Transformation::rotate(gpui::percentage(
                            progress,
                        )))
                    },
                )
                .into_any_element();
        }
        // The computer you're on has its dot; its tile only shows beside another computer's
        // (computer_mark.rs `with_here_dot`).
        super::computer_mark::computer_icon(
            self.native_machine_asset(machine, systems),
            size,
            appearance.scale,
            color,
            local && crate::app::gx_chat::session_directory::mark_this_computer(),
            appearance.muted,
        )
    }

    /// What a computer's tooltip says: its name and state, its error, a waiting Ghostex update.
    fn native_machine_tooltip(&self, machine: &NativeSidebarMachine) -> String {
        let mut text = format!("{} · {}", machine.label, machine_state_words(machine));
        if let Some(message) = &machine.message {
            text.push_str(&format!(": {message}"));
        }
        if machine.id != ghostex_gx_core::LOCAL_MACHINE_ID
            && self.remote_screen_open_available(&machine.id)
        {
            text.push_str(" · screen available");
        }
        if machine.id != ghostex_gx_core::LOCAL_MACHINE_ID
            && let Some(update) = self.remote_app_update_tab_badge(&machine.id)
        {
            text.push_str(&format!(" · {}", update.tooltip));
        }
        text
    }

    /// One computer's tile.
    fn render_native_machine_icon(
        &self,
        snapshot: &NativeSidebarSnapshot,
        machine: &NativeSidebarMachine,
        systems: &HashMap<String, &'static str>,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let id = machine.id.clone();
        let reconnect = id.clone();
        let local = id == ghostex_gx_core::LOCAL_MACHINE_ID;
        let owner = super::menus::MenuOwner::default();
        let menu_owner = owner.clone();
        let tab_menu = (!local).then(|| self.native_machine_tab_menu(&id));
        let selected = snapshot.selected_machine_id == id;
        // The connected computer you are on opens its card on a click (`native_machine_card_menu`).
        let card =
            (selected && !local && machine.state == ghostex_gx_core::MACHINE_STATE_CONNECTED)
                .then(|| self.native_machine_card_menu(machine));
        let card_owner = owner.clone();
        let reconnects = !local
            && machine.state != ghostex_gx_core::MACHINE_STATE_CONNECTED
            && !ghostex_gx_core::machine_state_is_busy(&machine.state);
        let dot_group = format!("native-machine-dots-{id}");
        let tooltip = self.native_machine_tooltip(machine);
        let tooltip_span = self.native_sidebar_tooltip_span(scale);
        // An update waiting there: the tab's arrow, small on the tile's top-right corner, or its
        // top-left while the status dot holds the top-right (status.rs `tile_status_dot`). Only another computer's tile shows one, so it never meets
        // the dot under this computer's icon (computer_mark.rs `with_here_dot`).
        let update = (!local)
            .then(|| self.remote_app_update_tab_badge(&id))
            .flatten()
            .map(|update| {
                gpui::svg()
                    .path(if update.busy {
                        "titlebar/loader2.svg"
                    } else {
                        "titlebar/download.svg"
                    })
                    .size(px(9.0 * scale))
                    .text_color(appearance.foreground)
            });
        // The picked computer's sessions are listed below, so its tile carries no dot or counts.
        let tile_counts = if selected {
            super::status::TileCounts::default()
        } else {
            machine.tile_counts()
        };
        let has_status = tile_counts.has_status();
        let tooltip = tile_counts.tooltip(&tooltip);
        let stop_key = format!("machine-tab:{id}");
        div()
            .id(format!("native-sidebar-machine-{id}"))
            .group(dot_group.clone())
            .on_prepaint(super::menus::record_menu_owner(&owner))
            .role(gpui::Role::Tab)
            .aria_label(tooltip.clone())
            .aria_selected(selected)
            .relative()
            .h(px(super::space_tabs::TAB_HEIGHT * scale))
            .w(px(MACHINE_ICON_SIZE * scale))
            // Beside the Spaces it may narrow to `SHARED_ROW_TILE_MIN` before anything folds.
            .flex_shrink(1.0)
            .min_w(px(super::selectors::SHARED_ROW_TILE_MIN * scale))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(super::space_tabs::tab_fill(
                dot_group.clone(),
                super::usage::usage_card_fills(appearance.light).hover,
                false,
                scale,
            ))
            .when(selected, |tile| {
                tile.child(super::space_tabs::chosen_line(
                    super::space_tabs::plain_line_ink(),
                    scale,
                ))
            })
            .child(
                super::space_tabs::tab_face(
                    div()
                        .when(!selected, |icon| icon.opacity(super::space_tabs::QUIET_TAB))
                        .child(self.native_machine_icon(
                            machine,
                            systems,
                            appearance,
                            15.0 * scale,
                        )),
                    scale,
                )
                /*
                CDXC:Sidebar 2026-09-25 DECISION:
                User: stop showing the status on the machine we're on and show it on the other machines as dots, not numbers, exactly like the Spaces. The picked computer's sessions are already listed below.
                Since 2026-11-21 one 4pt dot in the tile's top-right corner (status.rs `tile_status_dot`).
                */
                .children(super::status::tile_status_dot(
                    tile_counts,
                    scale,
                    super::status::DotBackdrop::new(appearance, None, dot_group.clone()),
                ))
                .children(update.map(|glyph| {
                    div()
                        .absolute()
                        .when(has_status, |arrow| arrow.left(px(2.0 * scale)))
                        .when(!has_status, |arrow| arrow.right(px(2.0 * scale)))
                        .top(px(2.0 * scale))
                        .child(glyph)
                })),
            )
            .when(
                self.native_sidebar.pointer_inside
                    && self.native_sidebar.menu.is_none()
                    && !cx.has_active_drag(),
                |tile| {
                    tile.managed_discrete_tooltip_with_placement(
                        tooltip_span.placement(),
                        appearance.tooltip_delay,
                        move |window, cx| {
                            super::tooltips::sidebar_free_width_tooltip(
                                tooltip.clone(),
                                tooltip_span,
                                scale,
                                window,
                                cx,
                            )
                        },
                    )
                },
            )
            // A click picks the computer; one that is not connected (and not already trying) is
            // asked to connect too, as a click on the old tab's icon did.
            .on_click(
                cx.listener(move |app, event: &gpui::ClickEvent, window, cx| {
                    cx.stop_propagation();
                    if let Some(items) = &card {
                        Self::show_native_sidebar_menu_hung(
                            items,
                            card_owner.get(),
                            card_owner.get(),
                            Some((
                                format!("machine-card:{id}"),
                                super::menus::press_position(event),
                            )),
                            event.position(),
                            scale,
                            window,
                            cx,
                        );
                        return;
                    }
                    app.dispatch_native_sidebar_ui(
                        json!({"type": "selectMachine", "machineId": id}),
                        cx,
                    );
                    if reconnects {
                        app.remote_reconnect_from_sidebar(&reconnect, cx);
                    }
                }),
            )
            .when_some(tab_menu, |tile, items| {
                tile.on_mouse_down(MouseButton::Right, move |event, window, cx| {
                    cx.stop_propagation();
                    Self::show_native_sidebar_context_menu(
                        &items,
                        menu_owner.get(),
                        event.position,
                        scale,
                        window,
                        cx,
                    );
                })
            })
            .map(|row| {
                self.sidebar_focus_stop(
                    row,
                    stop_key,
                    super::focus_order::SidebarStopPlace::Fixed,
                    appearance,
                    cx,
                )
            })
            .into_any_element()
    }

    /// The computers folded into one button: the picked computer's icon, the other computers'
    /// status dots on its corner, and a menu that lists every computer (a click picks it, and a
    /// remote one's row opens the menu its tile has).
    fn render_native_machines_button(
        &self,
        snapshot: &NativeSidebarSnapshot,
        systems: &HashMap<String, &'static str>,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let picked = snapshot
            .machines
            .iter()
            .find(|machine| machine.id == snapshot.selected_machine_id)
            .unwrap_or(&snapshot.machines[0]);
        let others = || {
            snapshot
                .machines
                .iter()
                .filter(|machine| machine.id != snapshot.selected_machine_id)
        };
        let sum =
            |count: fn(&NativeSidebarMachine) -> usize| -> usize { others().map(count).sum() };
        let tile_counts = super::status::TileCounts {
            approval: sum(|machine| machine.approval_count),
            failed: sum(|machine| machine.failed_count),
            question: sum(|machine| machine.question_count),
            attention: sum(|machine| machine.attention_count),
            working: sum(|machine| machine.working_count),
            background_work: sum(|machine| machine.background_work_count),
        };
        let items: Vec<_> = snapshot
            .machines
            .iter()
            .map(|machine| {
                let local = machine.id == ghostex_gx_core::LOCAL_MACHINE_ID;
                let icon = self.native_machine_asset(machine, systems);
                let mut item = json!({
                    "label": machine.label,
                    "detail": machine_state_words(machine),
                    // Its mark, as the name a menu row takes (`titlebar/<name>.svg`).
                    "icon": icon.asset.trim_start_matches("titlebar/").trim_end_matches(".svg"),
                    "iconLetters": icon.letters,
                    // The name and the state on two lines with room (menu_state.rs `item_height`).
                    "twoLineRow": true,
                    "checked": machine.id == snapshot.selected_machine_id,
                    "command": {"type": "selectMachine", "machineId": machine.id},
                });
                if !local {
                    item["rowMenu"] =
                        json!({"kind": "machine", "key": machine.id, "label": machine.label});
                }
                item
            })
            .collect();
        let items = serde_json::Value::Array(items);
        let owner = super::menus::MenuOwner::default();
        let menu_owner = owner.clone();
        let tooltip = tile_counts.tooltip(&format!(
            "Computers: {}",
            self.native_machine_tooltip(picked)
        ));
        let tooltip_span = self.native_sidebar_tooltip_span(scale);
        let dot_group = "native-machines-button-dots";
        div()
            .id("native-sidebar-machines")
            .group(dot_group)
            .on_prepaint(super::menus::record_menu_owner(&owner))
            .role(gpui::Role::Button)
            .aria_label(tooltip.clone())
            .relative()
            .w(px(MACHINE_ICON_SIZE * scale))
            .h(px(super::space_tabs::TAB_HEIGHT * scale))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(super::space_tabs::tab_fill(
                dot_group,
                super::usage::usage_card_fills(appearance.light).hover,
                false,
                scale,
            ))
            .child(
                super::space_tabs::tab_face(
                    self.native_machine_icon(picked, systems, appearance, 15.0 * scale),
                    scale,
                )
                .children(super::status::tile_status_dot(
                    tile_counts,
                    scale,
                    super::status::DotBackdrop::new(appearance, None, dot_group.to_string()),
                )),
            )
            .when(
                self.native_sidebar.pointer_inside
                    && self.native_sidebar.menu.is_none()
                    && !cx.has_active_drag(),
                |tile| {
                    tile.managed_discrete_tooltip_with_placement(
                        tooltip_span.placement(),
                        appearance.tooltip_delay,
                        move |window, cx| {
                            super::tooltips::sidebar_free_width_tooltip(
                                tooltip.clone(),
                                tooltip_span,
                                scale,
                                window,
                                cx,
                            )
                        },
                    )
                },
            )
            .on_click(cx.listener(move |_, event: &gpui::ClickEvent, window, cx| {
                cx.stop_propagation();
                Self::show_native_sidebar_menu_hung(
                    &items,
                    menu_owner.get(),
                    menu_owner.get(),
                    Some(("computers".to_owned(), super::menus::press_position(event))),
                    event.position(),
                    scale,
                    window,
                    cx,
                );
            }))
            // The menu opens on the click, so Enter and Space open it too.
            .map(|button| {
                self.sidebar_focus_stop(
                    button,
                    "machines",
                    super::focus_order::SidebarStopPlace::Fixed,
                    appearance,
                    cx,
                )
            })
            .into_any_element()
    }
}

impl GhostexGpuiApp {
    /// A remote machine tab's right-click menu, which the Unified filter dropdown's machine rows open
    /// too. This computer's tab has none.
    pub(crate) fn native_machine_tab_menu(&self, machine_id: &str) -> serde_json::Value {
        serde_json::Value::Array(self.native_machine_menu_items(machine_id, true))
    }

    /// CDXC:RemoteScreen 2026-12-14 DECISION:
    /// The user picked option A of the Remote screen access page (Q1562, "Click the computer tile you're on: its card opens"): a click on the connected computer you are already on opens its card, headed by its name and state, with Open screen as its filled main row, or Turn on Remote screen while it is off there and that computer can be switched from here; the rest are the tile's right-click rows. The tile's tooltip says "screen available" while Open screen is there.
    /// SEE-ALSO: app/remote_screen_state.rs (when each shows), apps/mobile/app/src/components/sessions (the phone's computer chip opens the same card).
    fn native_machine_card_menu(&self, machine: &NativeSidebarMachine) -> serde_json::Value {
        let id = machine.id.as_str();
        let mut items = vec![json!({
            "label": format!("{} · {}", machine.label, machine_state_words(machine)),
            "heading": true,
        })];
        if self.remote_screen_open_available(id) {
            items.push(json!({"label": "Open screen", "icon": "device-desktop", "primary": true, "command": {"type": "openRemoteScreen", "machineId": id}}));
        } else if self.remote_screen_can_turn_on(id) {
            let turning_on = self.remote_screen_turning_on(id);
            items.push(json!({
                "label": if turning_on { "Turning on Remote screen…" } else { "Turn on Remote screen" },
                "icon": "device-desktop",
                "primary": true,
                "disabled": turning_on,
                "command": {"type": "turnOnRemoteScreen", "machineId": id},
            }));
        }
        items.push(json!({"separator": true}));
        items.extend(self.native_machine_menu_items(id, false));
        serde_json::Value::Array(items)
    }

    /// Swaps the main row of `machine_id`'s card while it is open, once Turn on has its answer:
    /// Open screen after it turned on, Turn on again after it failed.
    pub(crate) fn refresh_native_machine_card(&mut self, machine_id: &str) {
        let open = self.remote_screen_open_available(machine_id);
        let trigger = format!("machine-card:{machine_id}");
        let Some(menu) = self
            .native_sidebar
            .menu
            .as_mut()
            .filter(|menu| menu.trigger.as_deref() == Some(trigger.as_str()))
        else {
            return;
        };
        for panel in &mut menu.panels {
            for item in &mut panel.items {
                if item["command"]["type"] != "turnOnRemoteScreen" {
                    continue;
                }
                *item = if open {
                    json!({"label": "Open screen", "icon": "device-desktop", "primary": true, "command": {"type": "openRemoteScreen", "machineId": machine_id}})
                } else {
                    json!({"label": "Turn on Remote screen", "icon": "device-desktop", "primary": true, "command": {"type": "turnOnRemoteScreen", "machineId": machine_id}})
                };
            }
        }
    }

    /// The rows of a remote computer's menu; `screen` puts Open screen first (the right-click
    /// menu), while its card draws Open screen as its own main row.
    fn native_machine_menu_items(&self, machine_id: &str, screen: bool) -> Vec<serde_json::Value> {
        #[cfg(not(ghostex_web))]
        if crate::app::gx_store::linked::link_only(machine_id).is_some() {
            return vec![
                json!({"label":"Manage Devices","icon":"settings","command":{"type":"machineAction","action":"configure","machineId":machine_id}}),
            ];
        }
        let mut items = Vec::new();
        if let Some(label) = self
            .remote_app_update_tab_badge(machine_id)
            .and_then(|update| update.menu_label)
        {
            items.push(json!({"label": label, "icon": "download", "command": {"type": "remoteAppUpdate", "op": "install", "remoteMachineId": machine_id}}));
            items.push(json!({"separator": true}));
        }
        // CDXC:RemoteScreen 2026-12-06 DECISION: Open screen leads a connected computer's menu
        // while it has Remote screen turned on (Q665, app/remote_screen_state.rs).
        if screen && self.remote_screen_open_available(machine_id) {
            items.push(json!({"label": "Open screen", "icon": "device-desktop", "command": {"type": "openRemoteScreen", "machineId": machine_id}}));
            items.push(json!({"separator": true}));
        }
        items.push(json!({"label": "Hide Machine", "icon": "eye-off", "command": {"type": "machineAction", "action": "hide", "machineId": machine_id}}));
        // The tab's workspace on this computer (gx-core `machine_workspace_menu`).
        if let Some(workspace_menu) = self.gx_store_machine_workspace_menu(machine_id) {
            items.push(workspace_menu);
        }
        items.push(json!({"separator": true}));
        items.push(json!({"label": "Manage Devices", "icon": "settings", "command": {"type": "machineAction", "action": "configure", "machineId": machine_id}}));
        items
    }
}
