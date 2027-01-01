// C1 wave-4 deferred split: apps/desktop/src/app/titlebar.rs (~3.9k lines)
// further divided into responsibility-scoped submodules, pure move (the
// only edit from the original app/titlebar.rs body is wrapping each group
// of `impl GhostexGpuiApp` methods in its own impl block; multiple impl
// blocks for the same type across files is the established pattern used by
// every sibling file in apps/desktop/src/app/). This file holds settings/tips-menu actions plus titlebar action selection/state and configured-action running.
// See docs/2026-08-22/repo-restructure/SPLITS.md C1.

// C1 wave-4 extraction: `impl GhostexGpuiApp` methods moved verbatim out of
// main.rs (pure move; the only edit is the `pub(crate) ` visibility prefix the
// cross-module split requires). See docs/2026-08-22/repo-restructure/SPLITS.md C1.
//
// Cluster: titlebar menus, popups, actions, and titlebar render_* builders

// RefCell backs cross-platform runtime state (window frame persistence), not
// just the macOS-only shims that first introduced the import.

use gpui::Window;

use crate::app::consts::*;
use crate::app::core::*;
use crate::app::helpers::board_gxserver::projects_and_previous_sessions::*;
use crate::app::helpers::remote::attach::*;
use crate::app::helpers::remote::sidebar_hud::*;
use crate::app::helpers::sidebar::native_action_exec::*;
use crate::app::helpers::titlebar::project_and_tips::*;
use crate::app::helpers::titlebar::titlebar_actions::*;
use crate::app::model::app_modal_kind::*;
use crate::app::model::command_pane_action_run::*;
use crate::app::window::toast::*;
use crate::shared_settings;

impl GhostexGpuiApp {
    pub(crate) fn open_gpui_settings_actions_modal_from_titlebar(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        /*
        CDXC:Titlebar 2026-06-24-14:24:
        Empty, missing, or unconfigured titlebar Actions paths must deep-link to the shared Settings modal Actions tab with `{ modal: "settings", initialTab: "actions" }`. Do not reopen the old configureActions modal id or a GPUI placeholder surface from this titlebar path.
        */
        let modal = GpuiAppModalKind::Settings;
        let sidebar_state_message = self.gpui_app_modal_sidebar_state_message_for_open(modal, cx);
        let mut open_message = serde_json::json!({
            "initialTab": "actions",
            "modal": modal.modal_id(),
            "type": "open",
        });
        open_message["latestSidebarStateMessage"] = sidebar_state_message.clone();
        self.open_gpui_app_modal_window(
            modal,
            open_message,
            sidebar_state_message,
            Some(window),
            cx,
        );
    }

    pub(crate) fn open_gpui_settings_extensions_page(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut gpui::Context<Self>,
    ) {
        /*
        CDXC:Extensions 2026-08-30:
        The standalone Extensions browser modal and the Settings "Customize"
        page are one Settings tab now, so every extensions entry point (app
        menu, titlebar Settings menu, titlebar right-click, the puzzle popup's
        browse row, and the `openExtensions` hotkey) deep-links here with
        `{ modal: "settings", initialTab: "extensions" }`. There is no
        `extensionsBrowser` app-modal kind any more.
        */
        let modal = GpuiAppModalKind::Settings;
        let sidebar_state_message = self.gpui_app_modal_sidebar_state_message_for_open(modal, cx);
        let mut open_message = serde_json::json!({
            "initialTab": "extensions",
            "modal": modal.modal_id(),
            "type": "open",
        });
        open_message["latestSidebarStateMessage"] = sidebar_state_message.clone();
        self.open_gpui_app_modal_window(modal, open_message, sidebar_state_message, window, cx);
    }

    /// Settings > Extensions on its Views tab, where every view has its switch.
    pub(crate) fn open_gpui_settings_views(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut gpui::Context<Self>,
    ) {
        let modal = GpuiAppModalKind::Settings;
        let sidebar_state_message = self.gpui_app_modal_sidebar_state_message_for_open(modal, cx);
        let mut open_message = serde_json::json!({
            "initialTab": "extensions",
            "initialExtensionsTab": "views",
            "modal": modal.modal_id(),
            "type": "open",
        });
        open_message["latestSidebarStateMessage"] = sidebar_state_message.clone();
        self.open_gpui_app_modal_window(modal, open_message, sidebar_state_message, window, cx);
    }

