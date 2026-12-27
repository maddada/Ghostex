//! Remote machines: the compact tile grid (remote-machine-grid.tsx (deleted 2026-10-01)) and the Add a machine / edit
//! dialog with its fields (remote-machine-dialog.tsx (deleted 2026-10-01), remote-machine-fields.tsx (deleted 2026-10-01)).
//!
//! CDXC:RemotePairing 2026-09-03 DECISION:
//! User: "simplify the machines area here like we simplified it in the mobile app exactly. It has too much info here. No need to show all available machines and a card for creating a new machine. just make it show 4 compact cards with ability to hide a machine from sidebar (disable toggle). and when i click on one of the machines then show that machine's details as a pop up in settings so i can edit it. First compact card needs to be 'Add a machine'".
//! The grid mirrors the mobile MachineCard: icon tile, name, one `user@host` (or "Easy Connect") line, and a Show-in-sidebar switch where the phone has its chevron. The switch is a sibling of the tile's button, so flipping it never opens the editor; a hidden machine renders dimmed. Every saved machine is listed.
//!
//! CDXC:RemotePairing 2026-09-03 DECISION:
//! User: clicking a machine card shows "that machine's details as a pop up in settings so i can edit it", with "a dark overlay on the settings main area and sidebar (fully)" that closes the pop-up when clicked.
//! The dialog owns the draft while open and writes Settings.remoteMachines only on Save. Passwords keep their one-shot keychain path: the save icon posts immediately, and Save flushes a password still sitting in the field (CDXC:RemoteMachines 2026-06-09: the settings JSON never retains the secret).
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    ButtonSize, ButtonVariant, full_value_tooltip, icon, is_long_value, settings_button_sized,
    settings_dialog_surface, settings_icon, settings_icon_button, settings_section_heading,
    short_version, tooltip_text,
};
use super::RemoteTab;
use super::model::*;
use super::ssh_form::{
    DraftField, SshFormInputs, apply_field, put_back_clipped, save_check, words,
};
use super::style::*;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, Entity, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div, px,
};
use gpui_component::input::InputState;
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};

/// The open Add a machine / edit dialog (`RemoteMachineDialogContent`).
pub(crate) struct MachineDialog {
    /// The saved machine being edited; `None` for Add a machine.
    machine_id: Option<String>,
    machine_name: String,
    draft: MachineDraft,
    advanced_open: bool,
    focus: FocusHandle,
    inputs: SshFormInputs,
    /// Pairing this computer with the one behind the code (pairing v2, GitHub #495).
    pairing: Option<ComputerPairing>,
    /// Asks where that pairing stands every `COMPUTER_PAIRING_POLL`; dropped with the dialog.
    pairing_poll: Option<gpui::Task<()>>,
    /// A code was pasted in this dialog; a saved machine's old code (whose secret is long spent)
    /// never pairs again by itself.
    code_edited: bool,
    _subscriptions: Vec<Subscription>,
}

/*
CDXC:RemotePairing 2026-11-08 DECISION:
User (GitHub #495): "Computers connecting through Easy Connect must not need their key added by hand under Advanced: give them the same flow as phones." Adding (or saving) an Easy Connect machine with a code from the other computer's Show QR window first pairs this computer with it through this computer's gxserver (`/api/pairComputer`, server/src/remote_access/computer_pairing.rs): the dialog shows three words, the other computer shows the same three under Paired devices, and once the owner approves there with Touch ID, Windows Hello or the system password this computer's Easy Connect key is on its allow-list and the machine is saved. A code without its secret (an older Copy code) saves as before, for a computer whose key is already listed.
*/
#[derive(Clone, Debug, PartialEq)]
enum ComputerPairing {
    Starting,
    Waiting {
        pending_id: String,
        pin: Option<String>,
        words: Vec<String>,
        computer: String,
    },
    Failed(String),
}

const COMPUTER_PAIRING_POLL: std::time::Duration = std::time::Duration::from_millis(1500);
/// `/api/pairComputer` opens a tunnel and waits for the other computer's answer.
const COMPUTER_PAIRING_START_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);
/// Approving can wait on the other computer's Windows administrator prompt.
const COMPUTER_PAIRING_STATUS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(190);

impl RemoteTab {
    /// Opens the dialog on `machine` (edit) or empty (Add a machine), replacing a dialog the last
    /// visit left open.
    pub(super) fn open_machine_dialog(
        &mut self,
        machine: Option<&Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page = self.page;
        self.store
            .update(cx, |store, _| store.open_forms_mut().discard(page));
        self.kept_machine_form = None;
        let draft = match machine {
            Some(machine) => machine_draft_from_settings(machine),
            None => create_remote_machine_draft(),
        };
        self.show_machine_dialog(machine, draft, false, window, cx);
    }

