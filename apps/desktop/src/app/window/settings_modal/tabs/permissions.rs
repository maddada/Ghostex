//! Settings > Agent Permissions: what agents may do without the user, what they did, and what always
//! asks, on one page. From the top: the level (level.rs), what differs from it (exceptions.rs),
//! what Autopilot may do while it answers (autopilot_answers.rs), then what agents did and what
//! always asks (security.rs), and the rules set on other pages. Picking Skip permissions shows its
//! notice once and asks for Touch ID, Windows Hello or the password first.
//!
//! The level and its switches are keys of the settings file (packages/settings-catalog/src/
//! permission_level.rs, where the user's decision is); the supervisor, read-only threads, the hard
//! limits and GitHub commands are gxserver's Autopilot choices (`/api/autopilot`), so phones and
//! `ghostex autopilot` keep reading and changing them as before.
//!
//! CDXC:Permissions 2026-12-06 DECISION: User: "i want 1 cohesive ux ... I wanna move most stuff to a new permissions page and keep autopilot just for few things that it makes sense to keep it for". Agent approvals, Never stop for approvals and Trust project folders automatically left Settings > Agents; When it asks permission, Removals Claude flags, the hard limits, GitHub commands and read-only threads left Settings > Autopilot. Supersedes CDXC:AgentProviders 2026-11-14 (turning folder trust on asked for the system's prompt): folder trust is part of Ask for risky things, and only Skip permissions asks.
//!
//! CDXC:Permissions 2026-12-28 DECISION: User, picking from the page of layouts for Agent Permissions: one page in the order people want it (Q1 "one page", over tabs and over a table of the levels), a list of only what differs from the level (Q2 "only different"), the switches a level sets in one closed row (Q3 "folded"), every line of what always asks on the page (Q4 "on page"), and one short line at Approve with, with the full text behind an i (Q5). Each level's card says what runs and what asks. The list of what always asks went to the docs on 2026-12-29 (CDXC:Security in security.rs). Supersedes the order, the Custom tag beside the heading and the two folds at the bottom of 2026-12-06.
//! With another computer picked in the title (computer_title.rs) the level and its switches are
//! that computer's (`/api/machineSettings`, server/src/server/machine_settings.rs) and its Autopilot
//! choices come from its `/api/autopilot`. That gxserver checks every change as it checks any API
//! write, so the level can be lowered from here but only raised on that computer or its paired
//! phone, after Touch ID, Windows Hello or Face ID there (CDXC:Permissions 2026-12-19 DECISION in
//! machine_settings.rs). Exceptions, Allowed folders and everything below them name that computer's
//! projects and folders, so they stay on it.
//! SEE-ALSO: packages/settings-catalog/src/pages/permissions.rs (its search rows), apps/desktop/src/app/window/onboarding/permissions_step.rs (the same pick in onboarding), server/src/settings_agent_writable.rs (agents may lower the level, never raise it).
mod autopilot_answers;
mod exceptions;
mod level;

pub(crate) use exceptions::{LIST as EXCEPTIONS, rows_of as exception_rows_of};

use super::super::super::native_modal_kit::*;
use super::super::catalog::SettingOption;
use super::super::fields::notice::{
    SERVICE_UNREACHABLE, is_service_unreachable, service_unreachable_state,
};
use super::super::fields::row::ROW_PADDING_X;
use super::super::fields::{
    ButtonVariant, CHECK_ICON, DropdownState, FieldStates, FoldFrame, FoldRow, RowSpec,
    SettingsDialogSpec, SettingsPage, Wait, dialog_footer, icon, keep_answer, last_answer,
    say_unread, select_field, setting_row, settings_button, settings_dialog, settings_fold_row,
    settings_icon, settings_list_item, settings_section, settings_section_heading, skeleton,
    static_note, toggle_field_with, unread_line, unseen, waiting_bar,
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
    PLAN_EXIT_SETTING, PermissionLevel, computer_level, delete_check_on, level_for_project,
    plan_exit_on, preset_matching, project_override, skip_confirmed,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::time::Duration;

const CALL_TIMEOUT: Duration = Duration::from_secs(10);
/// Settings > Browser's switch (CDXC:Settings 2026-11-26 in settings_modal/model.rs).
const OPEN_PAGES: &str = "agentPagesOpenWithoutAsking";
/// What the system prompt says Ghostex is trying to do ("Ghostex is trying to …" on macOS).
const PRESENCE_REASON: &str =
    "turn on Skip permissions, so agents run commands and edits without asking you";
/// Why a closed row's switches show during a search.
const OPEN_WHILE_SEARCHING: &str = "Open while the search matches settings in it.";

pub(crate) fn permissions_tab_view(store: &Entity<SettingsStore>, cx: &mut App) -> AnyView {
    cx.new(|cx| PermissionsTab::new(store.clone(), cx)).into()
}

/// This page's name for its last answers (fields/steady.rs).
pub(super) const PAGE: &str = "permissions";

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

/// What the page reads. Each keeps its own error, so an answer to one never hides why another
/// failed.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Asked {
    ReadSettings,
    ReadAutopilot,
    ReadGbots,
}