    /// The header ⋯ menu's Customize header buttons row: Settings > Extensions on its Panels & menus
    /// tab, whose first group is Header buttons (CDXC:Titlebar 2026-12-05 in
    /// render/workarea_header/header_pins.rs).
    pub(crate) fn open_gpui_settings_header_buttons(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut gpui::Context<Self>,
    ) {
        let modal = GpuiAppModalKind::Settings;
        let sidebar_state_message = self.gpui_app_modal_sidebar_state_message_for_open(modal, cx);
        let mut open_message = serde_json::json!({
            "initialTab": "extensions",
            "initialExtensionsTab": "panelsMenus",
            "initialSection": "official",
            "modal": modal.modal_id(),
            "type": "open",
        });
        open_message["latestSidebarStateMessage"] = sidebar_state_message.clone();
        self.open_gpui_app_modal_window(modal, open_message, sidebar_state_message, window, cx);
    }

    pub(crate) fn open_gpui_settings_accounts_page(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.open_gpui_settings_accounts_page_for_provider(None, window, cx);
    }

    /// CDXC:AgentProviders 2026-10-31 DECISION:
    /// User, of a usage notice: "why isn't there a button i can click on to relogin for that account or to go to the accounts settings page". Settings > Accounts is where a sign-in runs and shows its progress, so a notice's Reconnect opens it on that account with the sign-in already started.
    pub(crate) fn open_gpui_settings_accounts_reconnect(
        &mut self,
        account_id: Option<&str>,
        machine: Option<&str>,
        window: Option<&mut Window>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.open_gpui_settings_accounts_on(account_id, machine, true, window, cx);
    }

    /// Settings > Accounts on `account_id`'s page on `machine`, its sign-in started when
    /// `sign_in`.
    pub(crate) fn open_gpui_settings_accounts_on(
        &mut self,
        account_id: Option<&str>,
        machine: Option<&str>,
        sign_in: bool,
        window: Option<&mut Window>,
        cx: &mut gpui::Context<Self>,
    ) {
        let modal = GpuiAppModalKind::Settings;
        let sidebar_state_message = self.gpui_app_modal_sidebar_state_message_for_open(modal, cx);
        let mut open_message = serde_json::json!({
            "initialTab": "accounts",
            "modal": modal.modal_id(),
            "type": "open",
        });
        if let Some(account_id) = account_id {
            let field = if sign_in {
                "initialAccountsReconnect"
            } else {
                "initialAccountsAccount"
            };
            open_message[field] = serde_json::json!(account_id);
        }
        // Another computer's account signs in there, with that computer in the page's title
        // (the chat's Reconnect does the same: CDXC:AgentProviders 2026-12-28 in
        // native_chat/actions.rs).
        if let Some(machine) = machine.filter(|machine| *machine != "local") {
            open_message["initialMachineId"] = serde_json::json!(machine);
        }
        open_message["latestSidebarStateMessage"] = sidebar_state_message.clone();
        self.open_gpui_app_modal_window(modal, open_message, sidebar_state_message, window, cx);
    }

    /// Settings > Accounts, showing `provider`'s (`claude`, `codex`) accounts when one is named.
    /// Opens Settings on page `tab` (a `SettingsTabId` id).
    pub(crate) fn open_gpui_settings_tab(
        &mut self,
        tab: &str,
        window: Option<&mut Window>,
        cx: &mut gpui::Context<Self>,
    ) {
        let modal = GpuiAppModalKind::Settings;
        let sidebar_state_message = self.gpui_app_modal_sidebar_state_message_for_open(modal, cx);
        let open_message = serde_json::json!({
            "initialTab": tab,
            "modal": modal.modal_id(),
            "type": "open",
            "latestSidebarStateMessage": sidebar_state_message.clone(),
        });
        self.open_gpui_app_modal_window(modal, open_message, sidebar_state_message, window, cx);
    }

