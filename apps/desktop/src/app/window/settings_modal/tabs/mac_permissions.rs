//! Settings > System > Permissions (id `macPermissions`): what macOS lets Ghostex do on a Mac, one
//! list named by what each permission is for, with Allow on a row and Allow all on top. The app
//! reads this Mac's list and walks through System Settings (app/mac_permissions/); another Mac's
//! list comes from its gxserver (`/api/macPermissions`) and is read-only here, because macOS only
//! takes the clicks at that Mac.
//!
//! The rows, their words and the user's decisions: packages/gx-protocol/src/mac_permissions.rs.
use super::super::super::native_modal_kit::*;
use super::super::computer_title::{back_to_this_computer, icon_here, title_line};
use super::super::fields::{
    ButtonVariant, ComputerDropdownLook, ComputerOption, FieldStates, FoldFrame, FoldRow,
    ROW_MIN_HEIGHT, ROW_PADDING_X, ROW_PADDING_Y, SettingsPage, computer_dropdown, icon,
    settings_button, settings_fold_row, settings_icon, settings_note_row, settings_section,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, page_header, page_info, settings_page};
use super::super::palette::SettingsPalette;
use super::super::rail::{rail_pages, render_no_matches};
use super::super::search::TabSearch;
use super::super::store::{SettingsStore, post_store_message, store_machine_gxserver_rpc};
use super::machine_picker::{THIS_COMPUTER, request_machine_states, store_choices};
use super::updates::spinner;
use crate::app::gx_chat::session_directory::machine_icon;
use ghostex_gx_protocol::mac_permissions::{
    MAC_PERMISSIONS_ENDPOINT, MacPermissionGroup, MacPermissionId, MacPermissionRow,
    MacPermissionState, MacPermissions, MacPermissionsSummary,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Task, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// While the page is open the list is read again this often: it follows what the user does in
/// System Settings without a Refresh button.
const READ_EVERY: Duration = Duration::from_secs(2);
const REMOTE_TIMEOUT: Duration = Duration::from_secs(8);
/// How long the app on the other Mac gets to open this page there.
const SHOW_TIMEOUT: Duration = Duration::from_secs(15);
const PICKER_ID: &str = "mac-permissions-mac";
/// The row's icon and the space to its label; the opened part lines up with the label.
const ICON_SIZE: f32 = 18.0;
const ICON_GAP: f32 = 14.0;
const LATER_SECTION: &str = "asksLater";

/// What macOS asks for by itself the first time something needs it.
const ASKED_LATER: [(&str, &str); 4] = [
    ("Camera and Bluetooth", "Web pages that use them"),
    ("Local Network", "Your phone on the same Wi-Fi"),
    ("Automation", "Scripts that control another app"),
    ("App Management", "Agents that update other apps"),
];

pub(crate) fn mac_permissions_tab_view(store: &Entity<SettingsStore>, cx: &mut App) -> AnyView {
    cx.new(|cx| MacPermissionsTab::new(store.clone(), cx))
        .into()
}

/// The connected computers that are Macs, this one left out.
fn connected_macs(store: &SettingsStore) -> Vec<Mac> {
    let states = store.host_payload("remoteMachineConnectStates");
    let ids = |key: &str| -> HashSet<&str> {
        states
            .and_then(|states| states.get(key))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect()
    };
    let (macs, this_computer) = (ids("macs"), ids("thisComputer"));
    store_choices(store)
        .into_iter()
        .filter(|choice| choice.unavailable.is_none())
        .filter_map(|choice| {
            let id = choice.machine_id?;
            (macs.contains(id.as_str()) && !this_computer.contains(id.as_str())).then_some(Mac {
                machine_id: Some(id),
                name: choice.name,
            })
        })
        .collect()
}

/// Whether the page is on the rail: on a Mac, and elsewhere once a connected computer is one.
pub(crate) fn mac_permissions_listed(store: &SettingsStore) -> bool {
    this_is_a_mac(store) || !connected_macs(store).is_empty()
}

/// The preview binary's scenes show this Mac's list anywhere, except the one about another Mac.
fn this_is_a_mac(store: &SettingsStore) -> bool {
    cfg!(target_os = "macos")
        || store
            .request()
            .preview_state
            .as_deref()
            .is_some_and(|state| {
                state.starts_with("mac-permissions") && state != "mac-permissions-other"
            })
}

/// Opens the page on `id`'s row, from another page that needs it.
pub(crate) fn open_mac_permission(
    store: &Entity<SettingsStore>,
    id: MacPermissionId,
    cx: &mut App,
) {
    store.update(cx, |store, cx| {
        store.request_mut().initial_section = Some(id.id().to_string());
        store.set_active_tab(SettingsTabId::MacPermissions, cx);
    });
}

/// One Mac the page can show.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Mac {
    /// `None` is this one.
    machine_id: Option<String>,
    name: String,
}

