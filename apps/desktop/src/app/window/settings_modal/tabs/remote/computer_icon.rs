//! A computer's icon picker, under This computer and in a saved computer's dialog: a dropdown of
//! the icons a computer can wear (gx-core computer_icons.rs), its first row going back to its
//! system's logo, then the systems' logos, then the plain icons. A pick is saved on that computer, by its gxserver, through the app
//! (gx_store/computer_icons.rs), so every device that reaches it shows the same icon.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    DropdownAlign, DropdownState, close_dropdown, icon, searchable_dropdown_shell_at,
    settings_icon, toggle_dropdown,
};
use super::RemoteTab;
use super::style::*;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, ClickEvent, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, div, px,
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
    pub(super) connected: HashSet<String>,
    /// The short name picked for each computer, by machine id; `None` when it reads the default
    /// (CDXC:RemoteMachines 2026-12-05 in gx-core computer_short_names.rs).
    short_names: HashMap<String, Option<String>>,
    /// The short name each computer reads unpicked, by machine id.
    default_short_names: HashMap<String, String>,
    /// Each computer's short name field, made the first time it is drawn.
    short_name_inputs: HashMap<String, Entity<InputState>>,
    /// The placeholder each field was last given (its computer's default short name).
    short_name_placeholders: HashMap<String, String>,
    /// The icon dropdown, open for one computer at a time (`dropdown_machine`).
    dropdown: DropdownState,
    dropdown_machine: Option<String>,
    subscriptions: Vec<Subscription>,
    pub(super) letters: super::computer_letters::ComputerLetters,
}

impl ComputerIcons {
    /// Whether what a computer keeps of its look can be changed now: this one's always, a saved
    /// one's while it is connected.
    pub(super) fn can_change(&self, machine_id: &str) -> bool {
        machine_id == ghostex_gx_core::LOCAL_MACHINE_ID || self.connected.contains(machine_id)
    }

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
        icons.letters.receive(message);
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
const UNKNOWN_DEFAULT_ASSET: &str = "titlebar/computers/device-desktop.svg";

/// One entry of the icon dropdown: `None` goes back to the system's logo.
type IconEntry = Option<&'static ghostex_gx_core::computer_icons::ComputerIcon>;

/// Whether an icon is one of the systems' logos (the dropdown's first grid).
fn is_system_logo(icon: &ghostex_gx_core::computer_icons::ComputerIcon) -> bool {
    icon.asset.starts_with("titlebar/computers/brand-")
}

/// The dropdown's entries the filter keeps, in the order they are drawn: the system logo row,
/// then the logos, then the other icons.
fn icon_entries(query: &str) -> Vec<IconEntry> {
    let query = query.trim().to_lowercase();
    let keeps = |text: &str| query.is_empty() || text.to_lowercase().contains(&query);
    let named = |label: &str| keeps(label) || keeps(ghostex_i18n::tr(label));
    let mut entries: Vec<IconEntry> = Vec::new();
    if keeps("Use the system logo default") || named("Use the system logo") {
        entries.push(None);
    }
    let icons = ghostex_gx_core::computer_icons::COMPUTER_ICONS.iter();
    entries.extend(
        icons
            .clone()
            .filter(|icon| is_system_logo(icon) && named(icon.label))
            .map(Some),
    );
    entries.extend(
        icons
            .filter(|icon| !is_system_logo(icon) && named(icon.label))
            .map(Some),
    );
    entries
}

fn icon_dropdown_state(tab: &mut RemoteTab) -> &mut DropdownState {
    &mut tab.computer_icons.dropdown
}

impl RemoteTab {
    fn toggle_computer_icon_dropdown(
        &mut self,
        machine_id: &str,
        selected: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.computer_icons.dropdown_machine.as_deref() != Some(machine_id) {
            self.computer_icons.dropdown.open = false;
        }
        self.computer_icons.dropdown_machine = Some(machine_id.to_string());
        toggle_dropdown(
            self,
            icon_dropdown_state,
            "Search icons",
            selected,
            window,
            cx,
        );
    }
}

/// The icon picked for `machine_id`: the app's last word, or for a saved computer the icon last
/// read there until the app sends a fresher one.
fn picked_id(tab: &RemoteTab, machine_id: &str, cx: &gpui::App) -> Option<String> {
    let local = machine_id == ghostex_gx_core::LOCAL_MACHINE_ID;
    tab.computer_icons
        .picked
        .get(machine_id)
        .cloned()
        .flatten()
        .or_else(|| {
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
        })
}

/// The drawing `machine_id` wears now: its picked icon, or its system's logo.
pub(super) fn computer_icon_asset(
    tab: &RemoteTab,
    machine_id: &str,
    cx: &gpui::App,
) -> &'static str {
    picked_id(tab, machine_id, cx)
        .as_deref()
        .and_then(ghostex_gx_core::computer_icons::computer_icon)
        .map(|icon| icon.asset)
        .or_else(|| tab.computer_icons.default_asset(machine_id))
        .unwrap_or(UNKNOWN_DEFAULT_ASSET)
}

