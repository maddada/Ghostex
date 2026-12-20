//! The Accounts page, its own entry on the Settings rail: the Overview / Rules / Privacy / Tools /
//! Hubs tabs and the focused pane every task opens in (`overview.rs`), an account's details
//! (`editor.rs`), the rules (`rules.rs`), Add account's wizard (`add_wizard.rs`, `manager.rs`),
//! the sign-in flows (`connect.rs`), Claude Swap / Codex Swap (`helper_tools.rs`), and the Connect
//! your accounts guide.
//!
//! CDXC:Settings 2026-09-28 WHY:
//! The page reads and changes accounts through the Settings host's gxserver call
//! (`/api/agentAccounts`) instead of the React page's `fetch` with the injected bootstrap, so it
//! works without CEF. Only this computer is offered, as the desktop's React page did
//! (`getAccountsConnections()` had one connection there).
mod add_wizard;
mod agent_reads;
mod antigravity_sign_in;
mod claude_ai_wait;
pub(crate) mod client;
mod cliproxy_guide;
mod computers;
mod connect;
pub(crate) mod current_chat;
pub(crate) mod data;
mod details_usage;
mod editor;
mod guide;
mod helper_tools;
mod hub_setup;
mod hub_wizard;
mod hubs;
mod hubs_intro;
mod list;
mod manager;
mod menus;
mod overview;
mod preview;
mod remembered_form;
mod rules;
pub(crate) mod sign_in_code_box;
mod sign_in_watch;
mod usage_flow;
mod views;
pub(crate) mod widgets;

use super::super::fields::{
    FieldStates, RowSpec, SettingsPage, SizedButtonSize, SizedButtonVariant,
};
use super::super::fields::{
    settings_list_item, settings_section, settings_sized_button, toggle_field_with,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::rail::{rail_pages, render_no_matches};
use super::super::search::should_show_section;
use super::super::store::SettingsStore;
use client::AccountsClient;
use connect::FlowState;
use editor::EditorDraft;
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, FocusHandle, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Task, Window, div,
};
use helper_tools::HelperToolsState;
use manager::SetupDraft;
use overview::AccountsView;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// Creates the Accounts page view.
///
/// CDXC:Settings 2026-09-09 DECISION:
/// User: account management has its own Accounts page in Settings, replacing the Accounts section under Agents. Claude uses cswap and Codex uses xswap.
pub(crate) fn accounts_tab_view(
    store: &Entity<SettingsStore>,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    cx.new(|cx| AccountsTab::new(store.clone(), window, cx))
        .into()
}

/// `setInterval(poll, 2000)` of the manager's setup watch.
const SETUP_POLL: Duration = Duration::from_secs(2);

pub(crate) struct AccountsTab {
    pub(crate) store: Entity<SettingsStore>,
    fields: FieldStates,
    pub(crate) client: Entity<AccountsClient>,
    /// The provider whose Connection guide is open.
    pub(crate) guide: Option<String>,
    pub(crate) guide_focus: FocusHandle,
    /// The focused task, or None for the selected Accounts tab.
    pub(crate) pane: Option<Pane>,
    /// The account whose sign-in just finished: its pane says Connected for a few seconds.
    pub(crate) connected: Option<(String, Task<()>)>,
    /// The sign-in in progress (`pendingJob`).
    pub(crate) pending_job: Option<Value>,
    completed_jobs: std::collections::HashSet<String>,
    duplicate: Option<String>,
    setup_poll: Option<Task<()>>,
    pub(crate) helpers: HelperToolsState,
    pub(crate) editors: HashMap<String, EditorDraft>,
    pub(crate) setups: HashMap<String, SetupDraft>,
    pub(crate) flows: HashMap<String, FlowState>,
    /// The command whose copy button shows its check (`CopyCommand`'s `copied`).
    pub(crate) copied: Option<(String, Task<()>)>,
    was_active: bool,
    preview_applied: bool,
    /// The inputs masked as passwords (`sync_masked`).
    pub(crate) masked_inputs: HashMap<SharedString, bool>,
    /// The editor inputs that save when they lose focus or take Enter (`commit_on_blur`).
    pub(crate) commit_inputs: HashSet<SharedString>,
    /// A Sign in to claude.ai is under way and the page re-reads it (`claude_ai_wait`).
    claude_ai_polling: bool,
    /// The account a Reconnect outside the page asked to sign in, until the accounts are read.
    pending_reconnect: Option<String>,
    /// The ⋯ menu that is open (`menus.rs`), by its key.
    pub(crate) open_menu: Option<String>,
    /// The Cursor, Antigravity or Copilot sign-in under way (`usage_flow.rs`).
    pub(crate) usage_sign_in: Option<usage_flow::UsageSignIn>,
    /// The Antigravity entry's sign-in with its code box (`antigravity_sign_in.rs`).
    pub(crate) antigravity_sign_in: Option<antigravity_sign_in::AntigravityFlow>,
    /// The Antigravity entry whose pane already asked for a sign-in a chat runs.
    pub(crate) antigravity_looked: Option<String>,
    /// The Add a hub form and the saved hubs' fields being edited (`hubs.rs`), by hub id (`new`
    /// for Add a hub).
    pub(crate) hub_drafts: HashMap<String, hubs::HubDraft>,
    /// Whether the CLIProxyAPI info card on Settings > Accounts is collapsed.
    pub(crate) cliproxy_card_collapsed: bool,
    /// Whether the CLIProxyAPI setup instructions sheet is open.
    pub(crate) cliproxy_guide_open: bool,
    pub(crate) cliproxy_guide_needs_focus: bool,
    pub(crate) cliproxy_guide_focus: FocusHandle,
    /// Turning on the built-in CLIProxyAPI extension is in flight.
    pub(crate) cliproxy_enabling: bool,
    /// Active v8 management OAuth sign-in flow on a CLIProxyAPI hub (`hubs.rs`).
    pub(crate) hub_oauth: Option<hubs::HubOAuthFlow>,
    pub(crate) hub_oauth_seq: u64,
    /// The hub account id whose inline Remove confirmation is open (`hubs.rs`).
    pub(crate) hub_account_remove: Option<String>,
    /// Set up a hub (`hub_setup.rs`), kept while the pane is closed.
    pub(crate) hub_setup: hub_setup::HubSetup,
    /// A Sign in its result asked for, run once this computer's accounts list the hub.
    pub(crate) pending_hub_sign_in: Option<hub_setup::PendingHubSignIn>,
    /// Set up a hub's first step (`hub_wizard.rs`): "I already have one" is picked instead of
    /// Create a new hub.
    pub(crate) hub_wizard_have: bool,
    /// The open Set up a hub or Add a hub pane is the wizard's second step, so Back returns to it.
    pub(crate) hub_wizard_step_two: bool,
    /// The agent picked on Add account's first step (`add_wizard.rs`).
    pub(crate) add_wizard_pick: &'static str,
    /// The open sign-in step was reached from Add account's first step, so Back returns to it.
    pub(crate) add_wizard_step_two: bool,
    /// Add account's sign-in step for an agent with one account per computer: where its own CLI's
    /// sign-in stands (`add_wizard.rs`).
    pub(crate) cli_login: Option<add_wizard::CliLoginStep>,
    /// The machine whose accounts the page shows (the machine picker's pick); `None` is this
    /// computer. Changing it starts the page over on that machine.
    shown_machine: Option<String>,
    /// The sign-ins row's Details are open (What Ghostex reads).
    pub(crate) sign_ins_details: bool,
    change_access: bool,
    /// The tab shown while no focused pane is open (`overview.rs`).
    pub(crate) view: AccountsView,
    /// The agent the Rules tab shows.
    pub(crate) rules_provider: &'static str,
    /// The agents whose Install & sign in waits for its install to open the browser.
    pub(crate) install_then_sign_in: HashSet<&'static str>,
    /// Every other computer's accounts as an account's Computers list last read them, by
    /// computer (`local` for this one), with when the read started (`computers.rs`).
    pub(crate) computer_reads: HashMap<String, (computers::ComputerRead, std::time::Instant)>,
}

