//! Settings > Permissions: how agents ask before acting, on one page. From the top: the three
//! level cards (with a quiet Custom when a switch below no longer matches the level), Delete
//! commands, Everyday auto-approvals, the level of each GBot, then two folds: Overrides (a project's own level) and
//! Protected folders and extra guardrails. Picking Skip permissions shows its notice once and asks
//! for Touch ID, Windows Hello or the password first.
//!
//! The level and its switches are keys of the settings file (packages/settings-catalog/src/
//! permission_level.rs, where the user's decision is); the supervisor, read-only threads, the hard
//! limits and GitHub commands are gxserver's Autopilot choices (`/api/autopilot`), so phones and
//! `ghostex autopilot` keep reading and changing them as before.
//!
//! CDXC:Permissions 2026-12-06 DECISION: User: "i want 1 cohesive ux ... I wanna move most stuff to a new permissions page and keep autopilot just for few things that it makes sense to keep it for". The design page's layout: level cards with a Custom tag as Settings > Experience has, Delete commands with the supervisor model, Everyday auto-approvals, then the collapsed Overrides and Protected folders and extra guardrails folds. Agent approvals, Never stop for approvals and Trust project folders automatically left Settings > Agents; When it asks permission, Removals Claude flags, the hard limits, GitHub commands and read-only threads left Settings > Autopilot. Supersedes CDXC:AgentProviders 2026-11-14 (turning folder trust on asked for the system's prompt): folder trust is part of Ask for risky things, and only Skip permissions asks.
//! With another computer picked at the top (machine_picker.rs) the level, Delete commands and
//! Everyday auto-approvals are that computer's (`/api/machineSettings`, server/src/server/
//! machine_settings.rs) and its Autopilot choices come from its `/api/autopilot`. That gxserver
//! checks every change as it checks any API write, so the level can be lowered from here but only
//! raised on that computer or its paired phone, after Touch ID, Windows Hello or Face ID there
//! (CDXC:Permissions 2026-12-19 DECISION in machine_settings.rs). Overrides, Allowed folders and the
//! approvals below name that computer's projects and folders, so they stay on it.
//! SEE-ALSO: packages/settings-catalog/src/pages/permissions.rs (its search rows), apps/desktop/src/app/window/onboarding/permissions_step.rs (the same pick in onboarding), server/src/settings_agent_writable.rs (agents may lower the level, never raise it).
/// Every GBot's level, in one list.
mod gbot_levels;

use super::super::super::native_modal_kit::*;
use super::super::catalog::SettingOption;
use super::super::fields::notice::{is_service_unreachable, service_unreachable_state};
use super::super::fields::{
    ButtonVariant, FieldStates, FoldFrame, FoldRow, ROW_PADDING_X, ROW_PADDING_Y, RowSpec,
    SettingsDialogSpec, SettingsPage, custom_note, dialog_footer, select_field, setting_row,
    settings_button, settings_dialog, settings_fold_row, settings_section,
    settings_section_heading, static_note, toggle_field_with,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::palette::SettingsPalette;
use super::super::rail::{rail_pages, render_no_matches};
use super::super::store::{SettingsStore, SettingsValues, store_machine_gxserver_rpc};
use super::machine_picker;
/// A page cannot ask the system for Touch ID or a password, so the web build's stand-in always refuses (apps/gpui-web/src/web_owner_keys.rs).
#[cfg(ghostex_web)]
use crate::web_owner_keys as ghostex_owner_keys;
use ghostex_settings_catalog::folder_trust::{
    TRUST_PROJECT_FOLDERS_CONFIRMED_SETTING, TRUST_PROJECT_FOLDERS_SETTING,
    trust_project_folders_on,
};
use ghostex_settings_catalog::permission_level::{
    DELETE_CHECK_SETTING, PERMISSION_LEVEL_CONFIRMED_SETTING, PERMISSION_LEVEL_PROJECTS_SETTING,
    PLAN_EXIT_SETTING, PermissionLevel, computer_level, delete_check_on, plan_exit_on,
    preset_matching, project_override, skip_confirmed,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Map, Value, json};
use std::time::Duration;

const CALL_TIMEOUT: Duration = Duration::from_secs(10);
/// Settings > Browser's switch (CDXC:Settings 2026-11-26 in settings_modal/model.rs).
const OPEN_PAGES: &str = "agentPagesOpenWithoutAsking";
/// What the system prompt says Ghostex is trying to do ("Ghostex is trying to …" on macOS).
const PRESENCE_REASON: &str =
    "turn on Skip permissions, so agents run commands and edits without asking you";

pub(crate) fn permissions_tab_view(store: &Entity<SettingsStore>, cx: &mut App) -> AnyView {
    cx.new(|cx| PermissionsTab::new(store.clone(), cx)).into()
}

/// Where the Skip permissions notice is for: this computer, or one project.
#[derive(Clone, Debug, PartialEq, Eq)]
enum SkipFor {
    Computer,
    Project(String),
}

/// The Skip permissions notice.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Notice {
    #[default]
    Closed,
    Open(SkipFor),
    /// The system prompt is up.
    Asking(SkipFor),
    /// The last try did not turn it on, and why.
    NotTurnedOn(SkipFor, String),
}

impl Notice {
    fn target(&self) -> Option<&SkipFor> {
        match self {
            Notice::Closed => None,
            Notice::Open(target) | Notice::Asking(target) | Notice::NotTurnedOn(target, _) => {
                Some(target)
            }
        }
    }
}