/// The icon dropdown for `machine_id` (`local` for this computer): a trigger showing the current
/// icon and its name, opening a menu with a search line, "Use the system logo", and the icons in
/// two grids (the systems' logos, then the other icons). A saved computer that is not connected
/// shows the trigger faded with a line saying why.
///
/// CDXC:RemoteMachines 2026-12-14 DECISION: User, of the computer dialog's 34-button icon grid:
/// "i want dropdown for icons not this crap we have now". The icon is one compact dropdown, here
/// and under This computer.
pub(super) fn computer_icon_picker(
    tab: &RemoteTab,
    t: &RemoteTokens,
    machine_id: &str,
    window: &Window,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let local = machine_id == ghostex_gx_core::LOCAL_MACHINE_ID;
    let enabled = local || tab.computer_icons.connected.contains(machine_id);
    let picked = picked_id(tab, machine_id, cx);
    let picked_icon = picked
        .as_deref()
        .and_then(ghostex_gx_core::computer_icons::computer_icon);
    let default_asset: &'static str = tab
        .computer_icons
        .default_asset(machine_id)
        .unwrap_or(UNKNOWN_DEFAULT_ASSET);
    let default_label = ghostex_gx_core::computer_icons::COMPUTER_ICONS
        .iter()
        .find(|icon| icon.asset == default_asset)
        .map_or("System logo", |icon| icon.label);
    let default_label = ghostex_i18n::tr(default_label);
    let (asset, label, is_default) = match picked_icon {
        Some(icon) => (icon.asset, ghostex_i18n::tr(icon.label), false),
        None => (default_asset, default_label, true),
    };
    let p = t.p.nested_dialog();
    let state = &tab.computer_icons;
    let open =
        enabled && state.dropdown.open && state.dropdown_machine.as_deref() == Some(machine_id);
    let query = if open {
        state.dropdown.query(cx)
    } else {
        String::new()
    };
    let entries = icon_entries(&query);
    let selected = entries.iter().position(|entry| match entry {
        None => picked_icon.is_none(),
        Some(icon) => Some(icon.id) == picked_icon.map(|icon| icon.id),
    });
    let trigger_bounds = state.dropdown.trigger_bounds.clone();
    let machine = machine_id.to_string();
    let trigger = h_flex()
        .id(SharedString::from(format!(
            "computer-icon-trigger-{machine_id}"
        )))
        .w_full()
        .min_w_0()
        .h(px(32.0))
        .px(px(10.0))
        .gap(px(8.0))
        .items_center()
        .rounded(px(MODAL_RADIUS_CONTROL))
        .border_1()
        .border_color(hsla(if open { p.muted } else { p.hairline }))
        .bg(hsla(p.input_background()))
        .when(enabled, |trigger| {
            trigger
                .cursor_pointer()
                .hover(move |trigger| trigger.border_color(hsla(p.foreground_alpha(0.22))))
                .on_click(cx.listener(move |tab, _: &ClickEvent, window, cx| {
                    tab.toggle_computer_icon_dropdown(&machine, selected, window, cx);
                }))
        })
        .when(!enabled, |trigger| trigger.opacity(0.5))
        .child(settings_icon(asset, 16.0, t.foreground).flex_shrink_0())
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap(px(4.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(14.0))
                .text_color(hsla(t.foreground))
                .child(label)
                .when(is_default, |line| {
                    line.child(
                        div()
                            .text_color(hsla(t.muted))
                            .child(ghostex_i18n::tr("(default)")),
                    )
                }),
        )
        .child(
            settings_icon(
                if open {
                    "modals/settings/chevron-up.svg"
                } else {
                    icon::CHEVRON_DOWN
                },
                14.0,
                t.muted,
            )
            .flex_shrink_0(),
        );
    let menu = open.then(|| {
        icon_menu(
            t,
            &entries,
            default_asset,
            default_label,
            &tab.computer_icons.dropdown,
            window,
            cx,
        )
    });
    v_flex()
        .w_full()
        .min_w_0()
        .gap(px(6.0))
        .child(
            div()
                .w_full()
                .on_children_prepainted(move |bounds, _window, _cx| {
                    trigger_bounds.set(bounds.first().copied());
                })
                .child(trigger),
        )
        .children(menu.flatten())
        .when(!enabled, |picker| {
            picker.child(detail(
                t,
                "Connect to this computer to change its icon.",
                true,
            ))
        })
        .into_any_element()
}

