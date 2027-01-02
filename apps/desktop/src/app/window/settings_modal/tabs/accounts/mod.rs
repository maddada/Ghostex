//! The Accounts page, its own entry on the Settings rail: its frame, the pages behind More and the
//! focused pane every task opens in (`overview.rs`), the account lists (`rows.rs`), the More rows
//! (`more.rs`), an account's page (`editor.rs`, `sign_ins.rs`), the rules (`rules.rs`), Add
//! account's wizard (`add_wizard.rs`, `manager.rs`), the sign-in flows (`connect.rs`), Claude Swap /
//! Codex Swap (`helper_tools.rs`), and the Connect your accounts guide.
//!
//! CDXC:Settings 2026-09-28 WHY:
//! The page reads and changes accounts through the Settings host's gxserver call
//! (`/api/agentAccounts`) instead of the React page's `fetch` with the injected bootstrap, so it
//! works without CEF. Only this computer is offered, as the desktop's React page did
//! (`getAccountsConnections()` had one connection there).
mod add_wizard;
mod agent_reads;
mod air;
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
mod grok_page;
mod guide;
mod helper_tools;
mod hub_setup;
mod hub_wizard;
mod hubs;
mod hubs_intro;
#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod kept_tests;
mod list;
mod long_token;
mod manager;
mod menus;
mod more;
mod overview;
mod preview;
mod remembered_form;
mod resets_row;
mod rows;
mod rules;
mod settled;
pub(crate) mod sign_in_code_box;
mod sign_in_watch;
mod sign_ins;
mod to_come;
pub(crate) mod token_paste;
mod usage_flow;
mod views;
pub(crate) mod widgets;
mod workspace;
mod year_sign_in;
mod year_state;

use super::super::fields::{
    FieldStates, OpenMenu, SettingsPage, SizedButtonSize, SizedButtonVariant,
};
use super::super::fields::{settings_list_item, settings_section, settings_sized_button};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::rail::{rail_pages, render_no_matches};
use super::super::search::should_show_section;
use super::super::store::SettingsStore;
pub(crate) use agent_reads::sign_ins_denied;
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
use settled::Notice;
use std::collections::{HashMap, HashSet};
use std::time::Duration;
pub(crate) use to_come::{LISTS, SHAPE, shape};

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
    /// The focused task, or None for the page itself (`view`).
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
    /// The user pressed a sign-in button for it on this page, so it starts though the old one works.
    pending_anyway: bool,
    /// Sign in there was pressed: the computer the page goes to, and the account.
    sign_in_there: Option<(Option<String>, String)>,
    /// The ⋯ menu that is open (`menus.rs`).
    pub(crate) open_menu: Option<OpenMenu>,
    /// Remove was pressed on a Grok Bot page login's own page and waits for the answer.
    grok_login_remove: bool,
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
    /// The page shown while no focused pane is open (`overview.rs`).
    pub(crate) view: AccountsView,
    /// Where the accounts and the notices stand while the page is open (`settled.rs`).
    pub(crate) settled: settled::Settled,
    /// The agent whose rules More rules shows.
    pub(crate) rules_provider: &'static str,
    /// The agents whose Install & sign in waits for its install to open the browser.
    pub(crate) install_then_sign_in: HashSet<&'static str>,
    /// Every other computer's accounts as an account's Computers list last read them, by
    /// computer (`local` for this one), with when the read started (`computers.rs`).
    pub(crate) computer_reads: HashMap<String, (computers::ComputerRead, web_time::Instant)>,
    /// The rows drawn in an account's Sign-ins since its page opened. They stay until it is opened
    /// again, whatever the answers say (`computers.rs`, `long_token.rs`).
    pub(crate) sign_in_rows: HashSet<String>,
    /// The Claude accounts' one-year tokens, one account at a time (`long_token.rs`).
    long_tokens: long_token::LongTokens,
    /// Sign in to Claude once a year, all accounts and computers at once (`year_sign_in.rs`).
    pub(crate) year: year_state::YearSignIn,
}

/// Where the page's machine pick stands.
enum MachineShown {
    Local,
    Remote,
    /// Picked (or opened on, from a remote session's Reconnect) but not connected: its name.
    Unreachable(String),
}