pub(crate) struct PermissionsTab {
    store: Entity<SettingsStore>,
    fields: FieldStates,
    /// The last `/api/autopilot` answer, with this page's unsaved changes applied.
    autopilot: Option<Value>,
    error: Option<String>,
    saving: usize,
    was_active: bool,
    notice: Notice,
    overrides_open: bool,
    guardrails_open: bool,
    /// Approvals for this computer and the security log, drawn below this page's own sections
    /// (formerly Settings > Security; CDXC:Permissions 2026-12-08 in security.rs).
    security: Entity<super::security::SecurityTab>,
    /// This computer's GBots as `/api/gbots {op:"list"}` answered them (gbot_levels.rs).
    gbots: Vec<Value>,
    confirm_focus: FocusHandle,
    /// The Allowed folders dialog is open.
    allowed_folders_open: bool,
    /// Why the last folder picked was not added.
    allowed_folders_note: Option<String>,
    allowed_folders_focus: FocusHandle,
    /// The computer shown (`None` is this computer), its name, and its settings when another.
    machine: Option<String>,
    machine_name: Option<String>,
    remote_values: Option<Map<String, Value>>,
}

/// The settings `/api/machineSettings` carries, with their defaults filled in for a computer that
/// never saved them.
const MACHINE_KEYS: [&str; 11] = [
    ghostex_settings_catalog::permission_level::PERMISSION_LEVEL_SETTING,
    PERMISSION_LEVEL_CONFIRMED_SETTING,
    PERMISSION_LEVEL_PROJECTS_SETTING,
    PLAN_EXIT_SETTING,
    DELETE_CHECK_SETTING,
    ghostex_settings_catalog::permission_level::ACCEPT_ALL_SETTING,
    TRUST_PROJECT_FOLDERS_SETTING,
    TRUST_PROJECT_FOLDERS_CONFIRMED_SETTING,
    ghostex_settings_catalog::never_stop::NEVER_STOP_SETTING,
    ghostex_settings_catalog::never_stop::NEVER_STOP_CONFIRMED_SETTING,
    OPEN_PAGES,
];

fn with_defaults(mut values: Map<String, Value>) -> Map<String, Value> {
    use ghostex_settings_catalog::ToJson as _;
    for key in MACHINE_KEYS {
        if !values.contains_key(key)
            && let Some(value) = ghostex_settings_catalog::default_value(key)
        {
            values.insert(key.to_string(), value.to_json().to_value());
        }
    }
    values
}

impl SettingsPage for PermissionsTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

impl super::HoldsUnsavedInput for PermissionsTab {
    /// The Skip permissions notice is open.
    fn holds_unsaved_input(&self, _cx: &App) -> bool {
        self.notice != Notice::Closed
    }
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn option(label: &str, value: &str) -> SettingOption {
    SettingOption {
        label: label.to_string(),
        value: value.to_string(),
    }
}

/// A row id for a project's level. Rows need `'static` ids, so each one is made once and kept.
fn row_id(id: String) -> &'static str {
    use std::collections::HashSet;
    use std::sync::Mutex;
    static IDS: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
    let mut ids = IDS.lock().unwrap_or_else(|error| error.into_inner());
    let ids = ids.get_or_insert_with(HashSet::new);
    if let Some(known) = ids.get(id.as_str()) {
        return known;
    }
    let leaked: &'static str = Box::leak(id.into_boxed_str());
    ids.insert(leaked);
    leaked
}

/// A line of muted text with a row's padding.
fn note_line(p: &SettingsPalette, text: impl Into<SharedString>) -> AnyElement {
    div()
        .w_full()
        .px(px(ROW_PADDING_X))
        .py(px(ROW_PADDING_Y + 2.0))
        .text_size(px(13.0))
        .text_color(hsla(p.muted))
        .child(text.into())
        .into_any_element()
}

