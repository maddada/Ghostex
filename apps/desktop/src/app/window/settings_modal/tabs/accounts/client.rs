//! `useAccounts` (packages/core-ui/accounts/use-accounts.ts (deleted 2026-10-01)) for this computer's gxserver: the last
//! `AgentAccountsState`, the error of the last read, busy and refreshing flags, a read when the page
//! opens (the last reading, then refreshed when `refresh_on_open`), and a quiet re-read every 30
//! seconds while it is open.
//! A newer request supersedes an older one's answer (`generation`).
//!
//! CDXC:AgentProviders 2026-11-13 DECISION:
//! User (Q2779 B): "Settings › Accounts gets a computer switch, so the user can manage (sign in, reconnect, see usage of) another computer's saved accounts from this device." Every request goes to the machine the page's machine picker shows (`machine`): this computer's gxserver, or a connected remote machine's through its tunnel (`store_machine_gxserver_rpc`, allowed in remote_conn/settings_rpc.rs). A sign-in there runs on that machine and is asked for from this device (`fromAnotherDevice`, server/src/accounts/setup.rs), under an owner of its own, so that machine's own Settings never shows it as its sign-in.
use super::super::super::fields::{Off, Wait, keep_answer, last_answer};
use super::super::super::store::{SettingsStore, store_machine_gxserver_rpc};
use super::data::AccountsState;
use super::widgets::account_text;
use gpui::{App, Context, Entity, Task};
use serde_json::{Value, json};
use std::time::Duration;

/// `setInterval(refresh, 30000)`.
const POLL_INTERVAL: Duration = Duration::from_secs(30);
/// A refreshed list asks the helpers for live usage, which can take a while.
pub(crate) const ACCOUNTS_TIMEOUT: Duration = Duration::from_secs(120);

/// Whose last answers these are (`keep_answer`), and the list's key among them.
pub(super) const PAGE: &str = "accounts";
pub(super) const LIST: &str = "list";

/// The owner the modal host's gxserver bootstrap names (`accountSetupOwner()` is its
/// `clientId`).
/// SEE-ALSO: GPUI_SIDEBAR_GXSERVER_CLIENT_ID in apps/desktop/src/app/helpers/os_cli/process_and_constants.rs.
pub(crate) const ACCOUNT_SETUP_OWNER: &str = "ghostex-gpui-sidebar";
/// The owner of the sign-ins this window runs on another computer.
pub(crate) const REMOTE_ACCOUNT_SETUP_OWNER: &str = "ghostex-gpui-settings-remote";

/// `params` as they go to `machine`: on another computer the sign-ins are this device's, run there
/// (`fromAnotherDevice`), under this window's remote owner.
fn for_machine(mut params: Value, machine: Option<&str>) -> Value {
    if machine.is_none() {
        return params;
    }
    if params.get("owner").is_some() {
        params["owner"] = json!(REMOTE_ACCOUNT_SETUP_OWNER);
    }
    // Antigravity's own sign-in too: a Switch Google account that runs there stays that computer's
    // (server/src/accounts/usage_only/cli_login.rs).
    let sign_in = params["operation"]
        .as_str()
        .is_some_and(|operation| operation == "setupStart" || operation.starts_with("cliLogin"));
    if sign_in {
        params["fromAnotherDevice"] = json!(true);
    }
    params
}

pub(crate) struct AccountsClient {
    store: Entity<SettingsStore>,
    pub(crate) data: Option<AccountsState>,
    /// Why the accounts could not be read, until a read succeeds.
    pub(crate) error: String,
    pub(crate) busy: bool,
    pub(crate) refreshing: bool,
    generation: u64,
    pending: bool,
    active: bool,
    refresh_on_open: bool,
    /// The open page has read the accounts itself; until then it draws the last answer, and `busy`
    /// holds every control: what was kept is only for drawing, also after a read that failed.
    pub(crate) answered: bool,
    /// Since when the open page waits for that.
    wait: Wait,
    poll: Option<Task<()>>,
    /// The remote machine whose accounts these are; `None` is this computer.
    machine: Option<String>,
}