    /// The dialog the last visit left open (`open_machine_form`), on its draft; an edited
    /// machine that was removed since is not reopened.
    pub(super) fn restore_machine_dialog(
        &mut self,
        form: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let machine = match form.get("machineId").and_then(Value::as_str) {
            Some(id) => {
                let Some(machine) = self
                    .remote_machines(cx)
                    .into_iter()
                    .find(|machine| machine.get("id").and_then(Value::as_str) == Some(id))
                else {
                    return;
                };
                Some(machine)
            }
            None => None,
        };
        let base = match &machine {
            Some(machine) => machine_draft_from_settings(machine),
            None => create_remote_machine_draft(),
        };
        let draft = machine_draft_from_form(form.get("draft").unwrap_or(&Value::Null), base);
        let advanced_open = form.get("advancedOpen").and_then(Value::as_bool) == Some(true);
        self.show_machine_dialog(machine.as_ref(), draft, advanced_open, window, cx);
    }

    /// The open dialog and its draft, without the password (CDXC:Settings 2026-10-16 in
    /// settings_modal/restore.rs).
    pub(super) fn open_machine_form(&self) -> Option<Value> {
        let dialog = self.machine_dialog.as_ref()?;
        Some(json!({
            "kind": "machine",
            "machineId": dialog.machine_id,
            "advancedOpen": dialog.advanced_open,
            "draft": machine_draft_to_form(&dialog.draft),
        }))
    }

    fn show_machine_dialog(
        &mut self,
        machine: Option<&Value>,
        draft: MachineDraft,
        advanced_open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (inputs, subscriptions) = SshFormInputs::new(
            &draft,
            window,
            cx,
            |tab: &mut Self, field, text, input, window, cx| {
                tab.dialog_field_changed(field, text, input, window, cx);
            },
        );
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        self.machine_dialog = Some(MachineDialog {
            machine_id: machine.and_then(|machine| {
                machine
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            }),
            machine_name: machine
                .and_then(|machine| machine.get("name").and_then(Value::as_str))
                .unwrap_or_default()
                .to_string(),
            draft,
            advanced_open,
            focus,
            inputs,
            pairing: None,
            pairing_poll: None,
            code_edited: false,
            _subscriptions: subscriptions,
        });
        // Its Paired computers (server_links.rs), asked through its tunnel.
        if let Some(machine_id) = machine
            .and_then(|machine| machine.get("id").and_then(Value::as_str))
            .map(str::to_string)
        {
            self.refresh_server_links(Some(machine_id), cx);
        }
        cx.notify();
    }

    fn close_machine_dialog(&mut self, cx: &mut Context<Self>) {
        // A computer still waiting for approval stops waiting (its request lapses there).
        if let Some(Some(ComputerPairing::Waiting { pending_id, .. })) = self
            .machine_dialog
            .as_ref()
            .map(|dialog| dialog.pairing.clone())
        {
            self.rpc(
                "/api/cancelComputerPairing",
                json!({ "pendingId": pending_id }),
                super::RPC_TIMEOUT,
                cx,
                |_, _, _| {},
            );
        }
        self.machine_dialog = None;
        cx.notify();
    }