/// This Mac first, then the connected ones.
fn macs(store: &SettingsStore) -> Vec<Mac> {
    let mut macs = connected_macs(store);
    if this_is_a_mac(store) {
        macs.insert(
            0,
            Mac {
                machine_id: None,
                name: crate::host_name::local_computer_name(),
            },
        );
    }
    macs
}

/// The Mac the page shows: the computer picked on the other pages when it is one, else this Mac,
/// else the first connected one.
fn shown_mac(macs: &[Mac], picked: Option<&str>) -> Option<Mac> {
    macs.iter()
        .find(|mac| picked.is_some() && mac.machine_id.as_deref() == picked)
        .or_else(|| macs.first())
        .cloned()
}

/// What another Mac last answered.
#[derive(Default)]
struct OtherMac {
    list: Option<MacPermissions>,
    /// It answered, with or without a list.
    answered: bool,
    /// It can't say: its Ghostex is older than this page.
    too_old: bool,
    reading: bool,
    /// The page is open there, and someone there is asked to do the rest.
    shown_there: bool,
    showing: bool,
    /// Why it couldn't be opened there.
    show_error: Option<String>,
}

/// The list as the page draws it, wherever it comes from.
struct Shown {
    other: Option<String>,
    list: Option<MacPermissions>,
    /// The step Allow is on here: which one, its number and how many.
    walk: Option<(MacPermissionId, u64, u64)>,
    restarting: bool,
}

pub(crate) struct MacPermissionsTab {
    store: Entity<SettingsStore>,
    fields: FieldStates,
    /// The rows opened to show where macOS lists them.
    open: HashSet<MacPermissionId>,
    later_open: bool,
    others: HashMap<String, OtherMac>,
    _reading: Task<()>,
}

impl SettingsPage for MacPermissionsTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

