//! The computers Settings can change: this one first, then the saved remote computers. The list
//! itself stands in the page's title (../computer_title.rs); picking one makes the pages read and
//! install through that machine's gxserver (`store_machine_gxserver_rpc`).
//!
//! CDXC:RemoteMachines 2026-11-10 DECISION:
//! User (Q2108, then Q2112 "Yes, connected only everywhere"): "for machine picker, please don't show disconneted machines. just show text at the bottom saying 'Only connected shown'", later worded "Only connected machines shown". The list shows only connected machines (and the picked one while it is away: CDXC:Settings 2026-12-28 in computer_title.rs). Since 2026-12-18 (issue #1814) the words say "computer", never "machine". A connected machine that can't do a page's work (an older Ghostex, no agent there) is still listed, and the page says why.
//!
//! CDXC:RemoteMachines 2026-10-26 DECISION:
//! User: "we need to show a dropdown at the top on agents page showing all the machines in settings and allowing us to update different remote machines. also same for integrations page (all should go through gxserver on that remote machine basically)". One pick serves every page and lasts until Settings closes; it shows only once a remote machine is saved. Since 2026-12-28 it stands in the title (computer_title.rs).
//! SEE-ALSO: apps/desktop/src/app/remote_conn/settings_rpc.rs, server/src/machine_integrations.rs, fields/computer_dropdown.rs.
use super::super::fields::ComputerOption;
use super::super::store::{SettingsStore, post_store_message};
use crate::app::gx_chat::session_directory::machine_icon;
use gpui::Entity;
use serde_json::{Value, json};

/// The select's value for this computer (also the key of its hidden Developer Mode notice,
/// windows_link_notice.rs).
pub(crate) const THIS_COMPUTER: &str = "this-computer";

/// One entry of the picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MachineChoice {
    /// `None` is this computer.
    pub(crate) machine_id: Option<String>,
    pub(crate) name: String,
    /// Why it can't be picked (not connected, turned off), shown after its name.
    pub(crate) unavailable: Option<String>,
}

impl MachineChoice {
    /// The choice as the computer dropdown lists it; this computer's id is [`THIS_COMPUTER`].
    pub(crate) fn option(&self) -> ComputerOption {
        let machine = self.machine_id.as_deref();
        ComputerOption {
            id: machine.unwrap_or(THIS_COMPUTER).to_string(),
            name: self.name.clone(),
            icon: Some(machine_icon(
                machine.unwrap_or(ghostex_gx_core::LOCAL_MACHINE_ID),
            )),
            this_computer: machine.is_none(),
            unavailable: self.unavailable.clone(),
        }
    }
}

/// The words for a machine that is not connected, from its wire state (`remoteMachineConnectStates`).
fn unavailable_reason(disabled: bool, state: Option<&str>) -> Option<String> {
    if disabled {
        return Some("Turned off".to_string());
    }
    match state {
        Some("connected") => None,
        Some("connecting" | "downloadingRemoteServerPackage") => Some("Connecting…".to_string()),
        Some("installApprovalRequired") => Some("Needs setup in Settings > Devices".to_string()),
        Some(
            "authFailed"
            | "sshFailed"
            | "tunnelFailed"
            | "tokenUnavailable"
            | "keychainFailed"
            | "installFailed"
            | "invalid"
            | "presentationSubscribeFailed"
            | "presentationStreamFailed",
        ) => Some("Can't connect".to_string()),
        Some("unsupported" | "unsupportedRemotePlatform") => Some("Not supported".to_string()),
        _ => Some("Not connected".to_string()),
    }
}

/// This computer, then each saved machine in its saved order.
pub(crate) fn machine_choices(machines: &Value, states: Option<&Value>) -> Vec<MachineChoice> {
    let mut choices = vec![MachineChoice {
        machine_id: None,
        name: crate::host_name::local_computer_name(),
        unavailable: None,
    }];
    for machine in machines.as_array().into_iter().flatten() {
        let Some(id) = machine
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let name = machine
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .or_else(|| machine.get("sshHost").and_then(Value::as_str))
            .unwrap_or(id)
            .to_string();
        let disabled = machine.get("disabled").and_then(Value::as_bool) == Some(true);
        let state = states
            .and_then(|states| states.get("states"))
            .and_then(|states| states.get(id))
            .and_then(Value::as_str);
        choices.push(MachineChoice {
            machine_id: Some(id.to_string()),
            name,
            unavailable: unavailable_reason(disabled, state),
        });
    }
    choices
}

pub(crate) fn store_choices(store: &SettingsStore) -> Vec<MachineChoice> {
    machine_choices(
        &store.value("remoteMachines"),
        store.host_payload("remoteMachineConnectStates"),
    )
}