    /// Settings > Projects searched to Chats without a project start in, which holds the For every
    /// project fold open on that row (No project's Configure, gx-core sidebar_menu/project.rs).
    pub(crate) fn open_gpui_settings_no_project(&mut self, cx: &mut gpui::Context<Self>) {
        let modal = GpuiAppModalKind::Settings;
        let sidebar_state_message = self.gpui_app_modal_sidebar_state_message_for_open(modal, cx);
        let open_message = serde_json::json!({
            "initialTab": "projects",
            "initialSearchQuery": "Chats without a project start in",
            "modal": modal.modal_id(),
            "type": "open",
            "latestSidebarStateMessage": sidebar_state_message.clone(),
        });
        self.open_gpui_app_modal_window(modal, open_message, sidebar_state_message, None, cx);
    }

    /// Settings > Permissions with its activity log open (the bell's security rows).
    pub(crate) fn open_gpui_settings_security_log(&mut self, cx: &mut gpui::Context<Self>) {
        let modal = GpuiAppModalKind::Settings;
        let sidebar_state_message = self.gpui_app_modal_sidebar_state_message_for_open(modal, cx);
        let open_message = serde_json::json!({
            "initialTab": "permissions",
            "initialSection": "log",
            "modal": modal.modal_id(),
            "type": "open",
            "latestSidebarStateMessage": sidebar_state_message.clone(),
        });
        self.open_gpui_app_modal_window(modal, open_message, sidebar_state_message, None, cx);
    }

    pub(crate) fn open_gpui_settings_accounts_page_for_provider(
        &mut self,
        provider: Option<&str>,
        window: Option<&mut Window>,
        cx: &mut gpui::Context<Self>,
    ) {
        let modal = GpuiAppModalKind::Settings;
        let sidebar_state_message = self.gpui_app_modal_sidebar_state_message_for_open(modal, cx);
        let mut open_message = serde_json::json!({
            "initialTab": "accounts",
            "modal": modal.modal_id(),
            "type": "open",
        });
        if let Some(provider) = provider {
            open_message["initialAccountsProvider"] = serde_json::json!(provider);
        }
        open_message["latestSidebarStateMessage"] = sidebar_state_message.clone();
        self.open_gpui_app_modal_window(modal, open_message, sidebar_state_message, window, cx);
    }

    pub(crate) fn open_gpui_settings_agent_hooks_page(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let modal = GpuiAppModalKind::Settings;
        let sidebar_state_message = self.gpui_app_modal_sidebar_state_message_for_open(modal, cx);
        /*
        CDXC:AgentHooks 2026-09-04 DECISION:
        User: the hook warning should "just open this page in settings and scroll down to" the Agents roster "without searching for anything".
        A seeded "Agent Hooks" search used to land on Integrations, where that section no longer exists, and showed an empty result.
        */
        let mut open_message = serde_json::json!({
            "initialAgentsSection": "agentHooks",
            "initialTab": "agents",
            "modal": modal.modal_id(),
            "type": "open",
        });
        open_message["latestSidebarStateMessage"] = sidebar_state_message.clone();
        self.open_gpui_app_modal_window(
            modal,
            open_message,
            sidebar_state_message,
            Some(window),
            cx,
        );
    }

    /// Empty while the Actions extension is off, so the Start menu, the Start Action hotkeys and
    /// every other runner find nothing to run; the saved actions themselves stay in gxserver.
    pub(crate) fn visible_gpui_titlebar_actions(&self) -> Vec<GpuiTitlebarAction> {
        if !self.built_in_extension_enabled(ghostex_settings_catalog::built_in_extensions::ACTIONS)
        {
            return Vec::new();
        }
        if !self.titlebar_actions_are_of_project() {
            return Vec::new();
        }
        self.titlebar_actions_snapshot.clone()
    }

    /// The Global Actions the Start menu lists under its "Global" heading; empty while the Actions
    /// extension is off, like the project's own.
    pub(crate) fn visible_gpui_titlebar_global_actions(&self) -> Vec<GpuiTitlebarAction> {
        if !self.built_in_extension_enabled(ghostex_settings_catalog::built_in_extensions::ACTIONS)
        {
            return Vec::new();
        }
        gpui_titlebar_global_actions_from_sidebar_hud(
            self.gx_store.runtime_facts.hud().map(|hud| hud.as_ref()),
        )
    }