impl MacPermissionsTab {
    fn new(store: Entity<SettingsStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |page: &mut Self, _, cx| {
            page.open_linked_row(cx);
            cx.notify();
        })
        .detach();
        let reading = cx.spawn(async move |page, cx| {
            let _ = page.update(cx, |page, cx| {
                request_machine_states(&page.store, cx);
                page.open_linked_row(cx);
            });
            loop {
                if page.update(cx, |page, cx| page.read(cx)).is_err() {
                    return;
                }
                cx.background_executor().timer(READ_EVERY).await;
            }
        });
        Self {
            store,
            fields: FieldStates::default(),
            open: HashSet::new(),
            later_open: false,
            others: HashMap::new(),
            _reading: reading,
        }
    }

    /// A feature that needs a permission opens this page on its row.
    fn open_linked_row(&mut self, cx: &mut Context<Self>) {
        let linked = self
            .store
            .read(cx)
            .request()
            .initial_section
            .as_deref()
            .and_then(MacPermissionId::from_id);
        if let Some(id) = linked {
            self.open.insert(id);
            self.store
                .update(cx, |store, _| store.request_mut().initial_section = None);
        }
    }

    fn shown_mac(&self, cx: &App) -> Option<Mac> {
        let store = self.store.read(cx);
        shown_mac(&macs(store), store.picked_machine())
    }

    /// Asks for the shown Mac's list again, while the page is the open one.
    fn read(&mut self, cx: &mut Context<Self>) {
        if self.store.read(cx).active_tab() != SettingsTabId::MacPermissions {
            return;
        }
        let Some(mac) = self.shown_mac(cx) else {
            return;
        };
        let Some(machine_id) = mac.machine_id else {
            post_store_message(&self.store, json!({ "type": "requestMacPermissions" }), cx);
            return;
        };
        let other = self.others.entry(machine_id.clone()).or_default();
        if std::mem::replace(&mut other.reading, true) {
            return;
        }
        let page = cx.weak_entity();
        store_machine_gxserver_rpc(
            &self.store,
            Some(&machine_id.clone()),
            MAC_PERMISSIONS_ENDPOINT,
            json!({ "op": "status" }),
            REMOTE_TIMEOUT,
            move |answer, cx| {
                let _ = page.update(cx, |page, cx| {
                    let other = page.others.entry(machine_id).or_default();
                    other.reading = false;
                    other.take(answer);
                    page.resized(cx);
                });
            },
            cx,
        );
    }

    /// Opens this page on the Mac it shows, for whoever is there.
    fn show_there(&mut self, machine_id: String, cx: &mut Context<Self>) {
        let other = self.others.entry(machine_id.clone()).or_default();
        other.showing = true;
        other.show_error = None;
        cx.notify();
        let page = cx.weak_entity();
        store_machine_gxserver_rpc(
            &self.store,
            Some(&machine_id.clone()),
            MAC_PERMISSIONS_ENDPOINT,
            json!({ "op": "show" }),
            SHOW_TIMEOUT,
            move |answer, cx| {
                let _ = page.update(cx, |page, cx| {
                    let other = page.others.entry(machine_id).or_default();
                    other.showing = false;
                    other.shown_there = answer.is_ok();
                    other.show_error = answer.err();
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// A row opened or a list arrived. Through the store, so the scroll area takes the new height.
    fn resized(&self, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| store.content_resized(cx));
        cx.notify();
    }

    fn post(&self, message: Value, cx: &mut Context<Self>) {
        post_store_message(&self.store, message, cx);
    }

    fn shown(&self, mac: &Mac, cx: &App) -> Shown {
        if let Some(machine_id) = &mac.machine_id {
            return Shown {
                other: Some(mac.name.clone()),
                list: self
                    .others
                    .get(machine_id)
                    .and_then(|other| other.list.clone()),
                walk: None,
                restarting: false,
            };
        }
        let payload = self.store.read(cx).host_payload("macPermissions");
        let field = |key: &str| payload.and_then(|payload| payload.get(key));
        let read = |value: &Value| serde_json::from_value(value.clone()).ok();
        Shown {
            other: None,
            list: field("permissions").and_then(read),
            walk: field("walk").and_then(|walk| {
                Some((
                    MacPermissionId::from_id(walk.get("id")?.as_str()?)?,
                    walk.get("step")?.as_u64()?,
                    walk.get("steps")?.as_u64()?,
                ))
            }),
            restarting: field("restarting").and_then(Value::as_bool) == Some(true),
        }
    }

    /// The title, what the page is for on the shown Mac, and which Mac that is.
    fn header(
        &mut self,
        p: &SettingsPalette,
        macs: &[Mac],
        mac: &Mac,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let place = match mac.machine_id {
            None => ghostex_i18n::tr("this Mac"),
            Some(_) => mac.name.as_str(),
        };
        let intro = ghostex_i18n::tr_args(
            "What macOS lets Ghostex do on {place}.",
            &[("place", &place.to_string())],
        );
        // The title names the Mac like every page's (../computer_title.rs), among Macs only.
        if macs.len() > 1 {
            let picker = self.picker(p, macs, mac, window, cx);
            let back = (mac.machine_id.is_some()
                && macs.iter().any(|mac| mac.machine_id.is_none()))
            .then(|| back_to_this_computer(p, &self.store, cx));
            let info = page_info(p, SettingsTabId::MacPermissions, intro);
            return title_line(
                p,
                SettingsTabId::MacPermissions,
                "on",
                picker,
                Some(info),
                back,
            )
            .into_any_element();
        }
        page_header(SettingsTabId::MacPermissions, p, Some(intro)).into_any_element()
    }

    fn picker(
        &mut self,
        p: &SettingsPalette,
        macs: &[Mac],
        mac: &Mac,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let here = icon_here(self.store.read(cx));
        let options = macs
            .iter()
            .map(|mac| ComputerOption {
                id: mac
                    .machine_id
                    .clone()
                    .unwrap_or_else(|| THIS_COMPUTER.to_string()),
                name: mac.name.clone(),
                icon: Some(mac.machine_id.as_deref().map_or(here, machine_icon)),
                this_computer: mac.machine_id.is_none(),
                unavailable: None,
            })
            .collect();
        computer_dropdown(
            p,
            PICKER_ID,
            options,
            mac.machine_id.as_deref().unwrap_or(THIS_COMPUTER),
            ComputerDropdownLook {
                footer: Some("Only connected Macs shown".into()),
                ..ComputerDropdownLook::default()
            },
            |page: &mut Self, value: String, _window, cx| {
                let machine = (value != THIS_COMPUTER).then_some(value);
                page.store
                    .clone()
                    .update(cx, |store, cx| store.set_picked_machine(machine, cx));
                page.read(cx);
            },
            window,
            cx,
        )
    }

    /// The card on top, for a list that has something to say as a whole.
    fn summary(
        &mut self,
        p: &SettingsPalette,
        mac: &Mac,
        shown: &Shown,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if shown.restarting {
            return Some(summary_card(
                p,
                Some(spinner(p, "mac-permissions-restarting", 22.0)),
                "Restarting Ghostex",
                "Your agents keep working.",
                None,
            ));
        }
        if let Some((id, step, steps)) = shown.walk.filter(|(_, _, steps)| *steps > 1) {
            let stop = self.stop_button(p, "mac-permissions-stop-all", cx);
            return Some(summary_card(
                p,
                Some(spinner(p, "mac-permissions-walk", 22.0)),
                ghostex_i18n::tr_args(
                    "{step} of {count}: {title}",
                    &[
                        ("step", &step.to_string()),
                        ("count", &steps.to_string()),
                        ("title", ghostex_i18n::tr(id.title())),
                    ],
                ),
                "Do this one in System Settings. The next one opens by itself.",
                Some(stop),
            ));
        }
        let list = shown.list.as_ref()?;
        let other = shown.other.as_deref();
        let summary = match other {
            None => list.summary(),
            Some(_) => list.summary_elsewhere(),
        }?;
        if let (Some(machine_id), Some(name), MacPermissionsSummary::Missing(_)) =
            (&mac.machine_id, other, summary)
        {
            return Some(self.missing_there(p, machine_id, name, summary, cx));
        }
        let (mark, button) = match (summary, other) {
            (MacPermissionsSummary::Missing(_), _) => (
                None,
                Some(settings_button(
                    p,
                    "mac-permissions-allow-all",
                    "Allow all",
                    None,
                    ButtonVariant::Primary,
                    shown.walk.is_some(),
                    Some("Finish the one that is open first.".into()),
                    |page: &mut Self, _window, cx| {
                        page.post(json!({ "type": "allowAllMacPermissions" }), cx)
                    },
                    cx,
                )),
            ),
            (MacPermissionsSummary::NeedsRestart, None) => (
                Some(settings_icon("modals/settings/refresh.svg", 22.0, p.muted)),
                Some(settings_button(
                    p,
                    "mac-permissions-restart",
                    "Restart",
                    None,
                    ButtonVariant::Primary,
                    false,
                    None,
                    |page: &mut Self, _window, cx| {
                        page.post(json!({ "type": "restartForMacPermission" }), cx)
                    },
                    cx,
                )),
            ),
            (MacPermissionsSummary::NeedsRestart, Some(_)) => (
                Some(settings_icon("modals/settings/refresh.svg", 22.0, p.muted)),
                None,
            ),
            _ => (
                Some(settings_icon(
                    "modals/settings/circle-check.svg",
                    22.0,
                    state_dot(MacPermissionState::Allowed, false),
                )),
                None,
            ),
        };
        let (title, body) = summary_words(summary, other);
        Some(summary_card(
            p,
            mark.map(IntoElement::into_any_element),
            title,
            body,
            button,
        ))
    }

    /// Another Mac's card while something is off there: the clicks happen at that Mac.
    fn missing_there(
        &mut self,
        p: &SettingsPalette,
        machine_id: &str,
        name: &str,
        summary: MacPermissionsSummary,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let other = self.others.get(machine_id);
        if other.is_some_and(|other| other.shown_there) {
            return summary_card(
                p,
                Some(spinner(p, "mac-permissions-there", 22.0)),
                ghostex_i18n::tr_args("The steps are open on {name}", &[("name", &name)]),
                "This page updates when someone there is done.",
                None,
            );
        }
        let showing = other.is_some_and(|other| other.showing);
        let (title, body) = summary_words(summary, Some(name));
        let body = other
            .and_then(|other| other.show_error.clone())
            .unwrap_or(body);
        let id = machine_id.to_string();
        let button = settings_button(
            p,
            "mac-permissions-show-there",
            "Show the steps there",
            None,
            ButtonVariant::Primary,
            showing,
            Some("Opening it there.".into()),
            move |page: &mut Self, _window, cx| page.show_there(id.clone(), cx),
            cx,
        );
        summary_card(p, None, title, body, Some(button))
    }

    fn stop_button(
        &self,
        p: &SettingsPalette,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        settings_button(
            p,
            id,
            "Stop",
            None,
            ButtonVariant::Outline,
            false,
            None,
            |page: &mut Self, _window, cx| page.post(json!({ "type": "stopMacPermissions" }), cx),
            cx,
        )
    }

    /// One permission: what it is for, its state, and the one thing to do about it.
    fn row(
        &mut self,
        p: &SettingsPalette,
        row: &MacPermissionRow,
        shown: &Shown,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = row.id;
        let open = self.open.contains(&id);
        let walking = shown
            .walk
            .filter(|(at, ..)| *at == id)
            .map(|(_, _, steps)| steps);
        let end = h_flex()
            .flex_shrink_0()
            .items_center()
            .py(px(8.0))
            .gap(px(14.0))
            .when(walking.is_some(), |end| {
                end.child(spinner(p, &format!("mac-permission-{}", id.id()), 15.0))
            })
            .child(state_label(p, row))
            .children(self.row_button(p, row, shown, walking, cx));
        let detail = match row.state {
            MacPermissionState::OutOfDate => ghostex_i18n::tr_args(
                "macOS still lists an older {program}. Allow swaps it for this one.",
                &[("program", id.listed_as())],
            ),
            _ => row.detail(),
        };
        let what = h_flex()
            .id(SharedString::from(format!("mac-permission-{}", id.id())))
            .role(gpui::Role::Button)
            .aria_label(ghostex_i18n::tr(id.title()))
            .aria_expanded(open)
            .flex_1()
            .flex_basis(px(210.0))
            .min_w_0()
            .min_h(px(ROW_MIN_HEIGHT))
            .pl(px(ROW_PADDING_X))
            .py(px(ROW_PADDING_Y))
            .gap(px(ICON_GAP))
            .items_center()
            .cursor_pointer()
            .on_press(cx, move |page: &mut Self, _window, cx| {
                if !page.open.remove(&id) {
                    page.open.insert(id);
                }
                page.resized(cx);
            })
            .child(settings_icon(row_icon(id), ICON_SIZE, p.muted).flex_shrink_0())
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.0))
                    .child(
                        h_flex()
                            .gap(px(5.0))
                            .items_center()
                            .text_size(px(14.0))
                            .line_height(px(18.9))
                            .text_color(hsla(p.foreground))
                            .child(ghostex_i18n::tr(id.title()))
                            .child(
                                settings_icon(
                                    if open {
                                        icon::CHEVRON_DOWN
                                    } else {
                                        icon::CHEVRON_RIGHT
                                    },
                                    14.0,
                                    p.muted,
                                )
                                .flex_shrink_0(),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .line_height(px(18.2))
                            .text_color(hsla(p.muted))
                            .child(ghostex_i18n::tr(&detail).to_string()),
                    ),
            );
        v_flex()
            .w_full()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_end()
                    .flex_wrap()
                    .gap_x(px(16.0))
                    .pr(px(ROW_PADDING_X))
                    .child(what)
                    .child(end),
            )
            .when(open, |item| item.child(self.places(p, id, shown, cx)))
            .into_any_element()
    }

    fn row_button(
        &mut self,
        p: &SettingsPalette,
        row: &MacPermissionRow,
        shown: &Shown,
        walking: Option<u64>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // macOS takes the clicks at that Mac.
        if shown.other.is_some() || shown.restarting {
            return None;
        }
        let id = row.id;
        if let Some(steps) = walking {
            // Allow all has its Stop on the card.
            return (steps == 1).then(|| self.stop_button(p, "mac-permissions-stop", cx));
        }
        let (label, message) = if row.state.missing() {
            ("Allow", "allowMacPermission")
        } else if row.state == MacPermissionState::NeedsRestart && !id.held_by_ghostex() {
            ("Restart", "restartForMacPermission")
        } else {
            return None;
        };
        Some(settings_button(
            p,
            SharedString::from(format!("mac-permission-do-{}", id.id())),
            label,
            None,
            ButtonVariant::Outline,
            shown.walk.is_some(),
            Some("Finish the one that is open first.".into()),
            move |page: &mut Self, _window, cx| {
                page.post(json!({ "type": message, "id": id.id() }), cx)
            },
            cx,
        ))
    }

    /// The opened part of a row: the lists it is on in System Settings, and under which name.
    fn places(
        &mut self,
        p: &SettingsPalette,
        id: MacPermissionId,
        shown: &Shown,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let macos = shown.list.as_ref().and_then(|list| list.macos());
        let show = shown.other.is_none().then(|| {
            settings_button(
                p,
                SharedString::from(format!("mac-permission-show-{}", id.id())),
                "Show in System Settings",
                None,
                ButtonVariant::Outline,
                false,
                None,
                move |page: &mut Self, _window, cx| {
                    page.post(
                        json!({ "type": "showMacPermissionList", "id": id.id() }),
                        cx,
                    )
                },
                cx,
            )
        });
        opened(p)
            .pl(px(ROW_PADDING_X + ICON_SIZE + ICON_GAP))
            .children(
                id.lists(macos)
                    .into_iter()
                    .map(|list| pair(p, list, id.listed_as(), false)),
            )
            .children(show.map(|show| div().max_w_full().pt(px(3.0)).flex().child(show)))
            .into_any_element()
    }

    /// The rows of `group` that this Mac has and the search shows.
    fn group(
        &mut self,
        p: &SettingsPalette,
        group: MacPermissionGroup,
        shown: &Shown,
        search: &TabSearch,
        cx: &mut Context<Self>,
    ) -> Option<PageBlock> {
        let section = group_section(group);
        if !search.section(section).has_visible() {
            return None;
        }
        let rows: Vec<MacPermissionRow> = shown
            .list
            .iter()
            .flat_map(|list| &list.rows)
            .filter(|row| {
                row.id != MacPermissionId::Unknown
                    && row.id.group() == group
                    && search.row_visible(section, &row_key(row.id))
            })
            .copied()
            .collect();
        let rows = rows.iter().map(|row| self.row(p, row, shown, cx)).collect();
        settings_section(p, group.title(), None, None, rows)
            .map(|element| PageBlock::section(section, element))
    }

    fn asked_later(
        &mut self,
        p: &SettingsPalette,
        searching: bool,
        cx: &mut Context<Self>,
    ) -> Option<PageBlock> {
        let open = self.later_open || searching;
        let fold = settings_fold_row(
            p,
            FoldRow {
                about: None,
                id: "mac-permissions-later".into(),
                label: "macOS asks for these when they come up".into(),
                open,
                frame: FoldFrame::SectionRow,
                trailing: None,
                held_open: searching.then_some("Open while you search"),
            },
            |page: &mut Self, _window, cx| {
                page.later_open = !page.later_open;
                page.resized(cx);
            },
            cx,
        );
        let mut rows = vec![fold];
        if open {
            rows.push(
                opened(p)
                    .pl(px(ROW_PADDING_X + 26.0))
                    .children(ASKED_LATER.map(|(permission, what)| pair(p, permission, what, true)))
                    .into_any_element(),
            );
        }
        settings_section(p, "", None, None, rows)
            .map(|element| PageBlock::section(LATER_SECTION, element))
    }

    /// Why there is no list yet.
    fn no_list(&self, mac: &Mac) -> String {
        let Some(machine_id) = &mac.machine_id else {
            return "Checking what macOS allows…".to_string();
        };
        let name = &mac.name;
        match self.others.get(machine_id) {
            Some(other) if other.too_old => ghostex_i18n::tr_args(
                "Update Ghostex on {name} to see its permissions here.",
                &[("name", &name)],
            ),
            Some(other) if other.answered => ghostex_i18n::tr_args(
                "Open Ghostex on {name} once to see its permissions here.",
                &[("name", &name)],
            ),
            _ => ghostex_i18n::tr_args("Asking {name}…", &[("name", &name)]),
        }
    }
}