impl Asked {
    const ALL: [Self; 3] = [Self::ReadSettings, Self::ReadAutopilot, Self::ReadGbots];
}

/// Why the page couldn't be read, each until the same request is answered: Try again takes nothing
/// away before that. A save that failed is not here, `not_saved` says it.
#[derive(Default)]
struct Errors(BTreeMap<Asked, String>);

impl Errors {
    fn failed(&mut self, asked: Asked, error: impl Into<String>) {
        self.0.insert(asked, error.into());
    }

    fn succeeded(&mut self, asked: Asked) {
        self.0.remove(&asked);
    }

    fn has(&self, asked: Asked) -> bool {
        self.0.contains_key(&asked)
    }
}

pub(crate) struct PermissionsTab {
    store: Entity<SettingsStore>,
    fields: FieldStates,
    /// The last `/api/autopilot` answer, with this page's unsaved changes applied.
    autopilot: Option<Value>,
    /// It was answered since the page was last read, not only remembered.
    autopilot_fresh: bool,
    wait: Wait,
    errors: Errors,
    saving: usize,
    was_active: bool,
    notice: Notice,
    /// Fine-tune this level and Steps you allow are open (level.rs, autopilot_answers.rs).
    fine_tune_open: bool,
    steps_open: bool,
    /// What agents did and what always asks, drawn below this page's own sections (formerly
    /// Settings > Security; CDXC:Permissions 2026-12-08 in security.rs).
    security: Entity<super::security::SecurityTab>,
    /// This computer's GBots as `/api/gbots {op:"list"}` answered them (exceptions.rs).
    gbots: Vec<Value>,
    /// They were read: GBots are on here and gxserver answered.
    gbots_read: bool,
    /// gxserver said which GBots there are, or that they can't be read.
    gbots_answered: bool,
    /// Every agent's id, permission mode and command when they were read (`follow_agents`).
    gbots_agents: Option<Vec<exceptions::AgentAsks>>,
    /// The levels picked for GBots that gxserver hasn't confirmed yet, by GBot (exceptions.rs).
    gbot_saves: BTreeMap<String, String>,
    /// The menu of Add exception, and the project or GBot picked there that has no level yet.
    add_exception: DropdownState,
    adding_exception: Option<exceptions::Follower>,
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

/// What the page draws of an `/api/autopilot` answer, for the next visit.
fn to_keep(answer: &Value) -> Value {
    let config = &answer["config"];
    json!({
        "config": {
            "enabled": config["enabled"],
            "limits": config["limits"],
            "ghCommands": config["ghCommands"],
            "allowedFolders": config["allowedFolders"],
            "readOnlyLeavePlan": config["readOnlyLeavePlan"],
        },
        "projects": answer["projects"],
        "supervisorLabels": { "supervisor": answer["supervisorLabels"]["supervisor"] },
    })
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

/// A few quiet words at the right of a row or a heading.
fn quiet(p: &SettingsPalette, text: impl Into<SharedString>) -> AnyElement {
    div()
        .text_size(px(13.0))
        .line_height(px(18.0))
        .text_color(hsla(p.muted))
        .child(tr_text(text))
        .into_any_element()
}

/// `drawn` where `real` comes: exactly its size in every width and language, for it is laid out too.
fn in_the_room_of(real: AnyElement, drawn: impl IntoElement) -> AnyElement {
    div()
        .relative()
        .w_full()
        .child(unseen(real))
        .child(h_flex().absolute().inset_0().items_center().child(drawn))
        .into_any_element()
}

/// The skeleton of a list's row: bars for its name and the line under it, a block for its control
/// and, with `icon`, one for its icon. The names differ in width, so it doesn't look like a table.
pub(super) fn row_to_come(
    p: &SettingsPalette,
    index: usize,
    icon: bool,
    control: AnyElement,
    real: AnyElement,
) -> AnyElement {
    const NAMES: [f32; 4] = [132.0, 96.0, 154.0, 112.0];
    let name = NAMES[index % NAMES.len()];
    let icon = icon.then(|| skeleton(p, div().size(px(20.0))).into_any_element());
    let drawn = settings_list_item(
        p,
        None,
        icon,
        waiting_bar(p, name, 18.9),
        Some(waiting_bar(p, name + 72.0, 18.2).into_any_element()),
        Some(skeleton(p, control).into_any_element()),
    );
    in_the_room_of(real, drawn)
}

/// The skeleton of a row that is one line of text.
pub(super) fn line_to_come(p: &SettingsPalette, width: f32, real: AnyElement) -> AnyElement {
    let bar = waiting_bar(p, width, 20.0);
    in_the_room_of(real, div().px(px(ROW_PADDING_X)).child(bar))
}

/// The section that holds a row now, for a link that names the one it had before 28 Dec 2026.
fn section_now(section: &str) -> Option<&'static str> {
    Some(match section {
        "deletes" => "everyday",
        "gbots" => "overrides",
        "approvals" => "stillAsks",
        "log" => "agentChanges",
        _ => return None,
    })
}

impl PermissionsTab {
    fn new(store: Entity<SettingsStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |page: &mut Self, store, cx| {
            let active = store.read(cx).active_tab() == SettingsTabId::Permissions;
            if active && !page.was_active {
                machine_picker::request_machine_states(&page.store, cx);
                page.read_again(cx);
            }
            if !active {
                page.notice = Notice::Closed;
                page.allowed_folders_open = false;
                page.adding_exception = None;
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
            autopilot_fresh: false,
            wait: Wait::default(),
            errors: Errors::default(),
            saving: 0,
            was_active: true,
            notice: Notice::Closed,
            fine_tune_open: false,
            steps_open: false,
            security,
            gbots: Vec::new(),
            gbots_read: false,
            gbots_answered: false,
            gbots_agents: None,
            gbot_saves: BTreeMap::new(),
            add_exception: DropdownState::default(),
            adding_exception: None,
            confirm_focus: cx.focus_handle(),
            allowed_folders_open: false,
            allowed_folders_note: None,
            allowed_folders_focus: cx.focus_handle(),
            machine: None,
            machine_name: None,
            remote_values: None,
        };
        page.show_last_answers();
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
                            // The answer to a save holds every setting too.
                            let values = with_defaults(
                                answer["values"].as_object().cloned().unwrap_or_default(),
                            );
                            keep_answer(PAGE, machine.as_deref(), "settings", values.clone());
                            page.remote_values = Some(values);
                            page.errors.succeeded(Asked::ReadSettings);
                        }
                        Err(error) if set => {
                            page.remote_values = last_answer(PAGE, machine.as_deref(), "settings");
                            page.not_saved(&error, cx);
                            page.machine_settings(json!({ "op": "read" }), cx);
                        }
                        Err(error) => {
                            if page.remote_values.is_some() {
                                page.not_up_to_date(&error, cx);
                            }
                            page.errors.failed(Asked::ReadSettings, error);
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
        self.show_last_answers();
        self.errors = Errors::default();
        self.notice = Notice::Closed;
        self.adding_exception = None;
        self.reload(cx);
    }

    /// Starts with what was last known about the computer shown, until the new answers are there.
    fn show_last_answers(&mut self) {
        let computer = self.machine.as_deref();
        self.remote_values = last_answer(PAGE, computer, "settings");
        self.autopilot = last_answer(PAGE, computer, "autopilot");
        if !self.gbots_answered
            && let Some((bots, read)) = last_answer(PAGE, None, "gbots")
        {
            self.gbots = bots;
            self.gbots_read = read;
            self.gbots_answered = true;
        }
    }

    /// A save that failed, in the app's own notice: it lies over the window and moves nothing.
    fn not_saved(&self, error: &str, cx: &mut Context<Self>) {
        let title = ghostex_i18n::tr("Couldn't save the setting").to_string();
        let error = ghostex_i18n::tr(error).to_string();
        self.store
            .update(cx, |store, cx| store.toast("error", &title, &error, cx));
    }

    /// What another computer said the last time is on screen and it can't be asked now. The reason
    /// with Try again stands at the end of the page.
    fn not_up_to_date(&self, error: &str, cx: &mut Context<Self>) {
        let Some(name) = self
            .machine_name
            .as_deref()
            .filter(|_| self.machine.is_some())
        else {
            return;
        };
        let title = ghostex_i18n::tr_args(
            "Showing {computer}'s last known settings",
            &[("computer", name)],
        )
        .to_string();
        let error = ghostex_i18n::tr(error).to_string();
        self.store
            .update(cx, |store, cx| store.toast("warning", &title, &error, cx));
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
        let named = [("computer", self.machine_name.as_deref().unwrap_or_default())];
        let title = ghostex_i18n::tr_args("Raise it on {computer}", &named).to_string();
        let how = ghostex_i18n::tr_args(
            "To raise the level, open this page on {computer}, or on a phone paired with it, and confirm there that it's you.",
            &named,
        )
        .to_string();
        self.store
            .update(cx, |store, cx| store.toast("info", &title, &how, cx));
        cx.notify();
        true
    }

    /// Reads everything again as the user asks for it: Try again, or coming back to the page. What
    /// is on screen stays until the answers are there, the errors too.
    fn read_again(&mut self, cx: &mut Context<Self>) {
        self.reload(cx);
        cx.notify();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.autopilot_fresh = false;
        self.wait = Wait::begin(cx);
        if self.machine.is_some() {
            self.machine_settings(json!({ "op": "read" }), cx);
        } else {
            self.read_gbots(cx);
        }
        self.call(json!({ "op": "read", "limit": 0 }), cx);
    }

    /// One `/api/autopilot` call; its answer is the page's new view of Autopilot's choices.
    fn call(&mut self, params: Value, cx: &mut Context<Self>) {
        let read = params["op"] == "read";
        if !self.store.read(cx).request().gxserver_rpc_available {
            if read {
                if self.autopilot.is_some() {
                    self.not_up_to_date(SERVICE_UNREACHABLE, cx);
                }
                self.errors
                    .failed(Asked::ReadAutopilot, SERVICE_UNREACHABLE);
            } else {
                self.autopilot = last_answer(PAGE, self.machine.as_deref(), "autopilot");
                self.not_saved(SERVICE_UNREACHABLE, cx);
            }
            cx.notify();
            return;
        }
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
                    if result.is_ok() {
                        page.errors.succeeded(Asked::ReadAutopilot);
                    }
                    match result {
                        Ok(_) if read && page.saving > 0 => {}
                        Ok(answer) => {
                            keep_answer(PAGE, machine.as_deref(), "autopilot", to_keep(&answer));
                            page.autopilot = Some(answer);
                            page.autopilot_fresh = true;
                        }
                        Err(error) if read => {
                            if page.autopilot.is_some() {
                                page.not_up_to_date(&error, cx);
                            }
                            page.errors.failed(Asked::ReadAutopilot, error);
                        }
                        Err(error) => {
                            page.autopilot = last_answer(PAGE, machine.as_deref(), "autopilot");
                            page.not_saved(&error, cx);
                            page.reload(cx);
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

    /// A link to a row opens the closed row that holds it, one to the log (the bell's security
    /// rows) opens the log, and one to a section from before 28 Dec 2026 goes to where its rows
    /// are now.
    fn follow_section_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tracker = self
            .store
            .update(cx, |store, _| store.tracker(SettingsTabId::Permissions));
        let Some(section) = tracker.borrow().pending_scroll.clone() else {
            return;
        };
        if let Some(now) = section_now(&section) {
            tracker.borrow_mut().pending_scroll = Some(now.to_string());
        }
        match section.as_str() {
            "log" => self
                .security
                .update(cx, |security, cx| security.open_log(window, cx)),
            "everyday" | "deletes" => self.fine_tune_open = true,
            "guardrails" => self.steps_open = true,
            _ => {}
        }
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
        // Another computer hasn't said its level yet.
        if self.waits(Asked::ReadSettings) {
            return;
        }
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
                                other => ghostex_i18n::tr_args(
                                    "This computer could not confirm it's you ({reason}).",
                                    &[("reason", &other.to_string())],
                                ),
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

    /// The rules about agents that have a page of their own.
    fn other_pages_section(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let open_home = settings_button(
            p,
            "permissions-open-home-folders",
            "Open in Agents",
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
            RowSpec::new("Folders agents can't read").description("In your home folder"),
            None,
            open_home,
            cx,
        )];
        if self.store.read(cx).connectors_visible() {
            let open_connectors = settings_button(
                p,
                "permissions-open-connectors",
                "Open Connectors",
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
                RowSpec::new("Connected apps").description("What agents may do through Connectors"),
                None,
                open_connectors,
                cx,
            ));
        }
        settings_section(p, "Set on other pages", None, None, rows)
    }

    /// The Allowed folders row, while one of the two limits on changes and deletes outside the
    /// project holds; `None` with both allowed, or from a gxserver without the list.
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
        let hint = match folders.len() {
            0 => ghostex_i18n::tr("None yet").to_string(),
            1 => ghostex_i18n::tr("1 folder outside the project it may change and clean up")
                .to_string(),
            count => ghostex_i18n::tr_args(
                "{count} folders outside the project it may change and clean up",
                &[("count", &count.to_string())],
            ),
        };
        let waits = self.waits(Asked::ReadAutopilot);
        let row = RowSpec::new("Allowed folders").coming(waits);
        let row = if waits {
            row.hint_coming(hint)
        } else {
            row.hint(hint)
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
            // The dialog saves the whole list.
            self.wait.off(
                self.autopilot_fresh,
                self.errors.has(Asked::ReadAutopilot),
                cx,
            ),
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
            row.description(
                "Folders outside the project where Autopilot may still change and delete files, such as a build tool's temporary folders.",
            ),
            None,
            button,
            cx,
        ))
    }

