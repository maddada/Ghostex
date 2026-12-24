//! The menus, hover buttons and header buttons the drawn sidebar list carries.
//!
//! CDXC:ContextMenus 2026-09-20 DECISION:
//! User (2026-09-19): the desktop app stops running product logic in QuickJS. Until this
//! milestone the list took its menus from the old projection's newest publish by row id, which
//! cost a row the projection had not published its whole menu and forced a reinstall of the list
//! on every accepted publish. They are built from the store here instead. A row's context menu is
//! still lazy, exactly as the TypeScript made it: the publish carries one placeholder and the
//! menu is built for the row the user actually opened, which is what keeps two hundred rows off
//! the install path.
//!
//! What the menus still read from outside the store is one list, and it is all HUD (M5): the
//! agents the launcher offers and the Saved Actions pinned to a project header. The HUD is held in
//! `runtime_facts.rs` instead of riding the old projection's publish. The agent the user launched
//! last and the keep-awake duration are client storage, read through `sidebar_ui_storage.rs` behind
//! a one-second cache, because both change while the app runs.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use ghostex_gx_core::{
    AgentChoices, AgentboxLocation, HeaderCommand, HoverAction, LauncherAgent, MachineLauncher,
    MenuHost, MenuOpenTarget, SidebarMenus,
};
use serde_json::Value;

use crate::GhostexGpuiApp;
use crate::app::helpers::{
    gpui_visible_open_targets_from_current_settings, titlebar_open_target_icon_for_id,
};

/// How long the in-memory menu host facts are reused between installs; settings edits, tunnel
/// transitions, window focus and menu opens force an immediate refresh.
const HOST_STATE_MAX_AGE: Duration = Duration::from_secs(10);
/// How often idle client-storage polling hits SQLite for out-of-band Keep Awake / launcher writes;
/// in-app writes and forced refreshes clear `storage_read_at`.
const HOST_STORAGE_POLL_INTERVAL: Duration = Duration::from_secs(10);

/// The client-storage half of the menu host, kept between installs.
#[derive(Default)]
pub(super) struct MenuHostCache {
    read_at: Option<Instant>,
    storage_read_at: Option<Instant>,
    /// A background read of the two client-storage values is under way.
    reading: bool,
    /// A forced storage refresh arrived while a read was already in flight, so one fresh read
    /// runs immediately after the in-flight read completes.
    pending_storage_read: bool,
    /// Local `write_agent_choices` background tasks still in flight. While non-zero, reads from
    /// disk may still see the pre-write pick and must not replace the already-noted choice.
    pending_agent_choice_writes: usize,
    /// A forced storage refresh ran while a local `write_agent_choices` was still in flight, so
    /// one fresh read runs once the last local write lands to pick up changes from other windows.
    pending_read_after_writes: bool,
    /// The first read has landed. Until then an install reads storage itself, once, so the first
    /// list shows the real agent picks instead of defaults for a second.
    seeded: bool,
    /// Bumped by every pick taken straight from a launch, so a background read that started
    /// before it cannot put the older stored pick back.
    noted: u64,
    /// The agent picks (last anywhere, per project, per Space) and the setting that picks among
    /// them (primary_launcher.rs).
    agent_choices: AgentChoices,
    keep_awake_minutes: Option<i64>,
    /// What Keep Awake runs right now, re-read on the same clock: Turn off automatically pauses and
    /// resumes it on its own.
    keep_awake_active: Option<i64>,
    /// The Open In targets, re-read from Settings on the same clock.
    open_targets: Vec<MenuOpenTarget>,
    /// The ready agentbox locations, re-read from the status cache on the same clock
    /// (gx_store/agentbox.rs).
    agentbox_locations: Vec<AgentboxLocation>,
    /// Each other computer's launcher, from the sidebar HUD last read from it (gx_store/hud/), so a
    /// project there offers its own agents (`MenuHost::for_group`, GitHub #1839).
    remote_launchers: BTreeMap<String, MachineLauncher>,
    /// Bumped whenever a re-read found a different value, so the install gate can see a change
    /// that neither the store nor a publish reports.
    generation: u64,
}