    /// A Start menu row's click, forwarded from the window that hosts the menu.
    pub(crate) fn run_start_menu_pick(
        &mut self,
        pick: crate::app::titlebar::actions_menu_rows::StartMenuPick,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        use crate::app::titlebar::actions_menu_rows::StartMenuPick;
        match pick {
            StartMenuPick::Project(index) => self.run_gpui_titlebar_action_index(index, window, cx),
            StartMenuPick::Global(command_id) => {
                self.run_gpui_titlebar_global_action(&command_id, window, cx)
            }
            StartMenuPick::Configure => {
                self.open_gpui_settings_actions_modal_from_titlebar(window, cx)
            }
        }
    }

    /// A Start menu Global Action row: resolved by `plan_sidebar_command_run` with the global
    /// scope, as a project row's pinned Global Action and `ghostex run-action <id> --scope global`
    /// are, and run in the active project (a Terminal Action in its folder).
    ///
    /// CDXC:AgentLauncher 2026-11-08 WHY: the Action runner records what it ran as the project's
    /// last-used Start Action, which is what the Start button's one click repeats. Only the
    /// project's own Actions may take that place, so the project's choice is put back after a
    /// Global run instead of being replaced by an id the button cannot find.
    pub(crate) fn run_gpui_titlebar_global_action(
        &mut self,
        command_id: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.built_in_extension_enabled(ghostex_settings_catalog::built_in_extensions::ACTIONS)
        {
            self.show_global_action_failed_toast(
                "Actions is turned off",
                "Turn it on in Settings > Extensions to run Actions.",
                cx,
            );
            return;
        }
        let plan = ghostex_gx_core::plan_sidebar_command_run(
            self.gx_store.runtime_facts.hud().map(|hud| hud.as_ref()),
            &serde_json::json!({ "commandId": command_id, "scope": "global" }),
            self.gx_store.core.focus().active_project.as_ref(),
        );
        let payload = match plan {
            ghostex_gx_core::SidebarCommandRun::Unsupported => {
                self.show_global_action_failed_toast(
                    "Global Action not found",
                    "It may have been removed. Check it in Settings > Actions.",
                    cx,
                );
                return;
            }
            ghostex_gx_core::SidebarCommandRun::OpenSettings => {
                self.open_gpui_settings_actions_modal_from_titlebar(window, cx);
                return;
            }
            ghostex_gx_core::SidebarCommandRun::Run { action, .. } => action,
        };
        let Ok(action) = gpui_sidebar_command_action_from_json(&payload.to_string()) else {
            self.show_global_action_failed_toast(
                "Couldn't run Global Action",
                "Its saved command or address could not be read. Open it in Settings > Actions and save it again.",
                cx,
            );
            return;
        };
        let project_choice = self.active_action_command_id.clone();
        self.run_gpui_titlebar_action(action, window, cx);
        if self.active_action_command_id != project_choice {
            if let Some(choice) = project_choice.as_deref() {
                self.persist_gpui_titlebar_project_selection(
                    GPUI_TITLEBAR_ACTION_SELECTIONS_SETTINGS_KEY,
                    choice,
                );
            }
            self.active_action_command_id = project_choice;
            cx.notify();
        }
    }

