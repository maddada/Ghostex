//! Settings > Devices (packages/core-ui/settings-modal/tabs/remote.tsx (deleted 2026-10-01) and its `remote-*` parts).
//!
//! CDXC:RemotePairing 2026-11-10 DECISION:
//! User, on the pairing design page (Q2188, Settings > Devices as a whole: the suggested screen), knowing it undoes the four tabs (2026-10-24, "i don't like scrolling so much") and the Current machine card on top (2026-11-08), both of which answered a page that was too long; this one fits without scrolling. His wording rule with it: "that can reach this machine", not "this one", and the same on the other side: never "this one", always "this machine". The page reads top to bottom: the card "Phones and computers that can reach this machine" (Easy Connect's switch in its head, one line on what that means, Connect a phone and Connect a computer, which open the Connect a phone window, then every waiting and paired device, a waiting one first with its words and Approve, whether Easy Connect is on or off); the card "Computers this machine connects to" (how many are connected, the saved computers' tiles, Add a computer last); then its sections (pages of their own now, all drawn from the shared Settings sections: CDXC:Settings on `style::devices_section`; Easy Connect's switch is the first card there, with its line): This computer (name, short name, SSH access; SSH off also puts a warning line with Turn on in the top card), Tailscale, and Advanced (the Relay picker, ports, allowed keys, the pairing address, the binary, gxserver, raw status). Gone: the tab strip and its status words, the Recommended and Running pills, the hidden code tile with its steps and fine print on Easy Connect, the phone or computer switcher, the "Only paired devices can connect" box (the card's line says it) and the four-step computer guide. This supersedes the 2026-10-24 tabs decisions that were here and the 2026-11-08 Current machine card (current_machine.rs).
//!
//! CDXC:RemotePairing 2026-10-16 DECISION:
//! User: "i want reopening settings to always reopen to the exact same spot i was in before (same scroll pos too and same open modals if possible)", and asked whether the open path card should be remembered too, picked "Remember it too" (supersedes the 2026-09-03 "The open card is plain UI state and is not persisted"). The expanded card (Easy Connect or Tailscale) is saved with the page's open machine dialog (`open_form`, CDXC:Settings 2026-10-16 in settings_modal/restore.rs) and reopens with Settings; an `initialRemoteSection` deep link still picks the card, and a machine dialog that open keeps closed is carried to the next open instead of being forgotten. (Since 2026-12-17 every section is always open, so only the machine dialog is remembered.)
//!
//! One owner (this page) reads everything the Remote page shows from the daemon, so the top card,
//! Tailscale and Advanced render the same snapshot: while Remote is the
//! active page, a fast poll (4s: the Easy Connect status and the pairing code, which rotates after
//! a phone pairs) and a slow one (10s: SSH access, Tailscale and the paired devices, which shell
//! out on the daemon), each guarded so a slow daemon never stacks requests; both stop as soon as
//! the page is left or Settings closes (`use-remote-access.ts` (deleted 2026-10-01)).
/// `/api/pairComputer`'s params for an Easy Connect code pasted from another computer's Show QR
/// sheet; `None` for a code without its one-time secret (the pair-again notice uses it too).
pub(crate) fn easy_connect_pairing_params(code: &str) -> Option<serde_json::Value> {
    model::computer_pairing_params(code)
}

/// `machine` (a `remoteMachines` entry) with `code` as its new Easy Connect code, saved the way
/// the machine dialog saves it; `None` when the code doesn't read.
pub(crate) fn machine_with_easy_connect_code(
    machine: &serde_json::Value,
    code: &str,
) -> Option<serde_json::Value> {
    let mut draft = model::machine_draft_from_settings(machine);
    model::apply_easy_connect_code(&mut draft, code);
    model::normalize_remote_machine_draft(&draft)
}

mod advanced;
#[cfg(not(ghostex_web))]
mod air_phone;
mod app_update;
mod computer_icon;
mod computer_letters;
mod computer_menu;
mod current_machine;
mod easy_connect;
mod machine_dialog_list;
mod machines;
mod model;
mod outside_apps;
mod pair_again;
mod paired_devices;
mod reach;
mod relay;
mod remote_screen;
#[cfg(not(ghostex_web))]
mod remote_screen_keys;
mod remote_screen_mic;
mod server_links;
pub(crate) mod shape;
mod ssh_form;
mod ssh_row;
mod style;
mod tailscale;
mod your_computers;
pub(crate) mod your_devices;

use super::super::fields::{
    FieldStates, QrGrid, SettingsPage, Wait, say_unread, static_note, unread_line,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::rail::{rail_pages, render_no_matches};
use super::super::search::should_show_section;
use super::super::store::{
    SettingsStore, SettingsStoreEvent, post_store_message, store_approve_request,
    store_copy_to_clipboard, store_gxserver_rpc,
};
use gpui::{
    AnyView, App, AppContext as _, Bounds, Context, Entity, FocusHandle, IntoElement,
    ParentElement as _, Pixels, Render, SharedString, Styled as _, Task, Window, div, px,
};
use model::*;
pub(crate) use model::{connect_back_code_params, easy_connect_join_target};
#[cfg(not(ghostex_web))]
pub(crate) use remote_screen::still_needs;
use serde_json::{Value, json};
pub(crate) use ssh_form::{
    DraftField as SshFormField, SshComputerForm, mask_input_while_broadcasting,
    words as ssh_form_words,
};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;
use style::RemoteTokens;
pub(crate) use tailscale::{TAILSCALE_OFF_NOTE, TailscaleCheck, tailscale_checklist_of_status};
use your_devices::Answer;

/// A request timeout for the polls and quick actions.
const RPC_TIMEOUT: Duration = Duration::from_secs(15);
/// `/api/enableSshAccess` waits on the admin prompt until the user answers it.
const ENABLE_SSH_TIMEOUT: Duration = Duration::from_secs(300);
/// `/api/removePairedDevice` waits on the Windows admin prompt when the key is in the
/// administrators keys file.
const REMOVE_PAIRED_DEVICE_TIMEOUT: Duration = Duration::from_secs(300);
/// Starting or stopping the sidecar.
const UPDATE_TAILCAT_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a copy button shows its check.
const COPIED_FLASH: Duration = Duration::from_millis(1200);
/// How often the paired devices' "connected now" is re-read against the clock.
const PAIRED_DEVICE_CLOCK: Duration = Duration::from_secs(30);

pub(crate) fn remote_tab_view(
    store: &Entity<SettingsStore>,
    page: SettingsTabId,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    cx.new(|cx| RemoteTab::new(store.clone(), page, window, cx))
        .into()
}

/// Which path card is open (`SettingsRemoteSection`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PathCard {
    EasyConnect,
    Tailscale,
}