impl MenuHostCache {
    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    /// Takes another computer's newly read sidebar HUD; says whether its launcher changed.
    pub(super) fn set_remote_launcher(&mut self, machine_id: &str, hud: &Value) -> bool {
        let launcher = MachineLauncher {
            agents: agents(&hud["agents"]),
            default_agent_id: hud["defaultAgentId"].as_str().map(str::to_string),
        };
        if self.remote_launchers.get(machine_id) == Some(&launcher) {
            return false;
        }
        self.remote_launchers
            .insert(machine_id.to_string(), launcher);
        self.generation += 1;
        true
    }

    /// Takes what a storage read found and says whether it changed anything.
    fn apply_storage(
        &mut self,
        keep_awake: Result<Option<i64>, &'static str>,
        choices: Result<AgentChoices, &'static str>,
        noted: u64,
        write_in_flight: bool,
    ) {
        self.seeded = true;
        if let Ok(keep_awake) = keep_awake
            && self.keep_awake_minutes != keep_awake
        {
            self.keep_awake_minutes = keep_awake;
            self.generation += 1;
        }
        // The agent picks and the "Remember the picked agent" setting, so a header's logo follows
        // a pick made in another window or a change of the setting. Never let a read that
        // overlapped a pending local write restore the pre-write pick from disk.
        if !write_in_flight
            && self.pending_agent_choice_writes == 0
            && noted == self.noted
            && let Ok(choices) = choices
            && self.agent_choices != choices
        {
            self.agent_choices = choices;
            self.generation += 1;
        }
    }
}

/// The two client-storage values the menus read. Runs off the GPUI thread except for the one seed
/// read.
fn read_menu_host_storage() -> (
    Result<Option<i64>, &'static str>,
    Result<AgentChoices, &'static str>,
) {
    let keep_awake =
        super::sidebar_ui_storage::read_menu_host_state().map(|(_, keep_awake)| keep_awake);
    (keep_awake, super::try_read_agent_choices())
}

impl GhostexGpuiApp {
    /// The Keep Awake period that runs, in minutes. Without one, its two switches in Settings
    /// count as Indefinitely.
    fn gx_store_active_keep_awake_minutes(&self) -> Option<i64> {
        if self.is_lead_window() {
            self.keep_awake_runtime
                .as_ref()
                .map(|runtime| runtime.duration_minutes.minutes() as i64)
        } else {
            crate::app::workspace_windows::app_keep_awake_minutes()
        }
        .or_else(|| crate::app::os_integration::keep_awake_always::holding().then_some(0))
    }

    /// Returns the menu host's generation, which moves only when a value really changed. The Open
    /// In targets and the agentbox locations are in-memory reads and are re-read here at most once
    /// a second; the two client-storage values are read on the background executor by
    /// [`Self::gx_store_poll_menu_host`] and only the first read, at startup, happens here.
    pub(super) fn gx_store_menu_host_generation(&mut self) -> u64 {
        let keep_awake_active = self.gx_store_active_keep_awake_minutes();
        let cache = &mut self.gx_store.menu_host;
        if !cache.seeded {
            let (keep_awake, choices) = read_menu_host_storage();
            let noted = cache.noted;
            cache.apply_storage(keep_awake, choices, noted, false);
        }
        if cache
            .read_at
            .is_some_and(|read_at| read_at.elapsed() < HOST_STATE_MAX_AGE)
        {
            return cache.generation;
        }
        cache.read_at = Some(Instant::now());
        if cache.keep_awake_active != keep_awake_active {
            cache.keep_awake_active = keep_awake_active;
            cache.generation += 1;
        }
        let open_targets = open_targets();
        if cache.open_targets != open_targets {
            cache.open_targets = open_targets;
            cache.generation += 1;
        }
        let agentbox_locations = super::agentbox::cached_agentbox_locations()
            .map(|locations| locations.ready)
            .unwrap_or_default();
        if cache.agentbox_locations != agentbox_locations {
            cache.agentbox_locations = agentbox_locations;
            cache.generation += 1;
        }
        cache.generation
    }

