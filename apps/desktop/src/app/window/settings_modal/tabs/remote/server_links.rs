//! Paired computers: the server links a computer keeps (GitHub #674), in a connected machine's
//! Edit dialog and, for this computer, on the Remote page.
//!
//! CDXC:ServerLinks 2026-11-19 DECISION:
//! User (4B on the server link design): "build the Paired computers list in Settings > Devices in this
//! change", so a link two headless servers keep between themselves is seen and ended from the app
//! like any paired device. The list asks that computer's own gxserver (`/api/serverLinks`, through
//! the machine's tunnel for a remote one), so its rows are exactly what that computer keeps. Each
//! row: the other computer, where the link stands, an Agent access menu switch (kept on disk
//! there, both ways from that computer) and Remove, which ends the link on both computers. An
//! older gxserver has no such route and the card does not show.
//! SEE-ALSO: server/src/remote_access/server_links.rs, server/src/remote_access/server_link_dialer.rs.

use super::super::super::fields::{Off, card_inset};
use super::super::super::store::store_machine_gxserver_rpc;
use super::RemoteTab;
use super::style::*;
use super::your_devices::Answer;
use crate::app::window::{CodeSize, older_there, pairing_code_boxes};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::time::Duration;

const ENDPOINT: &str = "/api/serverLinks";
const TIMEOUT: Duration = Duration::from_secs(20);
/// A removal tells the other computer first, through its tunnel.
const REMOVE_TIMEOUT: Duration = Duration::from_secs(60);

/// One server link, as `/api/serverLinks` lists it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct LinkRow {
    pub(super) server_id: String,
    pub(super) name: String,
    pub(super) state: String,
    pub(super) outgoing: bool,
    pub(super) incoming: bool,
    pub(super) agent_access: bool,
    pub(super) error: Option<String>,
    pub(super) pin: Option<String>,
    pub(super) words: Vec<String>,
}

/// This computer's links, for their skeletons (`SettingsStore::skeleton_rows`).
pub(super) const LINKED: &str = "devices/links";

/// One computer's list: this computer's (`""`) or a saved machine's (its id).
#[derive(Clone, Debug, Default)]
pub(super) struct LinksView {
    pub(super) rows: Vec<LinkRow>,
    pub(super) loaded: bool,
    pub(super) error: Option<String>,
    /// Why this computer's couldn't be read the last time.
    pub(super) unread: Option<String>,
    /// The row whose Remove waits for its confirmation.
    pub(super) confirming: Option<String>,
    /// The row a switch or Remove is being sent for.
    pub(super) busy: Option<String>,
}

