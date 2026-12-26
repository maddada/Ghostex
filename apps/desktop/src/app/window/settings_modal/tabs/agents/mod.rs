//! The Agents page: the Agent roles card at the top (Default agent, the agent for Ghostex's own prompts, Quick tasks model and
//! its custom command, Remember the agent you pick), the Agents card (a summary line when
//! something needs fixing, one row per agent with an on/off switch, drag to order, the "More
//! agents" grid of agents that are off and never used, the one-time tidy-up offer and "Add custom
//! agent"), the Defaults card and the Session resume hooks card. How agents ask before acting is
//! on Settings > Permissions (tabs/permissions.rs).
//!
//! With a remote machine picked at the top (../machine_picker.rs) the page shows that machine's
//! agent CLIs instead (remote_machine.rs).
//!
//! Like the React tab panel, the page forgets its view state (open rows, the form, CLI answers,
//! a dragged order) when another page is shown; hook status belongs to the modal and stays.
mod chips;
mod claude_context;
mod cli;
mod cli_switch;
mod compact_sizes;
mod config;
mod default_agent;
mod default_model_picker;
mod editor;
mod hooks_card;
mod idle_compaction;
mod inline_input;
pub(crate) mod logos;
mod memory;
pub(crate) mod model;
mod more_settings;
mod panel;
mod pi_messages;
mod remote_hooks;
mod remote_machine;
mod roster;
mod roster_data;
mod select;
mod skills;
mod status;
mod turn_on;

use super::super::fields::{FieldStates, SettingsPage, push_power_user_flags};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::rail::{rail_pages, render_no_matches};
use super::super::search::{RowTier, should_show_section};
use super::super::store::{SettingsStore, SettingsStoreEvent};
use super::{machine_picker, windows_link_notice};
use gpui::{
    AnyView, App, AppContext as _, Bounds, Context, Entity, FocusHandle, IntoElement,
    ParentElement as _, Pixels, Render, SharedString, Styled as _, Window, div,
};
use gpui_component::input::InputState;
use serde_json::json;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The icon paths the page draws (Tabler icons in assets/modals/settings/).
mod icons {
    pub(super) const ALERT_TRIANGLE: &str = "modals/settings/alert-triangle.svg";
    pub(super) const CHEVRON_DOWN: &str = "modals/settings/chevron-down.svg";
    pub(super) const CIRCLE_CHECK_FILLED: &str = "modals/settings/circle-check-filled.svg";
    pub(super) const CIRCLE_X: &str = "modals/settings/circle-x.svg";
    pub(super) const CODE_DOTS: &str = "modals/settings/code-dots.svg";
    pub(super) const COPY: &str = "modals/settings/copy.svg";
    pub(super) const ARROW_BACK_UP: &str = "modals/settings/arrow-back-up.svg";
    pub(super) const SPARKLES: &str = "modals/settings/sparkles.svg";
    pub(super) const DOTS: &str = "titlebar/dots.svg";
    pub(super) const DOWNLOAD: &str = "modals/settings/download.svg";
    pub(super) const EXTERNAL_LINK: &str = "modals/settings/external-link.svg";
    pub(super) const GRIP_VERTICAL: &str = "modals/settings/grip-vertical.svg";
    pub(super) const INFO_CIRCLE: &str = "modals/settings/info-circle.svg";
    pub(super) const MESSAGE_CIRCLE: &str = "modals/settings/message-circle.svg";
    pub(super) const PENCIL: &str = "modals/settings/pencil.svg";
    pub(super) const PLUS: &str = "modals/settings/plus.svg";
    pub(super) const REFRESH: &str = "modals/settings/refresh.svg";
    pub(super) const SEARCH: &str = "modals/settings/search.svg";
    pub(super) const SELECTOR: &str = "modals/settings/selector.svg";
    pub(super) const TRASH: &str = "modals/settings/trash.svg";
    pub(super) const X: &str = "modals/settings/x.svg";
}

/// The anchor of the Agents roster section (the `agentHooks` deep link lands on it).
const ROSTER_ANCHOR: &str = "agentList";
/// The anchor of the Session resume hooks card.
const HOOKS_ANCHOR: &str = "agentHooks";

/// Creates the Agents page view.
pub(crate) fn agents_tab_view(
    store: &Entity<SettingsStore>,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    cx.new(|cx| AgentsTab::new(store.clone(), window, cx))
        .into()
}