    /// Reads the two client-storage values on the background executor and installs the list when
    /// one of them moved.
    ///
    /// CDXC:Sidebar 2026-12-08 WHY:
    /// This read ran on the GPUI thread once a second, and while a background write held the
    /// storage lock it froze the window for seconds. It now runs on the background executor; a
    /// read already under way is not doubled, and its answer is dropped for the agent picks when a
    /// launch noted a newer pick while it ran. A forced poll while a read is in flight queues one
    /// fresh read behind it so callers do not wait for the next idle clock tick.
    fn gx_store_refresh_menu_host_storage(&mut self, force: bool, cx: &mut gpui::Context<Self>) {
        let cache = &mut self.gx_store.menu_host;
        if cache.reading {
            if force || cache.storage_read_at.is_none() {
                cache.pending_storage_read = true;
            }
            return;
        }
        if !force
            && cache
                .storage_read_at
                .is_some_and(|at| at.elapsed() < HOST_STORAGE_POLL_INTERVAL)
        {
            return;
        }
        let write_in_flight = cache.pending_agent_choice_writes > 0;
        if force && write_in_flight {
            cache.pending_read_after_writes = true;
        }
        cache.reading = true;
        cache.pending_storage_read = false;
        cache.storage_read_at = Some(Instant::now());
        let noted = cache.noted;
        let read = cx
            .background_executor()
            .spawn(async move { read_menu_host_storage() });
        cx.spawn(async move |this, cx| {
            let (keep_awake, choices) = read.await;
            let _ = this.update(cx, |this, cx| {
                let cache = &mut this.gx_store.menu_host;
                cache.reading = false;
                let rerun = std::mem::take(&mut cache.pending_storage_read);
                cache.apply_storage(keep_awake, choices, noted, write_in_flight);
                let generation = cache.generation;
                if this.gx_store_sidebar_list_ready()
                    && this.gx_store.sidebar_list.installed_menu_host_generation()
                        != Some(generation)
                {
                    this.gx_store_install_sidebar_list(cx);
                }
                if rerun {
                    this.gx_store_refresh_menu_host_storage(true, cx);
                }
            });
        })
        .detach();
    }

    /// Marks that a local `write_agent_choices` background write has been scheduled, so reads
    /// overlapping it cannot restore the pre-write pick from disk.
    pub(super) fn gx_store_begin_agent_choices_write(&mut self) {
        self.gx_store.menu_host.pending_agent_choice_writes += 1;
    }

    /// Completes a local `write_agent_choices` background write, invalidates any read that started
    /// before the write landed, and runs a deferred forced refresh once no local writes remain.
    pub(super) fn gx_store_finish_agent_choices_write(&mut self, cx: &mut gpui::Context<Self>) {
        let cache = &mut self.gx_store.menu_host;
        cache.pending_agent_choice_writes = cache.pending_agent_choice_writes.saturating_sub(1);
        cache.noted += 1;
        let rerun = cache.pending_agent_choice_writes == 0
            && std::mem::take(&mut cache.pending_read_after_writes);
        if rerun && self.gx_store_sidebar_list_ready() {
            self.gx_store_refresh_menu_host_storage(true, cx);
        }
    }

    /// The agent picks (last anywhere, per project, per Space) as the menus read them: re-read at
    /// most once a second, and taken at once from a launch (`gx_store_note_agent_choices`).
    pub(crate) fn gx_store_agent_choices(&self) -> &AgentChoices {
        &self.gx_store.menu_host.agent_choices
    }

    /// Takes a launch's pick before its storage write lands, so the header button, New Agent
    /// Session and the New Thread picker follow the launch that made it.
    pub(crate) fn gx_store_note_agent_choices(&mut self, choices: &AgentChoices) {
        let cache = &mut self.gx_store.menu_host;
        cache.noted += 1;
        if cache.agent_choices != *choices {
            cache.agent_choices = choices.clone();
            cache.generation += 1;
        }
    }

    /// Forces the next re-read. Called on the commands that write either value; the storage half
    /// lands on the next one-second tick.
    pub(crate) fn gx_store_note_menu_host_write(&mut self, command: &Value) {
        let writes = match command["type"].as_str() {
            Some("projectAction") => command["action"] == "agent",
            Some("command") => command["message"]["type"] == "runTitlebarKeepAwakeCommand",
            _ => false,
        };
        if writes {
            self.gx_store.menu_host.read_at = None;
            self.gx_store.menu_host.storage_read_at = None;
        }
    }