fn read_rows(answer: &Value) -> Vec<LinkRow> {
    let text = |row: &Value, key: &str| {
        row.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let flag = |row: &Value, key: &str| row.get(key).and_then(Value::as_bool) == Some(true);
    answer
        .get("links")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|row| LinkRow {
            server_id: text(row, "serverId"),
            name: text(row, "name"),
            state: text(row, "state"),
            outgoing: flag(row, "outgoing"),
            incoming: flag(row, "incoming"),
            agent_access: row.get("agentAccess").and_then(Value::as_bool) != Some(false),
            error: row
                .get("error")
                .and_then(Value::as_str)
                .filter(|error| !error.is_empty())
                .map(str::to_string),
            pin: row
                .get("pin")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|pin| !pin.is_empty())
                .map(str::to_string),
            words: row
                .get("words")
                .and_then(Value::as_array)
                .map(|words| {
                    words
                        .iter()
                        .filter_map(|word| word.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
        })
        .filter(|row| !row.server_id.is_empty())
        .collect()
}

/// The links the page may remember to draw. `None` while a pairing waits: its code stays out, and
/// its row would go again once it was answered. The page then waits for the answer.
pub(super) fn rows_to_keep(rows: &[LinkRow]) -> Option<Vec<LinkRow>> {
    let waits =
        |row: &LinkRow| row.state == "pairing" || row.pin.is_some() || !row.words.is_empty();
    (!rows.iter().any(waits)).then(|| rows.to_vec())
}

/// Where the link stands, in a line.
fn row_detail(row: &LinkRow) -> String {
    match row.state.as_str() {
        "pairing" => {
            if row.pin.as_deref().is_some_and(|pin| !pin.is_empty()) {
                ghostex_i18n::tr_args(
                    "Press Approve on {name} if it shows this PIN.",
                    &[("name", &row.name)],
                )
            } else {
                format!(
                    "{} {}",
                    ghostex_i18n::tr_args(
                        "Press Approve on {name} if it shows these words.",
                        &[("name", &row.name)]
                    ),
                    older_there(&row.name)
                )
            }
        }
        "ended" => ghostex_i18n::tr_args(
            "Not linked: {reason}",
            &[(
                "reason",
                row.error
                    .as_deref()
                    .unwrap_or(ghostex_i18n::tr("it ended.")),
            )],
        ),
        _ if !row.agent_access => "Agents off".to_string(),
        _ => match (row.outgoing, row.incoming) {
            (true, true) => "Linked both ways: the agents on each can use the other.".to_string(),
            (true, false) => "Linked one way so far: waiting for it to link back.".to_string(),
            (false, true) => {
                "Its agents can use this computer; it isn't linked back yet.".to_string()
            }
            (false, false) => "Not linked.".to_string(),
        },
    }
}

fn key(machine: Option<&str>) -> String {
    machine.unwrap_or_default().to_string()
}

impl RemoteTab {
    /// Asks `machine`'s gxserver (this computer's for `None`) for its server links.
    pub(super) fn refresh_server_links(&mut self, machine: Option<String>, cx: &mut Context<Self>) {
        self.server_link_call(machine, json!({ "op": "list" }), TIMEOUT, None, cx);
    }

    fn server_link_call(
        &mut self,
        machine: Option<String>,
        params: Value,
        timeout: Duration,
        busy: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let slot = key(machine.as_deref());
        let this_computer = machine.is_none();
        let clicked = busy.is_some();
        self.server_links.entry(slot.clone()).or_default().busy = busy;
        let weak = cx.weak_entity();
        store_machine_gxserver_rpc(
            &self.store,
            machine.as_deref(),
            ENDPOINT,
            params,
            timeout,
            move |result, cx| {
                let _ = weak.update(cx, |tab, cx| {
                    let view = tab.server_links.entry(slot).or_default();
                    view.busy = None;
                    view.loaded = true;
                    if this_computer && result.is_err() {
                        tab.unread.insert(Answer::Links);
                    }
                    match result {
                        Ok(answer) => {
                            view.rows = read_rows(&answer);
                            view.error = None;
                            view.unread = None;
                            if this_computer {
                                let rows = view.rows.len();
                                tab.remember_rows(LINKED, rows, cx);
                                tab.answered(Answer::Links);
                            }
                        }
                        Err(error) if this_computer && clicked => tab.say_it_failed(&error, cx),
                        Err(error) if this_computer => view.unread = Some(error),
                        // An older gxserver has no such route: no card. Anything else says so.
                        Err(error) if !view.rows.is_empty() => view.error = Some(error),
                        Err(_) => {}
                    }
                    cx.notify();
                });
            },
            cx,
        );
        cx.notify();
    }

    fn set_server_link_access(
        &mut self,
        machine: Option<String>,
        server_id: String,
        on: bool,
        cx: &mut Context<Self>,
    ) {
        self.server_link_call(
            machine,
            json!({ "op": "setAgentAccess", "serverId": server_id, "on": on }),
            TIMEOUT,
            Some(server_id),
            cx,
        );
    }

    fn remove_server_link(
        &mut self,
        machine: Option<String>,
        server_id: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(view) = self.server_links.get_mut(&key(machine.as_deref())) {
            view.confirming = None;
        }
        self.server_link_call(
            machine,
            json!({ "op": "remove", "serverId": server_id }),
            REMOVE_TIMEOUT,
            Some(server_id),
            cx,
        );
    }
}

fn link_rows(
    tab: &RemoteTab,
    t: &RemoteTokens,
    machine: Option<String>,
    cx: &mut Context<RemoteTab>,
) -> Option<Vec<AnyElement>> {
    let view = tab.server_links.get(&key(machine.as_deref()))?;
    // Only this computer's are drawn from the last time.
    let old = match machine {
        None => tab.waits_for(Answer::Links, cx),
        Some(_) => Off::No,
    };
    let rows: Vec<AnyElement> = view
        .rows
        .iter()
        .map(|row| {
            link_row(
                t,
                view,
                old,
                row,
                machine.clone(),
                tab.computer_menu.as_deref(),
                cx,
            )
        })
        .collect();
    (!rows.is_empty()).then_some(rows)
}

fn links_help(computer_name: &str) -> String {
    ghostex_i18n::tr_args(
        "Computers linked with {computer_name} as servers: their agents and {computer_name}'s reach each other with no app open. Remove ends a link on both computers.",
        &[("computer_name", &computer_name)],
    )
}

/// This computer's Paired computers section, or `None` when it keeps no server link.
pub(super) fn server_links_section(
    tab: &RemoteTab,
    t: &RemoteTokens,
    cx: &mut Context<RemoteTab>,
) -> Option<AnyElement> {
    // The row's own 4px and these make the rows' side space.
    let spaced = |row: AnyElement| div().px(px(16.0)).py(px(6.0)).child(row).into_any_element();
    let view = tab.server_links.get("");
    let known =
        view.is_some_and(|view| !view.rows.is_empty() || (view.loaded && view.unread.is_none()));
    let mut rows: Vec<AnyElement> = if known || !tab.rpc_available(cx) {
        link_rows(tab, t, None, cx)?
            .into_iter()
            .map(spaced)
            .collect()
    } else {
        // Nothing where there was none the last time.
        let count = tab.store.read(cx).skeleton_rows(LINKED, 0);
        let likely = read_rows(&json!({
            "links": [{
                "serverId": "waiting",
                "name": "Computer",
                "state": "linked",
                "outgoing": true,
                "incoming": true
            }]
        }));
        likely
            .iter()
            .cycle()
            .take(count)
            .map(|row| {
                let row = link_row(t, &LinksView::default(), Off::No, row, None, None, cx);
                two_lines_coming(t, spaced(row))
            })
            .collect()
    };
    let error = tab
        .server_links
        .get(&key(None))
        .and_then(|view| view.error.clone());
    rows.extend(error.map(|error| card_inset(error_line(t, error))));
    devices_section(
        t,
        "Paired computers",
        Some(links_help(ghostex_i18n::tr("this computer")).into()),
        None,
        rows,
    )
}

/// The Paired computers card in a saved computer's dialog, or `None` when it keeps no server link
/// (or its gxserver is older than server links).
pub(super) fn server_links_panel(
    tab: &RemoteTab,
    t: &RemoteTokens,
    machine: Option<String>,
    computer_name: &str,
    cx: &mut Context<RemoteTab>,
) -> Option<AnyElement> {
    let view = tab.server_links.get(&key(machine.as_deref()))?;
    let rows = link_rows(tab, t, machine.clone(), cx)?;
    let mut card = v_flex()
        .id(SharedString::from(format!(
            "remote-server-links-{}",
            key(machine.as_deref())
        )))
        .w_full()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(14.0))
                .line_height(px(20.0))
                .text_color(gpui::Hsla::from(t.foreground))
                .child(ghostex_i18n::tr("Paired computers")),
        )
        .child(detail(t, links_help(computer_name), true))
        .child(super::paired_devices::rows_frame(t, rows));
    if let Some(error) = &view.error {
        card = card.child(
            div()
                .text_size(px(13.0))
                .text_color(gpui::Hsla::from(t.p.destructive))
                .child(crate::app::screenshot_mode::masked_string(error.clone())),
        );
    }
    Some(card.into_any_element())
}

