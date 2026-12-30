//! The Agents page: Needs you while an agent doesn't work, New chats start with, one row per agent
//! with its model, what it may do and its switch (drag to order), Add an agent, For every agent,
//! Agents in the terminal while those show, and the page's Power User Flags. A row's arrow opens
//! the agent's own page (own_page.rs). How agents ask before acting is on Settings > Agent
//! Permissions (tabs/permissions.rs).
//!
//! With another computer picked in the title (../machine_picker.rs) the page shows that computer's
//! agent CLIs instead (remote_machine.rs).
//!
//! The page forgets its view state (the open agent, the form, a dragged order) when another page is
//! shown. Its last answers stay while the app runs, so it opens with them and nothing moves when
//! the new ones come (still.rs).
mod chips;
mod claude_context;
mod cli;
mod cli_switch;
mod compact_sizes;
mod config;
mod default_agent;
mod default_model_picker;
mod editor;
mod groups;
mod hooks_card;
mod idle_compaction;
mod inline_input;
mod kept_list;
pub(crate) mod logos;
mod memory;
mod menus;
pub(crate) mod model;
mod own_page;
mod panel;
mod pi_messages;
mod remote_hooks;
mod remote_machine;
mod roster;
mod roster_data;
mod row_controls;
mod select;
mod skills;
mod status;
mod still;
mod turn_on;