pub(crate) struct AgentsTab {
    store: Entity<SettingsStore>,
    fields: FieldStates,
    /// The page is the one shown (`isActive`).
    active: bool,
    /// `agentHookStatusLoading` of the modal host: set when a hook request is posted, cleared when
    /// a complete `agentHookStatus` arrives.
    hook_status_loading: bool,
    /// Agent ids whose row is expanded (CDXC:AgentHooks 2026-08-28: every row starts collapsed).
    expanded: Vec<String>,
    /// Agent ids whose open row shows its More settings (more_settings.rs).
    more_open: Vec<String>,
    /// A search found a row of Claude Code's Context group, so its panel shows open
    /// (claude_context.rs `search_opens_claude`).
    search_opens_claude: bool,
    /// A search found Messages sent while it works, so OMP's and Pi's panels show open
    /// (pi_messages.rs `search_opens_pi`).
    search_opens_pi: bool,
    /// The agents whose Compact idle chats switch a search found, so their panels show open
    /// (idle_compaction.rs `search_opens`).
    search_opens_idle_compaction: Vec<&'static str>,
    /// A search found Session mode, so Non-CLI-capable agent panels show open.
    search_opens_session_mode: bool,
    /// `draftAgentIds`: the order after a drop, until the synced roster catches up.
    draft_agent_ids: Option<Vec<String>>,
    synced_agent_ids: Vec<String>,
    /// The "Add custom agent" form at the end of the list.
    editor: Option<editor::AgentEditor>,
    /// gxserver's `agentRoster`: every agent, on and off, with when it was last used. `None`
    /// until read (or from an older gxserver), when the page falls back to `hud.agents`.
    roster: Option<Vec<model::AgentButton>>,
    /// gxserver's remembered per-agent last-used model (`agentModelPins`, family -> model id).
    agent_model_pins: HashMap<String, String>,
    roster_seq: u64,
    /// The `hud.agents` the roster was read against; a change re-reads it.
    roster_hud_signature: Option<String>,
    /// Switches flipped here whose write has not come back yet.
    pending_enabled: HashMap<String, bool>,
    /// The inline step a row shows right after it was turned on (install its CLI, or the
    /// one-time resume hook question).
    turn_on: HashMap<String, turn_on::TurnOnStep>,
    /// CLI agents whose resume hook installs once their CLI install finishes.
    hook_after_cli: HashSet<String>,
    /// The Name and Command inputs of expanded rows, keyed by input id.
    inline_inputs: HashMap<SharedString, Entity<InputState>>,
    /// "More agents" is open.
    more_agents_open: bool,
    /// The Session resume hooks card's ⋯ menu is open, and where its trigger was last drawn.
    hooks_menu_open: bool,
    hooks_menu_trigger: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Inline inputs whose text was saved and has not come back from gxserver yet.
    inline_committed: HashMap<SharedString, String>,
    /// Claude's and Codex's memory on the picked computer (memory.rs).
    memory: memory::MemoryState,
    /// Which Agent Sync agent each row is and whether it sees the Ghostex skill (skills.rs).
    skills: skills::SkillsState,
    /// The Uninstall hooks for all agents? confirmation is open (shares `confirm_focus`).
    confirming_uninstall_hooks: bool,
    /// What the i beside Offer to compact before sending opens is open (compact_sizes.rs; shares
    /// `confirm_focus`).
    compact_sizes_open: bool,
    confirm_focus: FocusHandle,
    cli: cli::CliModel,
    dropdowns: HashMap<SharedString, select::DropdownState>,
    /// `lastTargetedAgentsSectionRef`.
    last_targeted_section: Option<String>,
    /// The preview binary's page state was applied.
    preview_applied: bool,
    /// A dropdown to open on its next render (the preview binary's dropdown states).
    pending_open_dropdown: Option<String>,
    /// The remote machine the page shows (the machine picker's pick); `None` is this computer.
    shown_machine: Option<String>,
    shown_machine_name: Option<String>,
    /// The agent whose "Switch, no more passwords" confirmation shows (cli_switch.rs).
    cli_confirm_switch: Option<String>,
    /// The picked machine's hook status (remote_hooks.rs), its last failure, and a call in flight.
    remote_hooks: Option<serde_json::Value>,
    remote_hooks_error: Option<String>,
    remote_hooks_loading: bool,
    /// Each agent's Default model picker, by agent id (default_model_picker.rs).
    default_model_pickers: HashMap<String, default_model_picker::DefaultModelPicker>,
    /// The agent new chats start with and the projects that keep another one (default_agent.rs).
    default_agent_facts: super::super::model::DefaultAgentFacts,
    /// Which rows the Agent roles, Defaults, Home folder and hooks cards draw on this pass: the
    /// page body's (no Power User Flags) or the flags fold's. `None` draws every row (a remote
    /// machine's page).
    row_tier: Option<RowTier>,
}