    /// Starts pairing this computer with the one in the dialog's code (CDXC:RemotePairing
    /// 2026-11-08 above), saving the machine once that computer's owner approves.
    fn start_computer_pairing(&mut self, params: Value, cx: &mut Context<Self>) {
        let Some(dialog) = self.machine_dialog.as_mut() else {
            return;
        };
        dialog.pairing = Some(ComputerPairing::Starting);
        cx.notify();
        self.rpc(
            "/api/pairComputer",
            params,
            COMPUTER_PAIRING_START_TIMEOUT,
            cx,
            |this, result, cx| {
                let Some(dialog) = this.machine_dialog.as_mut() else {
                    return;
                };
                if dialog.pairing != Some(ComputerPairing::Starting) {
                    return;
                }
                let pin: Option<String> = result.as_ref().ok().and_then(|value| {
                    value
                        .get("pin")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|pin| !pin.is_empty())
                        .map(str::to_string)
                });
                let words: Vec<String> = result
                    .as_ref()
                    .ok()
                    .and_then(|value| {
                        value.get("words")?.as_array().map(|words| {
                            words
                                .iter()
                                .filter_map(|word| word.as_str().map(str::to_string))
                                .collect()
                        })
                    })
                    .unwrap_or_default();
                let pending_id = result
                    .as_ref()
                    .ok()
                    .and_then(|value| value.get("pendingId")?.as_str().map(str::to_string));
                dialog.pairing = Some(match (result, pending_id) {
                    (Ok(value), Some(pending_id)) if pin.is_some() || !words.is_empty() => {
                        ComputerPairing::Waiting {
                            pending_id,
                            pin,
                            words,
                            computer: value
                                .get("computerName")
                                .and_then(Value::as_str)
                                .unwrap_or("the other computer")
                                .to_string(),
                        }
                    }
                    (Err(error), _) => ComputerPairing::Failed(error),
                    _ => ComputerPairing::Failed(
                        "The other computer sent an unreadable answer.".to_string(),
                    ),
                });
                if matches!(dialog.pairing, Some(ComputerPairing::Waiting { .. })) {
                    dialog.pairing_poll = Some(cx.spawn(async move |this, cx| {
                        loop {
                            cx.background_executor().timer(COMPUTER_PAIRING_POLL).await;
                            let Ok(keep_going) =
                                this.update(cx, |this, cx| this.poll_computer_pairing(cx))
                            else {
                                break;
                            };
                            if !keep_going {
                                break;
                            }
                        }
                    }));
                }
                cx.notify();
            },
        );
    }

    /// One ask; `false` once nothing is waiting any more.
    fn poll_computer_pairing(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(Some(ComputerPairing::Waiting { pending_id, .. })) = self
            .machine_dialog
            .as_ref()
            .map(|dialog| dialog.pairing.clone())
        else {
            return false;
        };
        if self.computer_pairing_in_flight {
            return true;
        }
        self.computer_pairing_in_flight = true;
        let asked = pending_id.clone();
        self.rpc(
            "/api/computerPairingStatus",
            json!({ "pendingId": pending_id }),
            COMPUTER_PAIRING_STATUS_TIMEOUT,
            cx,
            move |this, result, cx| {
                this.computer_pairing_in_flight = false;
                let Some(dialog) = this.machine_dialog.as_mut() else {
                    return;
                };
                let still_this = matches!(
                    &dialog.pairing,
                    Some(ComputerPairing::Waiting { pending_id, .. }) if *pending_id == asked
                );
                if !still_this {
                    return;
                }
                let status = result
                    .as_ref()
                    .ok()
                    .and_then(|value| value.get("status")?.as_str().map(str::to_string));
                match (status.as_deref(), result) {
                    (Some("pending"), _) => {}
                    (Some("approved"), _) => {
                        dialog.pairing = None;
                        dialog.pairing_poll = None;
                        this.store_dialog_machine(cx);
                    }
                    (Some("denied"), _) => {
                        dialog.pairing = Some(ComputerPairing::Failed(
                            "The other computer denied this machine. Show a new code there and try again.".to_string(),
                        ));
                        dialog.pairing_poll = None;
                    }
                    (_, Err(error)) => {
                        dialog.pairing = Some(ComputerPairing::Failed(error));
                        dialog.pairing_poll = None;
                    }
                    _ => {
                        dialog.pairing = Some(ComputerPairing::Failed(
                            "Nobody approved this computer in time. Show a new code on the other computer and try again.".to_string(),
                        ));
                        dialog.pairing_poll = None;
                    }
                }
                cx.notify();
            },
        );
        true
    }

    /// One field's `onChange`: the draft follows it, clipped to its `maxLength` (and digits only
    /// for the port); a pasted Easy Connect code fills the name, user and port it carries.
    fn dialog_field_changed(
        &mut self,
        field: DraftField,
        text: String,
        input: Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = put_back_clipped(field, &text, &input, window, cx);
        let Some(dialog) = self.machine_dialog.as_mut() else {
            return;
        };
        match field {
            DraftField::Code => {
                dialog.code_edited = true;
                apply_easy_connect_code(&mut dialog.draft, &next);
                // The code brings the name, user and port with it.
                let draft = dialog.draft.clone();
                for (input, value) in [
                    (&dialog.inputs.name, draft.name.clone()),
                    (&dialog.inputs.user, draft.ssh_user.clone()),
                    (&dialog.inputs.port, draft.ssh_port.clone()),
                ] {
                    if input.read(cx).value().as_ref() != value {
                        input.update(cx, |input, cx| input.set_value(value, window, cx));
                    }
                }
            }
            _ => apply_field(&mut dialog.draft, field, next),
        }
        cx.notify();
    }

    /// `setTransport`: switching modes keeps the shared fields and drops only the other mode's
    /// address.
    fn set_dialog_transport(
        &mut self,
        easy_connect: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self.machine_dialog.as_mut() else {
            return;
        };
        dialog.draft.easy_connect = easy_connect;
        let cleared = if easy_connect {
            dialog.draft.ssh_host.clear();
            dialog.draft.ssh_port.clear();
            vec![&dialog.inputs.host, &dialog.inputs.port]
        } else {
            dialog.draft.easy_connect_code.clear();
            dialog.draft.easy_connect_address.clear();
            vec![&dialog.inputs.code]
        };
        for input in cleared {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        cx.notify();
    }

    /// `savePassword`: the one-shot keychain save of the edit dialog's floppy button.
    fn save_dialog_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.machine_dialog.as_mut() else {
            return;
        };
        let Some(machine_id) = dialog.machine_id.clone() else {
            return;
        };
        let password = dialog.draft.ssh_password.clone();
        let was_saved = self
            .remote_machines(cx)
            .iter()
            .find(|machine| machine.get("id").and_then(Value::as_str) == Some(machine_id.as_str()))
            .is_some_and(|machine| {
                machine.get("sshPasswordSaved").and_then(Value::as_bool) == Some(true)
            });
        if password.is_empty() && !was_saved {
            return;
        }
        let Some(dialog) = self.machine_dialog.as_mut() else {
            return;
        };
        dialog.draft.ssh_password.clear();
        dialog.draft.ssh_password_saved = !password.trim().is_empty();
        let saved = dialog.draft.ssh_password_saved;
        let input = dialog.inputs.password.clone();
        input.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.set_placeholder(words::password_placeholder(saved), window, cx);
        });
        self.post(
            json!({ "password": password, "remoteMachineId": machine_id, "type": "saveRemoteMachinePassword" }),
            cx,
        );
        cx.notify();
    }

    /// Save: an Easy Connect code from the other computer's Show QR window pairs first.
    fn save_dialog_machine(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.machine_dialog.as_ref() else {
            return;
        };
        if matches!(
            dialog.pairing,
            Some(ComputerPairing::Starting | ComputerPairing::Waiting { .. })
        ) {
            return;
        }
        if dialog.draft.easy_connect
            && dialog.code_edited
            && let Some(params) = computer_pairing_params(&dialog.draft.easy_connect_code)
        {
            self.start_computer_pairing(params, cx);
            return;
        }
        self.store_dialog_machine(cx);
    }

    /// `saveMachine`: replaces or appends the machine, then sends a password still in the field.
    fn store_dialog_machine(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.machine_dialog.as_ref() else {
            return;
        };
        let Some(mut machine) = normalize_remote_machine_draft(&dialog.draft) else {
            return;
        };
        let password = dialog.draft.ssh_password.clone();
        let id = machine
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let mut machines = self.remote_machines(cx);
        match machines
            .iter()
            .position(|candidate| candidate.get("id").and_then(Value::as_str) == Some(id.as_str()))
        {
            Some(index) => {
                /*
                CDXC:RemoteMachines 2026-11-16 FIX:
                The dialog doesn't edit the computer's icon fields: its picker saves through the
                app (gx_store/computer_icons.rs), which writes them on the saved machine. Its Save
                wrote back the icon the draft held when the dialog opened, so an icon picked in the
                dialog went back to the old one (for m7-arch, the penguin) on Save. The saved
                machine's own icon fields are kept instead.
                */
                keep_independent_settings(&mut machine, &machines[index]);
                machines[index] = machine;
            }
            None => {
                #[cfg(not(ghostex_web))]
                crate::app::native_sidebar::device_checks::mesh_saved::connected_here(&id, cx);
                machines.push(machine)
            }
        }
        self.save_remote_machines(normalize_remote_machines(&Value::Array(machines)), cx);
        if !password.trim().is_empty() {
            self.post(
                json!({ "password": password, "remoteMachineId": id, "type": "saveRemoteMachinePassword" }),
                cx,
            );
        }
        self.close_machine_dialog(cx);
    }

    fn remove_machine(&mut self, machine_id: String, cx: &mut Context<Self>) {
        super::post_store_message(
            &self.store,
            serde_json::json!({"type":"reviewRemoteRemoval","machineId":machine_id}),
            cx,
        );
    }

    /// `setMachineVisible`: the tile switch writes `disabled`.
    fn set_machine_visible(&mut self, machine_id: &str, visible: bool, cx: &mut Context<Self>) {
        let machines: Vec<Value> = self
            .remote_machines(cx)
            .into_iter()
            .map(|mut machine| {
                if machine.get("id").and_then(Value::as_str) == Some(machine_id) {
                    machine["disabled"] = json!(!visible);
                }
                machine
            })
            .collect();
        self.save_remote_machines(normalize_remote_machines(&Value::Array(machines)), cx);
    }
}