/// The search section of the lists on Your devices.
pub(crate) const YOUR_COMPUTERS: &str = "yourComputers";
/// The section name that opens Ways to connect at its SSH row, highlighted.
const CURRENT_MACHINE_SSH: &str = "currentMachineSsh";

/// The sections of the Devices pages (`ghostex_settings_catalog::DEVICES_PAGES`) a Settings search
/// matches, in page order; `None` while nothing is searched.
pub(crate) fn search_page_sections(store: &SettingsStore) -> Option<Vec<&'static str>> {
    if !store.is_searching() {
        return None;
    }
    let search = store.tab_search(SettingsTabId::Remote);
    if !search.has_matches() {
        return Some(Vec::new());
    }
    Some(
        ghostex_settings_catalog::DEVICES_PAGES
            .into_iter()
            .map(|(section, _)| section)
            .filter(|section| should_show_section(&search.section(section), None))
            .collect(),
    )
}

/// The Devices pages a Settings search matches, each once, in list order.
pub(crate) fn search_pages(store: &SettingsStore) -> Option<Vec<SettingsTabId>> {
    let mut pages: Vec<SettingsTabId> = Vec::new();
    for section in search_page_sections(store)? {
        let page = SettingsTabId::devices_page_of(section);
        pages.extend(page.filter(|page| !pages.contains(page)));
    }
    if ssh_row_found(store) && !pages.contains(&SettingsTabId::DevicesPairing) {
        pages.push(SettingsTabId::DevicesPairing);
    }
    Some(pages)
}

/// Whether a search finds the SSH access row.
fn ssh_row_found(store: &SettingsStore) -> bool {
    store.is_searching()
        && store
            .tab_search(SettingsTabId::Remote)
            .section("currentMachine")
            .visible_keys
            .contains("sshAccess")
}

/// The gxserver install state native reported for a saved machine (`RemoteGxserverInstallState`).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct GxserverInstall {
    pub(super) installed: bool,
    pub(super) version: Option<String>,
    /// Ghostex installed it there, so the machine's status panel offers Reinstall.
    pub(super) managed: bool,
}

pub(crate) struct RemoteTab {
    /// The Devices page this shows, or every one a search matches on `Remote`.
    pub(super) page: SettingsTabId,
    store: Entity<SettingsStore>,
    fields: FieldStates,
    // ---- what the daemon reports (`RemoteAccessState`) -----------------------------------------
    pub(super) easy_connect: Option<TailcatStatus>,
    pub(super) access: Option<AccessStatus>,
    pub(super) pairing: Option<PairingCodes>,
    pub(super) paired_devices: Option<Vec<PairedDevice>>,
    /// Where the phones removed here can still get in ([`model::read_still_open`]).
    pub(super) still_open: Vec<String>,
    /// Phones waiting for approval, with their words (pairing v2).
    pub(super) pending_devices: Vec<PendingDevice>,
    /// The approval request being approved for a waiting phone or computer (its system prompt is up).
    pub(super) approving_device: Option<String>,
    /// A `/api/computerPairingStatus` ask is out (machines.rs).
    pub(super) computer_pairing_in_flight: bool,
    /// Why Easy Connect couldn't be read the last time.
    pub(super) request_error: Option<String>,
    /// The same for SSH access, Tailscale and the paired devices.
    pub(super) access_error: Option<String>,
    /// Try again was pressed and the answers are still out.
    trying_again: bool,
    pub(super) enabling_ssh: bool,
    pub(super) install_pending: bool,
    pub(super) install_request_error: Option<String>,
    pub(super) ssh_attempt: Option<SshEnableAttempt>,
    pub(super) removing_device: Option<String>,
    fast_in_flight: bool,
    slow_in_flight: bool,
    polling: Option<(Task<()>, Task<()>)>,
    clock: Option<Task<()>>,
    pub(super) now: i64,
    // ---- page state -----------------------------------------------------------------------------
    /// The Show QR dialog open, and which card's pairing code it shows.
    pub(super) qr_preview: Option<PathCard>,
    pub(super) qr_preview_focus: FocusHandle,
    /// The Remote screen keys pop-up while it is open.
    #[cfg(not(ghostex_web))]
    pub(super) screen_keys: Option<remote_screen_keys::ScreenKeys>,
    pub(super) manual_open: bool,
    pub(super) confirming_device: Option<String>,
    /// The per-OS SSH instructions popover open, keyed by the row that owns it.
    pub(super) os_popover: Option<(SharedString, &'static str)>,
    pub(super) os_popover_focus: FocusHandle,
    pub(super) os_button_bounds: HashMap<SharedString, Rc<Cell<Option<Bounds<Pixels>>>>>,
    pub(super) copied: HashSet<SharedString>,
    copy_tasks: HashMap<SharedString, Task<()>>,
    pub(super) advanced: advanced::AdvancedState,
    pub(super) relay: relay::RelayState,
    pub(super) machine_dialog: Option<machines::MachineDialog>,
    /// Every computer's icon pick, as the app sends it (`computerIcons`, computer_icon.rs).
    pub(super) computer_icons: computer_icon::ComputerIcons,
    /// The machine dialog the last visit left open, kept closed by this open's deep link and
    /// carried to the next open until another machine dialog opens.
    pub(super) kept_machine_form: Option<Value>,
    /// The window of the computer you're on is open (your_devices.rs).
    this_computer_open: bool,
    from_app: your_devices::FromApp,
    /// What needed the user when the page was first drawn: only that stands on top.
    on_top: Option<Vec<&'static str>>,
    /// The parts of Your devices under the computers, in the order they have while the page is open.
    below: Vec<&'static str>,
    /// What this computer answered since the page opened.
    fresh: std::collections::HashSet<Answer>,
    /// What it couldn't say, and since when the page waits for the rest ([`Self::waits_for`]).
    unread: std::collections::HashSet<Answer>,
    wait: Wait,
    /// Easy Connect as the last opening knew it, only to draw it until it answers: without its
    /// token and keys.
    easy_before: Option<TailcatStatus>,
    /// The section and computer of a link followed since the page opened.
    followed: Option<(Option<String>, Option<String>)>,
    /// When a setup step's link last brought you to the SSH access row,
    /// which stays highlighted for `current_machine::SSH_HIGHLIGHT`.
    pub(super) ssh_highlight: Option<web_time::Instant>,
    ssh_highlight_task: Option<Task<()>>,
    pub(super) installs: HashMap<String, GxserverInstall>,
    /// Each connected machine's Ghostex version and update row (`remoteAppUpdateState`).
    pub(super) app_updates: HashMap<String, Value>,
    /// Each saved machine's connection state from the app (`remoteMachineConnectStates`).
    pub(super) connect_states: HashMap<String, String>,
    /// The saved machines whose gxserver is this computer's own (`thisComputer`).
    pub(super) this_computer: HashSet<String>,
    /// Each failing machine's sanitized reason (`messages`), drawn on its tile.
    pub(super) status_messages: HashMap<String, String>,
    probed_keys: HashSet<String>,
    probe_task: Option<Task<()>>,
    probed_list: Option<Value>,
    easy_connect_qr: Option<(String, Option<QrGrid>)>,
    tailscale_qr: Option<(String, Option<QrGrid>)>,
    targeted_section: Option<String>,
    targeted_machine: Option<String>,
    was_active: bool,
    preview_applied: bool,
    /// Phones and computers from before 11.0.1 that still wait to be paired again (pair_again.rs).
    pair_again_waiting: usize,
    /// Each computer's server links (Paired computers, server_links.rs): `""` is this computer.
    computer_menu: Option<String>,
    server_links: HashMap<String, server_links::LinksView>,
    /// The apps outside Ghostex that may use it (outside_apps.rs).
    outside_apps: outside_apps::OutsideAppsView,
    /// This computer's Remote screen (remote_screen.rs).
    pub(super) remote_screen: remote_screen::RemoteScreenView,
    /// This computer's Remote screen virtual microphone row (remote_screen_mic.rs).
    pub(super) remote_screen_mic: remote_screen_mic::RemoteScreenMicView,
    /// The connected computers with Remote screen on, whose dialog shows Open screen.
    pub(super) remote_screen_machines: HashSet<String>,
    /// The connected computers with Remote screen off whose dialog offers Turn on, and those whose
    /// Turn on is on its way (app/remote_screen_state.rs).
    pub(super) remote_screen_off_machines: HashSet<String>,
    pub(super) remote_screen_turning_on: HashSet<String>,
    open_page: Option<OpenSettingsPage>,
}

/// Opens another page of the Settings window from this one.
pub(crate) type OpenSettingsPage = Rc<dyn Fn(SettingsTabId, &mut Window, &mut gpui::App)>;

impl super::HoldsUnsavedInput for RemoteTab {
    /// An open Add a machine / edit dialog, an unsaved Advanced edit or a device removal
    /// confirmation.
    fn holds_unsaved_input(&self, _cx: &gpui::App) -> bool {
        self.machine_dialog.is_some()
            || self.advanced.has_draft()
            || self.confirming_device.is_some()
    }
}

impl super::open_forms::RemembersOpenForm for RemoteTab {
    /// The Add a computer / edit dialog (or the one a deep link kept closed on this open).
    fn open_form(&self, _cx: &gpui::App) -> Option<Value> {
        let machine = self
            .open_machine_form()
            .or_else(|| self.kept_machine_form.clone());
        machine.map(|machine| json!({ "kind": "remote", "machine": machine }))
    }
}

impl SettingsPage for RemoteTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

impl RemoteTab {
    /// CDXC:Settings 2026-12-23 WHY: Devices' page has a store of its own (`make_remote_store`), so choosing a page there moved nothing in the Settings window and the "Matches on" buttons looked dead. The app that draws the page passes how to move the window.
    pub(crate) fn opening_pages_with(mut self, open_page: OpenSettingsPage) -> Self {
        self.open_page = Some(open_page);
        self
    }