impl AgentsTab {
    fn new(store: Entity<SettingsStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_in(&store, window, |page: &mut Self, _, window, cx| {
            page.sync_active(window, cx);
            page.follow_machine(cx);
            page.default_agent_refresh(cx);
            cx.notify();
        })
        .detach();
        // Chats started while Settings is behind the main window can change a project's agent.
        cx.observe_window_activation(window, |page: &mut Self, window, cx| {
            if window.is_window_active() {
                page.default_agent_refresh(cx);
            }
        })
        .detach();
        cx.subscribe(
            &store,
            |page: &mut Self, store, event: &SettingsStoreEvent, cx| {
                match event {
                    SettingsStoreEvent::HostPayload(kind) if kind == "agentHookStatus" => {}
                    _ => return,
                }
                {
                    // A partial post of the host's provider walk says `complete: false`.
                    let complete = store
                        .read(cx)
                        .host_payload("agentHookStatus")
                        .and_then(|payload| payload.get("complete"))
                        .and_then(serde_json::Value::as_bool)
                        != Some(false);
                    if complete {
                        page.hook_status_loading = false;
                    }
                    cx.notify();
                }
            },
        )
        .detach();
        // Back in Settings from the Agents Hub, the rows check the Ghostex skill again (skills.rs).
        cx.observe_window_activation(window, |page: &mut Self, window, cx| {
            if window.is_window_active() {
                page.recheck_skill_agents();
                page.cli_read_after_password(cx);
                cx.notify();
            }
        })
        .detach();
        let mut page = Self {
            store,
            fields: FieldStates::default(),
            active: false,
            hook_status_loading: false,
            expanded: Vec::new(),
            more_open: Vec::new(),
            search_opens_claude: false,
            search_opens_pi: false,
            search_opens_idle_compaction: Vec::new(),
            search_opens_session_mode: false,
            draft_agent_ids: None,
            synced_agent_ids: Vec::new(),
            editor: None,
            roster: None,
            agent_model_pins: HashMap::new(),
            roster_seq: 0,
            roster_hud_signature: None,
            pending_enabled: HashMap::new(),
            turn_on: HashMap::new(),
            hook_after_cli: HashSet::new(),
            inline_inputs: HashMap::new(),
            inline_committed: HashMap::new(),
            more_agents_open: false,
            hooks_menu_open: false,
            hooks_menu_trigger: Rc::new(Cell::new(None)),
            memory: Default::default(),
            skills: Default::default(),
            confirming_uninstall_hooks: false,
            compact_sizes_open: false,
            confirm_focus: cx.focus_handle(),
            cli: cli::CliModel::default(),
            dropdowns: HashMap::new(),
            last_targeted_section: None,
            preview_applied: false,
            pending_open_dropdown: None,
            shown_machine: None,
            shown_machine_name: None,
            cli_confirm_switch: None,
            row_tier: None,
            remote_hooks: None,
            remote_hooks_error: None,
            remote_hooks_loading: false,
            default_model_pickers: HashMap::new(),
            default_agent_facts: Default::default(),
        };
        page.follow_machine(cx);
        page.sync_active(window, cx);
        // The Add custom agent form the last visit left open (settings_modal/restore.rs).
        if let Some(form) = page.store.update(cx, |store, _| {
            store.open_forms_mut().take(SettingsTabId::Agents)
        }) {
            page.restore_editor(&form, window, cx);
        }
        page
    }