/// A dialog draft as remembered between visits: every field but the password, which only ever
/// goes to the keychain.
fn machine_draft_to_form(draft: &MachineDraft) -> Value {
    json!({
        "id": draft.id,
        "name": draft.name,
        "shortName": draft.short_name,
        "easyConnect": draft.easy_connect,
        "easyConnectCode": draft.easy_connect_code,
        "easyConnectAddress": draft.easy_connect_address,
        "sshHost": draft.ssh_host,
        "sshIdentityFile": draft.ssh_identity_file,
        "reuseSshConnection": draft.reuse_ssh_connection,
        "sshPort": draft.ssh_port,
        "sshUser": draft.ssh_user,
        "wslDistribution": draft.wsl_distribution,
        "disabled": draft.disabled,
        "agentAccessOff": draft.agent_access_off,
    })
}

/// `machine_draft_to_form` read back onto `base` (the edited machine's draft, or a new one); a
/// field missing from `form` keeps `base`'s value.
fn machine_draft_from_form(form: &Value, base: MachineDraft) -> MachineDraft {
    let text = |key: &str, fallback: String| {
        form.get(key)
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or(fallback)
    };
    let flag =
        |key: &str, fallback: bool| form.get(key).and_then(Value::as_bool).unwrap_or(fallback);
    MachineDraft {
        id: form
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.trim().is_empty())
            .map_or_else(|| base.id.clone(), str::to_string),
        name: text("name", base.name.clone()),
        short_name: text("shortName", base.short_name.clone()),
        icon: base.icon.clone(),
        easy_connect: flag("easyConnect", base.easy_connect),
        easy_connect_code: text("easyConnectCode", base.easy_connect_code.clone()),
        easy_connect_address: text("easyConnectAddress", base.easy_connect_address.clone()),
        ssh_host: text("sshHost", base.ssh_host.clone()),
        ssh_identity_file: text("sshIdentityFile", base.ssh_identity_file.clone()),
        ssh_password: String::new(),
        ssh_password_saved: base.ssh_password_saved,
        reuse_ssh_connection: flag("reuseSshConnection", base.reuse_ssh_connection),
        ssh_port: text("sshPort", base.ssh_port.clone()),
        ssh_user: text("sshUser", base.ssh_user.clone()),
        wsl_distribution: text("wslDistribution", base.wsl_distribution.clone()),
        disabled: flag("disabled", base.disabled),
        agent_access_off: flag("agentAccessOff", base.agent_access_off),
    }
}