/// The focused pane the page shows instead of itself (`overview.rs`); `None` shows the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pane {
    /// A saved account (its id).
    Account(String),
    /// Where a saved account is signed in, its number and Remove (its id, `sign_ins.rs`).
    SignIns(String),
    /// A Claude account's one-year sign-in (its id, `long_token.rs`).
    Token(String),
    /// A provider's rules for new chats and limits.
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
    /// Sign in once a year, and how it stands (`year_sign_in.rs`).
    YearSignIn,
    /// A saved CLIProxyAPI hub (its id).
    Hub(String),
    /// One account a hub pools (its row id), read only.
    HubAccount(String),
    /// One login of the Grok Bot page (its id, `grok_page.rs`).
    GrokLogin(String),
}

impl super::HoldsUnsavedInput for AccountsTab {
    /// A Remove confirmation, an Uninstall confirmation or a pasted token is open (account edits save as they are
    /// made, and adding an account asks nothing to type).
    fn holds_unsaved_input(&self, cx: &gpui::App) -> bool {
        self.editors.values().any(|draft| draft.remove)
            || self.long_tokens.holds_unsaved_input(cx)
            || self.helpers.confirm_uninstall.is_some()
            || self.grok_login_remove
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
        cx.observe(&client, |page: &mut Self, _, cx| {
            page.remember_rows(cx);
            cx.notify();
        })
        .detach();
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
            pending_anyway: false,
            sign_in_there: None,
            open_menu: None,
            grok_login_remove: false,
            usage_sign_in: None,
            antigravity_sign_in: None,
            antigravity_looked: None,
            shown_machine: None,
            sign_ins_details: false,
            change_access: false,
            view: AccountsView::Overview,
            settled: Default::default(),
            rules_provider: "claude",
            install_then_sign_in: HashSet::new(),
            computer_reads: HashMap::new(),
            sign_in_rows: HashSet::new(),
            long_tokens: Default::default(),
            year: year_state::YearSignIn::remembered(),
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
            .and_then(data::chat_provider)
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
            page.pane = Some(Pane::SignIns(account_id));
        }
        page
    }

    /// Once this visit has read the accounts, starts the sign-in a Reconnect outside the page asked
    /// for. An account that needs none (signed in again meanwhile) or is gone just shows, and the
    /// request ends when the user leaves the account's page.
    fn start_pending_reconnect(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.pending_reconnect.as_ref() else {
            return;
        };
        if !matches!(&self.pane, Some(Pane::Account(shown)) if shown == id) {
            self.pending_reconnect = None;
            self.pending_anyway = false;
            return;
        }
        let client = self.client.read(cx);
        let Some(data) = client.data.as_ref().filter(|_| client.answered) else {
            return;
        };
        let account = data
            .accounts()
            .into_iter()
            .find(|account| account.id() == *id);
        // A Cursor or Copilot account's first answer can be that it is still being read.
        if account
            .as_ref()
            .is_some_and(|account| account.status() == "loading")
        {
            return;
        }
        let anyway = std::mem::take(&mut self.pending_anyway);
        let account = account.filter(|account| {
            anyway || account.needs_sign_in() || account.on_token_since().is_some()
        });
        self.pending_reconnect = None;
        match account {
            // A Cursor, Antigravity or Copilot account signs in through its own flow (its Sign in again).
            Some(account) if account.usage_only() => self.reconnect_usage_account(&account, cx),
            Some(account) => self.start_reconnect(&account, cx),
            None => {}
        }
    }

    /// The computer the page shows, for an answer to check that it still does when it arrives:
    /// one that was asked for on the computer shown before is dropped.
    pub(crate) fn shown_computer(&self, cx: &App) -> Option<String> {
        self.client.read(cx).machine().map(str::to_string)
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
            // A sign-in asked for on the computer left behind never starts on this one: both can have
            // an account of the same id.
            self.pending_reconnect = None;
            self.pending_anyway = false;
            self.shown_machine = picked.clone();
            self.pane = None;
            self.pending_job = None;
            self.completed_jobs.clear();
            self.duplicate = None;
            self.connected = None;
            self.flows.clear();
            self.leave_cli_login_step(cx);
            // Each computer has an Antigravity sign-in of its own.
            self.usage_sign_in = None;
            self.antigravity_sign_in = None;
            self.antigravity_looked = None;
            self.install_then_sign_in.clear();
            self.editors.clear();
            self.setups.clear();
            self.settled.forget();
            self.open_menu = None;
            self.hub_oauth = None;
            self.hub_account_remove = None;
            self.client
                .update(cx, |client, cx| client.show_machine(picked.clone(), cx));
            // After the client, which sends the read to the computer it shows.
            self.reset_helper_tools(cx);
            if let Some((machine, id)) = self.sign_in_there.take()
                && machine == picked
            {
                self.pane = Some(Pane::Account(id.clone()));
                self.pending_reconnect = Some(id);
                self.pending_anyway = true;
            }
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
        // Gx Max has Back to this computer in the title (../computer_title.rs).
        let show_here = self.store.read(cx).request().air.then(|| {
            settings_sized_button(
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
                    let store = page.store.clone();
                    store.update(cx, |store, cx| store.set_picked_machine(None, cx));
                },
                cx,
            )
        });
        settings_section(
            &p,
            "",
            None,
            None,
            vec![settings_list_item(
                &p,
                Some(super::super::fields::ListItemStatus::Warning),
                None,
                ghostex_i18n::tr_args("Can't reach {computer} right now", &[("computer", name)]),
                Some(
                    div()
                        .child(ghostex_i18n::tr_args(
                            "Its accounts sign in there. Reconnect them in Ghostex on {computer}, or come back once it's connected.",
                            &[("computer", name)],
                        ))
                        .into_any_element(),
                ),
                show_here,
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
            // A sign-in asked for that hasn't started yet doesn't start on the way back.
            self.sign_in_there = None;
            self.pending_reconnect = None;
            self.pending_anyway = false;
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
        self.settled.forget();
        self.sign_in_rows.clear();
        sign_in_watch::stop();
        // The machine picker and the can't-reach line need the machines' connection states.
        super::machine_picker::request_machine_states(&self.store, cx);
        if !self.client.read(cx).connected(cx) {
            return;
        }
        self.show_asked_sign_in(cx);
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
        // With the accounts, not once they are drawn: its card stands above them.
        if !self.sign_ins_denied(cx) && !self.store.read(cx).request().air {
            self.year.visit(cx);
            self.read_year(cx);
        }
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
                let _ = this.update(cx, |page, cx| {
                    if source.as_deref() != page.client.read(cx).machine() {
                        return;
                    }
                    let Ok(state) = result else {
                        page.helpers.missed = true;
                        return;
                    };
                    page.reload_missed_helpers(cx);
                    if page.sign_ins_denied(cx) {
                        return;
                    }
                    let jobs: Vec<Value> =
                        state["setupJobs"].as_array().cloned().unwrap_or_default();
                    page.pending_job = jobs
                        .iter()
                        .filter(|job| {
                            !matches!(job["status"].as_str(), Some("complete" | "failed"))
                        })
                        .next_back()
                        .cloned();
                    if let Some(job) = &page.pending_job
                        && let Some(provider) =
                            job["provider"].as_str().and_then(data::chat_provider)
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
        self.leave_token_pane();
        if let Some(Pane::SignIns(id)) = &self.pane {
            self.editors.remove(id);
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

    /// The focused pane shown: the chosen one while it still exists; `None` shows the page.
    pub(crate) fn effective_pane(
        &self,
        data: &data::AccountsState,
        providers: &[&str],
        cx: &App,
    ) -> Option<Pane> {
        let exists = |pane: &Pane| match pane {
            Pane::Account(id) | Pane::SignIns(id) | Pane::Token(id) => {
                data.accounts().iter().any(|account| {
                    account.id() == *id
                        && account.registered()
                        && (account.usage_only()
                            || providers.contains(&account.provider().as_str()))
                })
            }
            Pane::Added(id) => data.accounts().iter().any(|account| {
                account.id() == *id
                    && (account.usage_only() || providers.contains(&account.provider().as_str()))
            }),
            Pane::Rules(provider) | Pane::Add(provider) => providers.contains(provider),
            Pane::AddWizard | Pane::AddUsage(_) => true,
            Pane::AddHub => data.hubs().is_some(),
            Pane::SetUpHub | Pane::HubWizard | Pane::YearSignIn => true,
            Pane::Hub(id) => data.hub(id).is_some(),
            Pane::HubAccount(id) => data.hub_account(id).is_some(),
            Pane::GrokLogin(id) => self.grok_login_exists(id, cx),
        };
        self.pane.clone().filter(exists)
    }

    /// The quiet line on What Ghostex reads that opens the Broadcast Mode page, where Hide emails and Broadcast
    /// mode moved (CDXC:ScreenshotMode 2026-12-23 in app/screenshot_mode.rs).
    fn render_broadcast_mode_line(
        &self,
        p: &super::super::palette::SettingsPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        gpui_component::h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap(gpui::px(6.0))
            .px(gpui::px(2.0))
            .child(
                div()
                    .text_size(gpui::px(13.0))
                    .text_color(p.muted)
                    .child(ghostex_i18n::tr(
                        "Looking for Hide emails or Broadcast mode?",
                    )),
            )
            .child(settings_sized_button(
                p,
                "accounts-open-broadcast-mode",
                "Open Broadcast Mode",
                None,
                Some("modals/settings/chevron-right.svg"),
                SizedButtonVariant::Ghost,
                SizedButtonSize::Sm,
                false,
                None,
                |page: &mut Self, _window, cx| {
                    let store = page.store.clone();
                    store.update(cx, |store, cx| {
                        // A search that found this line would leave the page it opens empty.
                        store.set_search_query(String::new(), cx);
                        store.set_active_tab(SettingsTabId::BroadcastMode, cx)
                    });
                },
                cx,
            ))
            .into_any_element()
    }

    /// The notices above the lists there would be now.
    fn settle_page(&mut self, cx: &mut Context<Self>) {
        let client = self.client.read(cx);
        // What was known the last time doesn't say yet who needs the user now.
        let data = client.data.clone().filter(|_| client.answered);
        if data.is_none() && !self.never_read(cx) {
            return;
        }
        let mut notices = Vec::new();
        for provider in data::CHAT_PROVIDERS {
            if self.helper_setup_needed(provider, cx).is_some() {
                notices.push(Notice::Setup(provider));
            }
            if self.flow_active(&format!("setup:{provider}:new")) {
                notices.push(Notice::Waiting(provider));
            }
        }
        match data {
            Some(data) => self.settled.settle(&data, notices),
            None => self.settled.begin(notices),
        }
    }

    /// The setup rows, `top` those above the lists, else those that came once the lists stood, with
    /// what a failed read said. `None` when it has no rows (nothing to set up): an empty block only
    /// left a gap above the next section.
    fn render_accounts_section(&mut self, top: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.store.read(cx).palette();
        let hide = self.hide_emails(cx);
        let (connected, error) = {
            let client = self.client.read(cx);
            (client.connected(cx), client.error.clone())
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        if connected {
            rows.extend(self.render_helper_setup_rows(&p, top, cx));
        }
        if !connected && top {
            rows.push(settings_list_item(
                &p,
                None,
                None,
                ghostex_i18n::tr("No computer connected"),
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
        // At the end, where it moves nothing. The line beside the page's title says it too and has Try
        // again (overview.rs); Gx Air has no such line.
        if connected && !error.is_empty() && !top {
            let retry = self.store.read(cx).request().air.then(|| {
                settings_sized_button(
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
                        page.account_request(
                            json!({ "operation": "list", "refresh": true }),
                            None,
                            cx,
                        )
                    },
                    cx,
                )
            });
            rows.push(settings_list_item(
                &p,
                Some(super::super::fields::ListItemStatus::Warning),
                None,
                ghostex_i18n::tr("Accounts could not be read"),
                Some(
                    gpui_component::v_flex()
                        .gap(gpui::px(4.0))
                        .child(div().child(ghostex_i18n::tr(overview::why_unread(&error))))
                        .child(super::super::fields::notice::raw_details(
                            &p,
                            "accounts-read-error",
                            widgets::account_text(&error, hide),
                            &self.store,
                        ))
                        .into_any_element(),
                ),
                retry,
            ));
        }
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
        if self.store.read(cx).request().air {
            return self.render_air(&shown, window, cx).into_any_element();
        }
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
        // Search routes to a single page too. Never attach consent controls to the chooser.
        let matches_accounts = should_show_section(&search.section("accounts"), None);
        let reads = should_show_section(&search.section(agent_reads::SECTION), None);
        if searching && !matches_accounts && !reads {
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
            self.view = if (reads && !matches_accounts)
                || [
                    "privacy",
                    "outside ghostex",
                    "what ghostex reads",
                    "sign-ins",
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
        // The wizard's steps stand alone.
        if self.shown_machine.is_none()
            && !searching
            && !matches!(self.pane, Some(Pane::YearSignIn))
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
        // Until the first answer the page stands on what the sidebar knows, with skeletons for the rest.
        let unread = self.never_read(cx);
        let data = self.client.read(cx).data.clone();
        let data = data.or_else(|| unread.then(|| self.sidebar_accounts(cx)));
        let to_come = (data.as_ref())
            .filter(|_| unread)
            .map(|known| self.rows_to_come(known, cx));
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
            .and_then(|data| self.effective_pane(data, providers, cx))
            .filter(|pane| !unread || to_come::stands_unread(pane));
        let view = self.view;
        // Opened on an account the sidebar doesn't show: its page's frame stands while it is read.
        let opening =
            (unread || data.is_none()) && focused.is_none() && self.pane.is_some() && !searching;
        if opening {
            let body = if unread {
                to_come::pane_to_come(&p)
            } else {
                let notice = self.render_accounts_section(true, cx);
                div().w_full().children(notice).into_any_element()
            };
            let frame = self.render_focused(&p, None, body, cx);
            blocks.push(PageBlock::section("accounts-focused", frame));
        } else if focused.is_none() || searching {
            let fresh = !denied
                && view == AccountsView::Overview
                && to_come.is_none_or(|rows| rows.is_empty())
                && data.as_ref().is_some_and(|data| {
                    providers
                        .iter()
                        .chain(data.usage_providers())
                        .all(|provider| data.listed(provider).is_empty())
                        && data.hubs().is_none_or(|hubs| hubs.is_empty())
                });
            blocks.push(PageBlock::plain(self.render_toolbar(&p, fresh, cx)));
        }
        match (&focused, &data) {
            _ if opening => {}
            (Some(pane), Some(data)) if !searching => {
                let focused = self.render_focused_pane(&p, pane.clone(), data, window, cx);
                blocks.push(PageBlock::section("accounts-focused", focused));
            }
            _ => {
                let overview = view == AccountsView::Overview;
                if overview {
                    self.settle_page(cx);
                }
                if !denied
                    && overview
                    && let Some(section) = self.render_accounts_section(true, cx)
                {
                    blocks.push(PageBlock::section("accounts", section));
                }
                if denied && overview {
                    blocks.push(PageBlock::section(
                        "accounts-access-off",
                        self.render_access_off_section(&p, cx),
                    ));
                }
                let sections: Vec<(String, AnyElement)> = match (view, &data) {
                    (overview::AccountsView::Overview, Some(data)) => {
                        self.render_overview(&p, data, to_come, window, cx)
                    }
                    (overview::AccountsView::Rules, Some(data)) => {
                        self.render_rules_view(&p, data, window, cx)
                    }
                    (overview::AccountsView::Privacy, _) => self.render_privacy_view(&p, cx),
                    (overview::AccountsView::Tools, _) => self.render_tools_view(&p, cx),
                    (overview::AccountsView::Hubs, data) => {
                        let read = data.as_ref().filter(|_| !unread);
                        self.render_hubs_view(&p, read, cx)
                    }
                    _ => Vec::new(),
                };
                for (anchor, element) in sections {
                    blocks.push(PageBlock::section(anchor, element));
                }
                if !denied && overview {
                    let late = [
                        ("accounts-waiting", self.render_late_sign_ins(&p, cx)),
                        ("accounts-late", self.render_accounts_section(false, cx)),
                    ];
                    for (anchor, section) in late {
                        blocks.extend(section.map(|section| PageBlock::section(anchor, section)));
                    }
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