    /// A Start menu Global Action that could not run says so instead of doing nothing.
    fn show_global_action_failed_toast(
        &mut self,
        title: &str,
        description: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        self.app_toast_id_counter = self.app_toast_id_counter.wrapping_add(1);
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                id: format!("gpui-app-toast-{}", self.app_toast_id_counter),
                level: GpuiAppToastLevel::Error,
                title: title.to_string(),
                description: Some(description.to_string()),
                copy_text: None,
                action: None,
                loading: false,
                persistent: false,
                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                epoch: 0,
            },
            cx,
        );
    }

    /// The settings poll's read of the titlebar's Actions: only when the sidebar HUD moved since
    /// `seen`, the HUD the last such read went with.
    ///
    /// CDXC:AgentLauncher 2026-10-23 WHY:
    /// The poll used to ask gxserver for `/api/readSidebarHud` every two seconds, forever, to keep
    /// the Actions current. gxserver announces every Actions change (a project's row for its own
    /// Actions, `globalSidebarCommandsChanged` for the Global ones) and the store re-reads and
    /// recomposes the sidebar HUD from it, so a HUD that did not move means Actions that did not
    /// either. A project switch, a Settings save and a remote reconnect still read them at once.
    /// The poll keeps the 30-second extensions check those reads used to carry.
    pub(crate) fn refresh_titlebar_actions_if_hud_moved(
        &mut self,
        seen: &mut Option<std::sync::Weak<serde_json::Value>>,
        cx: &mut gpui::Context<Self>,
    ) {
        let hud = self
            .native_sidebar
            .snapshot
            .as_ref()
            .map(|snapshot| &snapshot.hud);
        let moved = match (hud, seen.as_ref()) {
            (Some(hud), Some(seen)) => !std::ptr::eq(std::sync::Arc::as_ptr(hud), seen.as_ptr()),
            (Some(_), None) => true,
            (None, _) => false,
        };
        if !moved {
            self.refresh_extensions_if_stale(cx);
            return;
        }
        // A weak handle keeps the old allocation from being reused for a new HUD at the same
        // address, without keeping the old document alive.
        *seen = hud.map(std::sync::Arc::downgrade);
        self.refresh_titlebar_actions_in_background(cx);
    }

    /// Whether the Actions at hand are those of the project in view, not of the one before it.
    fn titlebar_actions_are_of_project(&self) -> bool {
        self.titlebar_actions_project.as_deref() == self.view_project_id()
    }

    /// Until the project's own Actions are read, Start has the ones it had last time, never those of
    /// the project that was in view before: its command would run in this one.
    fn show_known_titlebar_actions_of_project(&mut self) {
        if self.titlebar_actions_are_of_project() {
            return;
        }
        let project = self.view_project_id().map(str::to_string);
        let seen = project
            .as_ref()
            .and_then(|project| self.titlebar_actions_seen.get(project));
        self.titlebar_actions_snapshot = seen.cloned().unwrap_or_default();
        if seen.is_some() {
            self.titlebar_actions_project = project;
        }
    }

    pub(crate) fn refresh_titlebar_actions_in_background(&mut self, cx: &mut gpui::Context<Self>) {
        self.show_known_titlebar_actions_of_project();
        if self.titlebar_actions_refresh_in_flight {
            return;
        }
        self.titlebar_actions_refresh_in_flight = true;
        let fetched_project_id = self.view_project_id().map(str::to_string);
        let request_project_id = fetched_project_id.clone();
        /*
        CDXC:RemoteMachines 2026-08-29:
        A remote project's Actions live on the machine that owns it, so a remote
        active project reads that machine's HUD through its live tunnel. The
        local daemon does not know a `remote:` project id and would answer with
        its own unconfigured defaults, which is what used to make the Actions
        button deep-link to Settings for every remote project. A remote project
        whose machine is not connected has no Actions to show, so it stays empty
        rather than borrowing the local daemon's answer.
        */
        let remote_reference = request_project_id
            .as_deref()
            .and_then(gpui_remote_project_reference_from_project_id);
        let remote_request = remote_reference.as_ref().map(|reference| {
            (
                self.gpui_remote_gxserver_request_target(reference.remote_machine_id.as_str()),
                reference.project_id.clone(),
            )
        });
        cx.spawn(async move |this, cx| {
            let actions = cx
                .background_executor()
                .spawn(async move {
                    match remote_request {
                        Some((Some(target), project_id)) => {
                            gpui_remote_titlebar_actions_for_project(&target, project_id.as_str())
                        }
                        Some((None, _)) => Vec::new(),
                        None => gpui_titlebar_actions_for_active_project_id(
                            request_project_id.as_deref(),
                        ),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.titlebar_actions_refresh_in_flight = false;
                let current_project_id = this.view_project_id().map(str::to_string);
                if current_project_id != fetched_project_id {
                    this.refresh_titlebar_actions_in_background(cx);
                    return;
                }
                if let Some(project) = &fetched_project_id {
                    this.titlebar_actions_seen
                        .insert(project.clone(), actions.clone());
                }
                this.titlebar_actions_project = fetched_project_id;
                if this.titlebar_actions_snapshot != actions {
                    this.titlebar_actions_snapshot = actions;
                    cx.notify();
                }
                this.refresh_extensions_if_stale(cx);
            });
        })
        .detach();
    }

    pub(crate) fn titlebar_selection_owner_project_id(&self) -> Option<&str> {
        self.view_project_snapshot()
            .and_then(|snapshot| snapshot.selection_owner_project_id.as_ref())
            .map(|project_id| project_id.0.as_str())
    }

    pub(crate) fn restore_gpui_titlebar_project_selections(&mut self) {
        let Some(project_id) = self
            .titlebar_selection_owner_project_id()
            .map(str::to_string)
        else {
            self.active_open_target_id = None;
            self.active_action_command_id = None;
            return;
        };
        let settings = shared_settings::shared_sidebar_settings_snapshot();
        self.active_open_target_id = gpui_titlebar_project_selection_from_settings(
            settings.object(),
            GPUI_TITLEBAR_OPEN_TARGET_SELECTIONS_SETTINGS_KEY,
            &project_id,
        );
        self.active_action_command_id = gpui_titlebar_project_selection_from_settings(
            settings.object(),
            GPUI_TITLEBAR_ACTION_SELECTIONS_SETTINGS_KEY,
            &project_id,
        );
    }

    pub(crate) fn persist_gpui_titlebar_project_selection(&self, settings_key: &str, value: &str) {
        let Some(project_id) = self.titlebar_selection_owner_project_id() else {
            return;
        };
        let _ = gpui_persist_titlebar_project_selection(settings_key, project_id, value);
    }

    pub(crate) fn configured_gpui_titlebar_actions(&self) -> Vec<GpuiTitlebarAction> {
        self.visible_gpui_titlebar_actions()
            .into_iter()
            .filter(GpuiTitlebarAction::is_configured)
            .collect()
    }

    pub(crate) fn active_gpui_titlebar_action(&self) -> Option<GpuiTitlebarAction> {
        let actions = self.configured_gpui_titlebar_actions();
        self.active_action_command_id
            .as_deref()
            .and_then(|active_id| {
                actions
                    .iter()
                    .find(|action| action.command_id == active_id)
                    .cloned()
            })
            .or_else(|| actions.into_iter().next())
    }

    pub(crate) fn titlebar_quick_action_button_on_cooldown(&self) -> bool {
        self.titlebar_quick_action_cooldown_until
            .is_some_and(|until| std::time::Instant::now() < until)
    }

    pub(crate) fn begin_titlebar_quick_action_button_cooldown(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        /*
        CDXC:AgentLauncher 2026-08-27:
        Every command-Action terminal launch arms a 2-second cooldown on the
        titlebar Quick Actions button, because clicking it while the Action is
        still running now kills and relaunches that terminal — without the
        cooldown, spamming the button would churn kill/create cycles. Popup
        menu rows and hotkeys stay ungated; only the primary button click is.
        */
        let cooldown = std::time::Duration::from_secs(2);
        self.titlebar_quick_action_cooldown_until = Some(std::time::Instant::now() + cooldown);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(cooldown).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    pub(crate) fn run_active_gpui_titlebar_action(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.titlebar_quick_action_button_on_cooldown()
            || !self
                .built_in_extension_enabled(ghostex_settings_catalog::built_in_extensions::ACTIONS)
        {
            return;
        }
        // Not read yet is not the same as none: that one opens Settings.
        if !self.titlebar_actions_are_of_project() {
            return;
        }
        let Some(action) = self.active_gpui_titlebar_action() else {
            self.open_gpui_settings_actions_modal_from_titlebar(window, cx);
            return;
        };
        self.run_gpui_titlebar_action_from_titlebar(action, window, cx);
    }

    pub(crate) fn run_gpui_titlebar_action_index(
        &mut self,
        action_index: usize,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(action) = self
            .visible_gpui_titlebar_actions()
            .into_iter()
            .nth(action_index)
        else {
            return;
        };
        self.run_gpui_titlebar_action_from_titlebar(action, window, cx);
    }

    pub(crate) fn run_configured_gpui_titlebar_action_index(
        &mut self,
        action_index: usize,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(action) = self
            .configured_gpui_titlebar_actions()
            .into_iter()
            .nth(action_index)
        else {
            return;
        };
        self.run_gpui_titlebar_action_from_titlebar(action, window, cx);
    }

    pub(crate) fn run_gpui_titlebar_action_from_titlebar(
        &mut self,
        mut action: GpuiTitlebarAction,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        /*
        CDXC:Titlebar 2026-06-27-09:26:
        Titlebar left-clicks, right-click menu rows, and positional Action hotkeys are click sources, so GPUI derives Debug reruns from sanitized local feedback just like the React command palette. Sidebar bridge payloads call `run_gpui_titlebar_action` directly and keep their explicit `runMode` authority.
        */
        action.run_mode = gpui_titlebar_action_run_mode_for_click(
            &action,
            self.sidebar_command_run_feedback_states
                .get(&action.command_id),
        );
        self.run_gpui_titlebar_action(action, window, cx);
    }

    pub(crate) fn run_gpui_titlebar_action(
        &mut self,
        action: GpuiTitlebarAction,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if !action.is_configured() {
            self.open_gpui_settings_actions_modal_from_titlebar(window, cx);
            return;
        }

        match action.action_type {
            GpuiTitlebarActionType::Browser => {
                let Some(url) = action
                    .url
                    .as_deref()
                    .and_then(|url| gpui_trimmed_nonempty_str(Some(url)))
                    .map(str::to_string)
                else {
                    self.open_gpui_settings_actions_modal_from_titlebar(window, cx);
                    return;
                };
                self.persist_gpui_titlebar_project_selection(
                    GPUI_TITLEBAR_ACTION_SELECTIONS_SETTINGS_KEY,
                    &action.command_id,
                );
                self.active_action_command_id = Some(action.command_id);
                self.open_gpui_browser_action_url(url, window, cx);
            }
            GpuiTitlebarActionType::Terminal => {
                let Some(command) = action
                    .command
                    .as_deref()
                    .and_then(|command| gpui_trimmed_nonempty_str(Some(command)))
                    .map(str::to_string)
                else {
                    self.open_gpui_settings_actions_modal_from_titlebar(window, cx);
                    return;
                };
                let title = action.command_title();
                let command_id = action.command_id.clone();
                self.persist_gpui_titlebar_project_selection(
                    GPUI_TITLEBAR_ACTION_SELECTIONS_SETTINGS_KEY,
                    &command_id,
                );
                self.active_action_command_id = Some(command_id.clone());
                #[cfg(not(ghostex_web))]
                if self.islands_on() {
                    self.islands_start(&action, &command, cx);
                    self.open_gpui_titlebar_action_links(&action.links, window, cx);
                    return;
                }
                /*
                CDXC:RemoteMachines 2026-08-29:
                The Action belongs to a remote project, so its command has to run
                on the machine that owns that project — the local command pane
                would run the project's command here, against a path that only
                exists there. Debug reruns collapse into the same remote launch
                because the debug workspace terminal is a local surface too.
                */
                if let Some(reference) = self.view_remote_project_reference() {
                    self.run_gpui_remote_command_action_terminal(
                        reference, command_id, title, command, window, cx,
                    );
                    self.open_gpui_titlebar_action_links(&action.links, window, cx);
                    return;
                }
                match action.run_mode {
                    GpuiTitlebarActionRunMode::Default => {
                        self.open_gpui_command_action_terminal(
                            command_id,
                            title,
                            command,
                            action.play_completion_sound,
                            action.close_terminal_on_exit,
                            window,
                            cx,
                        );
                    }
                    GpuiTitlebarActionRunMode::Debug => {
                        self.open_gpui_debug_command_action_terminal(title, command, cx);
                    }
                }
                self.open_gpui_titlebar_action_links(&action.links, window, cx);
            }
        }
    }
}