fn link_row(
    t: &RemoteTokens,
    view: &LinksView,
    old: Off,
    row: &LinkRow,
    machine: Option<String>,
    menu: Option<&str>,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let id = format!("{}-{}", key(machine.as_deref()), row.server_id);
    let off = old.or(view.busy.as_deref() == Some(row.server_id.as_str()));
    let confirming = view.confirming.as_deref() == Some(row.server_id.as_str());
    let settled = row.state == "linked" || row.state == "incomingOnly";
    let on = row.agent_access;
    let menu_id = format!("link-{id}");
    let toggle_machine = machine.clone();
    let toggle_id = row.server_id.clone();
    let main = v_flex()
        .flex_1()
        .min_w_0()
        .gap(px(3.0))
        .child(
            div()
                .text_size(px(14.0))
                .line_height(px(20.0))
                .text_color(gpui::Hsla::from(t.foreground))
                .child(row.name.clone()),
        )
        .child(detail(t, row_detail(row), true))
        .when(row.state == "pairing", |main| {
            main.child(pairing_code_boxes(
                &t.p.modal,
                row.pin.as_deref(),
                &row.words,
                CodeSize::Small,
            ))
        });
    let remove_machine = machine.clone();
    let remove_id = row.server_id.clone();
    let confirm_machine = machine.clone();
    let confirm_id = row.server_id.clone();
    let actions = if confirming {
        h_flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(6.0))
            .child(compact_button(
                &t.p,
                SharedString::from(format!("remote-server-link-{id}-confirm")),
                "Remove both ways",
                None,
                Look::Destructive,
                24.0,
                14.0,
                None,
                off,
                None,
                move |tab: &mut RemoteTab, _window, cx| {
                    tab.remove_server_link(remove_machine.clone(), remove_id.clone(), cx);
                },
                cx,
            ))
            .child(compact_button(
                &t.p,
                SharedString::from(format!("remote-server-link-{id}-cancel")),
                "Cancel",
                None,
                Look::Filled,
                24.0,
                14.0,
                Some(t.muted),
                false,
                None,
                move |tab: &mut RemoteTab, _window, cx| {
                    if let Some(view) = tab.server_links.get_mut(&key(confirm_machine.as_deref())) {
                        view.confirming = None;
                    }
                    cx.notify();
                },
                cx,
            ))
            .into_any_element()
    } else {
        compact_button(
            &t.p,
            SharedString::from(format!("remote-server-link-{id}-remove")),
            "Remove",
            None,
            Look::Filled,
            24.0,
            14.0,
            Some(t.muted),
            off,
            None,
            move |tab: &mut RemoteTab, _window, cx| {
                if let Some(view) = tab.server_links.get_mut(&key(machine.as_deref())) {
                    view.confirming = Some(confirm_id.clone());
                }
                tab.computer_menu = None;
                cx.notify();
            },
            cx,
        )
    };
    let row = h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap(px(8.))
        .px(px(4.))
        .py(px(4.))
        .child(main);
    if confirming || !settled {
        return row.child(actions).into_any_element();
    }
    let mut body = v_flex()
        .w_full()
        .child(row.child(super::computer_menu::trigger(t, menu_id.clone(), off, cx)));
    if !off.locked() && menu == Some(menu_id.as_str()) {
        body = body.child(super::computer_menu::actions(
            t,
            &menu_id,
            on,
            actions,
            move |tab, enabled, cx| {
                tab.set_server_link_access(toggle_machine.clone(), toggle_id.clone(), enabled, cx);
            },
            cx,
        ));
    }
    body.into_any_element()
}

