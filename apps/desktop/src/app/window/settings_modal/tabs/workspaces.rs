//! The Workspaces page: every workspace with its name, color, kind (Work or Personal), Linear API
//! key, Jira sign-in, Claude and Codex accounts and browser sign-ins, plus New workspace and Delete. It reads
//! `/api/readWorkspaces`, `/api/readWorkModeStatus` (which keys exist, never their values) and
//! `/api/agentAccounts` (the Claude and Codex accounts), and writes through `/api/createWorkspace`,
//! `/api/updateWorkspace`, `/api/deleteWorkspace`, `/api/setLinearApiKey` and
//! `/api/setJiraSignIn` (`workspaces/jira.rs`).
//!
//! CDXC:Workspaces 2026-10-09 DECISION:
//! User (mockup 09): one Settings page for the workspaces, each with a field per key and a status
//! line under it; Work or Personal sets whether its projects start with work mode on. The Linear
//! key is shared by the workspace's projects (a project can still override it), and the Personal
//! workspace's key is the shared one. A Work workspace also gets its team's rows (Convex, Slack,
//! the team's Linear key: `workspaces/team.rs`), its Team flow (`workspaces/slack_flow.rs`) and its
//! team-flow steps (`workspaces/flow_steps.rs`).
//! SEE-ALSO: server/src/server/route_http/workspaces.rs, server/src/work_mode/credentials.rs,
//! apps/desktop/src/app/workspace_browser.rs (`clear_workspace_browser_signins`).
mod claude_accounts;
mod coming;
mod drafts;
mod flow_steps;
mod instructions;
mod jira;
pub(crate) mod shape;
mod slack_flow;
mod still;
mod team;
mod tracker;

use super::super::catalog::SettingOption;
use super::super::fields::notice::{greyed_out, is_service_unreachable, service_unreachable_state};
use super::super::fields::{
    ButtonVariant, ComputerDropdownLook, ComputerOption, FieldStates, RowSpec, SettingsPage,
    coming_rows, computer_dropdown, hold_link, rows_are_coming, say_unread, setting_row,
    settings_button, settings_icon, settings_section, settings_section_named, settings_segmented,
    settings_text_input, skeleton, static_note, switch_control, unread_line,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::palette::SettingsPalette;
use super::super::rail::{rail_pages, render_no_matches};
use super::super::store::{SettingsStore, post_store_message, store_gxserver_rpc};
use crate::app::gx_chat::session_directory::machine_icon;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Task, Window, div, px, rgb,
};
use gpui_component::h_flex;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use still::Read;

const RPC_TIMEOUT: Duration = Duration::from_secs(15);
/// Checking a Linear key is a call to Linear.
const LINEAR_KEY_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a typed name waits before it is saved.
const NAME_SAVE_DELAY: Duration = Duration::from_millis(600);
const DEFAULT_WORKSPACE_ID: &str = "personal";
/// The list of the workspaces themselves, for `SettingsStore::remember_rows`.
pub(crate) const WORKSPACES: &str = "workspaces/list";

/// The workspace colors offered (the Spaces palette).
const WORKSPACE_COLORS: [&str; 12] = [
    "#596fd1", "#3f8fc7", "#2f9b95", "#3aa675", "#8c9b45", "#c4a23d", "#d6873f", "#c95353",
    "#d75b72", "#b36ad4", "#7c6df2", "#4f5663",
];

pub(crate) fn workspaces_tab_view(store: &Entity<SettingsStore>, cx: &mut App) -> AnyView {
    cx.new(|cx| WorkspacesTab::new(store.clone(), cx)).into()
}

pub(crate) struct WorkspacesTab {
    store: Entity<SettingsStore>,
    /// Whether this is the page Settings shows, as of the store's last change.
    shown: bool,
    fields: FieldStates,
    /// `sidebarWorkspaces` from the last read.
    workspaces: Option<Value>,
    error: Option<String>,
    /// `linearKeys` from `/api/readWorkModeStatus`: which keys exist.
    linear_keys: Option<Value>,
    /// `jira` from `/api/readWorkModeStatus`: each workspace's Jira site, email and account.
    jira: Option<Value>,
    /// Workspaces whose Jira sign-in is being checked and saved.
    saving_jira: HashSet<String>,
    /// The saved Claude accounts with their detected `claude.ai` connectors.
    claude_accounts: Vec<claude_accounts::WorkspaceAccountInfo>,
    codex_accounts: Vec<claude_accounts::WorkspaceAccountInfo>,
    grok_accounts: Vec<claude_accounts::WorkspaceAccountInfo>,
    /// Whether `/api/agentAccounts` is being refreshed.
    reloading_accounts: bool,
    /// Per-workspace file-backed agent instructions from `/api/readWorkspaceInstructions`.
    instructions: HashMap<String, instructions::WorkspaceInstructionsState>,
    /// The instructions of every workspace could not be read; cleared once a read works.
    instructions_failed: bool,
    /// A Linear key typed but not saved yet, per workspace.
    key_drafts: HashMap<String, String>,
    /// Workspaces whose Linear key is being checked and saved.
    saving_keys: HashSet<String>,
    /// The Linear account a key was saved for, per workspace, from this session's saves.
    key_accounts: HashMap<String, String>,
    /// A name typed, waiting to be saved.
    name_saves: HashMap<String, Task<()>>,
    masked: HashMap<SharedString, bool>,
    confirm_delete: Option<String>,
    /// Typed-but-unsaved text on the team rows, by input id.
    drafts: HashMap<SharedString, String>,
    /// Each Work workspace's team connection, Slack flow settings and team-flow steps.
    team: HashMap<String, team::TeamConnectionState>,
    slack_flows: HashMap<String, slack_flow::SlackFlowState>,
    flow_steps: HashMap<String, flow_steps::FlowStepsState>,
    /// Each workspace's primary tracker (Linear or GitHub).
    trackers: HashMap<String, tracker::TrackerState>,
    /// Which of these answers are this visit's own.
    reads: still::Reads,
}