impl AccountsClient {
    pub(crate) fn new(
        store: Entity<SettingsStore>,
        refresh_on_open: bool,
        _cx: &mut Context<Self>,
    ) -> Self {
        Self {
            store,
            data: last_answer(PAGE, None, LIST).map(|raw| AccountsState { raw }),
            error: String::new(),
            busy: false,
            refreshing: false,
            generation: 0,
            pending: false,
            active: false,
            refresh_on_open,
            answered: false,
            wait: Wait::default(),
            poll: None,
            machine: None,
        }
    }

    /// Whether this host reaches gxserver (the React `getAccountsConnections()` had one).
    pub(crate) fn connected(&self, cx: &App) -> bool {
        self.store.read(cx).request().gxserver_rpc_available
    }

    pub(crate) fn is_active(&self) -> bool {
        self.active
    }

    /// Whether what is filled from the accounts is off, while this visit hasn't read them.
    pub(crate) fn unread(&self, cx: &App) -> Off {
        (self.wait).off(self.answered, !self.error.is_empty(), cx)
    }

    /// Whether the controls are off, as [`Self::busy`] holds them.
    pub(crate) fn off(&self, cx: &App) -> Off {
        match self.busy {
            true => self.unread(cx).or(self.answered),
            false => Off::No,
        }
    }