impl PermissionsTab {
    fn new(store: Entity<SettingsStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |page: &mut Self, store, cx| {
            let active = store.read(cx).active_tab() == SettingsTabId::Permissions;
            if active && !page.was_active {
                machine_picker::request_machine_states(&page.store, cx);
                page.reload(cx);
            }
            if !active {
                page.notice = Notice::Closed;
                page.allowed_folders_open = false;
            }
            page.was_active = active;
            cx.notify();
        })
        .detach();
        let security = super::security::security_sections(&store, cx);
        cx.observe(&security, |_, _, cx| cx.notify()).detach();
        let mut page = Self {
            store,
            fields: FieldStates::default(),
            autopilot: None,
            error: None,
            saving: 0,
            was_active: true,
            notice: Notice::Closed,
            overrides_open: false,
            guardrails_open: false,
            security,
            gbots: Vec::new(),
            confirm_focus: cx.focus_handle(),
            allowed_folders_open: false,
            allowed_folders_note: None,
            allowed_folders_focus: cx.focus_handle(),
            machine: None,
            machine_name: None,
            remote_values: None,
        };
        page.reload(cx);
        page
    }

    fn values(&self, cx: &App) -> SettingsValues {
        match (&self.machine, &self.remote_values) {
            (Some(_), Some(values)) => SettingsValues::from_map(values.clone()),
            (Some(_), None) => SettingsValues::from_map(with_defaults(Map::new())),
            (None, _) => self.store.read(cx).values(),
        }
    }

    fn apply(&mut self, patch: Map<String, Value>, cx: &mut Context<Self>) {
        if self.machine.is_none() {
            self.store.update(cx, |store, cx| {
                store.apply_patch(patch, "settings:control", cx)
            });
            return;
        }
        // On screen at once, then saved there; a refusal reads that computer's settings again.
        if let Some(values) = self.remote_values.as_mut() {
            values.extend(patch.clone());
        }
        cx.notify();
        self.machine_settings(json!({ "op": "set", "patch": patch }), cx);
    }

    /// One `/api/machineSettings` call to the computer shown.
    fn machine_settings(&mut self, params: Value, cx: &mut Context<Self>) {
        let machine = self.machine.clone();
        let set = params["op"] == "set";
        let this = cx.weak_entity();
        store_machine_gxserver_rpc(
            &self.store.clone(),
            machine.clone().as_deref(),
            "/api/machineSettings",
            params,
            CALL_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if page.machine != machine {
                        return;
                    }
                    match result {
                        Ok(answer) => {
                            page.remote_values = Some(with_defaults(
                                answer["values"].as_object().cloned().unwrap_or_default(),
                            ));
                            page.error = None;
                        }
                        Err(error) => {
                            page.error = Some(error);
                            if set {
                                page.machine_settings(json!({ "op": "read" }), cx);
                            }
                        }
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Follows the computer picker: a newly picked computer reads its settings and Autopilot.
    fn follow_picked_machine(&mut self, cx: &mut Context<Self>) {
        let choice = machine_picker::picked_machine_choice(&self.store, cx);
        let machine = choice.as_ref().and_then(|choice| choice.machine_id.clone());
        self.machine_name = choice.map(|choice| choice.name);
        if machine == self.machine {
            return;
        }
        self.machine = machine;
        self.remote_values = None;
        self.autopilot = None;
        self.error = None;
        self.notice = Notice::Closed;
        self.reload(cx);
    }

    /// Raising the level of another computer is done on that computer or its paired phone.
    fn refuse_remote_raise(&mut self, key: &str, value: &Value, cx: &mut Context<Self>) -> bool {
        if self.machine.is_none()
            || !ghostex_settings_catalog::permission_level::api_write_raises_level(
                key,
                value,
                self.values(cx).map(),
            )
        {
            return false;
        }
        let name = self
            .machine_name
            .clone()
            .unwrap_or_else(|| "that computer".into());
        self.error = Some(format!(
            "To raise the level on {name}, open Settings > Agent Permissions there, or on a phone paired with it, and confirm with Touch ID, Windows Hello or Face ID. You can lower it from here."
        ));
        cx.notify();
        true
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        if self.machine.is_some() {
            self.machine_settings(json!({ "op": "read" }), cx);
        } else {
            self.read_gbots(cx);
        }
        self.call(json!({ "op": "read", "limit": 0 }), cx);
    }

    /// One `/api/autopilot` call; its answer is the page's new view of Autopilot's choices.
    fn call(&mut self, params: Value, cx: &mut Context<Self>) {
        if !self.store.read(cx).request().gxserver_rpc_available {
            self.error = Some("Ghostex's background service is not reachable.".to_string());
            cx.notify();
            return;
        }
        let read = params["op"] == "read";
        if !read {
            self.saving += 1;
        }
        let this = cx.weak_entity();
        let machine = self.machine.clone();
        store_machine_gxserver_rpc(
            &self.store.clone(),
            machine.clone().as_deref(),
            "/api/autopilot",
            params,
            CALL_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if !read {
                        page.saving = page.saving.saturating_sub(1);
                    }
                    if page.machine != machine {
                        return;
                    }
                    match result {
                        Ok(_) if read && page.saving > 0 => {}
                        Ok(answer) => {
                            page.autopilot = Some(answer);
                            page.error = None;
                        }
                        Err(error) => {
                            page.error = Some(error);
                            if !read {
                                page.reload(cx);
                            }
                        }
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Changes some of Autopilot's choices: on screen at once, then saved.
    fn set_autopilot(&mut self, patch: Value, cx: &mut Context<Self>) {
        if let (Some(config), Some(fields)) = (
            self.autopilot
                .as_mut()
                .and_then(|view| view.get_mut("config"))
                .and_then(Value::as_object_mut),
            patch.as_object(),
        ) {
            for (key, value) in fields {
                match (config.get_mut(key), value) {
                    (Some(Value::Object(current)), Value::Object(changes)) if key == "limits" => {
                        for (limit, on) in changes {
                            current.insert(limit.clone(), on.clone());
                        }
                    }
                    _ => {
                        config.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        cx.notify();
        self.call(json!({ "op": "set", "patch": patch }), cx);
    }

    fn autopilot_config(&self) -> Value {
        self.autopilot
            .as_ref()
            .and_then(|view| view.get("config"))
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// A level card was picked: Skip permissions shows its notice first unless it was confirmed.
    fn pick_level(&mut self, level: PermissionLevel, window: &mut Window, cx: &mut Context<Self>) {
        if self.refuse_remote_raise(
            ghostex_settings_catalog::permission_level::PERMISSION_LEVEL_SETTING,
            &json!(level.as_str()),
            cx,
        ) {
            return;
        }
        let values = self.values(cx);
        if level == PermissionLevel::SkipPermissions && !skip_confirmed(values.map()) {
            self.open_notice(SkipFor::Computer, window, cx);
            return;
        }
        let confirmed_at = values
            .map()
            .get(PERMISSION_LEVEL_CONFIRMED_SETTING)
            .and_then(Value::as_str)
            .filter(|at| !at.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(now);
        self.apply(level.preset_patch(&confirmed_at), cx);
    }

    fn open_notice(&mut self, target: SkipFor, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.notice, Notice::Asking(_)) {
            return;
        }
        self.notice = Notice::Open(target);
        self.confirm_focus.focus(window, cx);
        cx.notify();
    }

    /// "Use Skip permissions": the system's own prompt, then the pick.
    fn confirm_notice(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.notice.target().cloned() else {
            return;
        };
        if matches!(self.notice, Notice::Asking(_)) {
            return;
        }
        self.notice = Notice::Asking(target.clone());
        cx.notify();
        let background = cx.background_executor().clone();
        cx.spawn(async move |page, cx| {
            let presence = background
                .spawn(async move { ghostex_owner_keys::confirm_presence(PRESENCE_REASON) })
                .await;
            let _ = page.update(cx, |page, cx| {
                match presence {
                    Ok(_) => {
                        page.notice = Notice::Closed;
                        let at = now();
                        let patch = match &target {
                            SkipFor::Computer => PermissionLevel::SkipPermissions.preset_patch(&at),
                            SkipFor::Project(project_id) => {
                                let mut patch = page.projects_patch(
                                    project_id,
                                    Some(PermissionLevel::SkipPermissions),
                                    cx,
                                );
                                patch.insert(
                                    PERMISSION_LEVEL_CONFIRMED_SETTING.to_string(),
                                    json!(at),
                                );
                                patch
                            }
                        };
                        page.apply(patch, cx);
                    }
                    Err(error) => {
                        page.notice = Notice::NotTurnedOn(
                            target,
                            match error {
                                ghostex_owner_keys::KeyError::Cancelled => {
                                    "The confirmation was cancelled.".to_string()
                                }
                                other => {
                                    format!("This computer could not confirm it's you ({other}).")
                                }
                            },
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The projects map with one project's level set (`None` follows this computer).
    fn projects_patch(
        &self,
        project_id: &str,
        level: Option<PermissionLevel>,
        cx: &App,
    ) -> Map<String, Value> {
        let mut projects = self
            .values(cx)
            .map()
            .get(PERMISSION_LEVEL_PROJECTS_SETTING)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        match level {
            Some(level) => {
                projects.insert(project_id.to_string(), json!(level.as_str()));
            }
            None => {
                projects.remove(project_id);
            }
        }
        let mut patch = Map::new();
        patch.insert(
            PERMISSION_LEVEL_PROJECTS_SETTING.to_string(),
            Value::Object(projects),
        );
        patch
    }

    fn set_project_level(
        &mut self,
        project_id: String,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let level = PermissionLevel::parse(&value);
        if level == Some(PermissionLevel::SkipPermissions) && !skip_confirmed(self.values(cx).map())
        {
            self.open_notice(SkipFor::Project(project_id), window, cx);
            return;
        }
        let patch = self.projects_patch(&project_id, level, cx);
        self.apply(patch, cx);
    }

    /// The three level cards, with Custom beside the heading when a switch below no longer
    /// matches the level.
    fn level_section(&mut self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        let values = self.values(cx);
        let current = computer_level(values.map());
        let custom = preset_matching(values.map()).is_none();
        let cards = PermissionLevel::ALL.into_iter().map(|level| {
            let selected = level == current;
            let hover = p.raised_hover;
            div()
                .id(SharedString::from(format!(
                    "permissions-level-{}",
                    level.as_str()
                )))
                .role(gpui::Role::RadioButton)
                .aria_label(level.label())
                .aria_toggled(a11y_toggled(selected))
                .flex_1()
                // One under the other when three don't fit.
                .min_w(px(110.0))
                .px(px(14.0))
                .py(px(12.0))
                .rounded(px(12.0))
                .border_1()
                .border_color(hsla(p.hairline))
                .bg(hsla(if selected {
                    p.card_picked_fill()
                } else {
                    p.raised
                }))
                .cursor_pointer()
                .hover(move |this| this.bg(hsla(hover)))
                .on_press(cx, move |page: &mut Self, window, cx| {
                    page.pick_level(level, window, cx)
                })
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(p.foreground))
                        .child(level.label()),
                )
                .child(
                    div()
                        .mt(px(6.0))
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .text_color(hsla(p.muted))
                        .child(level.description()),
                )
        });
        v_flex()
            .w_full()
            .gap(px(12.0))
            .child(settings_section_heading(
                p,
                "Default level",
                Some("How every agent on this computer asks before acting. Pairing, Easy Connect, Collab and private secret cards always ask.".into()),
                custom.then(|| custom_note(p)),
            ))
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(px(10.0))
                    .items_stretch()
                    .children(cards),
            )
            .into_any_element()
    }

    fn deletes_section(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let values = self.values(cx);
        let mut rows = vec![toggle_field_with(
            p,
            DELETE_CHECK_SETTING,
            RowSpec::new("Check delete commands with the supervisor").description(
                "On Skip permissions, commands that delete files or data go to the supervisor model first, even while Autopilot is off. If it doesn't approve, the command is blocked and the agent tries another way. Removing your home, system or project folder is always blocked.",
            ),
            delete_check_on(values.map()),
            None,
            |page: &mut Self, checked, _, cx| {
                let mut patch = Map::new();
                patch.insert(DELETE_CHECK_SETTING.to_string(), json!(checked));
                page.apply(patch, cx);
            },
            cx,
        )];
        let label = self
            .autopilot
            .as_ref()
            .and_then(|view| view["supervisorLabels"]["supervisor"].as_str())
            .map(str::to_string);
        let change = settings_button(
            p,
            "permissions-change-supervisor",
            "Change in Autopilot",
            Some("modals/settings/arrow-up-right.svg"),
            ButtonVariant::Outline,
            false,
            None,
            |page: &mut Self, _window, cx| {
                page.store.update(cx, |store, cx| {
                    store.open_advanced_fold(SettingsTabId::Autopilot);
                    store.scroll_to_section(SettingsTabId::Autopilot, "supervisor", cx);
                });
            },
            cx,
        );
        rows.push(setting_row(
            p,
            "permissionsSupervisor",
            RowSpec::new("Supervisor model").description(match label {
                Some(label) => format!("{label}. The same supervisor Autopilot uses."),
                None => "The same supervisor Autopilot uses.".to_string(),
            }),
            None,
            change,
            cx,
        ));
        settings_section(p, "Delete commands", None, None, rows)
    }

    fn everyday_section(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let values = self.values(cx);
        let mut rows = vec![
            toggle_field_with(
                p,
                TRUST_PROJECT_FOLDERS_SETTING,
                RowSpec::new("Trust project and worktree folders").description(
                    "Mark each project and worktree folder as trusted before its agent starts, so no session stops at \"Do you trust this folder?\".",
                ),
                trust_project_folders_on(values.map()),
                None,
                |page: &mut Self, checked, _, cx| {
                    let mut patch = Map::new();
                    patch.insert(TRUST_PROJECT_FOLDERS_SETTING.to_string(), json!(checked));
                    patch.insert(
                        TRUST_PROJECT_FOLDERS_CONFIRMED_SETTING.to_string(),
                        json!(if checked { now() } else { String::new() }),
                    );
                    page.apply(patch, cx);
                },
                cx,
            ),
            toggle_field_with(
                p,
                PLAN_EXIT_SETTING,
                RowSpec::new("Switch from plan mode to edit mode").description(
                    "Approve an agent's \"Ready to code?\" at once in Native chats on Skip permissions.",
                ),
                plan_exit_on(values.map()),
                None,
                |page: &mut Self, checked, _, cx| {
                    let mut patch = Map::new();
                    patch.insert(PLAN_EXIT_SETTING.to_string(), json!(checked));
                    page.apply(patch, cx);
                },
                cx,
            ),
        ];
        // Not shown while the built-in browser is uninstalled (CDXC:CefRuntime 2026-12-08 in
        // tabs/general/web_runtime.rs).
        if !super::general::web_runtime::built_in_browser_removed() {
            rows.push(toggle_field_with(
                p,
                "permissionsOpenPages",
                RowSpec::new("Open preview pages in the Browser")
                    .description("Let agents open and switch Browser pages without asking."),
                values.bool(OPEN_PAGES),
                None,
                |page: &mut Self, checked, _, cx| {
                    let mut patch = Map::new();
                    patch.insert(OPEN_PAGES.to_string(), json!(checked));
                    page.apply(patch, cx);
                },
                cx,
            ));
        }
        // An older gxserver may not send it; the row then stays hidden.
        if let Some(on) = self.autopilot_config()["readOnlyLeavePlan"].as_bool() {
            rows.push(toggle_field_with(
                p,
                "autopilotReadOnlyLeavePlan",
                RowSpec::new("Let read-only helper threads leave plan mode").description(
                    "Approve a read-only helper's request to stop planning and start changing files.",
                ),
                on,
                None,
                |page: &mut Self, checked, _, cx| {
                    page.set_autopilot(json!({ "readOnlyLeavePlan": checked }), cx)
                },
                cx,
            ));
        }
        settings_section(p, "Everyday auto-approvals", None, None, rows)
    }

    fn fold(
        &mut self,
        p: &SettingsPalette,
        id: &'static str,
        label: &'static str,
        open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        settings_fold_row(
            p,
            FoldRow {
                id: id.into(),
                label: label.into(),
                open,
                frame: FoldFrame::Card,
                trailing: None,
                held_open: None,
            },
            move |page: &mut Self, _window, cx| {
                match id {
                    "permissions-overrides-fold" => page.overrides_open = !page.overrides_open,
                    _ => page.guardrails_open = !page.guardrails_open,
                }
                cx.notify();
            },
            cx,
        )
    }

    fn overrides_section(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let values = self.values(cx);
        let projects = self
            .autopilot
            .as_ref()
            .and_then(|view| view["projects"].as_array())
            .cloned()
            .unwrap_or_default();
        let mut options = vec![option("This computer's level", "")];
        options.extend(
            PermissionLevel::ALL
                .into_iter()
                .map(|level| option(level.label(), level.as_str())),
        );
        let mut rows = Vec::new();
        for project in projects {
            let Some(project_id) = project["projectId"].as_str().map(str::to_string) else {
                continue;
            };
            let name = project["name"].as_str().unwrap_or(&project_id).to_string();
            let current = project_override(values.map(), &project_id)
                .map(PermissionLevel::as_str)
                .unwrap_or("");
            rows.push(select_field(
                self,
                p,
                row_id(format!("permissions-project-{project_id}")),
                RowSpec::new(name),
                None,
                &options,
                current,
                Some(240.0),
                move |page: &mut Self, value, window, cx| {
                    page.set_project_level(project_id.clone(), value, window, cx)
                },
                window,
                cx,
            ));
        }
        if rows.is_empty() {
            rows.push(note_line(
                p,
                "Your projects show here once Ghostex's background service answers.",
            ));
        }
        rows.push(note_line(
            p,
            "A project's worktrees follow it. An agent's own permission mode, set in its row under Settings > Agents, wins over these for that agent.",
        ));
        settings_section(
            p,
            "Project levels",
            Some("Give a project its own level.".into()),
            None,
            rows,
        )
    }

    fn guardrails_section(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let open_home = settings_button(
            p,
            "permissions-open-home-folders",
            "Open",
            Some("modals/settings/arrow-up-right.svg"),
            ButtonVariant::Outline,
            false,
            None,
            |page: &mut Self, _window, cx| {
                page.store.update(cx, |store, cx| {
                    store.scroll_to_section(SettingsTabId::Agents, "homeFolder", cx)
                });
            },
            cx,
        );
        let mut rows = vec![setting_row(
            p,
            "permissionsHomeFolders",
            RowSpec::new("Folders agents can't read in your home folder")
                .description("Set under Settings > Agents > Home folder."),
            None,
            open_home,
            cx,
        )];
        if self.store.read(cx).connectors_visible() {
            let open_connectors = settings_button(
                p,
                "permissions-open-connectors",
                "Open",
                Some("modals/settings/arrow-up-right.svg"),
                ButtonVariant::Outline,
                false,
                None,
                |page: &mut Self, _window, cx| {
                    page.store.update(cx, |store, cx| {
                        store.set_active_tab(SettingsTabId::Connectors, cx)
                    });
                },
                cx,
            );
            rows.push(setting_row(
                p,
                "permissionsConnectors",
                RowSpec::new("Connectors rules")
                    .description("What agents may do through your connected apps."),
                None,
                open_connectors,
                cx,
            ));
        }
        let config = self.autopilot_config();
        if config["limits"].is_object() {
            rows.push(note_line(
                p,
                "Hard limits: Autopilot never crosses one while it answers cards for you, unless you turn it on here.",
            ));
            for (key, label, description) in HARD_LIMITS {
                rows.push(toggle_field_with(
                    p,
                    *key,
                    RowSpec::new(*label).description(*description).dependent(),
                    config["limits"][*key].as_bool() == Some(true),
                    None,
                    move |page: &mut Self, checked, _, cx| {
                        page.set_autopilot(json!({ "limits": { *key: checked } }), cx)
                    },
                    cx,
                ));
                if *key == "writeOutsideProject"
                    && self.machine.is_none()
                    && let Some(row) = self.allowed_folders_row(p, &config, cx)
                {
                    rows.push(row);
                }
            }
        }
        // An older gxserver sends no `ghCommands`, so the row stays hidden there.
        if let Some(held) = config["ghCommands"].as_str() {
            let held = held.to_string();
            rows.push(select_field(
                self,
                p,
                "autopilotGhCommands",
                RowSpec::new("GitHub commands").description(match held.as_str() {
                    "checkSupervisor" => "The supervisor checks each gh command that changes something on GitHub, and approves it or tells the agent what to do instead.",
                    "holdRisky" => "Commands that are hard to undo or touch access (deleting, repository settings, secrets, keys) are declined; the rest are approved.",
                    _ => "Other gh commands are approved. Merging, pull requests, comments, releases and workflows follow the hard limits.",
                }),
                None,
                &[
                    option("Allow all", "allowAll"),
                    option("Check them with the supervisor", "checkSupervisor"),
                    option("Hold the risky ones", "holdRisky"),
                ],
                held.as_str(),
                Some(300.0),
                |page: &mut Self, value, _, cx| {
                    page.set_autopilot(json!({ "ghCommands": value }), cx)
                },
                window,
                cx,
            ));
        }
        settings_section(
            p,
            "Protected folders and extra guardrails",
            None,
            None,
            rows,
        )
    }

    /// The Allowed folders row, under the two limits on changes and deletes outside the project
    /// while one of them holds; `None` with both allowed, or from a gxserver without the list.
    ///
    /// CDXC:Autopilot 2026-12-07 DECISION in server/src/autopilot/allowed_folders.rs (#1345): one
    /// row whose button opens the list in a dialog, so the page stays short.
    fn allowed_folders_row(
        &mut self,
        p: &SettingsPalette,
        config: &Value,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let folders = config["allowedFolders"].as_array()?;
        let limits = &config["limits"];
        let holds = limits["deleteOutsideProject"].as_bool() != Some(true)
            || limits["writeOutsideProject"].as_bool() != Some(true);
        if !holds {
            return None;
        }
        let description = match folders.len() {
            0 => "Folders outside the project where Autopilot may still change and delete files, such as a build tool's temporary folders.".to_string(),
            1 => "1 folder outside the project where Autopilot may change and delete files.".to_string(),
            count => format!("{count} folders outside the project where Autopilot may change and delete files."),
        };
        let button = settings_button(
            p,
            "permissions-allowed-folders-edit",
            if folders.is_empty() {
                "Add folders"
            } else {
                "Edit folders"
            },
            Some("modals/settings/folder.svg"),
            ButtonVariant::Outline,
            false,
            None,
            |page: &mut Self, window, cx| {
                page.allowed_folders_open = true;
                page.allowed_folders_note = None;
                page.allowed_folders_focus.focus(window, cx);
                cx.notify();
            },
            cx,
        );
        Some(setting_row(
            p,
            "autopilotAllowedFolders",
            RowSpec::new("Allowed folders")
                .description(description)
                .dependent(),
            None,
            button,
            cx,
        ))
    }

    fn allowed_folders(&self) -> Vec<String> {
        self.autopilot_config()["allowedFolders"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|folder| folder.as_str().map(str::to_string))
            .collect()
    }

    /// Opens the system folder picker and adds the folders picked; the root folder and the home
    /// folder itself are refused here as gxserver refuses them.
    fn pick_allowed_folders(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("Allow".into()),
        });
        cx.spawn(async move |page, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let _ = page.update(cx, |page, cx| {
                let home = std::env::var("HOME")
                    .or_else(|_| std::env::var("USERPROFILE"))
                    .ok()
                    .map(|home| home.trim_end_matches(['/', '\\']).to_string());
                let mut folders = page.allowed_folders();
                let mut refused = false;
                for path in paths {
                    let path = path.to_string_lossy().into_owned();
                    let trimmed = path.trim_end_matches(['/', '\\']).to_string();
                    let is_root = trimmed.is_empty()
                        || (trimmed.len() == 2 && trimmed.as_bytes()[1] == b':');
                    if is_root || home.as_deref() == Some(trimmed.as_str()) {
                        refused = true;
                        continue;
                    }
                    if !folders.contains(&trimmed) {
                        folders.push(trimmed);
                    }
                }
                page.allowed_folders_note = refused.then(|| {
                    "Your home folder and the top folder of the disk can't be allowed. Pick a folder inside them.".to_string()
                });
                page.set_autopilot(json!({ "allowedFolders": folders }), cx);
            });
        })
        .detach();
    }

    fn remove_allowed_folder(&mut self, folder: &str, cx: &mut Context<Self>) {
        let mut folders = self.allowed_folders();
        folders.retain(|kept| kept != folder);
        self.allowed_folders_note = None;
        self.set_autopilot(json!({ "allowedFolders": folders }), cx);
    }

    /// The Allowed folders dialog: the list, each with Remove, then Add folder and Done.
    fn render_allowed_folders(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.allowed_folders_open {
            return None;
        }
        let p = &p.nested_dialog();
        let folders = self.allowed_folders();
        let mut list = v_flex()
            .w_full()
            .rounded(px(10.0))
            .border_1()
            .border_color(hsla(p.hairline));
        if folders.is_empty() {
            list = list.child(
                div()
                    .px_3()
                    .py(px(14.0))
                    .text_color(hsla(p.muted))
                    .child("No folders yet. Add one, and Autopilot may clean it up."),
            );
        }
        for (index, folder) in folders.iter().enumerate() {
            let remove_folder = folder.clone();
            let remove = settings_button(
                p,
                row_id(format!("permissions-allowed-folder-remove-{index}")),
                "Remove",
                None,
                ButtonVariant::Outline,
                false,
                None,
                move |page: &mut Self, _window, cx| page.remove_allowed_folder(&remove_folder, cx),
                cx,
            );
            list = list.child(
                h_flex()
                    .id(row_id(format!("permissions-allowed-folder-{index}")))
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .when(index > 0, |row| {
                        row.border_t_1().border_color(hsla(p.hairline))
                    })
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .overflow_hidden()
                            .text_ellipsis_middle()
                            .whitespace_nowrap()
                            .child(crate::app::screenshot_mode::masked_string(folder.clone())),
                    )
                    .child(remove),
            );
        }
        let add = settings_button(
            p,
            "permissions-allowed-folders-add",
            "Add folder…",
            Some("modals/settings/plus.svg"),
            ButtonVariant::Outline,
            false,
            None,
            |page: &mut Self, _window, cx| page.pick_allowed_folders(cx),
            cx,
        );
        let done = settings_button(
            p,
            "permissions-allowed-folders-done",
            "Done",
            None,
            ButtonVariant::Primary,
            false,
            None,
            |page: &mut Self, _window, cx| {
                page.allowed_folders_open = false;
                cx.notify();
            },
            cx,
        );
        let mut body = vec![list.into_any_element()];
        if let Some(note) = self.allowed_folders_note.clone() {
            body.push(
                div()
                    .text_color(hsla(p.muted))
                    .child(note)
                    .into_any_element(),
            );
        }
        body.push(
            div()
                .text_size(px(13.0))
                .text_color(hsla(p.muted))
                .child("Keys, logins and settings files stay protected inside these folders. Only you can add a folder; agents can't.")
                .into_any_element(),
        );
        let focus = self.allowed_folders_focus.clone();
        Some(settings_dialog(
            p,
            SettingsDialogSpec::new("permissions-allowed-folders", "Allowed folders")
                .width(520.0)
                .description(
                    "Autopilot may change and delete files in these folders outside the project, as if they were inside it.",
                ),
            body,
            Some(dialog_footer(vec![add, done])),
            Some(&focus),
            |page: &mut Self, _window, cx| {
                page.allowed_folders_open = false;
                cx.notify();
            },
            window,
            cx,
        ))
    }

    /// The Skip permissions notice, from the design page's words.
    fn render_notice(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let target = self.notice.target()?.clone();
        let asking = matches!(self.notice, Notice::Asking(_));
        let failed = match &self.notice {
            Notice::NotTurnedOn(_, why) => Some(why.clone()),
            _ => None,
        };
        let p = &p.nested_dialog();
        let cancel = settings_button(
            p,
            "permissions-skip-cancel",
            "Cancel",
            None,
            ButtonVariant::Outline,
            asking,
            None,
            |page: &mut Self, _window, cx| {
                page.notice = Notice::Closed;
                cx.notify();
            },
            cx,
        );
        let confirm = settings_button(
            p,
            "permissions-skip-confirm",
            if asking {
                "Waiting for your computer…"
            } else {
                "Use Skip permissions"
            },
            None,
            ButtonVariant::Primary,
            asking,
            None,
            |page: &mut Self, _window, cx| page.confirm_notice(cx),
            cx,
        );
        let line = |bold: &'static str, rest: &'static str| {
            div()
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(p.foreground))
                        .child(bold),
                )
                .child(rest)
        };
        let lead = match target {
            SkipFor::Computer => {
                "Agents will edit and copy files, trust your project folders, leave plan mode, and run commands without asking you first."
            }
            SkipFor::Project(_) => {
                "Agents in this project will edit and copy files, trust its folders, leave plan mode, and run commands without asking you first."
            }
        };
        let focus = self.confirm_focus.clone();
        Some(settings_dialog(
            p,
            SettingsDialogSpec::new("permissions-skip", "Turn on Skip permissions?")
                .width(460.0)
                .spacing(20.0, 16.0)
                .description(
                    v_flex()
                        .gap_3()
                        .child(lead)
                        .child(
                            v_flex()
                                .gap_2()
                                .p_3()
                                .rounded(px(10.0))
                                .border_1()
                                .border_color(hsla(p.hairline))
                                .child(line(
                                    "Your responsibility",
                                    "Back up important data and run agents in a sandbox or Cloud Box when working with untrusted code.",
                                ))
                                .child(line(
                                    "Still checked",
                                    "Delete commands (like rm -rf or git clean) go to the supervisor model first. Removing your home, system, or project folder is always blocked.",
                                ))
                                .child(line(
                                    "Still asks you",
                                    "Pairing a phone or computer, Easy Connect, Collab shares, and private secret cards.",
                                )),
                        )
                        .child("Turning this on asks for Touch ID, Windows Hello, or your password once.")
                        .when_some(failed, |this, why| this.child(why))
                        .into_any_element(),
                ),
            Vec::new(),
            Some(dialog_footer(vec![cancel, confirm])),
            Some(&focus),
            |page: &mut Self, _window, cx| {
                if !matches!(page.notice, Notice::Asking(_)) {
                    page.notice = Notice::Closed;
                    cx.notify();
                }
            },
            window,
            cx,
        ))
    }
}

/// The hard limits: their key in Autopilot's `limits`, label and line (moved from Settings >
/// Autopilot; CDXC:Autopilot 2026-11-30 Q292/Q310 on `writeOutsideProject` still holds).
const HARD_LIMITS: &[(&str, &str, &str)] = &[
    (
        "pushBranch",
        "Push a branch",
        "Push work to a branch other than main. Nothing reaches your users.",
    ),
    (
        "finishRelease",
        "Finish a release you asked for",
        "Retry its failed jobs, push and publish it. It never starts one.",
    ),
    (
        "pushMain",
        "Push main",
        "Other sessions' local commits could go with it.",
    ),
    (
        "merge",
        "Merge pull requests",
        "Merge a pull request on GitHub.",
    ),
    (
        "deleteOutsideProject",
        "Delete outside the project",
        "Delete files outside the project and its work folders.",
    ),
    (
        "writeOutsideProject",
        "Change files outside the project",
        "Edit files outside the project. Never keys or settings files.",
    ),
    (
        "postPublicly",
        "Post publicly",
        "Post on Discord or X, comment on GitHub, or send email.",
    ),
];

impl Render for PermissionsTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = SettingsTabId::Permissions;
        let (p, search, matching) = {
            let store = self.store.read(cx);
            let matching: Vec<SettingsTabId> = if store.is_searching() {
                rail_pages(store).into_iter().map(|page| page.tab).collect()
            } else {
                Vec::new()
            };
            (store.palette(), store.tab_search(tab), matching)
        };
        let mut blocks: Vec<PageBlock> = Vec::new();
        if search.tab.is_searching && !search.tab.has_visible() {
            let store = self.store.clone();
            blocks.push(PageBlock::plain(render_no_matches(
                &p,
                tab,
                &matching,
                move |tab, _window, cx| store.update(cx, |store, cx| store.set_active_tab(tab, cx)),
            )));
            return div()
                .size_full()
                .child(settings_page(&self.store, tab, &p, blocks, cx));
        }
        self.follow_picked_machine(cx);
        let ask_to_skip = self.store.update(cx, |store, _| {
            std::mem::take(&mut store.request_mut().ask_to_skip)
        });
        if ask_to_skip {
            self.pick_level(PermissionLevel::SkipPermissions, window, cx);
        }
        let shown = |section: &str| {
            let result = search.section(section);
            !result.is_searching || result.has_visible()
        };
        let mut picker = None;
        if !search.tab.is_searching {
            picker = machine_picker::render_machine_picker_described(
                self,
                &p,
                &self.store.clone(),
                |shown| match shown {
                    Some(name) => format!(
                        "Showing how agents on {name} ask before acting. You can lower {name}'s level from here; raise it on {name} or its paired phone."
                    ),
                    None => "Pick a connected computer to see and change how its agents ask."
                        .to_string(),
                },
                window,
                cx,
            );
        }
        if let Some(picker) = picker {
            let mut block = PageBlock::section("machinePicker", picker);
            block.margin_top += 20.0;
            blocks.push(block);
        }
        let remote = self.machine.is_some();
        if remote && self.remote_values.is_none() && self.error.is_none() {
            blocks.push(PageBlock::plain(static_note(
                &p,
                "Reading that computer's permissions…",
                false,
            )));
        }
        if shown("level") && (!remote || self.remote_values.is_some()) {
            let mut block = PageBlock::plain(self.level_section(&p, cx));
            if blocks.is_empty() {
                block.margin_top += 20.0;
            }
            blocks.push(block);
        }
        if shown("deletes")
            && (!remote || self.remote_values.is_some())
            && let Some(section) = self.deletes_section(&p, cx)
        {
            blocks.push(PageBlock::section("deletes", section));
        }
        if shown("everyday")
            && (!remote || self.remote_values.is_some())
            && let Some(section) = self.everyday_section(&p, cx)
        {
            blocks.push(PageBlock::section("everyday", section));
        }
        if self.error.as_deref().is_some_and(is_service_unreachable) {
            blocks.push(PageBlock::plain(service_unreachable_state(
                &p,
                "permissions-unreachable",
                |page: &mut Self, _window, cx| page.reload(cx),
                cx,
            )));
        } else if let Some(error) = self.error.clone() {
            blocks.push(PageBlock::plain(static_note(&p, error, true)));
        }
        // A search that matches a fold's rows shows them in place, as Advanced folds do.
        let searching = search.tab.is_searching;
        if remote {
            let name = self.machine_name.clone().unwrap_or_default();
            blocks.push(PageBlock::plain(static_note(
                &p,
                format!("Project overrides, GBots, Allowed folders, approvals and the Activity log name {name}'s own projects and folders, so they are changed in Settings on {name}."),
                false,
            )));
        }
        if shown("gbots")
            && !remote
            && let Some(section) = self.gbots_section(&p, window, cx)
        {
            blocks.push(PageBlock::section("gbots", section));
        }
        if shown("overrides") && !remote {
            if !searching {
                let open = self.overrides_open;
                blocks.push(PageBlock::section(
                    "overridesFold",
                    self.fold(&p, "permissions-overrides-fold", "Overrides", open, cx),
                ));
            }
            if (searching || self.overrides_open)
                && let Some(section) = self.overrides_section(&p, window, cx)
            {
                blocks.push(PageBlock::section("overrides", section));
            }
        }
        if shown("guardrails") {
            if !searching {
                let open = self.guardrails_open;
                blocks.push(PageBlock::section(
                    "guardrailsFold",
                    self.fold(
                        &p,
                        "permissions-guardrails-fold",
                        "Protected folders and extra guardrails",
                        open,
                        cx,
                    ),
                ));
            }
            if (searching || self.guardrails_open)
                && let Some(section) = self.guardrails_section(&p, window, cx)
            {
                blocks.push(PageBlock::section("guardrails", section));
            }
        }
        if !remote {
            blocks.extend(
                self.security
                    .update(cx, |security, cx| security.blocks(&p, window, cx)),
            );
        }
        let dialog = self.render_notice(&p, window, cx);
        let folders_dialog = self.render_allowed_folders(&p, window, cx);
        div()
            .size_full()
            .child(settings_page(&self.store, tab, &p, blocks, cx))
            .children(dialog)
            .children(folders_dialog)
    }
}