impl SettingsPage for WorkspacesTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

/// The workspaces of `/api/readWorkspaces`' answer, in their order.
fn ordered(state: Option<&Value>) -> Vec<Value> {
    let Some(state) = state else {
        return Vec::new();
    };
    state
        .get("order")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter_map(|id| state.get("workspaces")?.get(id).cloned())
        .collect()
}

/// Whether a workspace has a Linear key, by `linearKeys` of `/api/readWorkModeStatus`.
fn linear_key_in(keys: Option<&Value>, workspace_id: &str) -> bool {
    let Some(keys) = keys else {
        return false;
    };
    if workspace_id == DEFAULT_WORKSPACE_ID {
        return keys.get("shared").and_then(Value::as_bool) == Some(true);
    }
    keys.get("workspaces")
        .and_then(Value::as_array)
        .is_some_and(|ids| ids.iter().any(|id| id.as_str() == Some(workspace_id)))
}

impl WorkspacesTab {
    fn new(store: Entity<SettingsStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |page, store, cx| {
            // Back on this page: an account added in Accounts meanwhile shows.
            let shown = store.read(cx).active_tab() == SettingsTabId::Workspaces;
            if shown && !page.shown {
                page.reload_accounts(cx);
            }
            page.shown = shown;
            cx.notify();
        })
        .detach();
        let shown = store.read(cx).active_tab() == SettingsTabId::Workspaces;
        cx.spawn(async move |page, cx| {
            let _ = page.update(cx, |page, cx| page.reload(cx));
        })
        .detach();
        let known = store.read(cx).request().sidebar_workspaces.clone();
        let mut page = Self {
            store,
            shown,
            fields: FieldStates::default(),
            workspaces: None,
            error: None,
            linear_keys: None,
            jira: None,
            saving_jira: HashSet::new(),
            claude_accounts: Vec::new(),
            codex_accounts: Vec::new(),
            grok_accounts: Vec::new(),
            reloading_accounts: false,
            instructions: HashMap::new(),
            instructions_failed: false,
            key_drafts: HashMap::new(),
            saving_keys: HashSet::new(),
            key_accounts: HashMap::new(),
            name_saves: HashMap::new(),
            masked: HashMap::new(),
            confirm_delete: None,
            drafts: HashMap::new(),
            team: HashMap::new(),
            slack_flows: HashMap::new(),
            flow_steps: HashMap::new(),
            trackers: HashMap::new(),
            reads: still::Reads::begin(cx),
        };
        page.start_with_the_last_answers(known);
        page
    }

    fn rpc_available(&self, cx: &App) -> bool {
        self.store.read(cx).request().gxserver_rpc_available
    }

    fn toast(&self, level: &str, title: &str, description: &str, cx: &mut App) {
        self.store
            .update(cx, |store, cx| store.toast(level, title, description, cx));
    }

    /// Reads the workspaces, which Linear keys exist, and the Claude and Codex accounts.
    fn reload(&mut self, cx: &mut Context<Self>) {
        if !self.rpc_available(cx) {
            self.error = Some("Ghostex's background service is not reachable.".to_string());
            cx.notify();
            return;
        }
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/readWorkspaces",
            json!({}),
            RPC_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    let worked = result.is_ok();
                    match result {
                        Ok(result) => {
                            page.workspaces = result.get("sidebarWorkspaces").cloned();
                            page.error = None;
                            page.read_each_workspace(cx);
                        }
                        Err(error) => page.error = Some(error),
                    }
                    page.read_ended(Read::Workspaces, "", worked);
                    cx.notify();
                });
            },
            cx,
        );
        // Those the app or an earlier visit knows don't wait for that answer.
        self.ask_failed_again(cx);
        self.read_each_workspace(cx);
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/readWorkModeStatus",
            json!({}),
            RPC_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    let worked = result.is_ok();
                    match result {
                        Ok(result) => {
                            page.linear_keys = result.get("linearKeys").cloned();
                            page.jira = result.get("jira").cloned();
                        }
                        Err(error) => page.reads.failed_because(Read::Status, error),
                    }
                    page.read_ended(Read::Status, "", worked);
                    cx.notify();
                });
            },
            cx,
        );
        self.reload_accounts(cx);
        self.reload_all_workspace_instructions(cx);
    }

    /// One workspace write, then a reload so the page shows what the daemon kept.
    fn write(
        &mut self,
        path: &'static str,
        params: Value,
        failure: &'static str,
        cx: &mut Context<Self>,
    ) {
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            path,
            params,
            RPC_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if let Err(error) = result {
                        page.toast("error", failure, &error, cx);
                    }
                    page.reload(cx);
                });
            },
            cx,
        );
    }

    fn update_workspace(&mut self, workspace_id: &str, patch: Value, cx: &mut Context<Self>) {
        let mut params = json!({ "workspaceId": workspace_id });
        if let (Some(params), Some(patch)) = (params.as_object_mut(), patch.as_object()) {
            params.extend(patch.clone());
        }
        // Shown at once; the reload after the write settles it.
        if let Some(workspace) = self
            .workspaces
            .as_mut()
            .and_then(|state| state.get_mut("workspaces"))
            .and_then(|workspaces| workspaces.get_mut(workspace_id))
            .and_then(Value::as_object_mut)
            && let Some(patch) = patch.as_object()
        {
            for (key, value) in patch {
                workspace.insert(key.clone(), value.clone());
            }
        }
        cx.notify();
        self.write(
            "/api/updateWorkspace",
            params,
            "Couldn't save the workspace",
            cx,
        );
    }

    fn schedule_name_save(&mut self, workspace_id: String, name: String, cx: &mut Context<Self>) {
        let name = name.trim().to_string();
        if name.is_empty() {
            return;
        }
        let key = workspace_id.clone();
        let task = cx.spawn(async move |page, cx| {
            cx.background_executor().timer(NAME_SAVE_DELAY).await;
            let _ = page.update(cx, |page, cx| {
                page.name_saves.remove(&workspace_id);
                let saved = page
                    .workspace(&workspace_id)
                    .and_then(|workspace| workspace.get("name"))
                    .and_then(Value::as_str)
                    == Some(name.as_str());
                if !saved {
                    // The letter follows the name unless the daemon was given one; send it.
                    let letter = name
                        .chars()
                        .find(|c| c.is_alphanumeric())
                        .map(|c| c.to_uppercase().collect::<String>());
                    page.update_workspace(
                        &workspace_id,
                        json!({ "name": name, "letter": letter }),
                        cx,
                    );
                }
            });
        });
        self.name_saves.insert(key, task);
    }

    fn save_linear_key(&mut self, workspace_id: String, cx: &mut Context<Self>) {
        let key = self
            .key_drafts
            .get(&workspace_id)
            .map(|key| key.trim().to_string())
            .unwrap_or_default();
        if key.is_empty() || self.saving_keys.contains(&workspace_id) {
            return;
        }
        self.saving_keys.insert(workspace_id.clone());
        cx.notify();
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/setLinearApiKey",
            json!({ "workspaceId": workspace_id, "apiKey": key }),
            LINEAR_KEY_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    page.saving_keys.remove(&workspace_id);
                    match result {
                        Ok(result) => {
                            page.key_drafts.remove(&workspace_id);
                            if let Some(account) = linear_account_label(&result) {
                                page.key_accounts.insert(workspace_id.clone(), account);
                            }
                            page.fields.texts.remove(&SharedString::from(format!(
                                "workspace-linear-{workspace_id}"
                            )));
                            // A workspace that never picked a tracker follows its Linear key.
                            page.reads.ask_again(Read::Tracker);
                        }
                        Err(error) => {
                            page.toast("error", "Couldn't save the Linear key", &error, cx)
                        }
                    }
                    page.reload(cx);
                });
            },
            cx,
        );
    }

    fn remove_linear_key(&mut self, workspace_id: String, cx: &mut Context<Self>) {
        self.key_accounts.remove(&workspace_id);
        self.reads.ask_again(Read::Tracker);
        self.write(
            "/api/setLinearApiKey",
            json!({ "workspaceId": workspace_id, "apiKey": "" }),
            "Couldn't remove the Linear key",
            cx,
        );
    }

    fn workspace(&self, workspace_id: &str) -> Option<&Value> {
        self.workspaces
            .as_ref()?
            .get("workspaces")?
            .get(workspace_id)
    }

    fn ordered_workspaces(&self) -> Vec<Value> {
        ordered(self.workspaces.as_ref())
    }

    fn has_linear_key(&self, workspace_id: &str) -> bool {
        linear_key_in(self.linear_keys.as_ref(), workspace_id)
    }

    /// The card of the workspace at `at`. What is still to come of it is a skeleton: until
    /// `together` everything of this computer's other answers, and all of it while the workspace
    /// is only a likely one.
    fn workspace_section(
        &mut self,
        p: &SettingsPalette,
        at: usize,
        workspace: &Value,
        together: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let workspace_id = text(workspace, "workspaceId");
        let name = text(workspace, "name");
        let color = text(workspace, "color");
        let kind = text(workspace, "kind");
        let is_default =
            workspace_id == DEFAULT_WORKSPACE_ID || workspace[coming::LIKELY_DEFAULT] == true;
        let mut rows: Vec<AnyElement> = Vec::new();

        // Name.
        let name_id = SharedString::from(format!("workspace-name-{workspace_id}"));
        let name_workspace = workspace_id.clone();
        let name_input = FieldStates::text_state(
            self,
            &name_id,
            &name,
            Some("Workspace name"),
            move |page: &mut Self, text, _window, cx| {
                page.schedule_name_save(name_workspace.clone(), text, cx);
            },
            window,
            cx,
        );
        rows.push(setting_row(
            p,
            name_id.clone(),
            RowSpec::new("Name")
                .description("Shown in the workspace menu and on the workspace tile's tooltip."),
            None,
            settings_text_input(p, &name_input, Some(220.0), false, window, cx),
            cx,
        ));

        // Color.
        let swatches =
            h_flex()
                .flex_wrap()
                .justify_end()
                .gap(px(6.0))
                .children(WORKSPACE_COLORS.iter().map(|swatch| {
                    let selected = swatch.eq_ignore_ascii_case(&color);
                    let value = swatch.to_string();
                    let target = workspace_id.clone();
                    div()
                        .id(SharedString::from(format!(
                            "workspace-color-{workspace_id}-{swatch}"
                        )))
                        .size(px(20.0))
                        .rounded(px(5.0))
                        .bg(hex(swatch))
                        .cursor_pointer()
                        .when(selected, |swatch| {
                            swatch
                                .border_2()
                                .border_color(gpui::Hsla::from(p.foreground))
                        })
                        .on_click(cx.listener(move |page, _, _, cx| {
                            page.update_workspace(&target, json!({ "color": value }), cx);
                        }))
                }));
        rows.push(setting_row(
            p,
            format!("workspace-color-{workspace_id}"),
            RowSpec::new("Color"),
            None,
            swatches.into_any_element(),
            cx,
        ));

        // Icon: the workspace icons (gx-protocol `WORKSPACE_ICONS`) as they draw on the tile, on
        // the workspace's colour; the one in use (picked, or the kind's default) is ringed.
        let disc = hex(&color);
        let current_icon =
            serde_json::from_value::<ghostex_gx_protocol::SidebarWorkspace>(workspace.clone())
                .map(|workspace| workspace.icon_id().to_string())
                .unwrap_or_default();
        let icons = h_flex().flex_wrap().gap(px(6.0)).children(
            ghostex_gx_protocol::WORKSPACE_ICONS.iter().map(|icon| {
                let selected = *icon == current_icon;
                let target = workspace_id.clone();
                div()
                    .id(SharedString::from(format!(
                        "workspace-icon-{workspace_id}-{icon}"
                    )))
                    .p(px(2.0))
                    .rounded_full()
                    .border_2()
                    .border_color(if selected {
                        gpui::Hsla::from(p.foreground)
                    } else {
                        gpui::transparent_black()
                    })
                    .cursor_pointer()
                    .child(icon_disc(icon, disc, 22.0))
                    .on_click(cx.listener(move |page, _, _, cx| {
                        page.update_workspace(&target, json!({ "icon": icon }), cx);
                    }))
            }),
        );
        rows.push(setting_row(
            p,
            format!("workspace-icon-{workspace_id}"),
            RowSpec::new("Icon").description(
                "On the workspace tile, the first tile of the Spaces row, and in the workspace menu.",
            ),
            None,
            icons.into_any_element(),
            cx,
        ));

        // Kind.
        let kind_workspace = workspace_id.clone();
        rows.push(setting_row(
            p,
            format!("workspace-kind-{workspace_id}"),
            RowSpec::new("Work or Personal").description(
                "A Work workspace can share a team backend with your team (requests from Slack, the team's Linear key); a Personal one is just yours.",
            ),
            None,
            settings_segmented(
                p,
                &format!("workspace-kind-{workspace_id}"),
                &[
                    SettingOption {
                        label: "Work".into(),
                        value: "work".into(),
                    },
                    SettingOption {
                        label: "Personal".into(),
                        value: "personal".into(),
                    },
                ],
                Some(kind.as_str()),
                move |page: &mut Self, value, _window, cx| {
                    page.update_workspace(&kind_workspace, json!({ "kind": value }), cx);
                },
                cx,
            ),
            cx,
        ));

        // Show another workspace's Spaces in this one's Spaces row.
        rows.extend(self.show_spaces_rows(p, workspace, cx));
        let mut rows = self.hold(&[Read::Workspaces], &workspace_id, rows, cx);
        let title = if name.is_empty() {
            workspace_id.clone()
        } else {
            shown_workspace_name(&workspace_id, &name)
        };
        let what = if kind == "work" {
            "Work workspace"
        } else {
            "Personal workspace"
        };

        // Primary tracker (and the GitHub Projects scope while `gh` lacks it).
        let answered = |tracker: &tracker::TrackerState| tracker.answered();
        if together && self.trackers.get(&workspace_id).is_some_and(answered) {
            let tracker = self.tracker_rows(p, &workspace_id, cx);
            self.remember(at, "tracker", tracker.len(), cx);
            rows.extend(self.hold(
                &[Read::Workspaces, Read::Tracker],
                &workspace_id,
                tracker,
                cx,
            ));
        } else {
            rows.extend(self.coming_tracker_rows(p, at, cx));
        }

        // Linear API key, then the Jira sign-in: site, email and API token.
        let known = together && self.knows(Read::Status);
        let keys = [
            self.linear_key_row(p, at, &workspace_id, is_default, known, window, cx),
            self.jira_row(p, at, &workspace_id, known, window, cx),
        ];
        rows.extend(self.hold(&[Read::Workspaces, Read::Status], &workspace_id, keys, cx));

        // Workspace computer (shown when remote computers are saved or this workspace lives on
        // another computer). Instructions, accounts and connectors live only on that one
        // computer's gxserver with no multi-machine sync.
        let computer = self.workspace_computer_row(p, workspace, window, cx);
        rows.extend(self.hold(&[Read::Workspaces], &workspace_id, computer, cx));

        let home_machine_id = text(workspace, "homeMachineId");
        if home_machine_id.trim().is_empty() {
            // Agent instructions (file-backed Markdown, local to this computer).
            rows.push(self.agent_instructions_row(p, at, &workspace_id, &name, window, cx));

            // Claude accounts (multi-account) and per-account claude.ai connectors + guide.
            let accounts = if together && self.knows(Read::Accounts) {
                self.remember_accounts(at, workspace, cx);
                self.accounts_rows(p, workspace, cx)
            } else {
                self.coming_accounts_rows(p, at, workspace, cx)
            };
            rows.extend(self.hold(
                &[Read::Workspaces, Read::Accounts],
                &workspace_id,
                accounts,
                cx,
            ));
        } else {
            let elsewhere = self.remote_workspace_local_only_row(p, workspace, cx);
            rows.extend(self.hold(&[Read::Workspaces], &workspace_id, [elsewhere], cx));
        }

        // A Work workspace's team rows: Convex, Slack and the team's Linear key.
        if kind == "work" && self.team_answered(&workspace_id) {
            let team = self.team_rows(p, &workspace_id, &name, window, cx);
            let count = self.team.get(&workspace_id).and_then(coming::team_rows_of);
            if let Some(count) = count {
                self.remember(at, "team", count, cx);
            }
            rows.extend(self.hold(&[Read::Workspaces, Read::Team], &workspace_id, team, cx));
        } else if kind == "work" {
            rows.extend(self.coming_team_rows(p, at, &name, window, cx));
        }

        // Browser sign-ins and site permissions, while the built-in browser is installed
        // (CDXC:CefRuntime 2026-12-08 in tabs/general/web_runtime.rs).
        let has_browser = !super::general::web_runtime::built_in_browser_removed();
        if has_browser && !is_default {
            let target = workspace_id.clone();
            rows.push(setting_row(
                p,
                format!("workspace-browser-{workspace_id}"),
                RowSpec::new("Browser sign-ins").description(
                    "This workspace's Browser keeps its own cookies and history, so you can be signed in to a different GitHub or Linear account here.",
                ),
                None,
                settings_button(
                    p,
                    SharedString::from(format!("workspace-signout-{workspace_id}")),
                    "Sign out of all sites",
                    None,
                    ButtonVariant::Outline,
                    false,
                    None,
                    move |page: &mut Self, _window, cx| {
                        post_store_message(
                            &page.store,
                            json!({ "type": "clearWorkspaceBrowserSignins", "workspaceId": target }),
                            cx,
                        );
                    },
                    cx,
                ),
                cx,
            ));
        }

        // Site permissions (CDXC:Browser 2026-10-10 in app/browser_site_requests.rs).
        let target = (!is_default).then(|| workspace_id.clone());
        if has_browser {
            rows.push(setting_row(
            p,
            format!("workspace-site-answers-{workspace_id}"),
            RowSpec::new("Site permissions").description(
                "Your Allow and Don't Allow answers to sites in this workspace's Browser, such as letting linear.app connect to apps on this computer. Forget them so each site asks again.",
            ),
            None,
            settings_button(
                p,
                SharedString::from(format!("workspace-site-answers-button-{workspace_id}")),
                "Forget all answers",
                None,
                ButtonVariant::Outline,
                false,
                None,
                move |page: &mut Self, _window, cx| {
                    post_store_message(
                        &page.store,
                        json!({ "type": "forgetWorkspaceBrowserSiteAnswers", "workspaceId": target }),
                        cx,
                    );
                },
                cx,
            ),
            cx,
        ));
        }

        // Delete.
        if !is_default {
            let confirming = self.confirm_delete.as_deref() == Some(workspace_id.as_str());
            let target = workspace_id.clone();
            let delete = setting_row(
                p,
                format!("workspace-delete-{workspace_id}"),
                RowSpec::new("Delete workspace").description(if confirming {
                    "Its projects and Spaces move to Personal. Click again to delete."
                } else {
                    "Its projects and Spaces move to Personal."
                }),
                None,
                settings_button(
                    p,
                    SharedString::from(format!("workspace-delete-button-{workspace_id}")),
                    if confirming { "Delete" } else { "Delete…" },
                    None,
                    ButtonVariant::Outline,
                    false,
                    None,
                    move |page: &mut Self, _window, cx| {
                        if page.confirm_delete.as_deref() == Some(target.as_str()) {
                            page.confirm_delete = None;
                            page.write(
                                "/api/deleteWorkspace",
                                json!({ "workspaceId": target }),
                                "Couldn't delete the workspace",
                                cx,
                            );
                        } else {
                            page.confirm_delete = Some(target.clone());
                            cx.notify();
                        }
                    },
                    cx,
                ),
                cx,
            );
            rows.extend(self.hold(&[Read::Workspaces], &workspace_id, [delete], cx));
        }

        if rows_are_coming() {
            let blank = || SharedString::from("\u{a0}");
            let section = settings_section(p, blank(), Some(blank()), None, rows)?;
            return Some(coming::heading_comes(p, at, section.into_any_element()));
        }
        settings_section_named(p, title, Some(what.into()), None, rows)
            .map(IntoElement::into_any_element)
    }

    fn team_answered(&self, workspace_id: &str) -> bool {
        let team = self.team.get(workspace_id);
        team.is_some_and(team::TeamConnectionState::answered)
    }

    /// The cards of all workspaces, or their skeletons while not even the workspaces are known.
    fn cards(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<PageBlock> {
        let together = self.card_stands(cx);
        if let Some(known) = &self.workspaces {
            let count = known["order"].as_array().map_or(0, Vec::len);
            self.store
                .update(cx, |store, cx| store.remember_rows(WORKSPACES, count, cx));
            return self.workspace_blocks(p, together, window, cx);
        }
        // Only for this drawing.
        self.workspaces = Some(self.likely_workspaces(cx));
        let blocks = coming_rows(|| self.workspace_blocks(p, false, window, cx));
        self.workspaces = None;
        blocks
    }

    /// Every workspace's card, and a Work one's Team flow and steps below it.
    fn workspace_blocks(
        &mut self,
        p: &SettingsPalette,
        together: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<PageBlock> {
        let mut blocks = Vec::new();
        for (at, workspace) in self.ordered_workspaces().into_iter().enumerate() {
            let id = text(&workspace, "workspaceId");
            let name = text(&workspace, "name");
            let work = text(&workspace, "kind") == "work";
            let anchor = format!("workspace-{id}");
            if !rows_are_coming() {
                self.remember(at, "work", usize::from(work), cx);
            }
            if let Some(section) = self.workspace_section(p, at, &workspace, together, window, cx) {
                blocks.push(PageBlock::section(anchor.clone(), section));
            }
            if !work {
                continue;
            }
            let flow = self.slack_flows.get(&id).filter(|flow| flow.answered());
            let flow = match flow.map(slack_flow::SlackFlowState::channels) {
                Some(channels) if self.team_answered(&id) => {
                    self.remember(at, "channels", channels, cx);
                    let flow = self.slack_flow_section(p, at, &id, &name, window, cx);
                    self.hold(&[Read::Team, Read::SlackFlow], &id, flow, cx)
                }
                _ => Vec::from_iter(self.coming_slack_flow(p, at, &id, &name, window, cx)),
            };
            for section in flow {
                blocks.push(PageBlock::section(format!("{anchor}-team-flow"), section));
            }
            let steps = self.flow_steps.get(&id).filter(|steps| steps.answered());
            // Steps that only stand in for the team's own don't count.
            let steps = match steps.map(flow_steps::FlowStepsState::saved_steps) {
                Some(count) => {
                    if let Some(count) = count {
                        self.remember(at, "steps", count, cx);
                    }
                    let steps = self.flow_steps_section(p, &id, &name, window, cx);
                    self.hold(&[Read::Steps], &id, steps, cx)
                }
                None => Vec::from_iter(self.coming_flow_steps(p, at, &id, &name, window, cx)),
            };
            for section in steps {
                blocks.push(PageBlock::section(format!("{anchor}-flow-steps"), section));
            }
        }
        blocks
    }

    fn workspace_computer_row(
        &mut self,
        p: &SettingsPalette,
        workspace: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let workspace_id = text(workspace, "workspaceId");
        let current_id = text(workspace, "homeMachineId");
        let saved_name = text(workspace, "homeMachineName");
        let machines = saved_remote_machines(&self.store.read(cx).value("remoteMachines"));
        if machines.is_empty() && current_id.is_empty() {
            return None;
        }
        let local_name = crate::host_name::local_computer_name();
        let mut options = vec![ComputerOption {
            id: String::new(),
            name: local_name,
            icon: Some(machine_icon(ghostex_gx_core::LOCAL_MACHINE_ID)),
            this_computer: true,
            unavailable: None,
        }];
        options.extend(machines.iter().map(|(id, label)| ComputerOption {
            id: id.clone(),
            name: label.clone(),
            icon: Some(machine_icon(id)),
            this_computer: false,
            unavailable: None,
        }));
        if !current_id.is_empty() && !machines.iter().any(|(id, _)| id == &current_id) {
            let fallback = if saved_name.is_empty() {
                current_id.clone()
            } else {
                saved_name
            };
            options.push(ComputerOption {
                id: current_id.clone(),
                name: fallback,
                icon: Some(machine_icon(&current_id)),
                this_computer: false,
                unavailable: None,
            });
        }
        let names_by_id: HashMap<String, String> = machines.into_iter().collect();
        let target_workspace = workspace_id.clone();
        let select = computer_dropdown(
            p,
            format!("workspace-home-machine-{workspace_id}"),
            options,
            &current_id,
            ComputerDropdownLook::fixed(260.0),
            move |page: &mut Self, value, _window, cx| {
                if value.is_empty() {
                    page.update_workspace(
                        &target_workspace,
                        json!({
                            "homeMachineId": Value::Null,
                            "homeMachineName": Value::Null,
                        }),
                        cx,
                    );
                } else {
                    let machine_name = names_by_id
                        .get(&value)
                        .cloned()
                        .unwrap_or_else(|| value.clone());
                    page.update_workspace(
                        &target_workspace,
                        json!({
                            "homeMachineId": value,
                            "homeMachineName": machine_name,
                        }),
                        cx,
                    );
                }
            },
            window,
            cx,
        );
        Some(setting_row(
            p,
            format!("workspace-home-machine-{workspace_id}"),
            RowSpec::new("Workspace computer").description(
                "Which computer owns this workspace's instructions file, Claude and Codex accounts and claude.ai connectors. They stay on that one computer and are not synced to other PCs.",
            ),
            None,
            select,
            cx,
        ))
    }

    /// Read-only note shown when a workspace is tied to another computer (its workspace PC).
    fn remote_workspace_local_only_row(
        &mut self,
        p: &SettingsPalette,
        workspace: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let workspace_id = text(workspace, "workspaceId");
        let home_id = text(workspace, "homeMachineId");
        let machines = saved_remote_machines(&self.store.read(cx).value("remoteMachines"));
        let machine_label = machines
            .into_iter()
            .find(|(id, _)| id == &home_id)
            .map(|(_, label)| label)
            .or_else(|| {
                let saved = text(workspace, "homeMachineName");
                (!saved.is_empty()).then_some(saved)
            })
            .unwrap_or(home_id);
        let target_workspace = workspace_id.clone();
        let card = h_flex()
            .w_full()
            .justify_between()
            .items_center()
            .gap(px(12.0))
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(super::super::super::native_modal_kit::hsla(p.hairline))
            .bg(super::super::super::native_modal_kit::hsla(p.surface))
            .child(
                gpui_component::v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.0))
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .items_center()
                            .child(settings_icon(
                                "modals/settings/device-desktop.svg",
                                14.0,
                                p.muted,
                            ))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(super::super::super::native_modal_kit::hsla(
                                        p.foreground,
                                    ))
                                    .child(ghostex_i18n::tr_args("Lives on {computer}", &[("computer", &machine_label)])),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(px(16.0))
                            .text_color(super::super::super::native_modal_kit::hsla(p.muted))
                            .child(ghostex_i18n::tr_args("This workspace's instructions file, Claude and Codex accounts and claude.ai connectors live on {computer}'s Ghostex service and are not synced across computers. Open Settings > Workspaces on {computer} to edit them.", &[("computer", &machine_label)])),
                    ),
            )
            .child(settings_button(
                p,
                SharedString::from(format!("workspace-use-this-pc-{workspace_id}")),
                "Use this computer",
                None,
                ButtonVariant::Outline,
                false,
                None,
                move |page: &mut Self, _window, cx| {
                    page.update_workspace(
                        &target_workspace,
                        json!({
                            "homeMachineId": Value::Null,
                            "homeMachineName": Value::Null,
                        }),
                        cx,
                    );
                },
                cx,
            ));
        setting_row(
            p,
            format!("workspace-remote-note-{workspace_id}"),
            RowSpec::new("Instructions & Claude connectors")
                .readout(ghostex_i18n::tr_args(
                    "On {computer}",
                    &[("computer", &machine_label)],
                ))
                .wide(),
            None,
            card.into_any_element(),
            cx,
        )
    }

    /// One switch per other workspace: "Show Work's Spaces" mixes that workspace's Spaces in with
    /// this one's in its windows' Spaces row (gx-protocol `SidebarWorkspace::show_spaces_from`).
    ///
    /// CDXC:Workspaces 2026-11-26 DECISION:
    /// User (Q5013 A): the switch lives on the viewing workspace's own section here, per
    /// workspace, worded "Show Work's Spaces"; no shortcut in the workspace menu. Off by default.
    fn show_spaces_rows(
        &mut self,
        p: &SettingsPalette,
        workspace: &Value,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let workspace_id = text(workspace, "workspaceId");
        let shown: Vec<String> = workspace
            .get("showSpacesFrom")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let mut rows = Vec::new();
        for other in self.ordered_workspaces() {
            let other_id = text(&other, "workspaceId");
            if other_id == workspace_id || other_id.is_empty() {
                continue;
            }
            let other_name = match text(&other, "name") {
                name if name.is_empty() => other_id.clone(),
                name => name,
            };
            let on = shown.contains(&other_id);
            let title = ghostex_i18n::tr_args("Show {name}'s Spaces", &[("name", &other_name)]);
            let target = workspace_id.clone();
            let current = shown.clone();
            let toggled = other_id.clone();
            let control = switch_control(
                p,
                SharedString::from(format!("workspace-show-spaces-{workspace_id}-{other_id}")),
                title.clone(),
                on,
                false,
                None,
                move |page: &mut Self, next, _window, cx| {
                    let mut ids: Vec<String> = current
                        .iter()
                        .filter(|id| **id != toggled)
                        .cloned()
                        .collect();
                    if next {
                        ids.push(toggled.clone());
                    }
                    page.update_workspace(&target, json!({ "showSpacesFrom": ids }), cx);
                },
                cx,
            )
            .into_any_element();
            let spec = if rows_are_coming() {
                RowSpec::coming_row(rows.len())
            } else {
                RowSpec::new(title).description(ghostex_i18n::tr_args(
                    "Mixes {name}'s Spaces in with yours in the Spaces row: drag them anywhere, swipe to them, and the workspace switch hides. Their sessions keep {name}'s accounts and sign-ins.",
                    &[("name", &other_name)],
                ))
            };
            rows.push(setting_row(
                p,
                format!("workspace-show-spaces-{workspace_id}-{other_id}"),
                spec,
                None,
                control,
                cx,
            ));
        }
        rows
    }

    /// The field for the workspace's Linear key. Whether one is saved, which its explanation and
    /// Remove depend on, may not be `known` yet.
    #[allow(clippy::too_many_arguments)]
    fn linear_key_row(
        &mut self,
        p: &SettingsPalette,
        at: usize,
        workspace_id: &str,
        is_default: bool,
        known: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let input_id = SharedString::from(format!("workspace-linear-{workspace_id}"));
        let draft_workspace = workspace_id.to_string();
        let draft = self
            .key_drafts
            .get(workspace_id)
            .cloned()
            .unwrap_or_default();
        let input = FieldStates::text_state(
            self,
            &input_id,
            &draft,
            Some("lin_api_…"),
            move |page: &mut Self, text, _window, cx| {
                page.key_drafts.insert(draft_workspace.clone(), text);
                cx.notify();
            },
            window,
            cx,
        );
        super::accounts::widgets::sync_masked(
            &mut self.masked,
            &input_id,
            &input,
            true,
            window,
            cx,
        );
        let configured = if known {
            let saved = self.has_linear_key(workspace_id);
            self.remember(at, "linear", usize::from(saved), cx);
            saved
        } else {
            self.last_rows(at, "linear", 0, cx) > 0
        };
        let saving = self.saving_keys.contains(workspace_id);
        let status = if saving {
            "Checking the key with Linear…".to_string()
        } else if configured {
            match self.key_accounts.get(workspace_id) {
                Some(account) => {
                    ghostex_i18n::tr_args("Saved · {account}", &[("account", &account)])
                }
                None => "Saved. Paste a new key to replace it.".to_string(),
            }
        } else if is_default {
            "Not set. Linear → Settings → Security & access → Personal API keys.".to_string()
        } else {
            "Not set: this workspace's projects use the Personal workspace's key. Linear → Settings → Security & access → Personal API keys.".to_string()
        };
        let save_workspace = workspace_id.to_string();
        let remove_workspace = workspace_id.to_string();
        let control = h_flex()
            .max_w_full()
            .flex_wrap()
            .justify_end()
            .gap(px(8.0))
            .child(settings_text_input(
                p,
                &input,
                Some(220.0),
                true,
                window,
                cx,
            ))
            .child(settings_button(
                p,
                SharedString::from(format!("workspace-linear-save-{workspace_id}")),
                "Save",
                None,
                ButtonVariant::Outline,
                saving || draft.trim().is_empty(),
                None,
                move |page: &mut Self, _window, cx| {
                    page.save_linear_key(save_workspace.clone(), cx)
                },
                cx,
            ))
            .when(configured && !saving, |row| {
                let remove = settings_button(
                    p,
                    SharedString::from(format!("workspace-linear-remove-{workspace_id}")),
                    "Remove",
                    None,
                    ButtonVariant::Ghost,
                    false,
                    None,
                    move |page: &mut Self, _window, cx| {
                        page.remove_linear_key(remove_workspace.clone(), cx)
                    },
                    cx,
                );
                row.child(if known {
                    remove
                } else {
                    skeleton(p, remove).into_any_element()
                })
            });
        setting_row(
            p,
            input_id,
            if known {
                RowSpec::new("Linear API key").description(status)
            } else {
                RowSpec::new("Linear API key")
            },
            None,
            control.into_any_element(),
            cx,
        )
    }

    fn create_workspace(&mut self, cx: &mut Context<Self>) {
        self.write(
            "/api/createWorkspace",
            json!({ "name": "New workspace", "kind": "work" }),
            "Couldn't create the workspace",
            cx,
        );
    }
}