impl OtherMac {
    fn take(&mut self, answer: Result<Value, String>) {
        let Ok(answer) = answer else {
            // A list that was here stays: the computer is only out of reach for a moment.
            self.too_old = !self.answered;
            return;
        };
        self.answered = true;
        self.too_old = false;
        self.list = answer
            .get("permissions")
            .and_then(|list| serde_json::from_value(list.clone()).ok());
        let done = self
            .list
            .as_ref()
            .is_some_and(|list| list.missing().iter().all(|id| id.optional()));
        if done {
            self.shown_there = false;
        }
    }
}

/// The section a group's rows are listed under in the settings catalog.
fn group_section(group: MacPermissionGroup) -> &'static str {
    match group {
        MacPermissionGroup::ScreenAndApps => "screenAndApps",
        MacPermissionGroup::VoiceAndAlerts => "voiceAndAlerts",
        MacPermissionGroup::FilesAndStartup => "filesAndStartup",
    }
}

/// A row's key in the settings catalog (packages/settings-catalog/src/pages/mac_permissions.rs).
fn row_key(id: MacPermissionId) -> String {
    let id = id.id();
    format!("macPermission{}{}", id[..1].to_uppercase(), &id[1..])
}

fn row_icon(id: MacPermissionId) -> &'static str {
    match id {
        MacPermissionId::Screenshots => "modals/settings/photo.svg",
        MacPermissionId::RemoteScreen => "modals/settings/device-desktop.svg",
        MacPermissionId::ComputerUse => "modals/settings/device-laptop.svg",
        MacPermissionId::Spaceo => "modals/settings/stack-2.svg",
        MacPermissionId::Freefall => "titlebar/parachute.svg",
        MacPermissionId::Microphone => "modals/settings/microphone.svg",
        MacPermissionId::Notifications => "modals/settings/bell.svg",
        MacPermissionId::Folders => "modals/settings/folder-open.svg",
        MacPermissionId::StartWithMac | MacPermissionId::Unknown => "modals/settings/power.svg",
    }
}