/// The preview's `remote-edit-machine-advanced` state: the open dialog with Advanced expanded.
pub(super) fn preview_open_dialog_advanced(tab: &mut RemoteTab) {
    if let Some(dialog) = tab.machine_dialog.as_mut() {
        dialog.advanced_open = true;
    }
}

/// The preview binary's `remote-add-ec` state: Easy Connect code mode with a code pasted.
pub(super) fn preview_paste_easy_connect_code(
    tab: &mut RemoteTab,
    window: &mut Window,
    cx: &mut Context<RemoteTab>,
) {
    tab.set_dialog_transport(true, window, cx);
    let Some(input) = tab
        .machine_dialog
        .as_ref()
        .map(|dialog| dialog.inputs.code.clone())
    else {
        return;
    };
    let code = json!({
        "v": 1,
        "address": "tc1q8v3k2m9x7p4r6t8w1y5z2a4c6e8g0j3l5n7q9s1u3w5y7a9c1e3g5i7k9m1o3q5s7u9w1y3",
        "name": "Studio",
        "user": "madda",
        "port": 58744,
        "sshPort": 22,
    });
    let payload = {
        use base64::Engine as _;
        format!(
            "ghostex-ec1:{}",
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(serde_json::to_string(&code).unwrap_or_default())
        )
    };
    input.update(cx, |input, cx| input.set_value(payload.clone(), window, cx));
    tab.dialog_field_changed(DraftField::Code, payload, input, window, cx);
}

/// "Computers this machine connects to": its head with how many are connected, and the tiles with
/// Add a computer last. This computer's own icon is behind the page's This computer row.
pub(super) fn machines_section(
    tab: &mut RemoteTab,
    t: &RemoteTokens,
    window: &Window,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    // The Remote pane shares the viewport with the sidebar. Leave room for the
    // name, status, update, removal and visibility controls on every saved tile.
    let per_row = if window.viewport_size().width < px(1320.) {
        1
    } else {
        2
    };
    let machines = tab.remote_machines(cx);
    // An edited machine that went away closes its dialog.
    if let Some(dialog) = tab.machine_dialog.as_ref()
        && let Some(id) = dialog.machine_id.as_deref()
        && !machines
            .iter()
            .any(|machine| machine.get("id").and_then(Value::as_str) == Some(id))
    {
        tab.machine_dialog = None;
    }
    let mut tiles: Vec<AnyElement> = machines
        .iter()
        .map(|machine| machine_tile(tab, t, machine, cx))
        .collect();
    tiles.push(add_tile(t, cx));
    let mut rows = Vec::new();
    let mut tiles = tiles.into_iter().peekable();
    while tiles.peek().is_some() {
        let mut row = h_flex().w_full().gap(px(8.0)).items_stretch();
        let mut count = 0;
        for tile in tiles.by_ref().take(per_row) {
            row = row.child(
                div()
                    .flex_1()
                    .flex_basis(px(0.0))
                    .min_w_0()
                    .flex()
                    .child(tile),
            );
            count += 1;
        }
        for _ in count..per_row {
            row = row.child(div().flex_1().flex_basis(px(0.0)).min_w_0());
        }
        rows.push(row);
    }
    let (connected, saved) = tab.connected_machine_count(cx);
    let line = if saved == 0 {
        "None yet. Add one over SSH or with its code.".to_string()
    } else {
        format!("{connected} of {saved} connected")
    };
    // The cards are the user's pick (CDXC:RemotePairing 2026-09-03 above); no frame around them.
    v_flex()
        .id("remote-machines")
        .w_full()
        .min_w_0()
        .gap(px(12.0))
        .child(settings_section_heading(
            &t.p,
            "Computers this machine connects to",
            Some(line.into()),
            None,
        ))
        .child(v_flex().w_full().min_w_0().gap(px(8.0)).children(rows))
        .into_any_element()
}

/// The 32px tile a machine tile's icon sits in.
pub(super) fn tile_frame(t: &RemoteTokens) -> gpui::Div {
    div()
        .flex_shrink_0()
        .size(px(32.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.0))
        .border_1()
        .border_color(hsla(t.edge(0.76)))
        .bg(hsla(t.card(0.58)))
}

/// The 32px icon tile of a machine tile.
pub(super) fn tile_icon(t: &RemoteTokens, path: &'static str) -> AnyElement {
    tile_frame(t)
        .child(settings_icon(
            path,
            18.0,
            css_mix(t.muted, 0.70, t.foreground),
        ))
        .into_any_element()
}