impl Render for WorkspacesTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (p, search, matching) = {
            let store = self.store.read(cx);
            let matching: Vec<SettingsTabId> = if store.is_searching() {
                rail_pages(store).into_iter().map(|page| page.tab).collect()
            } else {
                Vec::new()
            };
            (
                store.palette(),
                store.tab_search(SettingsTabId::Workspaces),
                matching,
            )
        };
        let mut blocks: Vec<PageBlock> = Vec::new();
        if search.tab.is_searching && !search.tab.has_visible() {
            let store = self.store.clone();
            blocks.push(PageBlock::plain(render_no_matches(
                &p,
                SettingsTabId::Workspaces,
                &matching,
                move |tab, _window, cx| store.update(cx, |store, cx| store.set_active_tab(tab, cx)),
            )));
            return settings_page(&self.store, SettingsTabId::Workspaces, &p, blocks, cx);
        }
        let intro = static_note(
            &p,
            "Each workspace has its own projects, Spaces, Linear key, agent instructions, Claude and Codex accounts and browser sign-ins. Switch workspaces with the button left of your Spaces; each window shows one workspace.",
            false,
        );
        let new_button = settings_button(
            &p,
            "workspace-new",
            "New workspace",
            Some("modals/settings/plus.svg"),
            ButtonVariant::Outline,
            !self.rpc_available(cx),
            None,
            |page: &mut Self, _window, cx| page.create_workspace(cx),
            cx,
        );
        blocks.push(PageBlock::plain(
            h_flex()
                .w_full()
                .flex_wrap()
                .justify_end()
                .gap(px(12.0))
                .items_center()
                .child(div().flex_1().flex_basis(px(200.0)).min_w_0().child(intro))
                .child(new_button),
        ));
        let unreachable = self.error.as_deref().is_some_and(is_service_unreachable);
        if unreachable {
            blocks.push(PageBlock::plain(service_unreachable_state(
                &p,
                "workspaces-unreachable",
                |page: &mut Self, _window, cx| page.reload(cx),
                cx,
            )));
        } else if let Some(error) = self.unread() {
            let again = self.reading_again();
            let try_again = |page: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                page.read_again(cx);
            };
            let line = unread_line(&p, "workspaces-unread", &error, again, try_again, cx);
            say_unread(line, cx);
        }
        // What follows needs the service to save: dimmed while it does not answer.
        let first_control_block = blocks.len();
        let stands = self.rest_stands(cx);
        let tracker = self
            .store
            .update(cx, |store, _| store.tracker(SettingsTabId::Workspaces));
        hold_link(&tracker, &mut self.reads.linked, stands);
        if self.workspaces.is_some() || !unreachable {
            blocks.extend(self.cards(&p, window, cx));
        }
        if unreachable {
            for block in &mut blocks[first_control_block..] {
                let element = std::mem::replace(&mut block.element, gpui::Empty.into_any_element());
                block.element = greyed_out(element);
            }
        }
        settings_page(&self.store, SettingsTabId::Workspaces, &p, blocks, cx)
    }
}