/// The open menu: the system logo row and the two grids, under the shared dropdown's search line.
fn icon_menu(
    t: &RemoteTokens,
    entries: &[IconEntry],
    default_asset: &'static str,
    default_label: &'static str,
    state: &DropdownState,
    window: &Window,
    cx: &mut Context<RemoteTab>,
) -> Option<AnyElement> {
    let p = t.p.nested_dialog();
    // The menu's own fill can be dark under a light page (an art theme's menu), so its ink
    // follows that fill rather than the page's.
    let fill = p.popup_background;
    let dark_fill = 0.2126 * fill.r + 0.7152 * fill.g + 0.0722 * fill.b < 0.5;
    let ink = if dark_fill {
        gpui::rgb(0xfafafa)
    } else {
        p.foreground
    };
    let muted = css_fade(ink, 0.6);
    let highlight = state.highlight;
    let hover = p.popup_hover;
    let picked_index = |tab: &RemoteTab, cx: &gpui::App, index: usize| -> Option<IconEntry> {
        icon_entries(&tab.computer_icons.dropdown.query(cx))
            .get(index)
            .copied()
    };
    let choose = move |tab: &mut RemoteTab,
                       index: usize,
                       _window: &mut Window,
                       cx: &mut Context<RemoteTab>| {
        let Some(entry) = picked_index(tab, cx, index) else {
            return;
        };
        let Some(machine) = tab.computer_icons.dropdown_machine.clone() else {
            return;
        };
        tab.pick_computer_icon(&machine, entry.map(|icon| icon.id), cx);
    };
    let tile = |index: usize,
                icon: &'static ghostex_gx_core::computer_icons::ComputerIcon,
                cx: &mut Context<RemoteTab>| {
        let highlighted = highlight == Some(index);
        div()
            .id(SharedString::from(format!(
                "computer-icon-option-{}",
                icon.id
            )))
            .size(px(32.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .cursor_pointer()
            .when(highlighted, |tile| tile.bg(hsla(hover)))
            .hover(move |tile| tile.bg(hsla(hover)))
            .tooltip(super::super::super::fields::tooltip_text(icon.label))
            .on_click(cx.listener(move |tab, _: &ClickEvent, window, cx| {
                close_dropdown(tab, icon_dropdown_state, cx);
                choose(tab, index, window, cx);
            }))
            .child(settings_icon(icon.asset, 16.0, ink))
            .into_any_element()
    };
    let heading = |text: &'static str| {
        div()
            .w_full()
            .px(px(8.0))
            .pt(px(8.0))
            .pb(px(4.0))
            .text_size(px(12.0))
            .line_height(px(16.0))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(hsla(muted))
            .child(crate::app::window::native_modal_kit::tr_text(text))
            .into_any_element()
    };
    let mut children: Vec<AnyElement> = Vec::new();
    let mut systems: Vec<AnyElement> = Vec::new();
    let mut others: Vec<AnyElement> = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        match entry {
            None => {
                let highlighted = highlight == Some(index);
                children.push(
                    h_flex()
                        .id("computer-icon-option-default")
                        .w_full()
                        .min_h(px(32.0))
                        .px(px(8.0))
                        .gap(px(8.0))
                        .items_center()
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .text_size(px(13.0))
                        .when(highlighted, |row| row.bg(hsla(hover)))
                        .hover(move |row| row.bg(hsla(hover)))
                        .on_click(cx.listener(move |tab, _: &ClickEvent, window, cx| {
                            close_dropdown(tab, icon_dropdown_state, cx);
                            choose(tab, index, window, cx);
                        }))
                        .child(settings_icon(default_asset, 16.0, ink))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(hsla(ink))
                                .child(ghostex_i18n::tr("Use the system logo")),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(hsla(muted))
                                .child(default_label),
                        )
                        .into_any_element(),
                );
            }
            Some(icon) if is_system_logo(icon) => systems.push(tile(index, icon, cx)),
            Some(icon) => others.push(tile(index, icon, cx)),
        }
    }
    let grid = |tiles: Vec<AnyElement>| {
        h_flex()
            .w_full()
            .px(px(4.0))
            .gap(px(3.0))
            .flex_wrap()
            .children(tiles)
            .into_any_element()
    };
    if !systems.is_empty() {
        children.push(heading("Systems"));
        children.push(grid(systems));
    }
    if !others.is_empty() {
        children.push(heading("Devices and symbols"));
        children.push(grid(others));
    }
    let body = (!entries.is_empty()).then(|| {
        v_flex()
            .id("computer-icon-menu-list")
            .w_full()
            .min_h_0()
            .p(px(4.0))
            .pb(px(8.0))
            .max_h(px(320.0))
            .overflow_y_scroll()
            .track_scroll(&state.scroll)
            .children(children)
            .into_any_element()
    });
    // Above the computer dialog's overlay (priority 2).
    searchable_dropdown_shell_at(
        3,
        &p,
        "computer-icon-menu".into(),
        state,
        icon_dropdown_state,
        entries.len(),
        body,
        "No icon matches.",
        DropdownAlign::Start,
        Some(300.0),
        false,
        None,
        std::rc::Rc::new(choose),
        window,
        cx,
    )
}