fn tile_text(t: &RemoteTokens, title: String, detail_text: String) -> AnyElement {
    tile_text_with_dot(t, title, detail_text, false)
}

/// [`tile_text`] whose one line leads with a red dot: a failing machine's short status.
fn tile_text_with_dot(
    t: &RemoteTokens,
    title: String,
    detail_text: String,
    dot: bool,
) -> AnyElement {
    v_flex()
        .flex_1()
        .min_w_0()
        .gap(px(2.0))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(14.0))
                .line_height(px(20.0))
                .text_color(hsla(t.foreground))
                .child(title),
        )
        .child(
            h_flex()
                .min_w_0()
                .gap(px(6.0))
                .items_center()
                .when(dot, |line| line.child(status_dot(t)))
                .child(detail(t, detail_text, false)),
        )
        .into_any_element()
}

/// The 7px red dot of a failing machine, in its tile and at the head of its status panel.
fn status_dot(t: &RemoteTokens) -> AnyElement {
    div()
        .flex_shrink_0()
        .size(px(7.0))
        .rounded_full()
        .bg(hsla(t.p.destructive))
        .into_any_element()
}

fn add_tile(t: &RemoteTokens, cx: &mut Context<RemoteTab>) -> AnyElement {
    let hover = t.card(0.58);
    h_flex()
        .id("remote-add-machine-tile")
        .w_full()
        .min_w_0()
        .min_h(px(60.0))
        .px(px(12.0))
        .py(px(10.0))
        .gap(px(8.0))
        .items_center()
        .rounded(px(MODAL_RADIUS_SECTION))
        .border_1()
        .border_dashed()
        .border_color(hsla(t.edge(0.92)))
        .bg(hsla(t.card(0.38)))
        .cursor_pointer()
        .hover(move |this| this.bg(hsla(hover)))
        // Add a computer opens the Connect a computer window, SSH details one link away in it
        // (CDXC:RemotePairing 2026-11-14 in connect_device_modal/computer_way.rs).
        .on_click(cx.listener(|tab, _: &ClickEvent, _window, cx| {
            tab.open_connect_device("computer", cx);
        }))
        .child(tile_icon(t, icon::PLUS))
        .child(tile_text(
            t,
            "Add a computer".to_string(),
            "With a code or SSH details".to_string(),
        ))
        .into_any_element()
}

fn machine_tile(
    tab: &RemoteTab,
    t: &RemoteTokens,
    machine: &Value,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let id = machine
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let name = machine
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let visible = machine.get("disabled").and_then(Value::as_bool) != Some(true);
    let status = machine_tile_status(
        tab.connect_states.get(&id).map(String::as_str),
        tab.this_computer.contains(&id),
    );
    let hover = t.card(0.58);
    let open_machine = machine.clone();
    let switch_id = id.clone();
    let forget = id.clone();
    let menu = format!("saved-{id}");
    let editable = !tab.this_computer.contains(&id) && id != ghostex_gx_core::LOCAL_MACHINE_ID;
    let on = machine.get("agentAccess").and_then(Value::as_bool) != Some(false);
    let row = h_flex()
        .id(SharedString::from(format!("remote-machine-tile-{id}")))
        .w_full()
        .min_w_0()
        .min_h(px(60.0))
        .pr(px(10.0))
        .gap(px(8.0))
        .items_center()
        .rounded(px(MODAL_RADIUS_SECTION))
        .border_1()
        .border_color(hsla(t.edge(0.92)))
        .bg(hsla(t.card(0.38)))
        .hover(move |this| this.bg(hsla(hover)))
        .child(
            h_flex()
                .id(SharedString::from(format!("remote-machine-open-{id}")))
                .flex_1()
                .min_w_0()
                .pl(px(12.0))
                .py(px(10.0))
                .gap(px(10.0))
                .items_center()
                .cursor_pointer()
                .when(!visible, |this| this.opacity(0.55))
                .on_click(cx.listener(move |tab, _: &ClickEvent, window, cx| {
                    tab.open_machine_dialog(Some(&open_machine), window, cx);
                }))
                // Its icon and letters as last read on that computer, else its system's logo
                // (gx-core computer_icons.rs).
                .child(tile_frame(t).child(tab.computer_glyph(&id, cx).element(
                    18.0,
                    1.0,
                    hsla(css_mix(t.muted, 0.70, t.foreground)),
                )))
                .child(tile_text_with_dot(
                    t,
                    if editable && !on {
                        format!("{name} · Agents off")
                    } else {
                        name
                    },
                    // A failing machine's short status, or that it is this computer, comes first;
                    // then a connected machine's Ghostex version (and its update) stands in for
                    // the SSH target. The reason is in the machine's sheet, never in the tile.
                    // Broadcast mode masks the SSH target (its host and user are registered values).
                    crate::app::screenshot_mode::masked_string(
                        status
                            .as_ref()
                            .map(|status| status.text.to_string())
                            .or_else(|| super::app_update::tile_update_line(tab, &id))
                            .unwrap_or_else(|| format_remote_machine_ssh_target(machine)),
                    ),
                    status.as_ref().is_some_and(|status| status.failed),
                )),
        )
        .children(super::app_update::tile_update_button(tab, t, &id, cx))
        .when(editable, |tile| {
            tile.child(super::computer_menu::trigger(t, menu.clone(), false, cx))
        })
        .child(
            div()
                .id(SharedString::from(format!("remote-machine-switch-{id}")))
                .flex_shrink_0()
                .cursor_pointer()
                .on_click(cx.listener(move |tab, _: &ClickEvent, _window, cx| {
                    cx.stop_propagation();
                    tab.set_machine_visible(&switch_id, !visible, cx);
                }))
                .child(small_switch(&t.p, visible)),
        )
        .into_any_element();
    if !editable || tab.computer_menu.as_ref() != Some(&menu) {
        return row;
    }
    let remove = settings_button_sized(
        &t.p,
        SharedString::from(format!("remote-remove-{id}")),
        "Remove",
        Some(icon::TRASH),
        ButtonVariant::Outline,
        ButtonSize::Sm,
        false,
        None,
        move |tab: &mut RemoteTab, _, cx| {
            tab.computer_menu = None;
            tab.remove_machine(forget.clone(), cx);
        },
        cx,
    );
    v_flex()
        .w_full()
        .min_w_0()
        .child(row)
        .child(super::computer_menu::actions(
            t,
            &menu,
            on,
            remove,
            move |tab, enabled, cx| {
                let mut machines = tab.remote_machines(cx);
                if let Some(machine) = machines
                    .iter_mut()
                    .find(|m| m["id"].as_str() == Some(id.as_str()))
                {
                    machine["agentAccess"] = json!(enabled);
                    tab.save_remote_machines(
                        normalize_remote_machines(&Value::Array(machines)),
                        cx,
                    );
                }
            },
            cx,
        ))
        .into_any_element()
}

