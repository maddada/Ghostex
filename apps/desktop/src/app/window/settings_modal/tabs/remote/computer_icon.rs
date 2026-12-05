//! A computer's icon picker, under This computer and in a saved computer's dialog: a grid of the
//! icons a computer can wear (gx-core computer_icons.rs), the first tile going back to its
//! system's logo, then the systems' logos, then the plain icons. A pick is saved on that computer, by its gxserver, through the app
//! (gx_store/computer_icons.rs), so every device that reaches it shows the same icon.
use super::super::super::super::native_modal_kit::*;
use super::RemoteTab;
use super::style::*;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, ClickEvent, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, div, px, svg,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// Every computer's pick as the app last sent it (`computerIcons`).
#[derive(Default)]
pub(crate) struct ComputerIcons {
    /// The picked icon by machine id (`local` for this one); `None` for one that uses its default.
    picked: HashMap<String, Option<String>>,
    /// The drawing each computer wears unpicked (its system's logo), by machine id.
    defaults: HashMap<String, String>,
    /// The saved computers connected now, whose icon can be changed from here.
    connected: HashSet<String>,
    /// The short name picked for each computer, by machine id; `None` when it reads the default
    /// (CDXC:RemoteMachines 2026-12-05 in gx-core computer_short_names.rs).
    short_names: HashMap<String, Option<String>>,
    /// The short name each computer reads unpicked, by machine id.
    default_short_names: HashMap<String, String>,
    /// Each computer's short name field, made the first time it is drawn.
    short_name_inputs: HashMap<String, Entity<InputState>>,
    /// The placeholder each field was last given (its computer's default short name).
    short_name_placeholders: HashMap<String, String>,
    subscriptions: Vec<Subscription>,
}

impl ComputerIcons {
    /// The icon the app last said was picked for that computer.
    pub(super) fn picked(&self, machine_id: &str) -> Option<&str> {
        self.picked.get(machine_id)?.as_deref()
    }

    /// The drawing that computer wears unpicked, as the app last sent it (always one of the
    /// computer icons' drawings).
    pub(super) fn default_asset(&self, machine_id: &str) -> Option<&'static str> {
        let asset = self.defaults.get(machine_id)?;
        ghostex_gx_core::computer_icons::COMPUTER_ICONS
            .iter()
            .find(|icon| icon.asset == asset)
            .map(|icon| icon.asset)
    }
}