/// The machine the page shows, as a choice: `None` for this computer. One that is not connected
/// stays the page's (computer_title.rs locks it meanwhile).
pub(crate) fn picked_machine_choice(
    store: &Entity<SettingsStore>,
    cx: &gpui::App,
) -> Option<MachineChoice> {
    let store = store.read(cx);
    let picked = store.picked_machine()?;
    store_choices(store)
        .into_iter()
        .find(|choice| choice.machine_id.as_deref() == Some(picked))
}

/// A saved machine's name and whether it can be reached, without dropping a pick (Settings ›
/// Accounts keeps a machine it was opened on and says it can't be reached, Q2781): `reachable` is
/// `None` until the states are known.
pub(crate) fn machine_status(
    store: &SettingsStore,
    machine_id: &str,
) -> Option<(String, Option<bool>)> {
    let known = states_known(store);
    store_choices(store)
        .into_iter()
        .find(|choice| choice.machine_id.as_deref() == Some(machine_id))
        .map(|choice| (choice.name, known.then_some(choice.unavailable.is_none())))
}

/// Asks the app for the machines' connection states (the page just opened).
pub(crate) fn request_machine_states(store: &Entity<SettingsStore>, cx: &mut gpui::App) {
    let has_machines = store_choices(store.read(cx)).len() > 1;
    if has_machines {
        post_store_message(
            store,
            json!({ "type": "requestRemoteMachineConnectStates" }),
            cx,
        );
    }
}

/// The computers' connection states have arrived; before, every computer reads as not connected.
pub(crate) fn states_known(store: &SettingsStore) -> bool {
    store.host_payload("remoteMachineConnectStates").is_some()
}

/// The name of the computer the page changes, for a question or button that can't be taken back
/// ("Remove Work from Studio?"); `None` with one computer only.
pub(crate) fn changed_computer(store: &SettingsStore) -> Option<String> {
    let choices = store_choices(store);
    if choices.len() < 2 {
        return None;
    }
    let picked = store.picked_machine();
    choices
        .into_iter()
        .find(|choice| choice.machine_id.as_deref() == picked)
        .map(|choice| choice.name)
}

/// This computer's name on a page that changes only this one; `None` with one computer only.
pub(crate) fn this_computer_among_others(store: &SettingsStore) -> Option<String> {
    (store_choices(store).len() > 1).then(crate::host_name::local_computer_name)
}

/// `question` with where it happens before its question mark: "Remove Hex?" becomes "Remove Hex
/// from Studio?". A translated one keeps its own order and names the computer after it. `question`
/// is the English text.
pub(crate) fn question_naming(question: &str, word: &str, computer: Option<&str>) -> String {
    match computer {
        Some(computer) if ghostex_i18n::is_translated(question) => {
            format!("{} ({computer})", ghostex_i18n::tr(question))
        }
        Some(computer) => format!("{} {word} {computer}?", question.trim_end_matches('?')),
        None => ghostex_i18n::tr(question).to_string(),
    }
}

/// `label` with where it happens: "Sign out" becomes "Sign out on Studio", or its translation with
/// the computer after it.
pub(crate) fn label_naming(label: &str, word: &str, computer: Option<&str>) -> String {
    match computer {
        Some(computer) if ghostex_i18n::is_translated(label) => {
            format!("{} ({computer})", ghostex_i18n::tr(label))
        }
        Some(computer) => format!("{label} {word} {computer}"),
        None => label.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_computer_comes_first_then_each_machine_with_its_state() {
        let machines = json!([
            { "id": "remote-a", "name": "Kubuntu VM", "sshHost": "10.0.0.2" },
            { "id": "remote-b", "name": "", "sshHost": "10.0.0.3", "disabled": true },
            { "id": "remote-c", "name": "M5" },
            { "name": "no id" },
        ]);
        let states = json!({ "type": "remoteMachineConnectStates", "states": { "remote-a": "connected", "remote-c": "sshFailed" } });
        let choices = machine_choices(&machines, Some(&states));
        let summary: Vec<(Option<&str>, &str, Option<&str>)> = choices
            .iter()
            .map(|choice| {
                (
                    choice.machine_id.as_deref(),
                    choice.name.as_str(),
                    choice.unavailable.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                (None, crate::host_name::local_computer_name().as_str(), None),
                (Some("remote-a"), "Kubuntu VM", None),
                (Some("remote-b"), "10.0.0.3", Some("Turned off")),
                (Some("remote-c"), "M5", Some("Can't connect")),
            ]
        );
    }

    #[test]
    fn a_machine_without_a_known_state_is_not_connected() {
        let choices = machine_choices(&json!([{ "id": "remote-a", "name": "A" }]), None);
        assert_eq!(choices[1].unavailable.as_deref(), Some("Not connected"));
        let choices = machine_choices(
            &json!([{ "id": "remote-a", "name": "A" }]),
            Some(&json!({ "states": { "remote-a": "connecting" } })),
        );
        assert_eq!(choices[1].unavailable.as_deref(), Some("Connecting…"));
    }
}