    pub(crate) fn new(
        store: Entity<SettingsStore>,
        page: SettingsTabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&store, |tab: &mut Self, _, cx| {
            tab.sync_activity(cx);
            cx.notify();
        })
        .detach();
        cx.subscribe(
            &store,
            |tab: &mut Self, store, event: &SettingsStoreEvent, cx| {
                let SettingsStoreEvent::HostPayload(kind) = event;
                if kind == "remoteGxserverInstallState"
                    && let Some(message) = store.read(cx).host_payload(kind).cloned()
                {
                    tab.receive_install_state(&message, cx);
                }
                if kind == "remoteAppUpdateState"
                    && let Some(message) = store.read(cx).host_payload(kind).cloned()
                {
                    tab.receive_app_update_state(&message, cx);
                }
                if kind == "computerIcons"
                    && let Some(message) = store.read(cx).host_payload(kind).cloned()
                {
                    tab.receive_computer_icons(&message, cx);
                }
                if kind == "remoteMachineConnectStates"
                    && let Some(message) = store.read(cx).host_payload(kind).cloned()
                {
                    tab.connect_states = message
                        .get("states")
                        .and_then(Value::as_object)
                        .map(|states| {
                            states
                                .iter()
                                .filter_map(|(id, state)| {
                                    Some((id.clone(), state.as_str()?.to_string()))
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    tab.this_computer = message
                        .get("thisComputer")
                        .and_then(Value::as_array)
                        .map(|ids| {
                            ids.iter()
                                .filter_map(|id| id.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    tab.status_messages = message
                        .get("messages")
                        .and_then(Value::as_object)
                        .map(|messages| {
                            messages
                                .iter()
                                .filter_map(|(id, text)| {
                                    Some((id.clone(), text.as_str()?.to_string()))
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    tab.remote_screen_machines = remote_screen::read_open_machines(&message);
                    tab.remote_screen_off_machines =
                        remote_screen::read_machine_ids(&message, "remoteScreenOff");
                    tab.remote_screen_turning_on =
                        remote_screen::read_machine_ids(&message, "remoteScreenTurningOn");
                    cx.notify();
                }
            },
        )
        .detach();
        let mut tab = Self {
            page,
            store,
            fields: FieldStates::default(),
            easy_connect: None,
            access: None,
            pairing: None,
            paired_devices: None,
            still_open: vec![],
            pending_devices: Vec::new(),
            computer_pairing_in_flight: false,
            approving_device: None,
            request_error: None,
            access_error: None,
            trying_again: false,
            enabling_ssh: false,
            install_pending: false,
            install_request_error: None,
            ssh_attempt: None,
            removing_device: None,
            fast_in_flight: false,
            slow_in_flight: false,
            polling: None,
            clock: None,
            now: now_ms(),
            qr_preview: None,
            qr_preview_focus: cx.focus_handle(),
            #[cfg(not(ghostex_web))]
            screen_keys: None,
            manual_open: false,
            confirming_device: None,
            os_popover: None,
            os_popover_focus: cx.focus_handle(),
            os_button_bounds: HashMap::new(),
            copied: HashSet::new(),
            copy_tasks: HashMap::new(),
            advanced: advanced::AdvancedState::default(),
            relay: relay::RelayState::default(),
            machine_dialog: None,
            computer_menu: None,
            server_links: HashMap::new(),
            outside_apps: Default::default(),
            remote_screen: Default::default(),
            remote_screen_mic: Default::default(),
            remote_screen_machines: HashSet::new(),
            remote_screen_off_machines: HashSet::new(),
            remote_screen_turning_on: HashSet::new(),
            open_page: None,
            computer_icons: Default::default(),
            kept_machine_form: None,
            this_computer_open: false,
            from_app: Default::default(),
            on_top: None,
            below: Vec::new(),
            fresh: Default::default(),
            unread: Default::default(),
            wait: Wait::begin(cx),
            easy_before: None,
            followed: None,
            ssh_highlight: None,
            ssh_highlight_task: None,
            installs: HashMap::new(),
            app_updates: HashMap::new(),
            connect_states: HashMap::new(),
            this_computer: HashSet::new(),
            status_messages: HashMap::new(),
            probed_keys: HashSet::new(),
            probe_task: None,
            probed_list: None,
            easy_connect_qr: None,
            tailscale_qr: None,
            targeted_section: None,
            targeted_machine: None,
            was_active: false,
            preview_applied: false,
            pair_again_waiting: 0,
        };
        tab.start_with_the_last_answers();
        cx.on_release(|tab, _| tab.keep_the_last_answers()).detach();
        tab.sync_activity(cx);
        tab.restore_open_form(window, cx);
        tab
    }

    /// The tab and machine dialog the last visit left open (settings_modal/restore.rs).
    /// An open that deep-links into Remote picks its own card and keeps the dialog closed, carrying
    /// it to the next open.
    fn restore_open_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.page;
        let (form, deep_linked) = self.store.update(cx, |store, _| {
            store.open_forms_mut().take_with_deep_link(page)
        });
        let Some(form) = form else {
            return;
        };
        // Saved before the card was remembered, the form was the machine dialog itself.
        let machine = match form.get("kind").and_then(Value::as_str) {
            Some("machine") => Some(form.clone()),
            _ => form
                .get("machine")
                .filter(|machine| machine.is_object())
                .cloned(),
        };
        if deep_linked {
            self.kept_machine_form = machine;
            return;
        }
        if let Some(machine) = machine {
            self.restore_machine_dialog(&machine, window, cx);
        }
    }

    pub(super) fn tokens(&self, cx: &App) -> RemoteTokens {
        RemoteTokens::new(&self.store.read(cx).palette())
    }

    pub(super) fn rpc_available(&self, cx: &App) -> bool {
        self.store.read(cx).request().gxserver_rpc_available
    }

    fn is_active(&self, cx: &App) -> bool {
        self.store.read(cx).active_tab() == self.page
    }

    /// The saved machines as the React draft holds them (normalized).
    pub(super) fn remote_machines(&self, cx: &App) -> Vec<Value> {
        normalize_remote_machines(&self.store.read(cx).value("remoteMachines"))
    }

    // ---- polling -----------------------------------------------------------------------------------

    /// Starts the polls, the probe pass and the paired-device clock when the page becomes the active
    /// one; stops them when it is left.
    fn sync_activity(&mut self, cx: &mut Context<Self>) {
        let active = self.is_active(cx);
        if active != self.was_active {
            self.was_active = active;
            if active {
                self.request_app_update_rows(cx);
                self.request_computer_icons(cx);
            }
            if !active {
                self.targeted_section = None;
                self.targeted_machine = None;
            }
        }
        let rpc = self.rpc_available(cx);
        if active && rpc && self.polling.is_none() {
            self.wait = Wait::begin(cx);
            self.refresh_fast(cx);
            self.refresh_slow(cx);
            let fast = cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(REMOTE_FAST_REFRESH_MS))
                        .await;
                    if this.update(cx, |this, cx| this.refresh_fast(cx)).is_err() {
                        break;
                    }
                }
            });
            let slow = cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(REMOTE_SLOW_REFRESH_MS))
                        .await;
                    if this.update(cx, |this, cx| this.refresh_slow(cx)).is_err() {
                        break;
                    }
                }
            });
            self.polling = Some((fast, slow));
        } else if !active && self.polling.is_some() {
            self.polling = None;
        }
        if active && self.clock.is_none() {
            self.clock = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(PAIRED_DEVICE_CLOCK).await;
                    if this
                        .update(cx, |this, cx| {
                            this.now = now_ms();
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        } else if !active {
            self.clock = None;
        }
        if active {
            self.schedule_install_probes(cx);
        }
    }

    /// A gxserver request whose answer lands on this page.
    pub(super) fn rpc(
        &self,
        path: &str,
        params: Value,
        timeout: Duration,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Result<Value, String>, &mut Context<Self>) + 'static,
    ) {
        let weak = cx.weak_entity();
        store_gxserver_rpc(
            &self.store,
            path,
            params,
            timeout,
            move |result, cx| {
                let _ = weak.update(cx, |this, cx| done(this, result, cx));
            },
            cx,
        );
    }

    /// Try again, after something the page asks for couldn't be read.
    fn try_again(&mut self, cx: &mut Context<Self>) {
        self.trying_again = true;
        self.refresh_fast(cx);
        self.refresh_slow(cx);
        self.note_answers_back();
        cx.notify();
    }

    fn note_answers_back(&mut self) {
        self.trying_again &= self.fast_in_flight || self.slow_in_flight;
    }

    /// Why what `page` shows couldn't be read, with Try again, for the room of the grey line under
    /// its title. What the read would have brought stays a skeleton.
    pub(super) fn unread_line_of(
        &self,
        page: SettingsTabId,
        t: &RemoteTokens,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let links = self.server_links.get("");
        let error = match page {
            SettingsTabId::DevicesPairing => {
                self.request_error.as_ref().or(self.access_error.as_ref())
            }
            SettingsTabId::DevicesScreen => {
                let microphone = self.remote_screen_mic.unread.as_ref();
                self.remote_screen.unread.as_ref().or(microphone)
            }
            _ => {
                let links = links.and_then(|links| links.unread.as_ref());
                self.access_error.as_ref().or(links)
            }
        }?;
        Some(unread_line(
            &t.p,
            "devices-unread",
            error,
            self.trying_again,
            |tab: &mut Self, _window, cx| tab.try_again(cx),
            cx,
        ))
    }

    /// `refreshFast`: the Easy Connect status and the pairing code, both or neither.
    pub(super) fn refresh_fast(&mut self, cx: &mut Context<Self>) {
        if !self.rpc_available(cx) || self.fast_in_flight {
            return;
        }
        self.fast_in_flight = true;
        self.rpc(
            "/api/tailcatStatus",
            json!({}),
            RPC_TIMEOUT,
            cx,
            |this, status, cx| {
                let status = status.and_then(|value| read_tailcat_status_result(&value));
                match status {
                    Err(error) => {
                        this.fast_in_flight = false;
                        this.note_answers_back();
                        this.request_error = Some(error);
                        cx.notify();
                    }
                    Ok(status) => this.rpc(
                        "/api/remotePairingCode",
                        // While the Easy Connect QR is on screen a new phone must get past the
                        // allow-list (CDXC:RemotePairing 2026-10-25 in server/src/tailcat/supervisor.rs).
                        json!({ "openTunnel": this.qr_preview == Some(PathCard::EasyConnect) }),
                        RPC_TIMEOUT,
                        cx,
                        move |this, code, cx| {
                            this.fast_in_flight = false;
                            this.note_answers_back();
                            match code.and_then(|value| read_remote_pairing_code_result(&value)) {
                                Ok(code) => {
                                    let no_helper = usize::from(!status.binary_found);
                                    this.remember_rows(reach::NO_HELPER, no_helper, cx);
                                    this.easy_connect = Some(status);
                                    this.pairing = Some(code);
                                    this.request_error = None;
                                    // A phone that just scanned shows its words on the sheet
                                    // without waiting for the slow refresh.
                                    if this.qr_preview == Some(PathCard::EasyConnect) {
                                        this.refresh_pending_devices(cx);
                                    }
                                }
                                Err(error) => this.request_error = Some(error),
                            }
                            cx.notify();
                        },
                    ),
                }
            },
        );
    }

    /// Approve on a waiting phone or computer: Touch ID / Windows Hello / the system password,
    /// then the signed approval (`owner_security`, GitHub #495); the device finishes pairing on
    /// its next ask.
    pub(super) fn approve_pending_device(&mut self, approval_id: String, cx: &mut Context<Self>) {
        if self.approving_device.is_some() || approval_id.is_empty() {
            return;
        }
        self.approving_device = Some(approval_id.clone());
        cx.notify();
        let weak = cx.weak_entity();
        store_approve_request(
            &self.store,
            approval_id,
            move |outcome, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.approving_device = None;
                    if let Err(error) = outcome {
                        this.say_it_failed(&error, cx);
                    }
                    this.refresh_pending_devices(cx);
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Not my phone on a waiting phone or computer: denies its request, as the Connect a phone
    /// window and the notice do, so the phone hears "The computer said no".
    pub(super) fn deny_pending_device(&mut self, approval_id: String, cx: &mut Context<Self>) {
        if approval_id.is_empty() || !self.rpc_available(cx) {
            return;
        }
        self.removing_device = self
            .pending_devices
            .iter()
            .find(|device| device.approval_id == approval_id)
            .map(|device| device.id.clone());
        cx.notify();
        self.rpc(
            "/api/denyApprovalRequest",
            json!({ "id": approval_id }),
            RPC_TIMEOUT,
            cx,
            |this, result, cx| {
                this.removing_device = None;
                if let Err(error) = result {
                    this.say_it_failed(&error, cx);
                }
                this.refresh_pending_devices(cx);
                cx.notify();
            },
        );
    }

    /// The phones waiting for approval, while the Show QR sheet is open.
    pub(super) fn refresh_pending_devices(&mut self, cx: &mut Context<Self>) {
        self.rpc(
            "/api/pairedDevices",
            json!({}),
            RPC_TIMEOUT,
            cx,
            |this, devices, cx| {
                if let Ok(value) = devices {
                    this.pending_devices = read_pending_devices(&value);
                    this.still_open = model::read_still_open(&value);
                    if let Ok(devices) = read_paired_devices_result(&value) {
                        this.set_paired_devices(devices);
                    }
                    cx.notify();
                }
            },
        );
    }

    /// `refreshSlow`: SSH access, Tailscale and this computer's identity, and the paired devices.
    fn refresh_slow(&mut self, cx: &mut Context<Self>) {
        if !self.rpc_available(cx) || self.slow_in_flight {
            return;
        }
        self.slow_in_flight = true;
        self.refresh_server_links(None, cx);
        self.refresh_outside_apps(cx);
        self.refresh_remote_screen(cx);
        self.rpc(
            "/api/securityUpgradeNotice",
            json!({ "op": "read" }),
            RPC_TIMEOUT,
            cx,
            |this, answer, cx| {
                // A read that failed says nothing about them.
                let Ok(waiting) = answer.map(|answer| pair_again::waiting_of(&answer)) else {
                    return;
                };
                if this.pair_again_waiting != waiting {
                    this.pair_again_waiting = waiting;
                    cx.notify();
                }
            },
        );
        self.rpc(
            "/api/remoteAccessStatus",
            json!({}),
            RPC_TIMEOUT,
            cx,
            |this, access, cx| match access
                .and_then(|value| read_remote_access_status_result(&value))
            {
                Err(error) => {
                    this.slow_in_flight = false;
                    this.note_answers_back();
                    this.unread.extend([Answer::Access, Answer::Paired]);
                    this.access_error = Some(error);
                    cx.notify();
                }
                Ok(access) => this.rpc(
                    "/api/pairedDevices",
                    json!({}),
                    RPC_TIMEOUT,
                    cx,
                    move |this, devices, cx| {
                        this.slow_in_flight = false;
                        this.note_answers_back();
                        let pending = devices.as_ref().ok().map(read_pending_devices);
                        let still_open = devices.as_ref().ok().map(model::read_still_open);
                        match devices.and_then(|value| read_paired_devices_result(&value)) {
                            Ok(devices) => {
                                if access.ssh.enabled {
                                    this.ssh_attempt = None;
                                }
                                this.access_error = None;
                                let ssh_off = usize::from(!access.ssh.enabled);
                                this.remember_rows(current_machine::SSH_OFF, ssh_off, cx);
                                tailscale::contribute_known_values(&access);
                                this.access = Some(access);
                                this.answered(Answer::Access);
                                this.set_paired_devices(devices);
                                this.pending_devices = pending.unwrap_or_default();
                                this.still_open = still_open.unwrap_or_default();
                            }
                            Err(error) => {
                                this.unread.extend([Answer::Access, Answer::Paired]);
                                this.access_error = Some(error);
                            }
                        }
                        cx.notify();
                    },
                ),
            },
        );
    }

    // ---- actions -------------------------------------------------------------------------------

    /// `setEasyConnectState(update)`.
    pub(super) fn set_easy_connect_state(&mut self, update: Value, cx: &mut Context<Self>) {
        if !self.rpc_available(cx) {
            return;
        }
        self.rpc(
            "/api/updateTailcatState",
            update,
            UPDATE_TAILCAT_TIMEOUT,
            cx,
            |this, result, cx| {
                match result.and_then(|value| read_tailcat_status_result(&value)) {
                    Ok(status) => {
                        // Turning Easy Connect on without the helper starts its install.
                        let installing = status.installing;
                        this.easy_connect = Some(status);
                        this.request_error = None;
                        // The address is published a moment after the sidecar starts.
                        this.refresh_fast(cx);
                        if installing {
                            this.follow_easy_connect_install(cx);
                        }
                    }
                    Err(error) => this.say_it_failed(&error, cx),
                }
                cx.notify();
            },
        );
    }

    /// Install of the Easy Connect helper (`/api/installTailcat`, which returns at once and runs in
    /// gxserver); the card reads the install's step every second until it ends.
    pub(super) fn install_easy_connect_helper(&mut self, cx: &mut Context<Self>) {
        if !self.rpc_available(cx) || self.install_pending {
            return;
        }
        self.install_pending = true;
        self.install_request_error = None;
        cx.notify();
        self.rpc(
            "/api/installTailcat",
            json!({}),
            RPC_TIMEOUT,
            cx,
            |this, result, cx| {
                this.install_pending = false;
                match result.and_then(|value| read_tailcat_status_result(&value)) {
                    Ok(status) => {
                        let installing = status.installing;
                        this.easy_connect = Some(status);
                        if installing {
                            this.follow_easy_connect_install(cx);
                        }
                    }
                    Err(error) => this.install_request_error = Some(error),
                }
                cx.notify();
            },
        );
    }

    /// Reads the Easy Connect status every second while the helper installs.
    fn follow_easy_connect_install(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
                let installing = this
                    .update(cx, |this, cx| {
                        this.refresh_fast(cx);
                        this.easy_connect
                            .as_ref()
                            .is_some_and(|status| status.installing)
                    })
                    .unwrap_or(false);
                if !installing {
                    break;
                }
            }
        })
        .detach();
    }

    /// `enableSshAccess`: one admin prompt; a cancelled or failed attempt shows under the button.
    pub(super) fn enable_ssh_access(&mut self, cx: &mut Context<Self>) {
        if !self.rpc_available(cx) || self.enabling_ssh {
            return;
        }
        self.enabling_ssh = true;
        self.ssh_attempt = None;
        cx.notify();
        self.rpc(
            "/api/enableSshAccess",
            json!({}),
            ENABLE_SSH_TIMEOUT,
            cx,
            |this, result, cx| {
                this.enabling_ssh = false;
                match result {
                    Ok(result) => {
                        let ssh_enabled = result
                            .get("ssh")
                            .and_then(|ssh| ssh.get("enabled"))
                            .and_then(Value::as_bool)
                            == Some(true);
                        if let Some(access) = this.access.as_mut() {
                            access.ssh.enabled = ssh_enabled;
                        }
                        this.ssh_attempt = (!ssh_enabled).then(|| SshEnableAttempt {
                            outcome: result
                                .get("outcome")
                                .and_then(Value::as_str)
                                .unwrap_or("failed")
                                .to_string(),
                            message: result
                                .get("message")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                            run_in_terminal: result
                                .get("runInTerminal")
                                .and_then(Value::as_str)
                                .filter(|id| !id.is_empty())
                                .map(str::to_string),
                        });
                    }
                    Err(error) => {
                        this.ssh_attempt = Some(SshEnableAttempt {
                            outcome: "failed".to_string(),
                            message: Some(error),
                            run_in_terminal: None,
                        });
                    }
                }
                cx.notify();
            },
        );
    }

    /// `removePairedDevice`: also drops the device's SSH key on the daemon.
    pub(super) fn remove_paired_device(&mut self, device_id: String, cx: &mut Context<Self>) {
        if !self.rpc_available(cx) {
            return;
        }
        self.removing_device = Some(device_id.clone());
        cx.notify();
        self.rpc(
            "/api/removePairedDevice",
            json!({ "deviceId": device_id }),
            REMOVE_PAIRED_DEVICE_TIMEOUT,
            cx,
            |this, result, cx| {
                this.removing_device = None;
                let pending = result.as_ref().ok().map(read_pending_devices);
                let still_open = result.as_ref().ok().map(model::read_still_open);
                match result.and_then(|value| read_paired_devices_result(&value)) {
                    Ok(devices) => {
                        this.set_paired_devices(devices);
                        this.still_open = still_open.unwrap_or_default();
                        this.pending_devices = pending.unwrap_or_default();
                        this.access_error = None;
                    }
                    Err(error) => this.say_it_failed(&error, cx),
                }
                cx.notify();
            },
        );
    }

    /// `onTailscaleEnabledChange`: `applySettingsPatch({ remoteTailscaleEnabled })`.
    pub(super) fn set_tailscale_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let mut patch = serde_json::Map::new();
        patch.insert("remoteTailscaleEnabled".to_string(), json!(enabled));
        self.store.update(cx, |store, cx| {
            store.apply_patch(patch, "settings:control", cx)
        });
    }