#[cfg(test)]
mod agent_menu_tests {
    use super::*;

    #[test]
    fn links_are_remembered_only_while_none_waits_with_its_code() {
        let linked = json!({"serverId":"a","state":"linked","agentAccess":true});
        let rows = read_rows(&json!({ "links": [linked] }));
        assert_eq!(rows_to_keep(&rows).unwrap()[0].server_id, "a");
        for code in [
            json!({"pin":"1234"}),
            json!({"words":["red","tree"]}),
            json!({}),
        ] {
            let mut waits = json!({"serverId":"b","state":"pairing"});
            waits
                .as_object_mut()
                .unwrap()
                .extend(code.as_object().unwrap().clone());
            let rows = read_rows(&json!({ "links": [linked, waits] }));
            assert!(rows_to_keep(&rows).is_none());
        }
    }

    #[test]
    fn off_is_visible_without_opening_the_menu_and_pending_keeps_approval_details() {
        let rows = read_rows(&json!({"links":[
            {"serverId":"a","state":"linked","agentAccess":false},
            {"serverId":"b","state":"pairing","pin":"1234","agentAccess":false},
            {"serverId":"c","state":"linked","agentAccess":true,"incoming":true,"outgoing":true}
        ]}));
        assert_eq!(row_detail(&rows[0]), "Agents off");
        // The PIN is in the boxes under this line.
        assert!(row_detail(&rows[1]).ends_with("if it shows this PIN."));
        assert_eq!(rows[1].pin.as_deref(), Some("1234"));
        assert!(row_detail(&rows[2]).contains("Linked both ways"));
    }
}