    /// Saves the whole list, so never from one that is only remembered: a folder taken off
    /// elsewhere would be allowed again.
    fn save_allowed_folders(&mut self, folders: Vec<String>, cx: &mut Context<Self>) {
        if self.autopilot_fresh {
            self.set_autopilot(json!({ "allowedFolders": folders }), cx);
        } else {
            self.not_saved("Try again in a moment.", cx);
        }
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
                page.save_allowed_folders(folders, cx);
            });
        })
        .detach();
    }

    fn remove_allowed_folder(&mut self, folder: &str, cx: &mut Context<Self>) {
        let mut folders = self.allowed_folders();
        folders.retain(|kept| kept != folder);
        self.allowed_folders_note = None;
        self.save_allowed_folders(folders, cx);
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
            list = list.child(div().px_3().py(px(14.0)).text_color(hsla(p.muted)).child(
                ghostex_i18n::tr("No folders yet. Add one, and Autopilot may clean it up."),
            ));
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
                .child(ghostex_i18n::tr("Keys, logins and settings files stay protected inside these folders. Agents aren't allowed to add a folder."))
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
                        .child(crate::app::window::native_modal_kit::tr_text(bold)),
                )
                .child(crate::app::window::native_modal_kit::tr_text(rest))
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
            SettingsDialogSpec::new(
                "permissions-skip",
                machine_picker::question_naming(
                    "Turn on Skip permissions?",
                    "on",
                    machine_picker::changed_computer(self.store.read(cx))
                        .filter(|_| matches!(target, SkipFor::Computer))
                        .as_deref(),
                ),
            )
                .width(460.0)
                .spacing(20.0, 16.0)
                .description(
                    v_flex()
                        .gap_3()
                        .child(crate::app::window::native_modal_kit::tr_text(lead))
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
                                    "Delete commands (like rm -rf or git clean) go to the supervisor model first. Removing your home, system, or project folder is always blocked. This doesn't cover Terminal-based chats.",
                                ))
                                .child(line(
                                    "Still asks you",
                                    "Pairing a phone or computer, Easy Connect, Collab shares, and private secret cards.",
                                )),
                        )
                        .child(ghostex_i18n::tr("Turning this on asks for Touch ID, Windows Hello, or your password once."))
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