    /// Copies `value` and flashes the button's check for 1.2s.
    pub(super) fn copy(&mut self, id: SharedString, value: String, cx: &mut Context<Self>) {
        store_copy_to_clipboard(&self.store, value, cx);
        self.copied.insert(id.clone());
        let clear_id = id.clone();
        self.copy_tasks.insert(
            id,
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(COPIED_FLASH).await;
                let _ = this.update(cx, |this, cx| {
                    this.copied.remove(&clear_id);
                    this.copy_tasks.remove(&clear_id);
                    cx.notify();
                });
            }),
        );
        cx.notify();
    }

    /// A setup step's "turn it on": Ways to connect at its SSH access row, highlighted for a moment.
    pub(super) fn show_current_machine_ssh(&mut self, cx: &mut Context<Self>) {
        if self.page != SettingsTabId::DevicesPairing {
            self.post(
                json!({
                    "type": "openRemoteGraph", "initialTab": "remote",
                    "initialRemoteSection": CURRENT_MACHINE_SSH,
                }),
                cx,
            );
            return;
        }
        self.scroll_to(CURRENT_MACHINE_SSH, cx);
        self.ssh_highlight = Some(web_time::Instant::now());
        self.ssh_highlight_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(current_machine::SSH_HIGHLIGHT)
                .await;
            let _ = this.update(cx, |this, cx| {
                this.ssh_highlight = None;
                this.ssh_highlight_task = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Opens the Connect a phone window (`device`: `phone` or `computer`), which closes Settings.
    pub(super) fn open_url(&self, url: &str, cx: &mut App) {
        self.post(json!({ "type": "openExternalUrl", "url": url }), cx);
    }

    pub(super) fn open_connect_device(&self, device: &str, cx: &mut App) {
        self.post(json!({ "type": "openConnectDevice", "device": device }), cx);
    }

    /// Run in terminal beside Turn on SSH access's failure: a Main Hub terminal with the command
    /// that failure names typed in (server/src/shown_commands/).
    pub(super) fn open_ssh_command_terminal(&self, command_id: String, cx: &mut App) {
        self.post(
            json!({ "type": "openShownCommandTerminal", "commandId": command_id }),
            cx,
        );
    }

    pub(super) fn post(&self, message: Value, cx: &mut App) {
        post_store_message(&self.store, message, cx);
    }

    // ---- saved machines ------------------------------------------------------------------------

    /// `onChange(remoteMachines)`: `applySettingsPatch({ remoteMachines }, 'settings:remoteMachines')`.
    pub(super) fn save_remote_machines(&mut self, machines: Vec<Value>, cx: &mut Context<Self>) {
        let mut patch = serde_json::Map::new();
        patch.insert("remoteMachines".to_string(), Value::Array(machines));
        self.store.update(cx, |store, cx| {
            store.apply_patch(patch, "settings:remoteMachines", cx)
        });
    }

    /// `remoteGxserverInstallState` from native.
    fn receive_install_state(&mut self, message: &Value, cx: &mut Context<Self>) {
        let machine_id = message
            .get("remoteMachineId")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        if machine_id.is_empty() {
            return;
        }
        let version = message
            .get("version")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|version| !version.is_empty())
            .map(str::to_string);
        self.installs.insert(
            machine_id.to_string(),
            GxserverInstall {
                installed: message.get("installed").and_then(Value::as_bool) == Some(true),
                version,
                managed: message.get("managed").and_then(Value::as_bool) == Some(true),
            },
        );
        cx.notify();
    }

    /// CDXC:RemoteMachines 2026-08-19:
    /// The saved-machine action reads as Install for a machine without gxserver and as Update for one that already runs it, with the installed version shown on the opposite edge of the same action row. The page never inspects the remote machine itself: it asks native for the state of the saved machine id (`probeRemoteGxserverInstall`) once per SSH target, 600ms after the saved list settles, and renders the version native reports back.
    fn schedule_install_probes(&mut self, cx: &mut Context<Self>) {
        let machines = Value::Array(self.remote_machines(cx));
        if self.probed_list.as_ref() == Some(&machines) {
            return;
        }
        self.probed_list = Some(machines.clone());
        self.probe_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(
                    REMOTE_GXSERVER_INSTALL_PROBE_DEBOUNCE_MS,
                ))
                .await;
            let _ = this.update(cx, |this, cx| {
                for machine in machines.as_array().into_iter().flatten() {
                    let Some(key) = machine_probe_key(machine) else {
                        continue;
                    };
                    if !this.probed_keys.insert(key) {
                        continue;
                    }
                    let id = machine
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    this.installs.remove(&id);
                    this.post(
                        json!({ "remoteMachineId": id, "type": "probeRemoteGxserverInstall" }),
                        cx,
                    );
                }
                cx.notify();
            });
        }));
    }

    // ---- QR codes --------------------------------------------------------------------------------

    /// The encoded grid of `payload`, re-encoded only when the payload rotates.
    pub(super) fn qr_for(&mut self, tailscale: bool, payload: &str) -> Option<QrGrid> {
        let slot = if tailscale {
            &mut self.tailscale_qr
        } else {
            &mut self.easy_connect_qr
        };
        if slot.as_ref().map(|(cached, _)| cached.as_str()) != Some(payload) {
            *slot = Some((payload.to_string(), QrGrid::encode(payload)));
        }
        slot.as_ref().and_then(|(_, grid)| grid.clone())
    }

    // ---- deep links and preview states --------------------------------------------------------------

    /// `initialRemoteSection` scrolls to its group or opens a window (this computer's, the empty Add
    /// a computer), `initialRemoteMachineId` opens that computer's; each applies once per visit.
    fn apply_deep_links(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_active(cx) {
            return;
        }
        let (section, machine_id) = self.followed.clone().unwrap_or_else(|| {
            let request = self.store.read(cx).request();
            (
                request.initial_remote_section.clone(),
                request.initial_remote_machine_id.clone(),
            )
        });
        // `addComputerSsh` (Connect a computer's Use SSH details) opens the empty Add a computer
        // dialog, which adds a computer over SSH; `addComputer` is its older name.
        if matches!(section.as_deref(), Some("addComputer" | "addComputerSsh"))
            && self.targeted_section != section
        {
            self.targeted_section = section.clone();
            // An Add a computer draft the last visit left unsaved comes back on its values
            // (CDXC:Settings 2026-10-16 in settings_modal/restore.rs); otherwise the form is empty.
            let new_machine_draft = self
                .kept_machine_form
                .take()
                .filter(|form| form.get("machineId").and_then(Value::as_str).is_none());
            match new_machine_draft {
                Some(form) => self.restore_machine_dialog(&form, window, cx),
                None => self.open_machine_dialog(None, window, cx),
            }
        }
        if self.targeted_section != section
            && let Some(name) = section.as_deref()
        {
            match name {
                CURRENT_MACHINE_SSH => self.show_current_machine_ssh(cx),
                "currentMachine" => self.this_computer_open = true,
                "advancedRemote" => self.scroll_to("remoteAdvanced", cx),
                // The page's own name is its first group's too: opened by it, it starts at its title.
                "easyConnect" => {}
                name if self.page == SettingsTabId::DevicesPairing => {
                    let name = name.to_owned();
                    self.scroll_to(&name, cx);
                }
                _ => {}
            }
            self.targeted_section = section.clone();
        }
        if let Some(machine_id) = machine_id
            && self.targeted_machine.as_deref() != Some(machine_id.as_str())
        {
            let machine = self.remote_machines(cx).into_iter().find(|machine| {
                machine.get("id").and_then(Value::as_str) == Some(machine_id.as_str())
            });
            if let Some(machine) = machine {
                self.targeted_machine = Some(machine_id);
                self.open_machine_dialog(Some(&machine), window, cx);
            }
        }
        if !self.preview_applied {
            self.preview_applied = true;
            let preview = self.store.read(cx).request().preview_state.clone();
            if let Some(preview) = preview {
                self.apply_preview_state(&preview, window, cx);
            }
        }
    }

    /// The preview binary's page states (dialogs, popovers and disclosures no open message reaches).
    fn apply_preview_state(&mut self, state: &str, window: &mut Window, cx: &mut Context<Self>) {
        match state {
            "remote-tailscale-qr" => {
                self.qr_preview = Some(PathCard::Tailscale);
                self.qr_preview_focus.focus(window, cx);
            }
            "remote-ssh-popover" => {
                self.os_popover = Some(("current-machine-ssh".into(), "windows"));
            }
            "remote-tailscale-manual" => {
                self.manual_open = true;
            }
            "remote-ssh-link" => self.show_current_machine_ssh(cx),
            "remote-paired-confirm" => self.confirming_device = Some("dev-1".to_string()),
            "remote-this-computer" => self.this_computer_open = true,
            "remote-advanced" => {
                self.advanced.raw_open = true;
                self.scroll_to("remoteAdvanced", cx);
            }
            "remote-add-machine" => self.open_machine_dialog(None, window, cx),
            state if state.starts_with("remote-apps") => {
                self.preview_outside_apps(state, window, cx)
            }
            "remote-edit-machine-advanced" => {
                machines::preview_open_dialog_advanced(self);
            }
            "remote-add-ec" => {
                self.open_machine_dialog(None, window, cx);
                machines::preview_paste_easy_connect_code(self, window, cx);
            }
            _ => {}
        }
        cx.notify();
    }
}