    /// Follows the shown page: entering it asks for hook status (once per modal) and the CLI list;
    /// leaving it drops the page's view state but the Add custom agent form, as the unmounted
    /// React tab panel did.
    fn sync_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.store.read(cx).active_tab() == SettingsTabId::Agents;
        if active == self.active {
            if active {
                self.follow_deep_link(cx);
            }
            return;
        }
        self.active = active;
        if !active {
            // The Add custom agent form stays: only its Cancel or Add agent forgets it
            // (CDXC:Settings 2026-10-16 in settings_modal/restore.rs).
            self.expanded.clear();
            self.more_open.clear();
            self.draft_agent_ids = None;
            self.roster_hud_signature = None;
            self.pending_enabled.clear();
            self.turn_on.clear();
            self.inline_inputs.clear();
            self.inline_committed.clear();
            self.confirming_uninstall_hooks = false;
            self.compact_sizes_open = false;
            self.hooks_menu_open = false;
            // Read again on the next visit: a file may have changed meanwhile.
            self.reset_memory();
            self.reset_skill_agents();
            self.cli_reset();
            self.dropdowns.clear();
            self.last_targeted_section = None;
            return;
        }
        // Like the React effects, the requests go out after the page is mounted.
        cx.spawn(async move |this, cx| {
            let _ = this.update(cx, |page, cx| {
                if !page.active {
                    return;
                }
                let (has_status, loading) = if page.shown_machine.is_some() {
                    (page.remote_hooks.is_some(), page.remote_hooks_loading)
                } else {
                    let has_status = page
                        .store
                        .read(cx)
                        .host_payload("agentHookStatus")
                        .is_some();
                    (has_status, page.hook_status_loading)
                };
                if !has_status && !loading {
                    page.request_hook_status(cx);
                }
                page.cli_list_refresh(cx);
                page.default_agent_refresh(cx);
                page.roster_refresh(cx);
                machine_picker::request_machine_states(&page.store, cx);
            });
        })
        .detach();
        self.apply_preview_state(window, cx);
        self.follow_deep_link(cx);
    }

    /// Follows the machine picker: another machine drops every CLI answer and open row of the
    /// last one and reads the new machine's list.
    fn follow_machine(&mut self, cx: &mut Context<Self>) {
        let choice = machine_picker::picked_machine_choice(&self.store, cx);
        let machine = choice.as_ref().and_then(|choice| choice.machine_id.clone());
        self.shown_machine_name = choice.map(|choice| choice.name);
        if machine == self.shown_machine {
            return;
        }
        self.shown_machine = machine;
        self.expanded.clear();
        self.more_open.clear();
        self.reset_memory();
        self.reset_skill_agents();
        self.cli_reset();
        self.cli_list_refresh(cx);
        self.remote_hooks = None;
        self.remote_hooks_error = None;
        self.remote_hooks_loading = false;
        self.hooks_menu_open = false;
        if self.shown_machine.is_some() {
            self.request_hook_status(cx);
        }
    }

    /// `initialAgentsSection`: close an open editor first, then scroll the roster into view once
    /// per visit.
    fn follow_deep_link(&mut self, cx: &mut Context<Self>) {
        let Some(section) = self.store.read(cx).request().initial_agents_section.clone() else {
            return;
        };
        if self.last_targeted_section.as_deref() == Some(section.as_str()) {
            return;
        }
        if self.editor.is_some() {
            self.editor = None;
            cx.notify();
        }
        self.last_targeted_section = Some(section);
        self.store.update(cx, |store, cx| {
            store.scroll_to_section(SettingsTabId::Agents, ROSTER_ANCHOR, cx)
        });
    }

    /// `onRequestAgentHookStatus`.
    fn request_hook_status(&mut self, cx: &mut Context<Self>) {
        if self.shown_machine.is_some() {
            self.remote_hook_call("/api/readAgentHookStatus", None, cx);
            return;
        }
        self.hook_status_loading = true;
        self.post(json!({ "type": "requestAgentHookStatus" }), cx);
    }

    /// `onInstallAgentHooks(agentIds)`; `None` installs every hook.
    fn install_hooks(&mut self, agent_ids: Option<Vec<String>>, cx: &mut Context<Self>) {
        if self.shown_machine.is_some() {
            self.remote_hook_call("/api/installAgentHooks", agent_ids, cx);
            return;
        }
        self.hook_status_loading = true;
        self.post(
            json!({ "agentIds": agent_ids, "type": "installAgentHooks" }),
            cx,
        );
    }

    /// `onUninstallAgentHooks(agentIds)`; `None` removes every Ghostex hook.
    fn uninstall_hooks(&mut self, agent_ids: Option<Vec<String>>, cx: &mut Context<Self>) {
        if self.shown_machine.is_some() {
            self.remote_hook_call("/api/uninstallAgentHooks", agent_ids, cx);
            return;
        }
        self.hook_status_loading = true;
        self.post(
            json!({ "agentIds": agent_ids, "type": "uninstallAgentHooks" }),
            cx,
        );
    }

    fn post(&self, message: serde_json::Value, cx: &mut Context<Self>) {
        self.store
            .update(cx, |store, cx| store.post_message(message, cx));
    }

    fn save(&self, key: &str, value: serde_json::Value, cx: &mut Context<Self>) {
        self.store
            .update(cx, |store, cx| store.update_setting(key, value, cx));
    }

    /// The preview binary's page states (`preview_state`): open rows, the editor, the confirmation.
    fn apply_preview_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.preview_applied {
            return;
        }
        self.preview_applied = true;
        let Some(state) = self.store.read(cx).request().preview_state.clone() else {
            return;
        };
        match state.as_str() {
            "agents-expanded" => self.expanded = vec!["codex".into(), "claude".into()],
            "agents-more-settings" => {
                self.expanded = vec!["claude".into()];
                self.more_open = self.expanded.clone();
            }
            "agents-off" | "machines-memory-codex" => self.expanded = vec!["codex".into()],
            "machines-memory" | "machines-memory-remote" => self.expanded = vec!["claude".into()],
            "agents-antigravity" | "agents-antigravity-agent-flag" => {
                self.expanded = vec!["antigravity".into()]
            }
            "agents-antigravity-custom" => self.expanded = vec!["agy-reviewer".into()],
            "agents-clis" => {
                self.expanded = vec!["zcode".into(), "claude".into(), "pi".into(), "grok".into()]
            }
            "agents-cli-running" => self.expanded = vec!["qoder".into()],
            "agents-cli-pacman" => self.expanded = vec!["claude".into(), "codex".into()],
            "agents-cli-failed" | "agents-native" | "agents-terminal" => {
                self.expanded = vec!["grok".into()]
            }
            "agents-editor-new" => self.open_editor(None, window, cx),
            "agents-editor-acp" | "agents-editor-acp-checked" => {
                let form = serde_json::json!({
                    "icon": "acp", "name": "My agent", "command": "my-agent acp",
                });
                self.restore_editor(&form, window, cx);
                if state == "agents-editor-acp-checked" {
                    self.check_acp_command(cx);
                }
            }
            "agents-editor-edit" => self.expanded = vec!["codex".into()],
            "agents-acp-works-like" => {
                self.expanded = vec!["custom-my-agent".into()];
                self.pending_open_dropdown = Some("agent-works-like-custom-my-agent".to_string());
            }
            "agents-acp-turned-plain" => self.expanded = vec!["custom-my-agent".into()],
            "agents-default-dropdown" => {
                self.pending_open_dropdown = Some("defaultAgentId".to_string())
            }
            "agents-prompt-dropdown" => {
                self.pending_open_dropdown = Some("defaultPromptAgent".to_string())
            }
            "agents-type-dropdown" => {
                self.open_editor(None, window, cx);
                self.pending_open_dropdown = Some("agent-editor-type".to_string());
            }
            _ => {}
        }
    }
}