impl PermissionsTab {
    /// This read has been answered, so an error of a later one takes nothing off the page.
    fn known(&self, asked: Asked) -> bool {
        match asked {
            Asked::ReadSettings => self.remote_values.is_some(),
            Asked::ReadAutopilot => self.autopilot.is_some(),
            Asked::ReadGbots => self.gbots_answered,
        }
    }

    /// This read is one of the computer shown.
    fn asks(&self, asked: Asked) -> bool {
        match asked {
            Asked::ReadSettings => self.machine.is_some(),
            Asked::ReadGbots => self.machine.is_none(),
            Asked::ReadAutopilot => true,
        }
    }

    fn unreachable(&self, asked: Asked) -> bool {
        let error = self.errors.0.get(&asked);
        self.asks(asked) && error.is_some_and(|error| is_service_unreachable(error))
    }

    /// The first answer to this read is still to come, or it failed: what it brings is a skeleton.
    fn waits(&self, asked: Asked) -> bool {
        self.asks(asked) && !self.known(asked) && !self.unreachable(asked)
    }

    /// What has to be said at once and moves nothing, in the room of the line under the page's
    /// title: that the log was changed, else why something couldn't be read.
    fn say_under_the_title(&self, p: &SettingsPalette, cx: &mut Context<Self>) {
        if self.machine.is_none()
            && let Some(line) =
                (self.security).update(cx, |security, cx| security.changed_line(p, cx))
        {
            return say_unread(line, cx);
        }
        let of_page = self.errors.0.iter();
        let mut of_page =
            of_page.filter(|(asked, _)| self.asks(**asked) && !self.unreachable(**asked));
        let error = of_page.next().map(|(_, error)| error.clone());
        let of_changes = || self.security.read(cx).changes_unread();
        let error = error.or_else(|| self.machine.is_none().then(of_changes).flatten());
        let Some(error) = error else {
            return;
        };
        let line = unread_line(
            p,
            "permissions-unread",
            &error,
            false,
            |page: &mut Self, _window, cx| {
                page.security.update(cx, |security, cx| security.reload(cx));
                page.read_again(cx);
            },
            cx,
        );
        say_unread(line, cx);
    }