// ---- the dialog ------------------------------------------------------------------------------------

pub(super) use dialog_view::machine_dialog;

mod dialog_view;

/// The first thing in a failing machine's sheet: what failed, why in a sentence, and the fixes.
///
/// CDXC:RemoteMachines 2026-11-08 DECISION: User (Q2018, Q2019 on the remote tile page): a
/// machine's failure and its fix live at the top of the machine's own sheet, not in its tile. The
/// panel has the state's title with the tile's red dot, the reason the app sent (or the state's
/// own words), and Reconnect, Reinstall on <machine> (only for a gxserver package Ghostex installed
/// there: the connect then replaces it even at the same build) and Copy details, which copies the
/// state and the full reason for a bug report.
fn machine_status_panel(
    tab: &RemoteTab,
    t: &RemoteTokens,
    colors: &DialogColors,
    machine_id: &str,
    machine_name: &str,
    cx: &mut Context<RemoteTab>,
) -> Option<AnyElement> {
    let state = tab
        .connect_states
        .get(machine_id)
        .map(String::as_str)
        .filter(|state| ghostex_gx_core::machine_state_is_failure(state))?;
    if tab.this_computer.contains(machine_id) {
        return None;
    }
    let (title, default_reason) = ghostex_gx_core::machine_state_copy(state);
    let reason = tab
        .status_messages
        .get(machine_id)
        .map(|message| message.trim().to_string())
        .filter(|message| !message.is_empty())
        .or_else(|| default_reason.map(str::to_string));
    let managed = tab
        .installs
        .get(machine_id)
        .is_some_and(|install| install.installed && install.managed);
    let details = format!(
        "{machine_name}: {title} ({state})\n{}",
        reason.clone().unwrap_or_default()
    );
    let p = t.p.nested_dialog();
    let copy_id = SharedString::from(format!("remote-machine-status-copy-{machine_id}"));
    let copied = tab.copied.contains(&copy_id);
    let reconnect_id = machine_id.to_string();
    let reinstall_id = machine_id.to_string();
    // The connect stopped because no SSH connection to reuse was open: Run in terminal types the
    // `ssh` sign-in the reason names into a Main Hub terminal here (`sshSignIn`).
    let sign_in = crate::app::helpers::gpui_remote_ssh_sign_in_needed(machine_id)
        .then(|| machine_id.to_string());
    let mut actions = h_flex()
        .w_full()
        .flex_wrap()
        .gap(px(6.0))
        .pl(px(15.0))
        .pt(px(4.0))
        .child(settings_button_sized(
            &p,
            "remote-machine-status-reconnect",
            "Reconnect",
            Some(ICON_REFRESH),
            ButtonVariant::Default,
            ButtonSize::Sm,
            false,
            None,
            move |tab: &mut RemoteTab, _window, cx| {
                tab.post(
                    json!({ "remoteMachineId": reconnect_id, "type": "reconnectRemoteMachine" }),
                    cx,
                );
            },
            cx,
        ));
    if let Some(sign_in_id) = sign_in {
        actions = actions.child(settings_button_sized(
            &p,
            "remote-machine-status-run-in-terminal",
            "Run in terminal",
            None,
            ButtonVariant::Default,
            ButtonSize::Sm,
            false,
            None,
            move |tab: &mut RemoteTab, _window, cx| {
                tab.post(
                    json!({
                        "type": "openShownCommandTerminal",
                        "commandId": "sshSignIn",
                        "args": { "machineId": sign_in_id },
                    }),
                    cx,
                );
            },
            cx,
        ));
    }
    if managed {
        actions = actions.child(settings_button_sized(
            &p,
            "remote-machine-status-reinstall",
            format!("Reinstall on {machine_name}"),
            Some(icon::DOWNLOAD),
            ButtonVariant::Secondary,
            ButtonSize::Sm,
            false,
            None,
            move |tab: &mut RemoteTab, _window, cx| {
                tab.post(
                    json!({
                        "reinstall": true,
                        "remoteMachineId": reinstall_id,
                        "type": "reconnectRemoteMachine",
                    }),
                    cx,
                );
            },
            cx,
        ));
    }
    actions = actions.child(settings_button_sized(
        &p,
        copy_id.clone(),
        if copied { "Copied" } else { "Copy details" },
        Some(ICON_COPY),
        ButtonVariant::Secondary,
        ButtonSize::Sm,
        false,
        None,
        move |tab: &mut RemoteTab, _window, cx| tab.copy(copy_id.clone(), details.clone(), cx),
        cx,
    ));
    Some(
        v_flex()
            .id("remote-machine-status-panel")
            .w_full()
            .gap(px(2.0))
            .p(px(12.0))
            .rounded(px(MODAL_RADIUS_CONTROL))
            .border_1()
            .border_color(hsla(colors.border))
            .child(
                h_flex()
                    .gap(px(8.0))
                    .items_center()
                    .child(status_dot(t))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .line_height(px(20.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(colors.foreground))
                            .child(title),
                    ),
            )
            .children(reason.map(|reason| {
                div()
                    .pl(px(15.0))
                    .text_size(px(13.0))
                    .line_height(px(19.0))
                    .text_color(hsla(colors.muted))
                    .child(reason)
            }))
            .child(actions)
            .into_any_element(),
    )
}