impl super::HoldsUnsavedInput for AgentsTab {
    /// The Add custom agent form or the uninstall hooks confirmation is open.
    fn holds_unsaved_input(&self, _cx: &gpui::App) -> bool {
        self.editor.is_some() || self.confirming_uninstall_hooks
    }
}

impl super::open_forms::RemembersOpenForm for AgentsTab {
    /// The Add custom agent form (not the uninstall confirmation).
    fn open_form(&self, cx: &gpui::App) -> Option<serde_json::Value> {
        self.open_editor_form(cx)
    }
}

impl SettingsPage for AgentsTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }

    /// CDXC:AgentLauncher 2026-10-14 DECISION:
    /// User: "let's not allow dragging to reorder on any agent here in the list that's expanded. when trying to drag we first collapse it then allow dragging". A drag that starts on an expanded agent row closes the row, and the drag then carries the closed row; the drag list waits one measured frame so the lifted row and its slot are the closed height. Other open rows stay open.
    fn reorder_prepare_lift(&mut self, list: &str, index: usize, cx: &mut Context<Self>) -> bool {
        if list != roster::LIST {
            return false;
        }
        let Some(agent_id) = self
            .ordered_agents(cx)
            .get(index)
            .map(|agent| agent.agent_id.clone())
        else {
            return false;
        };
        if !self.expanded.contains(&agent_id) {
            return false;
        }
        self.toggle_expanded(&agent_id, cx);
        true
    }
}