impl Render for RemoteTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.apply_deep_links(window, cx);
        let page = self.page;
        #[cfg(not(ghostex_web))]
        if page == SettingsTabId::DevicesPairing && self.store.read(cx).request().air {
            return self.render_air_phone(cx);
        }
        let t = self.tokens(cx);
        // What a search finds: each block under its page's name (CDXC:RemoteMachines 2026-12-15
        // in native_sidebar/device_checks/controls.rs).
        let found = search_pages(self.store.read(cx));
        let searching = found.is_some();
        // A page picked during a search shows only its own matches.
        let shown: Vec<SettingsTabId> = match &found {
            None => vec![page],
            Some(found) if page == SettingsTabId::Remote => found.clone(),
            Some(found) => found.iter().copied().filter(|one| *one == page).collect(),
        };
        let mut blocks: Vec<PageBlock> = Vec::new();
        if shown.is_empty() {
            let matching: Vec<SettingsTabId> = rail_pages(self.store.read(cx))
                .into_iter()
                .map(|page| page.tab)
                .collect();
            let store = self.store.clone();
            let open_page = self.open_page.clone();
            blocks.push(PageBlock::plain(render_no_matches(
                &t.p,
                page,
                &matching,
                move |tab, window, cx| match &open_page {
                    Some(open_page) => open_page(tab, window, cx),
                    None => store.update(cx, |store, cx| store.set_active_tab(tab, cx)),
                },
            )));
        }
        if let Some(line) = self.unread_line_of(page, &t, cx).filter(|_| !searching) {
            say_unread(line, cx);
        }
        let results = searching && page == SettingsTabId::Remote;
        // One page alone is named by the title.
        let names = results && shown.len() > 1;
        for one in shown {
            if names {
                blocks.push(PageBlock::plain(search_page_name(one.title())));
            }
            match one {
                SettingsTabId::DevicesPairing => {
                    reach::ways_to_connect(self, &t, &mut blocks, window, cx)
                }
                SettingsTabId::DevicesScreen => {
                    let search = self
                        .store
                        .read(cx)
                        .tab_search(SettingsTabId::Remote)
                        .section("remoteScreen");
                    let sections = remote_screen::remote_screen_sections(self, &t, &search, cx);
                    blocks.extend(
                        sections
                            .into_iter()
                            .map(|section| PageBlock::section("remoteScreen", section)),
                    );
                }
                SettingsTabId::DevicesApps => {
                    let sections = outside_apps::outside_apps_sections(self, &t, cx);
                    blocks.extend(
                        sections
                            .into_iter()
                            .map(|section| PageBlock::section("outsideApps", section)),
                    );
                }
                // The app draws this one itself, so among several pages' results it is a line.
                _ if results && self.store.read(cx).request().drawn_by_app => {
                    blocks.push(PageBlock::plain(your_computers::your_computers_line(
                        &t, cx,
                    )));
                }
                _ => {
                    let rpc = self.rpc_available(cx);
                    let whole = self.whole_page(&t, rpc, cx);
                    blocks.push(PageBlock::section("remote", whole));
                }
            }
        }
        let overlays = self.dialogs(&t, window, cx);
        div()
            .size_full()
            .child(settings_page(&self.store, page, &t.p, blocks, cx))
            .children(overlays)
    }
}

/// A Devices page's name over the search results that belong to it.
fn search_page_name(name: &'static str) -> gpui::AnyElement {
    div()
        .px(px(4.))
        .text_size(px(12.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .opacity(0.65)
        .child(ghostex_i18n::tr(name))
        .into_any_element()
}

/// Between two sections, as on every Settings page (page.rs: 24px, and 12px over each section).
pub(super) const SECTION_GAP: f32 = 36.0;

impl RemoteTab {
    /// Scrolls the page to its group `anchor` once it is laid out (page.rs), opening Power User Flags
    /// for one that is in there.
    pub(super) fn scroll_to(&self, anchor: &str, cx: &mut Context<Self>) {
        let page = self.page;
        self.store.update(cx, |store, _| {
            store.tracker(page).borrow_mut().pending_scroll = Some(anchor.to_owned());
        });
        cx.notify();
    }
}

/// The line the page shows where it needs gxserver and has none to talk to.
fn no_server_line(t: &RemoteTokens) -> gpui::AnyElement {
    static_note(
        &t.p,
        "Pairing needs the Ghostex server on this computer. Open Settings from the Ghostex app to set up your devices.",
        true,
    )
}