fn dialog_machine_id(tab: &RemoteTab) -> Option<String> {
    tab.machine_dialog
        .as_ref()
        .and_then(|dialog| dialog.machine_id.clone())
}

/// The dialog's pairing line: the code to compare, or why pairing stopped.
fn computer_pairing_panel(t: &RemoteTokens, pairing: &ComputerPairing) -> AnyElement {
    let frame = v_flex()
        .w_full()
        .gap(px(4.0))
        .p(px(12.0))
        .rounded(px(MODAL_RADIUS_CONTROL))
        .border_1()
        .border_color(hsla(t.edge(0.70)));
    match pairing {
        ComputerPairing::Starting => frame
            .child(detail(
                t,
                "Asking the other computer to let this machine in…",
                true,
            ))
            .into_any_element(),
        ComputerPairing::Waiting {
            pin,
            words,
            computer,
            ..
        } => {
            let has_pin = pin.as_deref().is_some_and(|pin| !pin.trim().is_empty());
            frame
                .items_center()
                .gap(px(8.0))
                .child(detail(
                    t,
                    if has_pin {
                        format!("Approve this computer on {computer}. Check it shows the same PIN:")
                    } else {
                        format!(
                            "Approve this computer on {computer}. Check it shows the same words:"
                        )
                    },
                    true,
                ))
                .child(pairing_code_boxes(
                    &t.p.modal,
                    pin.as_deref(),
                    words,
                    CodeSize::Row,
                ))
                .child(detail(
                    t,
                    if has_pin {
                        "Click Approve there only if it shows this PIN.".to_string()
                    } else {
                        format!(
                            "{} {}",
                            ghostex_i18n::tr("Click Approve there only if it shows these words."),
                            older_there(computer)
                        )
                    },
                    true,
                ))
                .into_any_element()
        }
        ComputerPairing::Failed(message) => frame
            .child(
                div()
                    .text_color(hsla(t.p.destructive))
                    .child(message.clone()),
            )
            .into_any_element(),
    }
}

// The tile menu and icon picker save independently of an open Edit draft.
fn keep_independent_settings(machine: &mut Value, saved: &Value) {
    if let Some(fields) = machine.as_object_mut() {
        for key in [
            "icon",
            "iconKeptHere",
            "logo",
            "computerShortName",
            "computerLetters",
            "computerServerId",
            "lettersKeptHere",
            "agentAccess",
        ] {
            match saved.get(key) {
                Some(value) => {
                    fields.insert(key.to_string(), value.clone());
                }
                None => {
                    fields.remove(key);
                }
            }
        }
    }
}

#[cfg(test)]
mod agent_menu_tests {
    use super::*;

    #[test]
    fn editing_a_name_never_undoes_the_latest_menu_choice() {
        for (saved, stale) in [
            (json!({"agentAccess": false}), json!(true)),
            (json!({}), json!(false)),
        ] {
            let mut draft = json!({"name":"Renamed", "agentAccess":stale});
            keep_independent_settings(&mut draft, &saved);
            assert_eq!(draft.get("agentAccess"), saved.get("agentAccess"));
            assert_eq!(draft["name"], "Renamed");
        }
    }
}