    /// Re-reads the two client-storage values (on the background executor) and the in-memory
    /// menu facts, and installs the list when one of them moved. `force` bypasses the 10s reuse
    /// caches on settings edits, tunnel transitions, window focus and menu opens.
    ///
    /// CDXC:Sidebar 2026-09-20 WHY:
    /// Both are written by surfaces outside the sidebar (the titlebar's Keep Awake control and the
    /// agent launcher), so neither the store nor a publish reports the change, and without this
    /// the more menu's Keep Awake tick and the project header's agent name would stay wrong until
    /// something unrelated redrew the list.
    pub(crate) fn gx_store_poll_menu_host(&mut self, force: bool, cx: &mut gpui::Context<Self>) {
        if !self.gx_store_sidebar_list_ready() {
            return;
        }
        if force {
            self.gx_store.menu_host.read_at = None;
            self.gx_store.menu_host.storage_read_at = None;
        }
        self.gx_store_poll_agentbox_locations(cx);
        self.gx_store_refresh_menu_host_storage(force, cx);
        let generation = self.gx_store_menu_host_generation();
        if self.gx_store.sidebar_list.installed_menu_host_generation() != Some(generation) {
            self.gx_store_install_sidebar_list(cx);
        }
    }

    /// The facts the menus read that are neither the store nor the settings.
    pub(super) fn gx_store_menu_host(&mut self) -> MenuHost {
        self.gx_store_menu_host_generation();
        // Borrowed, not cloned: the HUD is behind an `Arc` and this runs on every list install
        // (gx_store/runtime_facts.rs).
        let hud = self.gx_store.runtime_facts.hud.as_deref();
        // The selected tab and the connect states are the store's own since M4d, so Add Project on
        // a remote machine is decided by the same list the tabs are drawn from.
        let selected = self.gx_store.sidebar_ui.selected_machine_id().to_string();
        let machine_connected = self
            .gx_store
            .remote
            .tabs()
            .iter()
            .any(|machine| machine.machine_id == selected && machine.is_connected());
        MenuHost {
            agents: hud.map(|hud| agents(&hud["agents"])).unwrap_or_default(),
            default_agent_id: hud
                .and_then(|hud| hud["defaultAgentId"].as_str())
                .map(str::to_string),
            remote_launchers: self.gx_store.menu_host.remote_launchers.clone(),
            agent_choices: self.gx_store.menu_host.agent_choices.clone(),
            global_commands: hud
                .map(|hud| commands(&hud["globalCommands"]))
                .unwrap_or_default(),
            project_commands: hud
                .map(|hud| commands_by_project(&hud["commandsByProject"]))
                .unwrap_or_default(),
            // The Keep Awake period this app is running, which the More menu ticks; the lead
            // window holds it for every window (app/workspace_windows/).
            keep_awake_supported: cfg!(target_os = "macos"),
            keep_awake_minutes: self.gx_store_active_keep_awake_minutes(),
            machine_connected,
            open_targets: self.gx_store.menu_host.open_targets.clone(),
            app_lifecycle: true,
            menu_panels: true,
            agentbox_locations: self.gx_store.menu_host.agentbox_locations.clone(),
            // No Browser row while the built-in browser is uninstalled (CDXC:CefRuntime 2026-12-08
            // in app/workarea/view_visibility.rs).
            browser_view_tab_hidden: self
                .titlebar_mode_hidden_without_built_in_browser(crate::TitlebarMode::Browser)
                || hud
                    .and_then(|hud| hud["settings"]["browserViewTabHidden"].as_bool())
                    .unwrap_or(false),
        }
    }