impl Render for AgentsTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (p, search, matching_pages) = {
            let store = self.store.read(cx);
            let matching: Vec<SettingsTabId> = if store.is_searching() {
                rail_pages(store).into_iter().map(|page| page.tab).collect()
            } else {
                Vec::new()
            };
            (
                store.palette(),
                store.tab_search(SettingsTabId::Agents),
                matching,
            )
        };
        self.search_opens_claude = claude_context::search_opens_claude(&search);
        self.search_opens_pi = pi_messages::search_opens_pi(&search);
        self.search_opens_idle_compaction = idle_compaction::search_opens(&search);
        self.search_opens_idle_compaction
            .extend(memory::search_opens(&search));
        let agent_list_search = search.section("agentList");
        if agent_list_search.is_searching
            && agent_list_search
                .visible_keys
                .contains(panel::CODEX_SHOW_GHOSTEX_CHATS)
        {
            self.search_opens_idle_compaction.push("codex");
        }
        self.search_opens_session_mode = agent_list_search.is_searching
            && (agent_list_search.visible_keys.contains("agentSessionMode")
                || agent_list_search
                    .visible_keys
                    .contains("agentDefaultModels")
                || agent_list_search
                    .visible_keys
                    .contains("agentDefaultEfforts"));
        let mut blocks: Vec<PageBlock> = Vec::new();
        if search.tab.is_searching && !search.tab.has_visible() {
            let store = self.store.clone();
            blocks.push(PageBlock::plain(render_no_matches(
                &p,
                SettingsTabId::Agents,
                &matching_pages,
                move |tab, _window, cx| {
                    store.update(cx, |store, cx| store.set_active_tab(tab, cx));
                },
            )));
        }
        if let Some(picker) = machine_picker::render_machine_picker(
            self,
            &p,
            &self.store.clone(),
            "agent CLIs",
            window,
            cx,
        ) {
            blocks.push(PageBlock::section("machinePicker", picker));
        }
        if self.shown_machine.is_some()
            && let Some(name) =
                super::machine_picker::picked_machine_choice(&self.store.clone(), cx)
                    .map(|c| c.name)
            && let Some(note) = super::follow_main::picked_follows_this_section(
                self,
                &p,
                "syncAgents",
                "The agents you added and their settings",
                &name,
                cx,
            )
        {
            blocks.push(PageBlock::section("followMain", note));
        }
        if self.shown_machine.is_none()
            && !search.tab.is_searching
            && let Some(row) = super::follow_main::follow_main_section(
                self,
                &p,
                "syncAgents",
                "The agents you added and their settings",
                cx,
            )
        {
            blocks.push(PageBlock::section("followMain", row));
        }
        // A remote machine's own CLI answers say its platform; this computer's is the build's. The
        // notice waits for the machine's answers, which say when it can already make symbolic
        // links (Developer Mode on), so it never flashes before hiding; when this computer's list
        // read fails without an earlier answer it shows, as if the answer were "can't".
        let windows = match &self.shown_machine {
            Some(_) => self
                .cli
                .list
                .values()
                .any(|state| windows_link_notice::is_windows(Some(&state.platform))),
            None => {
                cfg!(target_os = "windows")
                    && (!self.cli.list.is_empty() || self.cli.list_error.is_some())
            }
        };
        let links_work = self
            .cli
            .list
            .values()
            .any(|state| state.can_create_symlinks);
        if windows && !links_work {
            let remote_name = self
                .shown_machine
                .as_ref()
                .map(|_| self.cli_machine_label());
            let machine = self.shown_machine.clone();
            if let Some(notice) = windows_link_notice::render_windows_link_notice(
                &p,
                &self.store.clone(),
                machine.as_deref(),
                remote_name.as_deref(),
                cx,
            ) {
                blocks.push(PageBlock::section("windowsLinkNotice", notice));
            }
        }
        if self.shown_machine.is_some() {
            if let Some(section) = self.render_remote_agents(&p, window, cx) {
                blocks.push(PageBlock::section(ROSTER_ANCHOR, section));
            }
            if should_show_section(&search.section(HOOKS_ANCHOR), None)
                && let Some(section) = self.render_hooks_card(&p, &search, window, cx)
            {
                blocks.push(PageBlock::section(HOOKS_ANCHOR, section));
            }
            let dialog = self.render_uninstall_hooks_dialog(&p, window, cx);
            return div()
                .size_full()
                .child(settings_page(
                    &self.store,
                    SettingsTabId::Agents,
                    &p,
                    blocks,
                    cx,
                ))
                .children(dialog);
        }
        // CDXC:AgentLauncher 2026-10-06 DECISION: User: "ok implement the plan": the agents come first, the Defaults card (today's Config) below them, and the bulk hook tools in their own card at the bottom.
        // CDXC:AgentLauncher 2026-12-09 DECISION: User (Q975, option A): the Agent roles card (Default Prompt Agent, Quick tasks model, Remember the agent you pick) now sits above the agents; the rest of the order above stands (CDXC:Settings 2026-12-09 in packages/settings-catalog/src/pages/agents.rs).
        self.row_tier = Some(RowTier::Everyday);
        if should_show_section(&search.section(config::AGENT_ROLES), None)
            && let Some(section) = self.render_agent_roles(&p, &search, window, cx)
        {
            blocks.push(PageBlock::section(config::AGENT_ROLES, section));
        }
        if (self.editor.is_some() || should_show_section(&search.section("agentList"), None))
            && let Some(section) = self.render_roster(&p, window, cx)
        {
            blocks.push(PageBlock::section(ROSTER_ANCHOR, section));
        }
        if should_show_section(&search.section("config"), None)
            && let Some(section) = self.render_config(&p, &search, window, cx)
        {
            blocks.push(PageBlock::section("config", section));
        }
        if should_show_section(&search.section(HOOKS_ANCHOR), None)
            && let Some(section) = self.render_hooks_card(&p, &search, window, cx)
        {
            blocks.push(PageBlock::section(HOOKS_ANCHOR, section));
        }
        // The Main Hub home folder card, last on the page (home_secret_folders.rs).
        if should_show_section(&search.section("homeFolder"), None)
            && let Some(section) = self.render_home_folder(&p, &search, window, cx)
        {
            blocks.push(PageBlock::section("homeFolder", section));
        }
        // Agent configs are the page's Power User Flags, in the collapsed fold at the bottom (shown
        // on Experience > Advanced or while one is changed), or in place while a search matches
        // them (CDXC:Settings 2026-11-27 in packages/settings-catalog/src/pages/agents.rs).
        let tab = SettingsTabId::Agents;
        if search.tab.is_searching {
            if should_show_section(&search.section(config::AGENTS_ADVANCED), None)
                && let Some(section) = self.render_agents_advanced(&p, &search, cx)
            {
                blocks.push(PageBlock::section(config::AGENTS_ADVANCED, section));
            }
        } else {
            // The rows of the cards above that are Power User Flags (CDXC:Settings 2026-12-10 in
            // packages/settings-catalog/src/power_user_flags.rs), each card again under its title.
            self.row_tier = Some(RowTier::PowerUserFlags);
            let mut flag_blocks: Vec<PageBlock> = Vec::new();
            flag_blocks.extend(
                self.render_agent_roles(&p, &search, window, cx)
                    .map(|section| PageBlock::section("agentRolesFlags", section)),
            );
            flag_blocks.extend(
                self.render_config(&p, &search, window, cx)
                    .map(|section| PageBlock::section("configFlags", section)),
            );
            flag_blocks.extend(
                self.render_hooks_card(&p, &search, window, cx)
                    .map(|section| PageBlock::section("hooksFlags", section)),
            );
            flag_blocks.extend(
                self.render_home_folder(&p, &search, window, cx)
                    .map(|section| PageBlock::section("homeFolderFlags", section)),
            );
            flag_blocks.extend(
                self.render_agents_advanced(&p, &search, cx)
                    .map(|section| PageBlock::section(config::AGENTS_ADVANCED, section)),
            );
            push_power_user_flags(&self.store, &p, tab, &mut blocks, flag_blocks, cx);
        }
        self.row_tier = None;
        let dialog = self
            .render_uninstall_hooks_dialog(&p, window, cx)
            .or_else(|| self.render_compact_sizes(&p, window, cx));
        div()
            .size_full()
            .child(settings_page(
                &self.store,
                SettingsTabId::Agents,
                &p,
                blocks,
                cx,
            ))
            .children(dialog)
    }
}