/// Green when it works, amber when it needs the user, grey when it is only optional or unknown.
fn state_dot(state: MacPermissionState, optional: bool) -> gpui::Rgba {
    match state {
        MacPermissionState::Allowed => modal_rgba(0x34d399, 0.8),
        MacPermissionState::NotAllowed if optional => modal_rgba(0x8b8b8b, 0.8),
        MacPermissionState::Unknown => modal_rgba(0x8b8b8b, 0.8),
        _ => modal_rgba(0xfbbf24, 0.85),
    }
}

/// A row's state: its dot and its word (Computer Use's one line too).
pub(super) fn state_label(p: &SettingsPalette, row: &MacPermissionRow) -> AnyElement {
    h_flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(7.0))
        .child(
            div()
                .size(px(6.0))
                .rounded_full()
                .bg(hsla(state_dot(row.state, row.id.optional()))),
        )
        .child(
            div()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .whitespace_nowrap()
                .text_color(hsla(p.muted))
                .child(ghostex_i18n::tr(row.state.word(row.id))),
        )
        .into_any_element()
}

/// The space under a row's line for what it opened.
fn opened(p: &SettingsPalette) -> gpui::Div {
    v_flex()
        .w_full()
        .gap(px(7.0))
        .pr(px(ROW_PADDING_X))
        .pt(px(10.0))
        .pb(px(12.0))
        .border_t_1()
        .border_color(hsla(p.hairline))
        .bg(hsla(p.foreground_alpha(0.02)))
        .text_size(px(13.0))
        .line_height(px(18.2))
        .text_color(hsla(p.muted))
}