/// A workspace's name as Settings shows it. The first workspace is called "Personal" by Ghostex
/// until the user gives it another name, so that word is said in the app's language.
pub(super) fn shown_workspace_name(id: &str, name: &str) -> String {
    match (id, name) {
        ("personal", "Personal") => ghostex_i18n::tr(name).to_string(),
        _ => name.to_string(),
    }
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn saved_remote_machines(machines: &Value) -> Vec<(String, String)> {
    machines
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|machine| {
            let id = machine
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())?
                .to_string();
            let name = machine
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .or_else(|| {
                    machine
                        .get("sshHost")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|host| !host.is_empty())
                })
                .unwrap_or(id.as_str())
                .to_string();
            Some((id, name))
        })
        .collect()
}

/// A workspace icon as the sidebar draws it (`workspace_badge` in native_sidebar/workspace_tile.rs,
/// which the native-modal demo this tab also builds into does not have): the icon in white on a
/// disc of the workspace's colour. The icon ids are their own `assets/titlebar/` file names.
fn icon_disc(icon: &str, color: gpui::Hsla, size: f32) -> gpui::AnyElement {
    div()
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(color)
        .child(
            gpui::svg()
                .path(SharedString::from(format!("titlebar/{icon}.svg")))
                .size(px((size * 0.62).round()))
                .text_color(gpui::white()),
        )
        .into_any_element()
}

fn hex(color: &str) -> gpui::Hsla {
    u32::from_str_radix(color.trim_start_matches('#'), 16)
        .map(rgb)
        .map(gpui::Hsla::from)
        .unwrap_or(gpui::Hsla::from(rgb(0x808080)))
}

/// "Name @ Organization" from a `/api/setLinearApiKey` answer.
fn linear_account_label(result: &Value) -> Option<String> {
    let account = result.get("account")?;
    let name = account.get("name").and_then(Value::as_str)?;
    let organization = account.get("organization").and_then(Value::as_str);
    Some(match organization {
        Some(organization) => format!("{name} @ {organization}"),
        None => name.to_string(),
    })
}