    /// The menu of a session's row, or the submenu of one of its hover buttons.
    pub(crate) fn gx_store_session_menu_rows(
        &mut self,
        session_id: &str,
        action: Option<HoverAction>,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<Value> {
        if self
            .gx_store
            .menu_host
            .read_at
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(1))
        {
            self.gx_store_poll_menu_host(true, cx);
        }
        let host = self.gx_store_menu_host();
        let now_ms = super::host::now_ms();
        // In Ghostex Flow the rows under this one, and the others selected with it, are the ones of
        // its lane, from whichever computers.
        let list = &self.gx_store.sidebar_list;
        let lanes = list.model().lanes_view().map(|lanes| {
            SidebarMenus::new(&self.gx_store.core, lanes, &list.last_inputs, &host, now_ms)
        });
        let selected = &list.last_inputs.ui.selected_session_ids;
        let is_selected = action.is_none() && selected.iter().any(|id| id == session_id);
        let bulk = lanes
            .as_ref()
            .filter(|_| is_selected)
            .and_then(SidebarMenus::bulk_menu);
        let bulk = bulk.map(|rows| {
            rows.iter()
                .map(ghostex_gx_core::MenuItem::to_json)
                .collect()
        });
        let is_bulk = bulk.is_some();
        let unified = bulk.or_else(|| {
            self.gx_store.unified_sidebar.row_menu_in_list(
                &self.gx_store.core,
                &host,
                session_id,
                action,
                lanes
                    .as_ref()
                    .and_then(|lanes| lanes.rows_drawn_below(session_id)),
                now_ms,
            )
        });
        let items = unified.or_else(|| {
            let list = &self.gx_store.sidebar_list;
            let menus = SidebarMenus::new(
                &self.gx_store.core,
                list.view(),
                &list.last_inputs,
                &host,
                now_ms,
            );
            let items = match action {
                Some(action) => menus.row_hover_submenu(session_id, action),
                None => menus.row_menu(session_id),
            };
            items.map(|items| {
                items
                    .iter()
                    .map(ghostex_gx_core::MenuItem::to_json)
                    .collect::<Vec<Value>>()
            })
        });
        // A row the list no longer draws answers with nothing, which closes the panel, exactly as
        // the TypeScript's empty reply did.
        let items = items.unwrap_or_default();
        // The desktop's own row, which the phone's menu never has (app/session_popup/).
        let items = if action.is_none() {
            popup_row_into_quick_row(crate::app::session_popup::with_open_in_new_window_row(
                items, session_id,
            ))
        } else {
            items
        };
        if action.is_none() {
            let items = self.with_native_sidebar_chief_rows(session_id, items, cx);
            match is_bulk {
                true => items,
                false => {
                    let items = self.gx_store_with_place_rows(session_id, items);
                    self.with_flow_chat_rows(session_id, items)
                }
            }
        } else {
            items
        }
    }

    /// The session menu for a chat island's three-dot button in Flow: the same single-session
    /// rows as the sidebar (including Move to lane and Popout), without sidebar multi-selection
    /// or list-relative Sleep Below / Close Below rows, and falling back to the unfiltered local
    /// view when the sidebar currently hides or filters the session.
    pub(crate) fn gx_store_island_chat_menu_rows(
        &mut self,
        session_id: &str,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<Value> {
        if self
            .gx_store
            .menu_host
            .read_at
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(1))
        {
            self.gx_store_poll_menu_host(true, cx);
        }
        let host = self.gx_store_menu_host();
        let now_ms = super::host::now_ms();
        let list = &self.gx_store.sidebar_list;
        let is_selected = list
            .last_inputs
            .ui
            .selected_session_ids
            .iter()
            .any(|id| id == session_id);
        let unified = (!is_selected).then(|| {
            self.gx_store.unified_sidebar.row_menu_in_list(
                &self.gx_store.core,
                &host,
                session_id,
                None,
                Some(Vec::new()),
                now_ms,
            )
        });
        let items = unified.flatten().or_else(|| {
            let mut inputs = list.last_inputs.clone();
            inputs.ui.selected_session_ids.clear();
            let menus = SidebarMenus::new(&self.gx_store.core, list.view(), &inputs, &host, now_ms)
                .with_rows_below(Some(Vec::new()));
            let drawn = menus.row_menu(session_id);
            let items = drawn.or_else(|| {
                let view = ghostex_gx_core::extension_panel::unfiltered_local_view(
                    &self.gx_store.core,
                    &inputs,
                    now_ms,
                );
                SidebarMenus::new(&self.gx_store.core, &view, &inputs, &host, now_ms)
                    .with_rows_below(Some(Vec::new()))
                    .row_menu(session_id)
            })?;
            Some(
                items
                    .iter()
                    .map(ghostex_gx_core::MenuItem::to_json)
                    .collect::<Vec<Value>>(),
            )
        });
        let items = items.unwrap_or_default();
        let items = popup_row_into_quick_row(
            crate::app::session_popup::with_open_in_new_window_row(items, session_id),
        );
        let items = self.with_native_sidebar_chief_rows(session_id, items, cx);
        let items = self.gx_store_with_place_rows(session_id, items);
        self.with_flow_chat_rows(session_id, items)
    }