    /// The page opened or closed.
    pub(crate) fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        self.start_reading(cx);
    }

    /// The remote machine these accounts are read from; `None` is this computer.
    pub(crate) fn machine(&self) -> Option<&str> {
        self.machine.as_deref()
    }

    /// Shows `machine`'s accounts (the page's machine picker changed): the last one's answer and
    /// error go, and an open page reads the new machine at once.
    pub(crate) fn show_machine(&mut self, machine: Option<String>, cx: &mut Context<Self>) {
        if self.machine == machine {
            return;
        }
        self.data = last_answer(PAGE, machine.as_deref(), LIST).map(|raw| AccountsState { raw });
        self.machine = machine;
        self.error.clear();
        self.start_reading(cx);
    }

    /// The reads of an open page (the last reading, then a fresh one, then every 30 seconds), or
    /// none while it is closed.
    fn start_reading(&mut self, cx: &mut Context<Self>) {
        self.answered = false;
        let active = self.active;
        if !active || !self.connected(cx) {
            self.poll = None;
            self.generation += 1;
            self.busy = false;
            self.refreshing = false;
            self.pending = false;
            cx.notify();
            return;
        }
        self.wait = Wait::begin(cx);
        let refresh = self.refresh_on_open;
        // The last reading first, so the page shows its accounts at once, then the read the page
        // opens with (see `cached_list` in server/src/accounts/endpoint.rs).
        let this = cx.weak_entity();
        self.request(
            json!({ "operation": "list", "cachedOnly": true }),
            Some(Box::new(move |_, cx| {
                let _ = this.update(cx, |client, cx| {
                    if client.active {
                        client.request(
                            json!({ "operation": "list", "refresh": refresh }),
                            None,
                            cx,
                        );
                    }
                });
            })),
            cx,
        );
        self.poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_INTERVAL).await;
                let Ok(()) = this.update(cx, |client, cx| {
                    if !client.pending {
                        client.request(json!({ "operation": "list" }), None, cx);
                    }
                }) else {
                    break;
                };
            }
        }));
    }

    /// `request(params)`: runs an operation whose answer is the new state; `done` gets whether it
    /// succeeded.
    /// `window.addEventListener('focus', refresh)`: a quiet re-read when the window comes back,
    /// unless one is already running.
    pub(crate) fn refresh_on_focus(&mut self, cx: &mut Context<Self>) {
        if self.active && !self.pending {
            self.request(json!({ "operation": "list" }), None, cx);
        }
    }

    pub(crate) fn request(
        &mut self,
        params: Value,
        done: Option<Box<dyn FnOnce(bool, &mut App)>>,
        cx: &mut Context<Self>,
    ) {
        if !self.connected(cx) {
            if let Some(done) = done {
                cx.defer(move |cx| done(false, cx));
            }
            return;
        }
        self.generation += 1;
        let generation = self.generation;
        let mutation = params["operation"] != "list";
        let meter_id = matches!(
            params["operation"].as_str(),
            Some("setTitlebar" | "setEnabled")
        )
        .then(|| params["id"].as_str().map(str::to_owned))
        .flatten();
        self.pending = true;
        // A re-read of accounts already shown runs in the background and leaves every control
        // usable; only the first read and changes mark the page busy.
        self.busy = mutation || (!self.answered && (self.data.is_some() || self.error.is_empty()));
        self.refreshing = params["refresh"].as_bool() == Some(true);
        cx.notify();
        let this = cx.weak_entity();
        store_machine_gxserver_rpc(
            &self.store.clone(),
            self.machine.as_deref(),
            "/api/agentAccounts",
            for_machine(params, self.machine.as_deref()),
            ACCOUNTS_TIMEOUT,
            move |result, cx| {
                let succeeded = result.is_ok();
                let mut meter = None;
                let mut not_saved = None;
                let mut current = false;
                let _ = this.update(cx, |client, cx| {
                    if client.generation != generation {
                        return;
                    }
                    current = true;
                    match result {
                        Ok(state) => {
                            let data = AccountsState { raw: state };
                            if let Some(id) = meter_id
                                && let Some(saved) =
                                    data.accounts().into_iter().find(|a| a.id() == id)
                            {
                                // Apply only the committed row on the computer that answered.
                                // This also covers older hosts without accountMetersChanged.
                                meter = Some((
                                    client.store.clone(),
                                    json!({
                                        "type": "accountTitlebarChanged",
                                        "machineId": client.machine().unwrap_or("local"),
                                        "account": saved.raw,
                                    }),
                                ));
                            }
                            keep_answer(PAGE, client.machine(), LIST, data.raw.clone());
                            client.data = Some(data);
                            client.answered = true;
                            client.error.clear();
                        }
                        Err(error) => {
                            let error = if error.trim().is_empty() {
                                "Account request failed.".to_string()
                            } else {
                                error
                            };
                            if mutation {
                                not_saved = Some((client.store.clone(), error));
                            } else {
                                client.error = error;
                            }
                        }
                    }
                    client.busy = client.data.is_some() && !client.answered;
                    client.refreshing = false;
                    client.pending = false;
                    cx.notify();
                });
                // The app's notice says why; the row shows what is saved, and nothing moves.
                if let Some((store, error)) = not_saved {
                    let hide = {
                        let store = store.read(cx);
                        store.bool("hideAccountEmails") || store.bool("screenshotMode")
                    };
                    let error = account_text(&error, hide);
                    store.update(cx, |store, cx| {
                        store.toast("error", "Couldn't save the setting", &error, cx)
                    });
                }
                if let Some((store, message)) = meter {
                    super::super::super::store::store_host_message(&store, message, cx);
                }
                if current && let Some(done) = done {
                    done(succeeded, cx);
                }
            },
            cx,
        );
    }

    /// `connection.request(params)` outside the state (setup status, helper status): the answer
    /// goes to `reply` only.
    pub(crate) fn call(
        this: &Entity<Self>,
        params: Value,
        reply: impl FnOnce(Result<Value, String>, &mut App) + 'static,
        cx: &mut App,
    ) {
        Self::call_at(this, "/api/agentAccounts", params, reply, cx);
    }

    /// [`Self::call`] on another gxserver route of the shown machine (`/api/agentSignInCode`).
    pub(crate) fn call_at(
        this: &Entity<Self>,
        path: &'static str,
        params: Value,
        reply: impl FnOnce(Result<Value, String>, &mut App) + 'static,
        cx: &mut App,
    ) {
        let (store, connected, machine) = {
            let client = this.read(cx);
            (
                client.store.clone(),
                client.connected(cx),
                client.machine.clone(),
            )
        };
        if !connected {
            cx.defer(move |cx| reply(Err("The computer connection is unavailable.".into()), cx));
            return;
        }
        store_machine_gxserver_rpc(
            &store,
            machine.as_deref(),
            path,
            for_machine(params, machine.as_deref()),
            ACCOUNTS_TIMEOUT,
            reply,
            cx,
        );
    }
}