use super::super::fields::{
    FieldStates, OpenMenu, SettingsPage, keep_answer, push_power_user_flags, unseen,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::rail::{rail_pages, render_no_matches};
use super::super::search::{RowTier, should_show_section};
use super::super::store::{SettingsStore, SettingsStoreEvent};
use super::extensions::cards::page_column_width;
use super::{machine_picker, windows_link_notice};
use gpui::{
    AnyView, App, AppContext as _, Context, Entity, FocusHandle, IntoElement, ParentElement as _,
    Pixels, Render, SharedString, Styled as _, Window, div, px,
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
    pub(super) const CHEVRON_RIGHT: &str = "modals/settings/chevron-right.svg";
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
    /// The agent whose own page shows, and the search it was opened from (own_page.rs).
    open_agent: Option<(String, String)>,
    /// Its program row shows its details (cli.rs `render_program`).
    program_details: bool,
    /// Where the list was scrolled to when an agent's page opened.
    list_scroll: gpui::Point<Pixels>,
    /// How wide the list was drawn last, which decides whether a row takes one line or two.
    list_width: Rc<Cell<Option<Pixels>>>,
    /// Which ⋯ menu is open (fields/more_menu.rs).
    open_menu: Option<OpenMenu>,
    /// A search found a row only Claude has, so Claude's page shows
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
    /// gxserver answered on this visit, with a roster or without one.
    roster_answered: bool,
    /// `roster` was read on this visit; until then it is what was known last (kept_list.rs).
    roster_fresh: bool,
    /// Its answer takes long or failed, so what waits for it is dimmed.
    roster_late: bool,
    roster_reading: bool,
    /// The `hud.agents` the roster was read against; a change re-reads it.
    roster_hud_signature: Option<String>,
    /// Switches flipped here whose write has not come back yet.
    pending_enabled: HashMap<String, bool>,
    /// The same for What it may do, so a pick shows at once.
    pending_modes: HashMap<String, String>,
    /// The inline step a row shows right after it was turned on (install its CLI, or the
    /// one-time resume hook question).
    turn_on: HashMap<String, turn_on::TurnOnStep>,
    /// CLI agents whose resume hook installs once their CLI install finishes.
    hook_after_cli: HashSet<String>,
    /// The Name and Command inputs of an agent's page, keyed by input id.
    inline_inputs: HashMap<SharedString, Entity<InputState>>,
    /// Inline inputs whose text was saved and has not come back from gxserver yet.
    inline_committed: HashMap<SharedString, String>,
    /// The saved value of each of these inputs, as it was drawn last.
    inline_saved: HashMap<SharedString, String>,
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
    /// What this visit to the page was drawn with first (still.rs).
    held: still::Held,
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
                    // An agent was deleted, or Undo brought it back.
                    SettingsStoreEvent::HostPayload(kind) if kind == "agentRosterChanged" => {
                        if page.active {
                            page.roster_refresh(cx);
                        }
                        return;
                    }
                    _ => return,
                }
                {
                    // A partial post of the host's provider walk says `complete: false`.
                    let status = store.read(cx).host_payload("agentHookStatus").cloned();
                    if status.as_ref().is_none_or(still::status_complete) {
                        page.hook_status_loading = false;
                        if let Some(status) = status
                            && model::HookStatus::parse(&status).error_message.is_none()
                        {
                            keep_answer(still::PAGE, None, still::HOOKS, status);
                        }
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
            open_agent: None,
            program_details: false,
            list_scroll: Default::default(),
            list_width: Rc::new(Cell::new(Some(px(page_column_width(window))))),
            open_menu: None,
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
            roster_answered: false,
            roster_fresh: false,
            roster_late: false,
            roster_reading: false,
            roster_hud_signature: None,
            pending_enabled: HashMap::new(),
            pending_modes: HashMap::new(),
            turn_on: HashMap::new(),
            hook_after_cli: HashSet::new(),
            inline_inputs: HashMap::new(),
            inline_committed: HashMap::new(),
            inline_saved: HashMap::new(),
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
            held: Default::default(),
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
            self.leave_agent();
            self.draft_agent_ids = None;
            self.roster_hud_signature = None;
            self.pending_enabled.clear();
            self.pending_modes.clear();
            self.turn_on.clear();
            self.inline_inputs.clear();
            self.inline_committed.clear();
            self.inline_saved.clear();
            self.confirming_uninstall_hooks = false;
            self.compact_sizes_open = false;
            // The next visit reads everything again and starts with the last answers (`recall`).
            self.cli_reset();
            self.dropdowns.clear();
            self.last_targeted_section = None;
            return;
        }
        self.recall(cx);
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
                page.watch_kept_list(cx);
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
        self.leave_agent();
        self.recall(cx);
        self.cli_list_refresh(cx);
        self.remote_hooks_error = None;
        self.remote_hooks_loading = false;
        if self.shown_machine.is_some() {
            self.request_hook_status(cx);
        } else {
            self.roster_refresh(cx);
            self.watch_kept_list(cx);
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

    fn preview_agent(&mut self, agent_id: &str, cx: &mut Context<Self>) {
        self.open_agent(agent_id, cx);
    }

    /// The preview binary's page states (`preview_state`): an open agent, the editor, the confirmation.
    fn apply_preview_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.preview_applied {
            return;
        }
        self.preview_applied = true;
        let Some(state) = self.store.read(cx).request().preview_state.clone() else {
            return;
        };
        match state.as_str() {
            "agents-expanded"
            | "agents-list-claude"
            | "agents-more-settings"
            | "machines-memory"
            | "machines-memory-remote" => self.preview_agent("claude", cx),
            "agents-off" | "machines-memory-codex" => self.preview_agent("codex", cx),
            "agents-antigravity" | "agents-antigravity-agent-flag" => {
                self.preview_agent("antigravity", cx)
            }
            "agents-antigravity-custom" => self.preview_agent("agy-reviewer", cx),
            "agents-clis" => self.preview_agent("zcode", cx),
            "agents-cli-running" => self.preview_agent("qoder", cx),
            "agents-cli-pacman" => {
                self.preview_agent("claude", cx);
                self.program_details = true;
            }
            "agents-cli-failed" | "agents-native" | "agents-terminal" => {
                self.preview_agent("grok", cx)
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
            "agents-editor-edit" => self.preview_agent("codex", cx),
            "agents-acp-works-like" => {
                self.preview_agent("custom-my-agent", cx);
                self.pending_open_dropdown = Some("agent-works-like-custom-my-agent".to_string());
            }
            "agents-acp-turned-plain" => self.preview_agent("custom-my-agent", cx),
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

/// Keeps the places of `blocks` for links into the page, and draws none of them.
fn keep_out_of_sight(blocks: &mut [PageBlock]) {
    for block in blocks {
        let element = std::mem::replace(&mut block.element, div().into_any_element());
        block.element = unseen(element);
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
            && [
                panel::CODEX_SHOW_GHOSTEX_CHATS,
                panel::CODEX_SHARED_BY_NATIVE_CHATS,
            ]
            .iter()
            .any(|key| agent_list_search.visible_keys.contains(*key))
        {
            self.search_opens_idle_compaction.push("codex");
        }
        self.search_opens_session_mode = agent_list_search.is_searching
            && agent_list_search.visible_keys.contains("agentSessionMode");
        // An agent's own page stays until the search changes: then the results show.
        let moved_on = self
            .open_agent
            .as_ref()
            .is_some_and(|(_, query)| query != self.store.read(cx).search_query());
        if moved_on {
            self.leave_agent();
            self.store.update(cx, |store, _| store.blocks_changed());
        }
        if self.shown_machine.is_none() {
            self.roster_follow_hud(cx);
            self.ensure_skill_agents(cx);
        }
        if let Some(page) = self.render_own_page(&p, window, cx) {
            return div().size_full().child(page).into_any_element();
        }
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
        let notice_leads = self.notice_leads();
        let mut late_notice = None;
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
                let notice = PageBlock::section("windowsLinkNotice", notice);
                if notice_leads {
                    blocks.push(notice);
                } else {
                    late_notice = Some(notice);
                }
            }
        }
        if self.shown_machine.is_some() {
            if let Some(section) = self.render_remote_agents(&p, cx) {
                blocks.push(PageBlock::section(ROSTER_ANCHOR, section));
            }
            let known = blocks.len();
            if should_show_section(&search.section(HOOKS_ANCHOR), None)
                && let Some(section) = self.render_hooks_card(&p, &search, window, cx)
            {
                blocks.push(PageBlock::section(HOOKS_ANCHOR, section));
            }
            blocks.extend(late_notice);
            // How many agents the computer has says where the rest stands.
            if self.cli.list.is_empty() && self.cli.list_error.is_none() {
                keep_out_of_sight(&mut blocks[known..]);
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
                .children(dialog)
                .into_any_element();
        }
        // CDXC:AgentLauncher 2026-10-06 DECISION: User: "ok implement the plan": the agents come first, the Defaults card (today's Config) below them, and the bulk hook tools in their own card at the bottom.
        // CDXC:AgentLauncher 2026-12-09 DECISION: User (Q975, option A): the Agent roles card (Default Prompt Agent, Quick tasks model, Remember the agent you pick) now sits above the agents; the rest of the order above stands (CDXC:Settings 2026-12-09 in packages/settings-catalog/src/pages/agents.rs).
        // CDXC:Settings 2026-12-28 DECISION in roster.rs (layout A): Needs you leads while something
        // is wrong; Add an agent and For every agent follow the list.
        self.row_tier = Some(RowTier::Everyday);
        if !search.tab.is_searching
            && let Some(section) = self.render_needs_you(&p, window, cx)
        {
            blocks.push(PageBlock::section("needsYou", section));
        }
        if should_show_section(&search.section(config::AGENT_ROLES), None)
            && let Some(section) = self.render_agent_roles(&p, &search, window, cx)
        {
            blocks.push(PageBlock::section(config::AGENT_ROLES, section));
        }
        let list_shown = should_show_section(&search.section("agentList"), None);
        if list_shown && let Some(section) = self.render_roster(&p, window, cx) {
            blocks.push(PageBlock::section(ROSTER_ANCHOR, section));
        }
        let known = blocks.len();
        let add_shown = !search.tab.is_searching
            || search
                .section("agentList")
                .visible_keys
                .contains("addCustomAgent");
        if self.editor.is_some() || (list_shown && add_shown) {
            let section = self.render_add_agent(&p, window, cx);
            blocks.push(PageBlock::section("addAgent", section));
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
        // Agent configs are the page's Power User Flags, in the collapsed fold at the bottom, or in place while a search matches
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
        blocks.extend(late_notice);
        if self.roster_pending(cx) {
            keep_out_of_sight(&mut blocks[known..]);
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
            .into_any_element()
    }
}