/// Two words at the ends of a line; the one that names the thing is in the text colour.
fn pair(p: &SettingsPalette, left: &str, right: &str, left_names_it: bool) -> AnyElement {
    let ink = |names_it: bool| hsla(if names_it { p.foreground } else { p.muted });
    h_flex()
        .w_full()
        .flex_wrap()
        .justify_between()
        .gap_x(px(14.0))
        .gap_y(px(2.0))
        .child(
            div()
                .min_w_0()
                .text_color(ink(left_names_it))
                .child(ghostex_i18n::tr(left).to_string()),
        )
        .child(
            div()
                .text_color(ink(!left_names_it))
                .child(ghostex_i18n::tr(right).to_string()),
        )
        .into_any_element()
}

/// The card's two lines. Those with a number or a name in them are said here, the others where the
/// card draws them; gx-protocol has them all in English (`MacPermissionsSummary`).
fn summary_words(summary: MacPermissionsSummary, other: Option<&str>) -> (String, String) {
    use MacPermissionsSummary::{AllAllowed, AllNeededAllowed, Missing, NeedsRestart};
    let title = match (summary, other) {
        (Missing(1), Some(name)) => {
            ghostex_i18n::tr_args("1 thing is off on {name}", &[("name", name)])
        }
        (Missing(count), Some(name)) => ghostex_i18n::tr_args(
            "{count} things are off on {name}",
            &[("count", &count.to_string()), ("name", name)],
        ),
        (Missing(count), None) if count != 1 => {
            ghostex_i18n::tr_args("{count} things to allow", &[("count", &count.to_string())])
        }
        (NeedsRestart, Some(name)) => {
            ghostex_i18n::tr_args("Restart Ghostex on {name} to finish", &[("name", name)])
        }
        _ => summary.title(other),
    };
    let body = match (summary, other) {
        (AllAllowed | AllNeededAllowed, Some(name)) => {
            ghostex_i18n::tr_args("Nothing left to do on {name}.", &[("name", name)])
        }
        _ => summary.body(other),
    };
    (title, body)
}