/// Where the page's machine pick stands.
enum MachineShown {
    Local,
    Remote,
    /// Picked (or opened on, from a remote session's Reconnect) but not connected: its name.
    Unreachable(String),
}

/// The focused pane the page shows over its tabs (`overview.rs`); `None` shows the tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pane {
    /// A saved account (its id).
    Account(String),
    /// A provider's rules for new sessions and limits.
    Rules(&'static str),
    /// Add account's second step for Claude or Codex: another saved account's sign-in.
    Add(&'static str),
    /// Add account's first step: the agent to add (`add_wizard.rs`).
    AddWizard,
    /// The receipt after a sign-in added this account (its id).
    Added(String),
    /// Add account's second step for Grok Build, Copilot, Antigravity or Cursor: its own CLI's
    /// sign-in on this computer, then its usage entry (`add_wizard.rs`).
    AddUsage(&'static str),
    /// Add a CLIProxyAPI hub.
    AddHub,
    /// Set up a CLIProxyAPI hub on this or a connected computer (`hub_setup.rs`).
    SetUpHub,
    /// Set up a hub's first step: create a new hub or connect one you run (`hub_wizard.rs`).
    HubWizard,
    /// A saved CLIProxyAPI hub (its id).
    Hub(String),
    /// One account a hub pools (its row id), read only.
    HubAccount(String),
}

impl super::HoldsUnsavedInput for AccountsTab {
    /// A Remove confirmation or an Uninstall confirmation is open (account edits save as they are
    /// made, and adding an account asks nothing to type).
    fn holds_unsaved_input(&self, _cx: &gpui::App) -> bool {
        self.editors.values().any(|draft| draft.remove)
            || self.helpers.confirm_uninstall.is_some()
            || self.hub_drafts.values().any(|draft| draft.remove)
            || self.hub_drafts.get("new").is_some_and(|draft| {
                !draft.client_key.is_empty() || !draft.management_key.is_empty()
            })
    }
}

impl SettingsPage for AccountsTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

impl AccountsTab {
    pub(crate) fn new(
        store: Entity<SettingsStore>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // The page view outlives a switch to another page, which is when it closes and reopens.
        cx.observe(&store, |page, _, cx| {
            page.sync_active(cx);
            cx.notify();
        })
        .detach();
        // CDXC:Settings 2026-09-08 DECISION: Refresh accounts every time the Accounts page opens and show loading on the Refresh accounts button itself.
        let client = cx.new(|cx| AccountsClient::new(store.clone(), true, cx));
        cx.observe(&client, |_, _, cx| cx.notify()).detach();
        // Settings closing drops the page with a sign-in still running in the browser.
        cx.on_release(|page: &mut Self, cx| page.hand_off_sign_ins(cx))
            .detach();
        cx.observe_window_activation(window, |page: &mut Self, window, cx| {
            if window.is_window_active() {
                page.client
                    .update(cx, |client, cx| client.refresh_on_focus(cx));
            }
        })
        .detach();
        let mut page = Self {
            store,
            fields: FieldStates::default(),
            client,
            guide: None,
            guide_focus: cx.focus_handle(),
            pane: None,
            connected: None,
            pending_job: None,
            completed_jobs: Default::default(),
            duplicate: None,
            setup_poll: None,
            helpers: HelperToolsState::default(),
            editors: HashMap::new(),
            setups: HashMap::new(),
            flows: HashMap::new(),
            copied: None,
            was_active: false,
            preview_applied: false,
            masked_inputs: HashMap::new(),
            hub_drafts: HashMap::new(),
            cliproxy_card_collapsed: !cliproxy_guide::cliproxy_card_expanded_this_run(),
            cliproxy_guide_open: false,
            cliproxy_guide_needs_focus: false,
            cliproxy_guide_focus: cx.focus_handle(),
            cliproxy_enabling: false,
            hub_oauth: None,
            hub_oauth_seq: 0,
            hub_account_remove: None,
            hub_setup: hub_setup::HubSetup::default(),
            pending_hub_sign_in: None,
            hub_wizard_have: false,
            hub_wizard_step_two: false,
            add_wizard_pick: "claude",
            add_wizard_step_two: false,
            cli_login: None,
            commit_inputs: HashSet::new(),
            claude_ai_polling: false,
            pending_reconnect: None,
            open_menu: None,
            usage_sign_in: None,
            antigravity_sign_in: None,
            antigravity_looked: None,
            shown_machine: None,
            sign_ins_details: false,
            change_access: false,
            view: AccountsView::Overview,
            rules_provider: "claude",
            install_then_sign_in: HashSet::new(),
            computer_reads: HashMap::new(),
        };
        // Opened on a machine (a remote session's Reconnect, or a pick made on another page): the
        // page starts there, so the pane and sign-in the opener asked for are kept.
        let picked = page.store.read(cx).picked_machine().map(str::to_string);
        page.shown_machine = picked.clone();
        page.client
            .update(cx, |client, cx| client.show_machine(picked, cx));
        page.restore_open_form(cx);
        // An account toast's Open Accounts opens on that agent's accounts and rules.
        if let Some(provider) = page
            .store
            .read(cx)
            .request()
            .initial_accounts_provider
            .as_deref()
            .and_then(|provider| data::PROVIDERS.into_iter().find(|known| *known == provider))
        {
            page.view = AccountsView::Rules;
            page.rules_provider = provider;
        }
        // A Reconnect in the usage panel or the chat's Accounts & limits panel opens here on that
        // account with its sign-in started.
        if let Some(account_id) = page
            .store
            .read(cx)
            .request()
            .initial_accounts_reconnect
            .clone()
        {
            page.pane = Some(Pane::Account(account_id.clone()));
            page.pending_reconnect = Some(account_id);
        }
        // A computer row's settings button in the usage pop-up opens that account's page on that
        // computer, its usage there included.
        if let Some(account_id) = page
            .store
            .read(cx)
            .request()
            .initial_accounts_account
            .clone()
        {
            page.pane = Some(Pane::Account(account_id));
        }
        // Back to Settings after a claude.ai sign-in returns to that account.
        if let Some(account_id) = claude_ai_wait::take_reopen_account() {
            page.pane = Some(Pane::Account(account_id));
        }
        page
    }

    /// Once the accounts are read, starts the sign-in a Reconnect outside the page asked for. An
    /// account that needs none (signed in again meanwhile) or is gone just shows.
    fn start_pending_reconnect(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.pending_reconnect.as_ref() else {
            return;
        };
        let Some(data) = self.client.read(cx).data.as_ref() else {
            return;
        };
        let account = data
            .accounts()
            .into_iter()
            .find(|account| account.id() == *id && account.needs_sign_in());
        self.pending_reconnect = None;
        match account {
            // A Cursor, Antigravity or Copilot account signs in through its own flow (its Sign in again).
            Some(account) if account.usage_only() => {
                self.start_usage_sign_in(&account.provider(), Some(account.id()), cx)
            }
            Some(account) => self.start_reconnect(&account, cx),
            None => {}
        }
    }

    /// The saved name of the remote machine the page shows, `None` for this computer.
    pub(crate) fn shown_machine_name(&self, cx: &App) -> Option<String> {
        let machine = self.client.read(cx).machine()?;
        Some(
            super::machine_picker::machine_status(self.store.read(cx), machine)
                .map(|(name, _)| name)
                .unwrap_or_else(|| machine.to_string()),
        )
    }

    /// Follows the machine picker: a new pick starts the page over on that machine (its
    /// accounts, panes and sign-ins), and a picked machine that isn't connected is named instead
    /// of being swapped for this computer, so a Reconnect for it never signs in this computer.
    fn sync_machine(&mut self, cx: &mut Context<Self>) -> MachineShown {
        let picked = self.store.read(cx).picked_machine().map(str::to_string);
        if picked != self.shown_machine {
            self.shown_machine = picked.clone();
            self.pane = None;
            self.pending_job = None;
            self.completed_jobs.clear();
            self.duplicate = None;
            self.connected = None;
            self.flows.clear();
            self.cli_login = None;
            self.install_then_sign_in.clear();
            self.editors.clear();
            self.setups.clear();
            self.open_menu = None;
            self.hub_oauth = None;
            self.hub_account_remove = None;
            self.client
                .update(cx, |client, cx| client.show_machine(picked.clone(), cx));
        }
        let Some(machine) = picked else {
            return MachineShown::Local;
        };
        match super::machine_picker::machine_status(self.store.read(cx), &machine) {
            Some((_, Some(true) | None)) => MachineShown::Remote,
            Some((name, Some(false))) => MachineShown::Unreachable(name),
            None => MachineShown::Unreachable(machine),
        }
    }

    /// The Accounts section for a machine that can't be reached (Q2781): what to do, and no
    /// button that can't work.
    fn render_unreachable_section(&mut self, name: &str, cx: &mut Context<Self>) -> AnyElement {
        let p = self.store.read(cx).palette();
        let show_here = settings_sized_button(
            &p,
            "accounts-show-this-computer",
            "Show this computer's accounts",
            None,
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            false,
            None,
            |page: &mut Self, _window, cx| {
                page.pending_reconnect = None;
                let store = page.store.clone();
                store.update(cx, |store, cx| store.set_picked_machine(None, cx));
            },
            cx,
        );
        settings_section(
            &p,
            "Configuration",
            None,
            None,
            vec![settings_list_item(
                &p,
                Some(super::super::fields::ListItemStatus::Warning),
                None,
                format!("Can't reach {name} right now"),
                Some(
                    div()
                        .child(format!(
                            "Its accounts sign in there. Reconnect them in Ghostex on {name}, or come back once it's connected."
                        ))
                        .into_any_element(),
                ),
                Some(show_here),
            )],
        )
        .map(IntoElement::into_any_element)
        .unwrap_or_else(|| div().into_any_element())
    }

    /// Whether this page masks account emails: Hide emails, or screenshot mode
    /// (CDXC:ScreenshotMode 2026-12-16 in app/screenshot_mode.rs).
    pub(crate) fn hide_emails(&self, cx: &App) -> bool {
        let store = self.store.read(cx);
        store.bool("hideAccountEmails") || store.bool("screenshotMode")
    }

    /// The page opened (read the accounts, watch sign-ins, read the helper tools) or closed.
    fn sync_active(&mut self, cx: &mut Context<Self>) {
        let active = self.store.read(cx).active_tab() == SettingsTabId::Accounts;
        if active == self.was_active {
            return;
        }
        self.was_active = active;
        self.client
            .update(cx, |client, cx| client.set_active(active, cx));
        if !active {
            self.hand_off_sign_ins(cx);
            self.setup_poll = None;
            self.helpers.poll = None;
            for flow in self.flows.values_mut() {
                flow.poll = None;
            }
            if let Some(flow) = self.hub_oauth.as_mut() {
                flow.poll = None;
            }
            return;
        }
        sign_in_watch::stop();
        // The machine picker and the can't-reach line need the machines' connection states.
        super::machine_picker::request_machine_states(&self.store, cx);
        if !self.client.read(cx).connected(cx) {
            return;
        }
        self.poll_setup_jobs(cx);
        self.setup_poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(SETUP_POLL).await;
                if this
                    .update(cx, |page, cx| page.poll_setup_jobs(cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
        self.load_helper_tools(false, false, cx);
    }

    /// The manager's watch: the sign-in in progress, and a finished one highlights and opens its
    /// account.
    ///
    /// CDXC:AgentProviders 2026-09-08 DECISION:
    /// Finishing login reopens Settings at Accounts, even if the user left Settings while the browser was open. The account is already registered before this completion is announced.
    /// This watch runs while the Accounts page is open; a sign-in still running when the page closes is watched by `sign_in_watch`, which reopens Settings at Accounts when it completes.
    fn poll_setup_jobs(&mut self, cx: &mut Context<Self>) {
        if self.sign_ins_denied(cx) {
            return;
        }
        let this = cx.weak_entity();
        let source = self.client.read(cx).machine().map(str::to_string);
        let params = json!({ "operation": "setupStatus", "owner": client::ACCOUNT_SETUP_OWNER });
        client::AccountsClient::call(
            &self.client.clone(),
            params,
            move |result, cx| {
                let Ok(state) = result else {
                    return;
                };
                let jobs: Vec<Value> = state["setupJobs"].as_array().cloned().unwrap_or_default();
                let _ = this.update(cx, |page, cx| {
                    if source.as_deref() != page.client.read(cx).machine()
                        || page.sign_ins_denied(cx)
                    {
                        return;
                    }
                    page.pending_job = jobs
                        .iter()
                        .filter(|job| {
                            !matches!(job["status"].as_str(), Some("complete" | "failed"))
                        })
                        .next_back()
                        .cloned();
                    if let Some(job) = &page.pending_job
                        && let Some(provider) = data::PROVIDERS
                            .into_iter()
                            .find(|provider| job["provider"] == *provider)
                        && let Some(id) = job["id"].as_str()
                        && !page.completed_jobs.contains(id)
                    {
                        let key = job["accountId"]
                            .as_str()
                            .map(|id| format!("reconnect:{id}"))
                            .unwrap_or_else(|| format!("setup:{provider}:new"));
                        page.flows.entry(key.clone()).or_insert_with(|| {
                            connect::FlowState::new(String::new(), true, Some(job.clone()))
                        });
                        page.ensure_flow_poll(&key, cx);
                    }
                    if let Some(job) = jobs
                        .iter()
                        .rfind(|job| job["status"] == "complete" && job["acknowledged"] != true)
                    {
                        page.finish_setup(job, cx);
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// The page is leaving with sign-ins still running: watch them from outside the page
    /// (`sign_in_watch`).
    fn hand_off_sign_ins(&self, cx: &mut App) {
        let mut job_ids: Vec<String> = self
            .flows
            .values()
            .filter_map(|flow| flow.job.as_ref())
            .chain(self.pending_job.as_ref())
            .filter(|job| !matches!(job["status"].as_str(), Some("complete" | "failed")))
            .filter_map(|job| job["id"].as_str().map(str::to_string))
            .collect();
        job_ids.sort();
        job_ids.dedup();
        // The watch reopens this computer's Settings; another computer's sign-in ends with the page.
        if !job_ids.is_empty()
            && self.client.read(cx).connected(cx)
            && self.client.read(cx).machine().is_none()
        {
            sign_in_watch::watch(self.store.read(cx).host(), job_ids, cx);
        }
    }

    /// `request(params)` of the manager: a mutation whose answer is the new state.
    pub(crate) fn account_request(
        &mut self,
        params: Value,
        done: Option<Box<dyn FnOnce(bool, &mut App)>>,
        cx: &mut Context<Self>,
    ) {
        self.client
            .update(cx, |client, cx| client.request(params, done, cx));
    }

    /// `showAccountFlowToast`.
    pub(crate) fn flow_toast(&self, title: &str, description: &str, cx: &mut App) {
        self.store
            .update(cx, |store, cx| store.toast("info", title, description, cx));
    }

    /// The preview binary's state: the rows and dialogs no open message reaches.
    fn apply_preview_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.preview_applied {
            return;
        }
        let Some(state) = self.store.read(cx).request().preview_state.clone() else {
            self.preview_applied = true;
            return;
        };
        if self.client.read(cx).data.is_none()
            && !matches!(state.as_str(), "accounts-error" | "accounts-loading")
        {
            return;
        }
        self.preview_applied = true;
        self.apply_preview_pane(&state, window, cx);
        cx.notify();
    }

    /// Shows `pane`. Leaving an account saves what its focused field still holds and forgets its
    /// draft, so returning starts fresh; a finished sign-in's flow is dropped too.
    pub(crate) fn select_pane(&mut self, pane: Pane, cx: &mut Context<Self>) {
        self.hub_wizard_step_two = matches!(pane, Pane::SetUpHub | Pane::AddHub)
            && (self.pane == Some(Pane::HubWizard)
                || (self.hub_wizard_step_two && self.pane.as_ref() == Some(&pane)));
        self.add_wizard_step_two = matches!(pane, Pane::Add(_) | Pane::AddUsage(_))
            && (self.pane == Some(Pane::AddWizard)
                || (self.add_wizard_step_two && self.pane.as_ref() == Some(&pane)));
        self.reset_navigation(cx);
        if !matches!(pane, Pane::Add(_)) {
            self.install_then_sign_in.clear();
        }
        if self.pane.as_ref() != Some(&pane) {
            self.leave_cli_login_step(cx);
        }
        if self.pane.as_ref() == Some(&pane) {
            return;
        }
        if let Some(Pane::Account(id)) = self.pane.clone() {
            // A sign-in that ended stays on its pane only; one that runs keeps going.
            self.antigravity_looked = None;
            if self
                .antigravity_sign_in
                .as_ref()
                .is_some_and(|flow| !flow.running())
            {
                self.antigravity_sign_in = None;
            }
            self.commit_editor(&id, cx);
            self.editors.remove(&id);
            let key = format!("reconnect:{id}");
            if self
                .flows
                .get(&key)
                .and_then(|flow| flow.job.as_ref())
                .is_none_or(|job| !connect::job_active(job))
                && self.flows.get(&key).is_none_or(|flow| !flow.starting)
            {
                self.flows.remove(&key);
            }
        }
        if let Pane::Add(provider) = &pane {
            // CDXC:AgentProviders 2026-10-04 WHY: the setup flow is keyed per provider and keeps its finished job, so without this reset a second Add account showed the first add's "Account connected" message instead of the sign-in button.
            self.reset_setup_flows(provider);
            self.setups.remove(*provider);
        }
        self.pane = Some(pane);
        cx.notify();
    }

    // The global watch and the foreground pane can receive the same completion, in either order.
    fn finish_setup(&mut self, job: &Value, cx: &mut Context<Self>) {
        let (Some(job_id), Some(id)) = (
            job["id"].as_str(),
            job["accountId"].as_str().filter(|id| !id.is_empty()),
        ) else {
            return;
        };
        if self.sign_ins_denied(cx)
            || job["acknowledged"] == true
            || !self.completed_jobs.insert(job_id.to_owned())
        {
            return;
        }
        let repair = job["reconnect"].as_bool().unwrap_or_else(|| {
            self.flows
                .get(&format!("reconnect:{id}"))
                .and_then(|flow| flow.job.as_ref())
                .is_some_and(|j| j["id"] == job_id)
        });
        self.flows
            .retain(|_, flow| flow.job.as_ref().is_none_or(|j| j["id"] != job_id));
        self.guide = None;
        self.duplicate = (!repair && job["alreadySaved"] == true).then(|| id.to_owned());
        self.select_pane(
            if repair {
                Pane::Account(id.to_owned())
            } else {
                Pane::Added(id.to_owned())
            },
            cx,
        );
        self.mark_connected(id.to_owned(), cx);
        client::AccountsClient::call(
            &self.client,
            json!({"operation":"setupAcknowledge","owner":client::ACCOUNT_SETUP_OWNER,"jobId":job_id}),
            |_, _| {},
            cx,
        );
    }
    /// The account's pane says Connected for six seconds and the list is read again.
    pub(crate) fn mark_connected(&mut self, account_id: String, cx: &mut Context<Self>) {
        let id = account_id.clone();
        let clear = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(6)).await;
            let _ = this.update(cx, |page, cx| {
                if page
                    .connected
                    .as_ref()
                    .is_some_and(|(shown, _)| *shown == id)
                {
                    page.connected = None;
                    page.flows.remove(&format!("reconnect:{id}"));
                    cx.notify();
                }
            });
        });
        let (client, store) = (self.client.clone(), self.store.clone());
        let added = account_id.clone();
        let newly_added =
            matches!(self.pane, Some(Pane::Added(_))) && self.duplicate.as_ref() != Some(&added);
        let this = cx.weak_entity();
        self.editors.remove(&account_id);
        self.connected = Some((account_id, clear));
        self.client.update(cx, |client_state, cx| {
            client_state.request(
                json!({ "operation": "list", "refresh": true }),
                Some(Box::new(move |ok, cx| {
                    if ok {
                        let _ = this.update(cx, |page, _| {
                            page.editors.remove(&added);
                        });
                        if newly_added {
                            show_added_account_in_sidebar(&client, &store, |a| a.id() == added, cx);
                        }
                    }
                })),
                cx,
            )
        });
        cx.notify();
    }

    /// The focused pane shown: the chosen one while it still exists; `None` shows the tab.
    pub(crate) fn effective_pane(
        &self,
        data: &data::AccountsState,
        providers: &[&str],
    ) -> Option<Pane> {
        let exists = |pane: &Pane| match pane {
            Pane::Account(id) => data.accounts().iter().any(|account| {
                account.id() == *id
                    && account.registered()
                    && (account.usage_only() || providers.contains(&account.provider().as_str()))
            }),
            Pane::Added(id) => data.accounts().iter().any(|account| {
                account.id() == *id
                    && (account.usage_only() || providers.contains(&account.provider().as_str()))
            }),
            Pane::Rules(provider) | Pane::Add(provider) => providers.contains(provider),
            Pane::AddWizard | Pane::AddUsage(_) => true,
            Pane::AddHub => data.hubs().is_some(),
            Pane::SetUpHub | Pane::HubWizard => true,
            Pane::Hub(id) => data.hub(id).is_some(),
            Pane::HubAccount(id) => data.hub_account(id).is_some(),
        };
        self.pane.clone().filter(exists)
    }

    /// CDXC:Settings 2026-12-12 DECISION: the approved Privacy page shows this section directly below What Ghostex reads, superseding the 2026-11-27 power-user fold here.
    /// It was named Screen sharing until 2026-12-14 (Q1563), then Screenshot privacy; since 2026-12-16 it is Broadcast privacy, as OrcDev grew Screenshot mode into Broadcast mode (CDXC:ScreenshotMode 2026-12-16 in app/screenshot_mode.rs).
    fn render_screen_sharing_section(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.store.read(cx).palette();
        let (hide_switch, screenshot_mode, auto_on, values) = {
            let store = self.store.read(cx);
            (
                store.bool("hideAccountEmails"),
                store.bool("screenshotMode"),
                store.bool("broadcastAutoOn"),
                store.values(),
            )
        };
        let rows: Vec<AnyElement> = vec![
            toggle_field_with(
                &p,
                "hide-account-emails",
                RowSpec::new("Hide emails")
                    .hint(
                        "Mask addresses but keep account names.",
                    )
                    .keyed(&values, "hideAccountEmails"),
                hide_switch,
                Some(super::super::fields::reset_key::<Self>("hideAccountEmails")),
                |page: &mut Self, next, _window, cx| {
                    let store = page.store.clone();
                    store.update(cx, |store, cx| {
                        store.update_setting("hideAccountEmails", json!(next), cx)
                    });
                },
                cx,
            ),
            // CDXC:ScreenshotMode 2026-12-16 DECISION in app/screenshot_mode.rs.
            toggle_field_with(
                &p,
                "screenshot-mode",
                RowSpec::new("Broadcast mode")
                    .hint(
                        "Hide emails, keys, IPs, hosts, account names and your home folder on screen, and cover web pages until you allow them. Syncs to your other computers and your phone. It can't catch everything: pictures, other apps and passwords that look like words still show.",
                    )
                    .keyed(&values, "screenshotMode"),
                screenshot_mode,
                Some(super::super::fields::reset_key::<Self>("screenshotMode")),
                |page: &mut Self, next, _window, cx| {
                    let store = page.store.clone();
                    store.update(cx, |store, cx| {
                        store.update_setting(
                            "screenshotMode",
                            json!(next),
                            cx,
                        )
                    });
                },
                cx,
            ),
            // CDXC:ScreenshotMode 2026-12-19 DECISION in app/screenshot_mode.rs.
            toggle_field_with(
                &p,
                "broadcast-auto-on",
                RowSpec::new("Turn on Broadcast mode automatically")
                    .hint(
                        "While Ghostex shares this computer's screen, or your phone records its screen. It turns off again when that stops.",
                    )
                    .keyed(&values, "broadcastAutoOn"),
                auto_on,
                Some(super::super::fields::reset_key::<Self>("broadcastAutoOn")),
                |page: &mut Self, next, _window, cx| {
                    let store = page.store.clone();
                    store.update(cx, |store, cx| {
                        store.update_setting("broadcastAutoOn", json!(next), cx)
                    });
                },
                cx,
            ),
        ];
        settings_section(&p, "Broadcast privacy", None, None, rows)
            .map(IntoElement::into_any_element)
    }

    /// `None` when it has no rows (accounts read, nothing to set up): an empty block only left a gap
    /// above the next section.
    fn render_accounts_section(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.store.read(cx).palette();
        let hide = self.hide_emails(cx);
        let (connected, data, error, busy) = {
            let client = self.client.read(cx);
            (
                client.connected(cx),
                client.data.is_some(),
                client.error.clone(),
                client.busy,
            )
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        if connected && data {
            let setup = self.render_helper_setup_rows(&p, cx);
            rows.splice(0..0, setup);
        }
        if !connected {
            rows.push(settings_list_item(
                &p,
                None,
                None,
                "No computer connected",
                Some(
                    div()
                        .child(ghostex_i18n::tr(
                            "Connect to a computer to manage its accounts.",
                        ))
                        .into_any_element(),
                ),
                None,
            ));
        }
        if connected && !error.is_empty() {
            let retry = settings_sized_button(
                &p,
                "accounts-try-again",
                "Try again",
                None,
                None,
                SizedButtonVariant::Outline,
                SizedButtonSize::Sm,
                false,
                None,
                |page: &mut Self, _window, cx| {
                    page.account_request(json!({ "operation": "list", "refresh": true }), None, cx)
                },
                cx,
            );
            rows.push(settings_list_item(
                &p,
                Some(super::super::fields::ListItemStatus::Warning),
                None,
                "Accounts could not be read",
                // The reason in plain words; the CLI's own text ("cswap list failed: …") only
                // under Details (User, Q2021 on the remote tile audit page).
                Some(
                    gpui_component::v_flex()
                        .gap(gpui::px(4.0))
                        .child(div().child(
                            if error.to_ascii_lowercase().contains("permission denied") {
                                "Ghostex wasn't allowed to read your saved accounts."
                            } else {
                                "Ghostex couldn't read your saved accounts."
                            },
                        ))
                        .child(super::super::fields::notice::raw_details(
                            &p,
                            "accounts-read-error",
                            widgets::account_text(&error, hide),
                            &self.store,
                        ))
                        .into_any_element(),
                ),
                Some(retry),
            ));
        }
        if connected && !data && error.is_empty() {
            rows.push(settings_list_item(
                &p,
                None,
                None,
                if busy {
                    "Reading saved accounts and usage…"
                } else {
                    "Account information is unavailable."
                },
                None,
                None,
            ));
        }
        // The page's ⋯ menu and Refresh sit in the toolbar and under the accounts (overview.rs).
        settings_section(&p, "Setup", None, None, rows).map(IntoElement::into_any_element)
    }
}

impl Render for AccountsTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // First, so a page opened on another machine never reads this computer's accounts.
        let shown = self.sync_machine(cx);
        self.sync_active(cx);
        self.apply_preview_state(window, cx);
        self.start_pending_reconnect(cx);
        self.drive_pending_hub_sign_in(cx);
        let (p, search, searching) = {
            let store = self.store.read(cx);
            (
                store.palette(),
                store.tab_search(SettingsTabId::Accounts),
                store.is_searching(),
            )
        };
        let mut blocks: Vec<PageBlock> = Vec::new();
        // CDXC:Settings 2026-12-12 DECISION: “the top part ... is supposed to be in privacy”.
        // Search routes to a single tab too. Never attach consent controls to the chooser.
        let matches_accounts = should_show_section(&search.section("accounts"), None);
        let reads = should_show_section(&search.section(agent_reads::SECTION), None);
        let sharing = should_show_section(&search.section("accounts-screen-sharing"), None);
        if searching && !matches_accounts && !reads && !sharing {
            {
                let store = self.store.clone();
                let matching: Vec<SettingsTabId> = rail_pages(self.store.read(cx))
                    .into_iter()
                    .map(|page| page.tab)
                    .collect();
                blocks.push(PageBlock::plain(render_no_matches(
                    &p,
                    SettingsTabId::Accounts,
                    &matching,
                    move |tab, _, cx| store.update(cx, |store, cx| store.set_active_tab(tab, cx)),
                )));
            }
            return settings_page(&self.store, SettingsTabId::Accounts, &p, blocks, cx);
        }
        let denied = self.sign_ins_denied(cx);
        if !self.offered_views(cx).contains(&self.view) {
            self.view = AccountsView::Overview;
        }
        if searching {
            let query = self.store.read(cx).search_query().to_lowercase();
            self.view = if ((reads || sharing) && !matches_accounts)
                || [
                    "privacy",
                    "hide email",
                    "hide account email",
                    "screenshot",
                    "outside ghostex",
                    "what ghostex reads",
                    "sign-ins",
                    "screenshot privacy",
                    "broadcast",
                    "stream",
                ]
                .iter()
                .any(|word| query.contains(word))
            {
                AccountsView::Privacy
            } else if !denied
                && ["install", "uninstall", "helper", "tools", "update"]
                    .iter()
                    .any(|term| query.contains(term))
            {
                AccountsView::Tools
            } else if !denied && (query.contains("hub") || query.contains("cliproxy")) {
                AccountsView::Hubs
            } else if !denied
                && (query.contains("reset")
                    || query.contains("rule")
                    || query.contains("at a limit"))
            {
                AccountsView::Rules
            } else {
                AccountsView::Overview
            };
        }
        if let MachineShown::Unreachable(name) = &shown
            && self.view != AccountsView::Privacy
        {
            let section = self.render_unreachable_section(name, cx);
            blocks.push(PageBlock::section("accounts", section));
            return settings_page(&self.store, SettingsTabId::Accounts, &p, blocks, cx);
        }
        let store = self.store.clone();
        if let Some(picker) = super::machine_picker::render_machine_picker_described(
            self,
            &p,
            &store,
            |shown| match shown {
                Some(name) => format!(
                    "Showing the accounts saved on {name}. Sign-ins run there, and their sign-in page opens here."
                ),
                None => "Pick a connected computer to see its accounts and sign them in from here."
                    .to_string(),
            },
            window,
            cx,
        ) {
            blocks.push(PageBlock::section("accounts-machine", picker));
        }
        if self.shown_machine.is_some()
            && let Some(name) =
                super::machine_picker::picked_machine_choice(&self.store.clone(), cx)
                    .map(|c| c.name)
            && let Some(note) = super::follow_main::picked_follows_this_section(
                self,
                &p,
                "syncAccounts",
                "Saved accounts and their settings",
                &name,
                cx,
            )
        {
            blocks.push(PageBlock::section("followMain", note));
        }
        if self.shown_machine.is_none()
            && !searching
            && let Some(row) = super::follow_main::follow_main_section(
                self,
                &p,
                "syncAccounts",
                "Saved accounts and their settings",
                cx,
            )
        {
            blocks.push(PageBlock::section("accounts-follow-main", row));
        }
        // Don't allow on the sign-ins row: Ghostex reads no Claude or Codex account, so their
        // settings and accounts are left out instead of showing as empty; Cursor, Copilot and
        // Antigravity stay
        // (CDXC:AgentDataAccess 2026-11-29 in server/src/agent_data_access.rs).
        let data = self.client.read(cx).data.clone();
        let providers = self.sign_in_providers(cx);
        // A denial can arrive from another computer while this page is open.
        if denied {
            self.install_then_sign_in.clear();
            self.flows.clear();
            self.pending_job = None;
        }
        // An account toast's Open Accounts (and the preview) still name a provider's rules pane.
        if !denied
            && !searching
            && let Some(Pane::Rules(provider)) = self.pane.clone()
        {
            self.view = overview::AccountsView::Rules;
            self.rules_provider = provider;
            self.pane = None;
        }
        let focused = data
            .as_ref()
            .and_then(|data| self.effective_pane(data, providers));
        let view = self.view;
        if focused.is_none() || searching {
            let fresh = !denied
                && view == AccountsView::Overview
                && data.as_ref().is_some_and(|data| {
                    providers
                        .iter()
                        .chain(data::USAGE_PROVIDERS.iter())
                        .all(|provider| data.listed(provider).is_empty())
                        && data.hubs().is_none_or(|hubs| hubs.is_empty())
                });
            blocks.push(PageBlock::plain(self.render_toolbar(&p, fresh, cx)));
        }
        match (&focused, &data) {
            (Some(pane), Some(data)) if !searching => {
                let focused = self.render_focused_pane(&p, pane.clone(), data, window, cx);
                blocks.push(PageBlock::section("accounts-focused", focused));
            }
            _ => {
                if !denied
                    && matches!(view, overview::AccountsView::Overview)
                    && let Some(section) = self.render_accounts_section(cx)
                {
                    blocks.push(PageBlock::section("accounts", section));
                }
                if denied && matches!(view, overview::AccountsView::Overview) {
                    blocks.push(PageBlock::section(
                        "accounts-access-off",
                        self.render_access_off_section(&p, cx),
                    ));
                }
                let sections: Vec<(String, AnyElement)> = match (view, &data) {
                    (overview::AccountsView::Overview, Some(data)) => {
                        self.render_overview(&p, data, window, cx)
                    }
                    (overview::AccountsView::Rules, Some(data)) => {
                        self.render_rules_view(&p, data, window, cx)
                    }
                    (overview::AccountsView::Privacy, _) => self.render_privacy_view(&p, cx),
                    (overview::AccountsView::Tools, _) => self.render_tools_view(&p, cx),
                    (overview::AccountsView::Hubs, data) => {
                        self.render_hubs_view(&p, data.as_ref(), cx)
                    }
                    _ => Vec::new(),
                };
                for (anchor, element) in sections {
                    blocks.push(PageBlock::section(anchor, element));
                }
            }
        }
        if let Some(guide) = self.render_guide(&p, window, cx) {
            blocks.push(PageBlock::plain(guide));
        }
        if let Some(guide) = self.render_cliproxy_guide(&p, window, cx) {
            blocks.push(PageBlock::plain(guide));
        }
        settings_page(&self.store, SettingsTabId::Accounts, &p, blocks, cx)
    }
}

/// Hands an account just added to the sidebar's usage strip, which otherwise picks it up on its
/// next 30-second read, and pins the strip (`added`, CDXC:Sidebar 2026-11-05 on
/// `update_titlebar_account_from_ui`). gxserver saves a new account as shown there
/// (CDXC:AgentProviders 2026-11-03 on `new_saved_account` in server/src/accounts/endpoint.rs); one
/// the list reports as hidden is left alone.
pub(crate) fn show_added_account_in_sidebar(
    client: &Entity<AccountsClient>,
    store: &Entity<SettingsStore>,
    is_added: impl Fn(&data::Account) -> bool,
    cx: &mut App,
) {
    let Some(account) = client
        .read(cx)
        .data
        .as_ref()
        .and_then(|data| data.accounts().into_iter().find(|a| is_added(a)))
    else {
        return;
    };
    if !account.show_in_titlebar() {
        return;
    }
    super::super::store::store_host_message(
        store,
        json!({ "type": "accountTitlebarChanged", "machineId": client.read(cx).machine().unwrap_or("local"), "account": account.raw, "added": true }),
        cx,
    );
}