impl RemoteTab {
    /// `computerIcons` from the app.
    pub(super) fn receive_computer_icons(&mut self, message: &Value, cx: &mut Context<Self>) {
        let icons = &mut self.computer_icons;
        icons.picked = message
            .get("picked")
            .and_then(Value::as_object)
            .map(|picked| {
                picked
                    .iter()
                    .map(|(id, icon)| (id.clone(), icon.as_str().map(str::to_string)))
                    .collect()
            })
            .unwrap_or_default();
        icons.defaults = message
            .get("defaultAssets")
            .and_then(Value::as_object)
            .map(|defaults| {
                defaults
                    .iter()
                    .filter_map(|(id, asset)| Some((id.clone(), asset.as_str()?.to_string())))
                    .collect()
            })
            .unwrap_or_default();
        if let Some(local) = message.get("localDefaultAsset").and_then(Value::as_str) {
            icons
                .defaults
                .entry(ghostex_gx_core::LOCAL_MACHINE_ID.to_string())
                .or_insert_with(|| local.to_string());
        }
        let text_map = |key: &str| -> HashMap<String, String> {
            message
                .get(key)
                .and_then(Value::as_object)
                .map(|names| {
                    names
                        .iter()
                        .filter_map(|(id, name)| Some((id.clone(), name.as_str()?.to_string())))
                        .collect()
                })
                .unwrap_or_default()
        };
        if message.get("shortNames").is_some() {
            icons.short_names = message
                .get("shortNames")
                .and_then(Value::as_object)
                .map(|names| {
                    names
                        .iter()
                        .map(|(id, name)| (id.clone(), name.as_str().map(str::to_string)))
                        .collect()
                })
                .unwrap_or_default();
            icons.default_short_names = text_map("defaultShortNames");
        }
        icons.connected = message
            .get("connected")
            .and_then(Value::as_array)
            .map(|ids| {
                ids.iter()
                    .filter_map(|id| id.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        cx.notify();
    }

    /// Asks the app for every computer's pick (the page became visible).
    pub(super) fn request_computer_icons(&self, cx: &mut gpui::App) {
        self.post(json!({ "type": "computerIcon", "op": "read" }), cx);
    }

    fn pick_computer_icon(&mut self, machine_id: &str, icon: Option<&str>, cx: &mut Context<Self>) {
        self.computer_icons
            .picked
            .insert(machine_id.to_string(), icon.map(str::to_string));
        self.post(
            json!({
                "type": "computerIcon",
                "op": "set",
                "machineId": machine_id,
                "icon": icon.unwrap_or_default(),
            }),
            cx,
        );
        cx.notify();
    }
}

impl RemoteTab {
    /// Sends the short name typed for that computer, when it differs from the one picked there.
    fn commit_computer_short_name(&mut self, machine_id: &str, cx: &mut Context<Self>) {
        let Some(input) = self.computer_icons.short_name_inputs.get(machine_id) else {
            return;
        };
        let typed = ghostex_gx_core::computer_short_names::clean_computer_short_name(
            input.read(cx).value().as_ref(),
        );
        let picked = self
            .computer_icons
            .short_names
            .get(machine_id)
            .cloned()
            .flatten()
            .unwrap_or_default();
        if typed == picked {
            return;
        }
        self.computer_icons.short_names.insert(
            machine_id.to_string(),
            (!typed.is_empty()).then(|| typed.clone()),
        );
        self.post(
            json!({
                "type": "computerIcon",
                "op": "setShortName",
                "machineId": machine_id,
                "shortName": typed,
            }),
            cx,
        );
        cx.notify();
    }
}

/// The short name field for `machine_id` (`local` for this computer): the name its Ghostex AI and
/// Autopilot rows read, saved on that computer when the field is left or Enter is pressed. Empty,
/// it reads the default, which the field shows greyed. A saved computer that is not connected
/// shows it faded with a line saying why.
pub(super) fn computer_short_name_field(
    tab: &mut RemoteTab,
    t: &RemoteTokens,
    machine_id: &str,
    window: &mut Window,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let local = machine_id == ghostex_gx_core::LOCAL_MACHINE_ID;
    let enabled = local || tab.computer_icons.connected.contains(machine_id);
    let picked = tab
        .computer_icons
        .short_names
        .get(machine_id)
        .cloned()
        .flatten()
        .unwrap_or_default();
    let placeholder = tab
        .computer_icons
        .default_short_names
        .get(machine_id)
        .cloned()
        .unwrap_or_default();
    let input = match tab
        .computer_icons
        .short_name_inputs
        .get(machine_id)
        .cloned()
    {
        Some(input) => {
            let focused = {
                use gpui::Focusable as _;
                input.read(cx).focus_handle(cx).is_focused(window)
            };
            if !focused && input.read(cx).value().as_ref() != picked {
                input.update(cx, |input, cx| input.set_value(picked.clone(), window, cx));
            }
            if tab.computer_icons.short_name_placeholders.get(machine_id) != Some(&placeholder) {
                tab.computer_icons
                    .short_name_placeholders
                    .insert(machine_id.to_string(), placeholder.clone());
                input.update(cx, |input, cx| {
                    input.set_placeholder(placeholder.clone(), window, cx)
                });
            }
            input
        }
        None => {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder.clone())
                    .default_value(picked.clone())
            });
            let machine = machine_id.to_string();
            let subscription = cx.subscribe_in(
                &input,
                window,
                move |tab: &mut RemoteTab, _input, event: &InputEvent, _window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        tab.commit_computer_short_name(&machine, cx);
                    }
                },
            );
            tab.computer_icons.subscriptions.push(subscription);
            tab.computer_icons
                .short_name_placeholders
                .insert(machine_id.to_string(), placeholder.clone());
            tab.computer_icons
                .short_name_inputs
                .insert(machine_id.to_string(), input.clone());
            input
        }
    };
    v_flex()
        .w_full()
        .min_w_0()
        .gap(px(6.0))
        .child(remote_input(
            &t.p, &input, 32.0, 10.0, None, false, !enabled, window, cx,
        ))
        .when(!enabled, |field| {
            field.child(detail(
                t,
                "Connect to this computer to change its short name.",
                true,
            ))
        })
        .into_any_element()
}