fn summary_card(
    p: &SettingsPalette,
    mark: Option<AnyElement>,
    title: impl Into<SharedString>,
    body: impl Into<SharedString>,
    button: Option<AnyElement>,
) -> AnyElement {
    let (title, body): (SharedString, SharedString) = (title.into(), body.into());
    h_flex()
        .w_full()
        .items_center()
        .gap(px(16.0))
        .px(px(ROW_PADDING_X))
        .py(px(14.0))
        .children(mark.map(|mark| div().flex_shrink_0().child(mark)))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(px(16.0))
                        .line_height(px(20.8))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(hsla(p.foreground))
                        .child(ghostex_i18n::tr(&title).to_string()),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.2))
                        .text_color(hsla(p.muted))
                        .child(ghostex_i18n::tr(&body).to_string()),
                ),
        )
        .children(button)
        .into_any_element()
}

impl Render for MacPermissionsTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (p, search, macs, matching) = {
            let store = self.store.read(cx);
            let matching: Vec<SettingsTabId> = if store.is_searching() {
                rail_pages(store).into_iter().map(|page| page.tab).collect()
            } else {
                Vec::new()
            };
            (
                store.palette(),
                store.tab_search(SettingsTabId::MacPermissions),
                macs(store),
                matching,
            )
        };
        let searching = search.tab.is_searching;
        let mut blocks: Vec<PageBlock> = Vec::new();
        let Some(mac) = shown_mac(&macs, self.store.read(cx).picked_machine()) else {
            // The last connected Mac went away while the page was open.
            blocks.push(PageBlock::plain(page_header(
                SettingsTabId::MacPermissions,
                &p,
                None,
            )));
            blocks.extend(
                settings_section(
                    &p,
                    "",
                    None,
                    None,
                    vec![settings_note_row(
                        &p,
                        "Connect a Mac to see what macOS lets Ghostex do there.",
                    )],
                )
                .map(PageBlock::plain),
            );
            return settings_page(&self.store, SettingsTabId::MacPermissions, &p, blocks, cx);
        };
        let shown = self.shown(&mac, cx);
        blocks.push(PageBlock::plain(self.header(&p, &macs, &mac, window, cx)));
        if searching && !search.tab.has_visible() {
            let store = self.store.clone();
            blocks.push(PageBlock::plain(render_no_matches(
                &p,
                SettingsTabId::MacPermissions,
                &matching,
                move |tab, _window, cx| store.update(cx, |store, cx| store.set_active_tab(tab, cx)),
            )));
        }
        if !searching {
            let card = match &shown.list {
                Some(_) => self.summary(&p, &mac, &shown, cx),
                None => Some(settings_note_row(&p, self.no_list(&mac))),
            };
            blocks.extend(
                card.and_then(|card| settings_section(&p, "", None, None, vec![card]))
                    .map(PageBlock::plain),
            );
        }
        for group in MacPermissionGroup::ALL {
            blocks.extend(self.group(&p, group, &shown, &search, cx));
        }
        if search.section(LATER_SECTION).has_visible() {
            blocks.extend(self.asked_later(&p, searching, cx));
        }
        settings_page(&self.store, SettingsTabId::MacPermissions, &p, blocks, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::catalog::settings_catalog;
    use super::*;

    fn mac(id: Option<&str>) -> Mac {
        Mac {
            machine_id: id.map(str::to_string),
            name: id.unwrap_or("here").to_string(),
        }
    }

    #[test]
    fn the_picked_computer_shows_only_when_it_is_a_mac() {
        let here = [mac(None), mac(Some("mini"))];
        assert_eq!(shown_mac(&here, None), Some(mac(None)));
        assert_eq!(shown_mac(&here, Some("mini")), Some(mac(Some("mini"))));
        assert_eq!(shown_mac(&here, Some("a-linux-box")), Some(mac(None)));
        // On Windows and Linux the page starts on the first connected Mac.
        let elsewhere = [mac(Some("mini")), mac(Some("m5"))];
        assert_eq!(shown_mac(&elsewhere, None), Some(mac(Some("mini"))));
        assert_eq!(shown_mac(&[], Some("mini")), None);
    }

    #[test]
    fn search_finds_every_row_under_the_name_the_page_shows() {
        let page = settings_catalog().extra_tab("macPermissions").unwrap();
        for group in MacPermissionGroup::ALL {
            let section = page
                .sections
                .iter()
                .find(|section| section.id == group_section(group))
                .unwrap();
            assert_eq!(section.title, group.title());
            let listed: Vec<_> = section
                .settings
                .iter()
                .map(|row| (row.key.clone(), row.title.clone()))
                .collect();
            let drawn: Vec<_> = MacPermissionId::ALL
                .into_iter()
                .filter(|id| id.group() == group)
                .map(|id| (row_key(id), id.title().to_string()))
                .collect();
            assert_eq!(listed, drawn);
        }
    }

    #[test]
    fn another_mac_keeps_its_list_through_a_dropped_call() {
        let mut other = OtherMac::default();
        other.take(Err("not found".to_string()));
        assert!(other.too_old);
        other.shown_there = true;
        other.take(Ok(json!({ "isMac": true, "permissions": {
            "rows": [{ "id": "screenshots", "state": "notAllowed" }]
        }})));
        assert!(!other.too_old && other.shown_there && other.list.is_some());
        other.take(Err("timed out".to_string()));
        assert!(!other.too_old && other.list.is_some());
        other.take(Ok(json!({ "isMac": true, "permissions": {
            "rows": [{ "id": "screenshots", "state": "allowed" }]
        }})));
        assert!(!other.shown_there);
        other.take(Ok(json!({ "isMac": true, "permissions": null })));
        assert!(other.answered && other.list.is_none());
    }
}