    /// Answers a `sessionMenu` request from the store rather than sending it to the old runtime.
    /// Returns whether it was answered here; `false` leaves the command on its old path.
    pub(crate) fn gx_store_answer_session_menu(
        &mut self,
        command: &Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if command["type"] != "sessionMenu" || !self.gx_store_sidebar_list_ready() {
            return false;
        }
        let Some(session_id) = command["sessionId"].as_str().map(str::to_string) else {
            return false;
        };
        let owner_id = command["ownerId"].as_str().unwrap_or_default().to_string();
        let action = command["action"].as_str().and_then(HoverAction::from_id);
        let items = self.gx_store_session_menu_rows(&session_id, action, cx);
        let owns_panel = self
            .native_sidebar
            .menu
            .as_ref()
            .and_then(|menu| menu.account_panel.as_ref())
            .is_some_and(|(owner, _)| *owner == owner_id);
        if !owns_panel {
            return true;
        }
        if items.is_empty() {
            self.dismiss_native_sidebar_menu(cx);
            return true;
        }
        let index = self
            .native_sidebar
            .menu
            .as_ref()
            .and_then(|menu| menu.account_panel.as_ref())
            .map(|(_, index)| *index)
            .unwrap_or_default();
        if let Some(panel) = self
            .native_sidebar
            .menu
            .as_mut()
            .and_then(|menu| menu.panels.get_mut(index))
        {
            panel.replace_items(items);
        }
        cx.notify();
        true
    }
}

/// `hud.agents`.
fn agents(value: &Value) -> Vec<LauncherAgent> {
    value
        .as_array()
        .map(|agents| {
            agents
                .iter()
                .map(|agent| LauncherAgent {
                    agent_id: text(agent, "agentId"),
                    name: text(agent, "name"),
                    icon: agent
                        .get("icon")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    uses_own_login: agent.get("usesOwnLogin").and_then(Value::as_bool)
                        == Some(true),
                    cli_missing: agent.get("cliMissing").and_then(Value::as_bool) == Some(true),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// One Saved Action list.
fn commands(value: &Value) -> Vec<HeaderCommand> {
    value
        .as_array()
        .map(|commands| {
            commands
                .iter()
                .map(|command| HeaderCommand {
                    command_id: text(command, "commandId"),
                    name: text(command, "name"),
                    icon: command
                        .get("icon")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    show_on_project_row: command.get("showOnProjectRow").and_then(Value::as_bool)
                        == Some(true),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The header Open In button's targets, each with the icon that button draws for it.
fn open_targets() -> Vec<MenuOpenTarget> {
    gpui_visible_open_targets_from_current_settings()
        .into_iter()
        .map(|target| {
            // The button's icons live in the folder a menu row's icon name resolves into, so the
            // row names the same file without its folder and extension.
            let (asset, _) = titlebar_open_target_icon_for_id(&target.id);
            MenuOpenTarget {
                icon: asset
                    .trim_start_matches("titlebar/")
                    .trim_end_matches(".svg")
                    .to_string(),
                target_id: target.id,
                label: target.label,
            }
        })
        .collect()
}

fn commands_by_project(value: &Value) -> BTreeMap<String, Vec<HeaderCommand>> {
    value
        .as_object()
        .map(|projects| {
            projects
                .iter()
                .map(|(project_id, list)| (project_id.clone(), commands(list)))
                .collect()
        })
        .unwrap_or_default()
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// CDXC:ContextMenus 2026-11-18 DECISION:
/// User: "move Popup to be the 3rd button after rename and pin". Popout (added by `session_popup::with_open_in_new_window_row`) moves into the menu's quick row right after Rename and Pin, and leaves the list; a menu with no quick row keeps it where it was added. Since 2026-11-20 (the one session menu, gx-core sidebar_menu/layout.rs) the action is named Popout everywhere, so the tile and a row read the same.
fn popup_row_into_quick_row(mut items: Vec<Value>) -> Vec<Value> {
    let Some(popup_at) = items.iter().position(|item| {
        item["command"]["action"] == crate::app::session_popup::OPEN_IN_NEW_WINDOW_ACTION
    }) else {
        return items;
    };
    let Some(quick_at) = items.iter().position(|item| item["quick"].is_array()) else {
        return items;
    };
    let popup = items.remove(popup_at);
    // Removing an earlier row shifts the quick row down by one; the quick row leads the menu, so
    // this only matters for odd shapes.
    let quick_at = if popup_at < quick_at {
        quick_at - 1
    } else {
        quick_at
    };
    if let Some(buttons) = items[quick_at]["quick"].as_array_mut() {
        let at = buttons.len().min(2);
        buttons.insert(at, popup);
    }
    items
}