/// The drawing a computer wears unpicked until the app says its system.
const UNKNOWN_DEFAULT_ASSET: &str = "titlebar/device-desktop.svg";

/// The icon grid for `machine_id` (`local` for this computer). A saved computer that is not
/// connected shows its grid faded with a line saying why.
pub(super) fn computer_icon_picker(
    tab: &RemoteTab,
    t: &RemoteTokens,
    machine_id: &str,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let local = machine_id == ghostex_gx_core::LOCAL_MACHINE_ID;
    let enabled = local || tab.computer_icons.connected.contains(machine_id);
    let picked = tab
        .computer_icons
        .picked
        .get(machine_id)
        .cloned()
        .flatten()
        .or_else(|| {
            // A saved computer's icon as last read there, until the app sends a fresher one.
            (!local)
                .then(|| {
                    tab.remote_machines(cx)
                        .iter()
                        .find(|machine| {
                            machine.get("id").and_then(Value::as_str) == Some(machine_id)
                        })
                        .and_then(|machine| machine.get("icon"))
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .flatten()
        });
    let default_asset: SharedString = tab
        .computer_icons
        .default_asset(machine_id)
        .unwrap_or(UNKNOWN_DEFAULT_ASSET)
        .into();
    let tile = |key: String,
                label: &'static str,
                asset: SharedString,
                icon: Option<&'static str>,
                selected: bool,
                cx: &mut Context<RemoteTab>| {
        let machine = machine_id.to_string();
        div()
            .id(SharedString::from(format!(
                "computer-icon-{machine_id}-{key}"
            )))
            .size(px(32.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(7.0))
            .border_1()
            .border_color(hsla(if selected { t.p.primary } else { t.edge(0.92) }))
            .when(selected, |tile| tile.bg(hsla(t.card(0.9))))
            .when(enabled, |tile| {
                tile.cursor_pointer()
                    .hover(move |tile| tile.bg(hsla(t.card(0.6))))
                    .on_click(cx.listener(move |tab, _: &ClickEvent, _window, cx| {
                        tab.pick_computer_icon(&machine, icon, cx);
                    }))
            })
            .tooltip(super::super::super::fields::tooltip_text(label))
            .child(
                svg()
                    .path(asset)
                    .size(px(16.0))
                    .text_color(hsla(if selected { t.foreground } else { t.muted })),
            )
            .into_any_element()
    };
    let mut tiles = vec![tile(
        "default".to_string(),
        "Default",
        default_asset,
        None,
        picked.is_none(),
        cx,
    )];
    for icon in ghostex_gx_core::computer_icons::COMPUTER_ICONS.iter() {
        tiles.push(tile(
            icon.id.to_string(),
            icon.label,
            icon.asset.into(),
            Some(icon.id),
            picked.as_deref() == Some(icon.id),
            cx,
        ));
    }
    v_flex()
        .w_full()
        .min_w_0()
        .gap(px(6.0))
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .gap(px(6.0))
                .when(!enabled, |grid| grid.opacity(0.5))
                .children(tiles),
        )
        .when(!enabled, |picker| {
            picker.child(detail(
                t,
                "Connect to this computer to change its icon.",
                true,
            ))
        })
        .into_any_element()
}