    /// Nothing can be asked: the page's own notice, with Try again.
    fn unreachable_card(p: &SettingsPalette, cx: &mut Context<Self>) -> PageBlock {
        PageBlock::plain(service_unreachable_state(
            p,
            "permissions-unreachable",
            |page: &mut Self, _window, cx| page.read_again(cx),
            cx,
        ))
    }

    /*
    CDXC:Permissions 2026-12-29 DECISION:
    User, on Settings > Agents and "other pages": "pls make sure if loading finishes stuff doesn't shift". And on 2026-12-30, over the page's empty start: "just show me a skeleton on them. Make sure the skeleton that you show me matches the size of the final." So the whole page stands from the first frame, with its headings, labels and everything the app knows, and what an answer brings is a skeleton in the size of the real thing, a list as long as it was the last time. A part that can't be read stays a skeleton, and the reason stands with Try again in the room of the line under the page's title; with the service away its notice takes the place of what is missing. What failed after a press is said in the app's own notice (`not_saved`). The warning about a changed log is the first card, as the user picked on 2026-12-28, when it is known as the page opens; one that comes later takes the room of the line under the title for that visit (security.rs).
    */
    fn page_blocks(
        &mut self,
        p: &SettingsPalette,
        search: &super::super::search::TabSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<PageBlock> {
        let mut blocks: Vec<PageBlock> = Vec::new();
        let shown = |section: &str| {
            let result = search.section(section);
            !result.is_searching || result.has_visible()
        };
        // A search that matches the switches of a closed row shows them in place.
        let searching = search.tab.is_searching;
        let remote = self.machine.is_some();
        // A search that finds the log keeps the warning with it.
        if !remote && shown("agentChanges") {
            let warning = self
                .security
                .update(cx, |security, cx| security.first_card(p, cx));
            blocks.extend(warning);
        }
        self.say_under_the_title(p, cx);
        // Once: in the place of the first part that is missing, else at the end.
        let mut unreachable = Asked::ALL.into_iter().any(|asked| self.unreachable(asked));
        let has_level =
            !remote || self.known(Asked::ReadSettings) || self.waits(Asked::ReadSettings);
        if !has_level {
            blocks.push(Self::unreachable_card(p, cx));
            unreachable = false;
        }
        if shown("level") && has_level {
            blocks.push(PageBlock::section("level", self.level_section(p, cx)));
        }
        if shown("everyday")
            && has_level
            && let Some(section) = self.fine_tune_section(p, searching, cx)
        {
            let mut block = PageBlock::section("everyday", section);
            // As near to the cards as they are to their heading.
            if shown("level") {
                block.margin_top = -12.0;
            }
            blocks.push(block);
        }
        let exceptions = !remote && shown("overrides");
        let is_missing = |asked: Asked| self.unreachable(asked) && !self.known(asked);
        if unreachable
            && (is_missing(Asked::ReadAutopilot) && (exceptions || shown("guardrails"))
                || is_missing(Asked::ReadGbots) && exceptions)
        {
            blocks.push(Self::unreachable_card(p, cx));
            unreachable = false;
        }
        if exceptions && let Some(section) = self.exceptions_section(p, window, cx) {
            blocks.push(PageBlock::section("overrides", section));
        }
        if shown("guardrails")
            && let Some(section) = self.autopilot_section(p, searching, window, cx)
        {
            blocks.push(PageBlock::section("guardrails", section));
        }
        if remote {
            let name = self.machine_name.clone().unwrap_or_default();
            blocks.push(PageBlock::plain(static_note(
                p,
                ghostex_i18n::tr_args(
                    "Exceptions, allowed folders, what agents did and what always asks are in Settings on {computer}.",
                    &[("computer", &name)],
                ),
                true,
            )));
        } else {
            let security = self
                .security
                .update(cx, |security, cx| security.blocks(p, window, cx));
            blocks.extend(security);
            if shown("otherPages")
                && let Some(section) = self.other_pages_section(p, cx)
            {
                blocks.push(PageBlock::section("otherPages", section));
            }
            if shown("helperNames")
                && let Some(section) = super::security::helper_names_section(p, cx)
            {
                blocks.push(PageBlock::section("helperNames", section));
            }
        }
        if unreachable {
            blocks.push(Self::unreachable_card(p, cx));
        }
        blocks
    }
}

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
        self.follow_agents(cx);
        let ask_to_skip = self.store.update(cx, |store, _| {
            std::mem::take(&mut store.request_mut().ask_to_skip)
        });
        if ask_to_skip {
            self.pick_level(PermissionLevel::SkipPermissions, window, cx);
        }
        self.follow_section_link(window, cx);
        blocks.extend(self.page_blocks(&p, &search, window, cx));
        if let Some(first) = blocks.first_mut() {
            first.margin_top = 20.0;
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

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod tests {
    use super::super::super::fields::take_unread;
    use super::super::sync::tests::{Host, settings};
    use super::*;
    use gpui::{TestAppContext, VisualTestContext, point, size};
    use std::cell::RefCell;
    use std::rc::Rc;

    fn open(store: &Entity<SettingsStore>, cx: &mut VisualTestContext) -> Entity<PermissionsTab> {
        let page = cx.update(|_, cx| {
            store.update(cx, |store, cx| {
                store.set_active_tab(SettingsTabId::Permissions, cx)
            });
            cx.new(|cx| PermissionsTab::new(store.clone(), cx))
        });
        cx.run_until_parked();
        page
    }

    fn answer(
        host: &Rc<RefCell<Host>>,
        path: &str,
        result: Result<Value, String>,
        cx: &mut VisualTestContext,
    ) {
        let (_, reply) = {
            let mut host = host.borrow_mut();
            let at = host.asked.iter().position(|(asked, _)| asked == path);
            host.asked
                .remove(at.unwrap_or_else(|| panic!("{path} wasn't asked")))
        };
        cx.update(|_, cx| reply(result, cx));
        cx.run_until_parked();
    }

    /// The page's sections in a view: buttons and tooltips ask which view they are in.
    struct Blocks {
        page: Entity<PermissionsTab>,
        seen: Rc<RefCell<Vec<String>>>,
    }

    impl Render for Blocks {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let anchors = self.page.update(cx, |page, cx| {
                let (p, search) = {
                    let store = page.store.read(cx);
                    (
                        store.palette(),
                        store.tab_search(SettingsTabId::Permissions),
                    )
                };
                page.page_blocks(&p, &search, window, cx)
                    .into_iter()
                    .filter_map(|block| block.anchor)
                    .collect()
            });
            *self.seen.borrow_mut() = anchors;
            div()
        }
    }

    /// The sections on the page now.
    fn drawn(page: &Entity<PermissionsTab>, cx: &mut VisualTestContext) -> Vec<String> {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let blocks = cx.new(|_| Blocks {
            page: page.clone(),
            seen: seen.clone(),
        });
        cx.draw(
            point(px(0.0), px(0.0)),
            size(px(900.0), px(700.0)),
            move |_, _| blocks.into_element(),
        );
        seen.take()
    }

    fn waits(page: &Entity<PermissionsTab>, cx: &mut VisualTestContext) -> bool {
        page.read_with(cx, |page, cx| {
            page.waits(Asked::ReadAutopilot)
                || page.waits(Asked::ReadGbots)
                || page.security.read(cx).waits()
        })
    }

    #[gpui::test]
    fn the_page_stands_from_the_first_frame_and_the_next_time(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (store, host) = settings(cx);
        let cx = cx.add_empty_window();
        let page = open(&store, cx);
        let first = drawn(&page, cx);
        for section in [
            "level",
            "everyday",
            "overrides",
            "guardrails",
            "agentChanges",
            "stillAsks",
        ] {
            assert!(first.iter().any(|drawn| drawn == section), "{section}");
        }
        assert!(waits(&page, cx));
        let changes = json!({ "changes": [{ "id": 1, "title": "Theme", "before": "mine" }] });
        answer(&host, "/api/agentControls", Ok(changes), cx);
        let log = json!({ "check": { "intact": true, "entries": 3 } });
        answer(&host, "/api/securityLog", Ok(log), cx);
        let autopilot = json!({
            "config": { "limits": { "merge": true }, "allowedFolders": ["/tmp/x"], "rules": "mine" },
            "projects": [{ "projectId": "p1", "name": "Atlas" }],
        });
        answer(&host, "/api/autopilot", Ok(autopilot.clone()), cx);
        assert!(waits(&page, cx));
        let gbots = json!({ "bots": [{
            "botId": "b1", "name": "Ada", "approval": "ask", "followedLevelLabel": "Ask",
            "followedFrom": "agent", "instructions": "mine",
        }] });
        answer(&host, "/api/gbots", Ok(gbots.clone()), cx);
        assert!(!waits(&page, cx));
        assert_eq!(drawn(&page, cx), first);
        // After a restart the skeletons are as long as the lists were.
        store.read_with(cx, |store, _| {
            assert_eq!(store.skeleton_rows("permissions/exceptions", 9), 1);
            assert_eq!(store.skeleton_rows("permissions/changes", 9), 1);
            // The first visit has the same number beforehand (first_shapes.rs).
            assert_eq!(exception_rows_of(store, &gbots, &autopilot), 1);
        });

        host.borrow_mut().asked.clear();
        let again = open(&store, cx);
        assert_eq!(drawn(&again, cx), first);
        again.read_with(cx, |page, cx| {
            // The dialog that saves the whole list waits; what isn't drawn wasn't kept.
            assert!(page.wait.off(page.autopilot_fresh, false, cx).locked());
            assert_eq!(page.allowed_folders(), ["/tmp/x"]);
            assert_eq!(page.autopilot_config().get("rules"), None);
            assert_eq!(page.gbots[0].get("instructions"), None);
            assert_eq!(page.gbots[0]["followedFrom"], "agent");
        });
    }

    #[gpui::test]
    fn reads_that_fail_do_not_hide_the_rest(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (store, host) = settings(cx);
        let cx = cx.add_empty_window();
        let page = open(&store, cx);
        let first = drawn(&page, cx);
        assert!(cx.update(|_, cx| take_unread(cx)).is_none());
        for path in [
            "/api/autopilot",
            "/api/gbots",
            "/api/agentControls",
            "/api/securityLog",
        ] {
            answer(&host, path, Err("no answer".to_string()), cx);
        }
        // Skeletons where the answers would be, and the reason under the page's title.
        assert!(waits(&page, cx));
        assert_eq!(drawn(&page, cx), first);
        assert!(cx.update(|_, cx| take_unread(cx)).is_some());
    }

    #[gpui::test]
    fn a_changed_log_found_late_moves_nothing(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (store, host) = settings(cx);
        let cx = cx.add_empty_window();
        let page = open(&store, cx);
        let first = drawn(&page, cx);
        let log = json!({ "check": { "intact": false, "entries": 3 } });
        answer(&host, "/api/securityLog", Ok(log), cx);
        assert_eq!(drawn(&page, cx), first);
        assert!(cx.update(|_, cx| take_unread(cx)).is_some());

        // Known as the page opens, it is the first card, and not said twice.
        let again = open(&store, cx);
        assert_eq!(drawn(&again, cx), first);
        assert!(cx.update(|_, cx| take_unread(cx)).is_none());
    }

    #[gpui::test]
    fn the_folder_list_waits_again_each_time_the_page_is_opened(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (store, host) = settings(cx);
        let cx = cx.add_empty_window();
        let page = open(&store, cx);
        let autopilot = json!({ "config": { "limits": {}, "allowedFolders": ["/tmp/x"] } });
        answer(&host, "/api/autopilot", Ok(autopilot), cx);
        assert!(page.read_with(cx, |page, _| page.autopilot_fresh));
        for tab in [SettingsTabId::Agents, SettingsTabId::Permissions] {
            store.update(cx, |store, cx| store.set_active_tab(tab, cx));
            cx.run_until_parked();
        }
        page.update(cx, |page, cx| {
            assert!(page.wait.off(page.autopilot_fresh, false, cx).locked());
            // The list from before is on screen, and never saved.
            assert_eq!(page.allowed_folders(), ["/tmp/x"]);
            page.save_allowed_folders(Vec::new(), cx);
            assert_eq!(page.allowed_folders(), ["/tmp/x"]);
        });
    }
}
