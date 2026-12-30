//! `ManagedToolsSection` (packages/core-ui/settings-modal/tabs/managed-tools-section.tsx (deleted 2026-10-01)) and
//! `useManagedTools` (packages/core-ui/managed-tools/use-managed-tools.ts (deleted 2026-10-01)): the Tools section of
//! the Integrations page, listing what Ghostex installs for the user from gxserver's
//! `/api/managedTools`, re-read every 1.5 s while a job runs, each finished job toasted once.
//!
//! CDXC:ManagedTools 2026-09-29 SEE-ALSO: the React twin above carries the user's decision (one
//! click installs, the Install tooltip says how); server/src/managed_tools/endpoint.rs answers.
use super::super::super::fields::action_words::{done_words, failed_words, running_words};
use super::super::super::fields::{
    ButtonVariant, ListItemStatus, Off, SizedButtonSize, SizedButtonVariant, Wait, keep_answer,
    last_answer, locked_cover, run_in_terminal_button, settings_button, settings_icon,
    settings_list_item, settings_section_unread, settings_sized_button, settings_square_button,
    skeleton, tooltip_text, unread_line, waiting_bar, waiting_name,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::saves::{JobEnd, Notice, ask_tools, job_end, job_runs};
use super::super::super::store::{SettingsStore, post_store_message, store_machine_gxserver_rpc};
use super::{IntegrationsTab, PAGE};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Task, div, px, rgb,
};
use gpui_component::h_flex;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Duration;

/// `MANAGED_TOOLS_POLL_MS`.
const POLL_INTERVAL: Duration = Duration::from_millis(1500);
/// A list reads versions and, once every six hours, the latest releases.
const TIMEOUT: Duration = Duration::from_secs(60);
/// `MANAGED_TOOL_ORDER`.
const ORDER: [&str; 9] = [
    "node",
    "uv",
    "homebrew",
    "systemTools",
    "beads",
    "gh",
    "glab",
    "geminiApi",
    "hex",
];
const SPINNER: &str = "modals/settings/loader-2.svg";
const SKY_400: u32 = 0x38bdf8;

#[derive(Default)]
pub(super) struct ManagedToolsState {
    /// The tools of the shown computer. Until this visit's own list came (`fresh`) they are what an
    /// earlier visit read, to look at only.
    pub(super) tools: Option<Vec<Value>>,
    fresh: bool,
    /// Since when this visit waits for its own list.
    wait: Wait,
    error: Option<String>,
    /// The list is being read.
    listing: bool,
    /// The tool whose "check again" read is in flight.
    checking: Option<String>,
    /// An operation whose start request has not answered yet: (tool, operation).
    starting: Option<(String, String)>,
    /// The last `finishedAt` seen per tool.
    seen_finish: HashMap<String, String>,
    /// The first read only records jobs that finished before the page opened.
    primed: bool,
    poll: Option<Task<()>>,
    confirm_uninstall: Option<String>,
    /// The Gemini API CLI explainer is open (gemini_api.rs), with the focus Escape closes it from.
    pub(super) explainer: Option<gpui::FocusHandle>,
}

/// What a row draws of a tool, for the next visit: what an install printed may hold anything, and
/// one that ran then is over.
fn to_keep(tool: &Value) -> Value {
    let mut kept = tool.clone();
    if let Some(tool) = kept.as_object_mut()
        && let Some(job) = tool.remove("job")
        && job["runInTerminal"].is_string()
        && !matches!(job["status"].as_str(), Some("queued" | "running"))
    {
        tool.insert(
            "job".into(),
            json!({ "runInTerminal": job["runInTerminal"] }),
        );
    }
    kept
}

impl ManagedToolsState {
    /// What an earlier visit read of this computer (`None`) or `machine`, until this one's list
    /// comes.
    pub(super) fn last_known(machine: Option<&str>, cx: &Context<IntegrationsTab>) -> Self {
        Self {
            tools: last_answer(PAGE, machine, "tools"),
            wait: Wait::begin(cx),
            ..Default::default()
        }
    }

    /// Whether the tools' buttons are off: what they would act on is from an earlier visit.
    fn off(&self, cx: &App) -> Off {
        self.wait.off(self.fresh, self.error.is_some(), cx)
    }

    pub(super) fn confirming_uninstall(&self, beads_on: bool) -> bool {
        self.confirm_uninstall
            .as_deref()
            .is_some_and(|tool| beads_on || tool != "beads")
    }

    /// A list has come back.
    pub(super) fn has_tools(&self) -> bool {
        self.tools.is_some()
    }
}

fn icon(tool: &str) -> &'static str {
    match tool {
        "node" => "modals/settings/brand-nodejs.svg",
        "uv" => "modals/settings/brand-python.svg",
        "homebrew" => "modals/settings/beer.svg",
        "beads" => "modals/settings/layout-kanban.svg",
        "gh" => "modals/settings/brand-github.svg",
        "glab" => "modals/settings/brand-gitlab.svg",
        "trycua" => "modals/settings/device-desktop.svg",
        "spaceo" => "modals/settings/device-laptop.svg",
        "hex" => "modals/settings/microphone.svg",
        "geminiApi" => "agent-icons/gemini.svg",
        _ => "modals/settings/tools.svg",
    }
}

/// An operation with no words of its own is an install.
fn tool_action(operation: &str) -> &str {
    match operation {
        "update" | "reinstall" | "uninstall" => operation,
        _ => "install",
    }
}

fn managed_running_words(operation: &str, name: &str) -> String {
    running_words(tool_action(operation), name)
}

pub(super) fn text<'a>(tool: &'a Value, key: &str) -> Option<&'a str> {
    tool.get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
}

pub(super) fn id(tool: &Value) -> String {
    text(tool, "id").unwrap_or_default().to_string()
}

fn label(tool: &Value) -> String {
    text(tool, "label").unwrap_or("Tool").to_string()
}

fn active_job(tool: &Value) -> Option<&Value> {
    tool.get("job")
        .filter(|job| matches!(job["status"].as_str(), Some("queued" | "running")))
}

fn can(tool: &Value, operation: &str) -> bool {
    tool["actions"]
        .as_array()
        .is_some_and(|actions| actions.iter().any(|action| action == operation))
}

fn sort(mut tools: Vec<Value>) -> Vec<Value> {
    let rank = |tool: &Value| {
        let id = id(tool);
        ORDER
            .iter()
            .position(|known| *known == id)
            .unwrap_or(ORDER.len())
    };
    tools.sort_by_key(rank);
    tools
}

/// `managedToolInstallTooltip`.
fn install_tooltip(tool: &Value) -> String {
    let plan = text(tool, "installPlan").unwrap_or_default().to_string();
    if tool["needsPassword"] == true && !plan.to_lowercase().contains("password") {
        format!(
            "{} {}",
            ghostex_i18n::tr(&plan),
            ghostex_i18n::tr("Asks for your password.")
        )
    } else {
        plan
    }
}

/// `uninstallDetail`.
fn uninstall_detail(tool: &Value) -> String {
    match id(tool).as_str() {
        "node" => {
            "Agent CLIs installed with Ghostex's Node.js stop working until it's installed again."
                .into()
        }
        "uv" => "Tools uv installed, such as Claude Swap, keep working.".into(),
        _ => ghostex_i18n::tr_args(
            "Removes Ghostex's copy of {name}.",
            &[("name", &label(tool))],
        ),
    }
}

/// `rowDetail`.
fn row_detail(tool: &Value) -> String {
    let name = label(tool);
    let description = ghostex_i18n::tr_sent(text(tool, "description").unwrap_or_default());
    if let Some(job) = active_job(tool) {
        if job["status"] == "queued" {
            return "Waiting for another install to finish…".into();
        }
        let running = managed_running_words(job["operation"].as_str().unwrap_or_default(), &name);
        let progress = job["output"].as_str().and_then(|output| {
            output
                .lines()
                .map(str::trim)
                .filter(|line| {
                    !line.is_empty()
                        && !(line.ends_with('%')
                            && line[..line.len() - 1].chars().all(|c| c.is_ascii_digit()))
                })
                .next_back()
        });
        return match progress {
            Some(progress) => format!("{running} {progress}"),
            None => running,
        };
    }
    if let Some(reason) = text(tool, "notAnswering") {
        return ghostex_i18n::tr_args(
            "{name} isn't answering. {reason}",
            &[("name", &name), ("reason", &ghostex_i18n::tr_sent(reason))],
        );
    }
    if tool["installed"] != true {
        return match text(tool, "detail") {
            Some(detail) => format!("{description} {}", ghostex_i18n::tr_sent(detail)),
            None => description,
        };
    }
    if id(tool) == "systemTools"
        && let Some(detail) = text(tool, "detail")
    {
        return ghostex_i18n::tr_sent(detail);
    }
    // An installed Fast Computer Use or SpaceO still waiting for its macOS grants.
    if let Some(note) = text(tool, "permissionNote") {
        return match text(tool, "version") {
            Some(version) => format!(
                "{} {}",
                ghostex_i18n::tr_args("Version {version}.", &[("version", version)]),
                ghostex_i18n::tr_sent(note)
            ),
            None => ghostex_i18n::tr_sent(note),
        };
    }
    let by_ghostex = text(tool, "source") == Some("ghostex");
    match text(tool, "version") {
        Some(version) => format!(
            "{description} {}",
            if by_ghostex {
                ghostex_i18n::tr_args(
                    "Version {version} · installed by Ghostex.",
                    &[("version", version)],
                )
            } else {
                ghostex_i18n::tr_args(
                    "Version {version} · installed by you.",
                    &[("version", version)],
                )
            }
        ),
        None => format!(
            "{description} {}",
            ghostex_i18n::tr(if by_ghostex {
                "Installed by Ghostex."
            } else {
                "Installed by you."
            })
        ),
    }
}

/// The row of a tool that is still to come; `known` is its name and its icon where the page has them.
fn tool_to_come(
    p: &SettingsPalette,
    index: usize,
    known: Option<(String, &'static str)>,
    cx: &mut Context<IntegrationsTab>,
) -> AnyElement {
    let (icon, name) = match known {
        Some((name, icon)) => (
            settings_icon(icon, 17.0, p.muted).into_any_element(),
            div().child(name).into_any_element(),
        ),
        None => (
            skeleton(p, div().size(px(20.0))).into_any_element(),
            waiting_name(p, index, 18.9).into_any_element(),
        ),
    };
    let install = settings_button(
        p,
        ("tool-to-come-install", index),
        "Install",
        Some("modals/settings/download.svg"),
        ButtonVariant::Outline,
        true,
        None,
        |_: &mut IntegrationsTab, _, _| {},
        cx,
    );
    settings_list_item(
        p,
        Some(ListItemStatus::Neutral),
        Some(icon),
        name,
        Some(waiting_bar(p, 280.0, 18.2).into_any_element()),
        Some(skeleton(p, install).into_any_element()),
    )
}

/// The `tools` with a row in the Tools section.
fn listed<'a>(
    store: &SettingsStore,
    tools: impl Iterator<Item = &'a Value>,
) -> impl Iterator<Item = &'a Value> {
    let beads_on =
        store.built_in_extension_on(ghostex_settings_catalog::built_in_extensions::BEADS);
    tools.filter(move |tool| {
        let tool_id = id(tool);
        tool["supported"] == true
            && !matches!(tool_id.as_str(), "powershell" | "trycua" | "spaceo")
            && (beads_on || tool_id != "beads")
    })
}

/// What this computer's `/api/managedTools` list says about the Tools section, for
/// `remember_rows`: nothing when it has no list.
pub(crate) fn tool_rows_of(store: &SettingsStore, answer: &Value) -> Vec<(&'static str, usize)> {
    let Some(tools) = answer["tools"].as_array() else {
        return Vec::new();
    };
    super::still::tools_to_remember(listed(store, tools.iter()).count())
}

impl IntegrationsTab {
    pub(super) fn managed_connected(&self, cx: &gpui::App) -> bool {
        self.store.read(cx).request().gxserver_rpc_available
    }

    fn managed_toast(&self, level: &str, title: &str, description: &str, cx: &mut gpui::App) {
        self.store
            .update(cx, |store, cx| store.toast(level, title, description, cx));
    }

    /// `load()`: the whole list (also the poll).
    pub(super) fn load_managed_tools(&mut self, cx: &mut Context<Self>) {
        if !self.managed_connected(cx) {
            return;
        }
        self.managed.listing = true;
        let this = cx.weak_entity();
        let machine = self.shown_machine.clone();
        store_machine_gxserver_rpc(
            &self.store.clone(),
            machine.clone().as_deref(),
            "/api/managedTools",
            // A remote machine's list adds Fast Computer Use and SpaceO (remote_machine.rs).
            json!({ "action": "list", "includeDesktopControl": machine.is_some() }),
            TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| match result {
                    _ if page.shown_machine != machine => {}
                    Ok(state) => {
                        page.managed.listing = false;
                        page.managed.error = None;
                        let tools = state["tools"].as_array().cloned().unwrap_or_default();
                        page.apply_managed_tools(tools, cx);
                    }
                    Err(error) => {
                        page.managed.listing = false;
                        page.managed.error = Some(if error.trim().is_empty() {
                            "Could not read the tools.".into()
                        } else {
                            error
                        });
                        cx.notify();
                    }
                });
            },
            cx,
        );
    }

    /// `announce(next)`: toasts each job that finished since the last read.
    fn announce_managed_tools(&mut self, next: &[Value], cx: &mut Context<Self>) {
        for tool in next {
            let Some(job) = tool.get("job") else {
                continue;
            };
            let Some(finished_at) = job["finishedAt"].as_str().filter(|at| !at.is_empty()) else {
                continue;
            };
            let key = id(tool);
            if self.managed.seen_finish.get(&key).map(String::as_str) == Some(finished_at) {
                continue;
            }
            self.managed
                .seen_finish
                .insert(key, finished_at.to_string());
            if !self.managed.primed {
                continue;
            }
            let name = label(tool);
            let operation = job["operation"].as_str().unwrap_or_default();
            match job["status"].as_str() {
                Some("succeeded") => {
                    let description = if operation == "uninstall" {
                        ghostex_i18n::tr_args(
                            "Ghostex removed its copy of {name}.",
                            &[("name", &name)],
                        )
                    } else if let Some(note) = text(tool, "permissionNote") {
                        note.to_string()
                    } else if let Some(version) = text(tool, "version") {
                        ghostex_i18n::tr_args(
                            "Version {version} is installed.",
                            &[("version", &version)],
                        )
                    } else {
                        ghostex_i18n::tr_args("{name} is ready.", &[("name", &name)])
                    };
                    self.managed_toast(
                        "success",
                        &done_words(tool_action(operation), &name),
                        &description,
                        cx,
                    );
                }
                Some("failed") => self.managed_toast(
                    "error",
                    &failed_words(tool_action(operation), &name),
                    text(job, "error").unwrap_or("The install did not finish."),
                    cx,
                ),
                _ => {}
            }
        }
        self.managed.primed = true;
    }

    fn apply_managed_tools(&mut self, next: Vec<Value>, cx: &mut Context<Self>) {
        self.announce_managed_tools(&next, cx);
        self.managed.tools = Some(sort(next));
        self.managed.fresh = true;
        self.keep_managed_tools();
        let rows = self.listed_tools(cx).len();
        self.remember_tools(rows, cx);
        self.sync_managed_poll(cx);
        cx.notify();
    }

    fn merge_managed_tool(&mut self, tool: Value, cx: &mut Context<Self>) {
        self.announce_managed_tools(std::slice::from_ref(&tool), cx);
        let key = id(&tool);
        let mut tools = self.managed.tools.take().unwrap_or_default();
        tools.retain(|existing| id(existing) != key);
        tools.push(tool);
        self.managed.tools = Some(sort(tools));
        self.keep_managed_tools();
        self.sync_managed_poll(cx);
        cx.notify();
    }

    /// Keeps the shown computer's tools for the next visit.
    fn keep_managed_tools(&self) {
        let tools = self.managed.tools.iter().flatten();
        let tools: Vec<Value> = tools.map(to_keep).collect();
        keep_answer(PAGE, self.shown_machine.as_deref(), "tools", tools);
    }

    /// Polls while any job is queued or running.
    fn sync_managed_poll(&mut self, cx: &mut Context<Self>) {
        let busy = self
            .managed
            .tools
            .iter()
            .flatten()
            .any(|tool| active_job(tool).is_some());
        if !busy {
            self.managed.poll = None;
            return;
        }
        if self.managed.poll.is_some() {
            return;
        }
        self.managed.poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_INTERVAL).await;
                if this
                    .update(cx, |page, cx| page.load_managed_tools(cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    /// `start(tool, operation)`.
    fn start_managed_tool(
        &mut self,
        tool: String,
        operation: &'static str,
        cx: &mut Context<Self>,
    ) {
        if !self.managed_connected(cx) {
            return;
        }
        self.managed.starting = Some((tool.clone(), operation.to_string()));
        cx.notify();
        let machine = self.shown_machine.clone();
        let mut tools = self.managed.tools.iter().flatten();
        let name = tools
            .find(|existing| id(existing) == tool)
            .map(label)
            .unwrap_or_else(|| tool.clone());
        let failed = failed_words(tool_action(operation), &name);
        let notice = Notice::new(&self.store, machine.as_deref(), cx)
            .titled(failed.clone())
            .when_the_page_cannot();
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let start = json!({ "action": "start", "tool": tool, "operation": operation });
            let answer = ask_tools(&store, machine.as_deref(), start, cx).await;
            let running = answer
                .as_ref()
                .ok()
                .filter(|state| job_runs(state))
                .cloned();
            let failure = answer.as_ref().err().cloned();
            let on_page = this.update(cx, |page, cx| {
                if page.shown_machine != machine {
                    return false;
                }
                page.managed.starting = None;
                match answer {
                    Ok(state) => page.merge_managed_tool(state, cx),
                    Err(error) => {
                        let error = match error.as_str() {
                            "" => "The install could not start.",
                            error => error,
                        };
                        page.managed_toast("error", &failed, error, cx);
                        cx.notify();
                    }
                }
                true
            });
            if let Some(error) = failure {
                cx.update(|cx| notice.say_unless_seen(on_page.unwrap_or(false), &error, cx));
                return;
            }
            // The page follows it too, while it shows this computer (`sync_managed_poll`).
            let Some(state) = running else {
                return;
            };
            match job_end(&store, machine.as_deref(), &tool, state, cx).await {
                JobEnd::Worked => {}
                JobEnd::Failed(error) => {
                    let on_page = this.update(cx, |page, _| page.shown_machine == machine);
                    cx.update(|cx| notice.say_unless_seen(on_page.unwrap_or(false), &error, cx));
                }
                JobEnd::Unknown(error) => cx.update(|cx| notice.say_unknown(&name, &error, cx)),
            }
        })
        .detach();
    }

    /// `checkAgain(tool)`: a fresh read and its toast.
    fn check_managed_tool(&mut self, tool: String, cx: &mut Context<Self>) {
        if !self.managed_connected(cx) {
            return;
        }
        self.managed.checking = Some(tool.clone());
        cx.notify();
        let this = cx.weak_entity();
        let machine = self.shown_machine.clone();
        store_machine_gxserver_rpc(
            &self.store.clone(),
            machine.clone().as_deref(),
            "/api/managedTools",
            json!({ "action": "read", "tool": tool, "fresh": true }),
            TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if page.shown_machine != machine {
                        return;
                    }
                    page.managed.checking = None;
                    match result {
                        Ok(state) => {
                            let name = label(&state);
                            let version = text(&state, "version").unwrap_or_default().to_string();
                            match state["updateAvailable"].as_bool() {
                                _ if text(&state, "notAnswering").is_some() => page.managed_toast(
                                    "warning",
                                    &ghostex_i18n::tr_args(
                                        "{name} isn't answering",
                                        &[("name", &name)],
                                    ),
                                    text(&state, "notAnswering").unwrap_or_default(),
                                    cx,
                                ),
                                Some(true) => page.managed_toast(
                                    "info",
                                    &ghostex_i18n::tr_args(
                                        "{name} update available",
                                        &[("name", &name)],
                                    ),
                                    &ghostex_i18n::tr_args(
                                        "Version {latest} is available; {version} is installed.",
                                        &[
                                            (
                                                "latest",
                                                &text(&state, "latestVersion").unwrap_or_default(),
                                            ),
                                            ("version", &version),
                                        ],
                                    ),
                                    cx,
                                ),
                                Some(false) => page.managed_toast(
                                    "success",
                                    &ghostex_i18n::tr_args(
                                        "{name} is up to date",
                                        &[("name", &name)],
                                    ),
                                    &ghostex_i18n::tr_args(
                                        "Version {version} is the latest release.",
                                        &[("version", &version)],
                                    ),
                                    cx,
                                ),
                                None => page.managed_toast(
                                    "warning",
                                    &ghostex_i18n::tr_args(
                                        "Couldn't check for {name} updates",
                                        &[("name", &name)],
                                    ),
                                    text(&state, "checkError").unwrap_or("Try again in a moment."),
                                    cx,
                                ),
                            }
                            page.merge_managed_tool(state, cx);
                        }
                        Err(error) => {
                            page.managed_toast(
                                "error",
                                "Update check failed",
                                if error.is_empty() {
                                    "Try again in a moment."
                                } else {
                                    &error
                                },
                                cx,
                            );
                            cx.notify();
                        }
                    }
                });
            },
            cx,
        );
    }

    /// `onRunTerminalCommand`: the desktop reads the tool's `terminalCommand` from gxserver itself.
    fn run_managed_tool_in_terminal(&mut self, tool: String, cx: &mut Context<Self>) {
        post_store_message(
            &self.store,
            json!({ "type": "runManagedToolTerminalCommand", "toolId": tool }),
            cx,
        );
    }

    /// `ManagedToolsSection`.
    /// CDXC:ManagedTools 2026-09-29 DECISION:
    /// User: "when they click on something, we help them install it on windows/macos/linux automatically (show a button with a tooltip explaining how we'll install) but 1 click installs it for them as much as possible". Settings > Integrations > Tools lists what Ghostex can install for the user: Install carries the server's plan as its tooltip, and an installed tool gets the Update (or check again), Reinstall and Uninstall icon buttons of the Trycua row, each only when gxserver offers it. Tools the user installed themselves are shown as theirs without buttons.
    pub(super) fn managed_tools_section(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.managed_connected(cx) {
            return None;
        }
        let refresh = settings_button(
            p,
            "integrations-tools-refresh",
            "Refresh",
            Some("modals/settings/refresh.svg"),
            ButtonVariant::Ghost,
            false,
            None,
            |page: &mut Self, _window, cx| page.load_managed_tools(cx),
            cx,
        );
        let mut rows: Vec<AnyElement> = Vec::new();
        if self.managed.has_tools() {
            for tool in self.listed_tools(cx) {
                rows.push(self.managed_tool_row(p, &tool, cx));
                if self.managed.confirm_uninstall == Some(id(&tool)) && active_job(&tool).is_none()
                {
                    rows.push(self.managed_uninstall_confirmation(p, &tool, cx));
                }
            }
        } else {
            for index in 0..self.tools_to_come(cx) {
                rows.push(tool_to_come(p, index, None, cx));
            }
        }
        let unread = self.tools_unread_line(p, cx);
        settings_section_unread(
            p,
            "Tools",
            Some("Ghostex installs these when something you set up needs them. Your own copies are used when you have them.".into()),
            unread,
            Some(refresh),
            rows,
        )
        .map(IntoElement::into_any_element)
    }

    /// The tools with a row in this section. PowerShell 7 has its own in General > Terminal; a
    /// remote machine's Fast Computer Use and SpaceO have theirs in their own sections.
    fn listed_tools(&self, cx: &gpui::App) -> Vec<Value> {
        let tools = self.managed.tools.iter().flatten();
        listed(self.store.read(cx), tools).cloned().collect()
    }

    /// Why the tools couldn't be read.
    pub(super) fn tools_unread_line(
        &self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let error = self.managed.error.clone()?;
        Some(unread_line(
            p,
            "integrations-tools-unread",
            &error,
            self.managed.listing,
            |page: &mut Self, _window, cx| page.load_managed_tools(cx),
            cx,
        ))
    }

    /// The rows of the managed tools `ids` names, in that order, with an unsupported one saying why
    /// (a remote machine's Fast Computer Use and SpaceO, in their own sections).
    pub(super) fn managed_rows_for(
        &mut self,
        p: &SettingsPalette,
        ids: &[&str],
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(tools) = self.managed.tools.clone() else {
            return (ids.iter().enumerate())
                .map(|(index, wanted)| {
                    let name = match *wanted {
                        "spaceo" => super::spaceo::spaceo_name(),
                        _ => super::trycua_name(),
                    };
                    tool_to_come(p, index, Some((name, icon(wanted))), cx)
                })
                .collect();
        };
        let mut rows = Vec::new();
        for wanted in ids {
            let Some(tool) = tools.iter().find(|tool| id(tool) == *wanted) else {
                continue;
            };
            if tool["supported"] != true {
                rows.push(settings_list_item(
                    p,
                    Some(ListItemStatus::Neutral),
                    Some(settings_icon(icon(wanted), 17.0, p.muted).into_any_element()),
                    label(tool),
                    Some(
                        div()
                            .child(
                                text(tool, "unsupportedReason")
                                    .unwrap_or("Not available on this machine.")
                                    .to_string(),
                            )
                            .into_any_element(),
                    ),
                    None,
                ));
                continue;
            }
            rows.push(self.managed_tool_row(p, tool, cx));
            if self.managed.confirm_uninstall.as_deref() == Some(*wanted)
                && active_job(tool).is_none()
            {
                rows.push(self.managed_uninstall_confirmation(p, tool, cx));
            }
        }
        rows
    }

    fn managed_uninstall_confirmation(
        &mut self,
        p: &SettingsPalette,
        tool: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = id(tool);
        let cancel = settings_sized_button(
            p,
            SharedString::from(format!("tool-{key}-uninstall-cancel")),
            "Cancel",
            None,
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            false,
            None,
            |page: &mut Self, _window, cx| {
                page.managed.confirm_uninstall = None;
                cx.notify();
            },
            cx,
        );
        let confirm_key = key.clone();
        let confirm = settings_sized_button(
            p,
            SharedString::from(format!("tool-{key}-uninstall-confirm")),
            "Uninstall",
            None,
            None,
            SizedButtonVariant::Destructive,
            SizedButtonSize::Sm,
            false,
            None,
            move |page: &mut Self, _window, cx| {
                page.managed.confirm_uninstall = None;
                page.start_managed_tool(confirm_key.clone(), "uninstall", cx);
            },
            cx,
        );
        settings_list_item(
            p,
            Some(ListItemStatus::Warning),
            None,
            super::super::machine_picker::question_naming(
                &ghostex_i18n::tr_args("Uninstall {name}?", &[("name", &label(tool))]),
                "from",
                super::super::machine_picker::changed_computer(self.store.read(cx)).as_deref(),
            ),
            Some(
                div()
                    .whitespace_normal()
                    .child(uninstall_detail(tool))
                    .into_any_element(),
            ),
            Some(
                h_flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(cancel)
                    .child(confirm)
                    .into_any_element(),
            ),
        )
    }

    /// `ManagedToolRow`.
    fn managed_tool_row(
        &mut self,
        p: &SettingsPalette,
        tool: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = id(tool);
        let name = label(tool);
        let installed = tool["installed"] == true;
        let running: Option<String> = active_job(tool)
            .and_then(|job| job["operation"].as_str().map(str::to_string))
            .or_else(|| {
                self.managed
                    .starting
                    .as_ref()
                    .filter(|(starting, _)| *starting == key)
                    .map(|(_, operation)| operation.clone())
            });
        let busy = running.is_some();
        let held = self.managed.off(cx);
        let checking = self.managed.checking.as_deref() == Some(key.as_str());
        let busy_reason: SharedString = match &running {
            Some(operation) => managed_running_words(operation, &name).into(),
            None => {
                ghostex_i18n::tr_args("{name} isn't available here.", &[("name", &name)]).into()
            }
        };
        let version = text(tool, "version").map(str::to_string);
        let installed_suffix = version
            .as_deref()
            .map(|version| {
                format!(
                    " {}",
                    ghostex_i18n::tr_args("(installed v{version})", &[("version", &version)])
                )
            })
            .unwrap_or_default();
        // GitHub #336: a tool whose check didn't answer in time gets a Retry and nothing else.
        let not_answering = !busy && text(tool, "notAnswering").is_some();
        let status = if not_answering
            || tool["updateAvailable"] == true
            || (installed && text(tool, "permissionNote").is_some())
        {
            ListItemStatus::Warning
        } else if installed {
            ListItemStatus::Success
        } else {
            ListItemStatus::Neutral
        };

        let mut controls: Vec<AnyElement> = Vec::new();
        if not_answering {
            let click_key = key.clone();
            controls.push(settings_button(
                p,
                SharedString::from(format!("tool-{key}-retry")),
                if checking { "Checking…" } else { "Retry" },
                Some(if checking {
                    SPINNER
                } else {
                    "modals/settings/refresh.svg"
                }),
                ButtonVariant::Outline,
                held.or(checking),
                checking.then(|| {
                    ghostex_i18n::tr_args("Checking {name} again…", &[("name", &name)]).into()
                }),
                move |page: &mut Self, _window, cx| {
                    page.check_managed_tool(click_key.clone(), cx);
                },
                cx,
            ));
        } else if !installed {
            let terminal = text(tool, "terminalCommand").map(str::to_string);
            // A terminal install opens a terminal on this computer, so a remote machine's waits for one there.
            let remote_terminal = terminal.is_some() && self.shown_machine.is_some();
            let disabled = busy || remote_terminal || (terminal.is_none() && !can(tool, "install"));
            let reason: SharedString = if busy {
                busy_reason.clone()
            } else if remote_terminal {
                ghostex_i18n::tr_args(
                    "Install {name} from a terminal on that machine.",
                    &[("name", &name)],
                )
                .into()
            } else {
                text(tool, "unavailableReason")
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        ghostex_i18n::tr_args("{name} can't be installed here.", &[("name", &name)])
                    })
                    .into()
            };
            let installing = running.as_deref() == Some("install");
            let click_key = key.clone();
            let via_terminal = terminal.is_some();
            let button = settings_button(
                p,
                SharedString::from(format!("tool-{key}-install")),
                if installing {
                    "Installing…"
                } else {
                    "Install"
                },
                Some(if installing {
                    SPINNER
                } else if via_terminal {
                    "modals/settings/terminal-2.svg"
                } else {
                    "modals/settings/download.svg"
                }),
                ButtonVariant::Outline,
                held.or(disabled),
                disabled.then_some(reason),
                move |page: &mut Self, _window, cx| {
                    if via_terminal {
                        page.run_managed_tool_in_terminal(click_key.clone(), cx);
                    } else {
                        page.start_managed_tool(click_key.clone(), "install", cx);
                    }
                },
                cx,
            );
            // `AppTooltip content={plan}` around the enabled button; a disabled one shows its reason.
            controls.push(if disabled {
                button
            } else {
                div()
                    .id(ElementId::Name(format!("tool-{key}-install-tip").into()))
                    .tooltip(tooltip_text(install_tooltip(tool)))
                    .child(button)
                    .into_any_element()
            });
        } else {
            if can(tool, "update") {
                let (icon_path, color, tooltip, is_update) = match tool["updateAvailable"].as_bool()
                {
                    Some(true) => (
                        "modals/settings/circle-arrow-up.svg",
                        Some(rgb(SKY_400)),
                        match text(tool, "latestVersion") {
                            Some(latest) => {
                                format!(
                                    "{}{installed_suffix}",
                                    ghostex_i18n::tr_args(
                                        "Update {name} to v{version}",
                                        &[("name", &name), ("version", latest)]
                                    )
                                )
                            }
                            None => format!(
                                "{}{installed_suffix}",
                                ghostex_i18n::tr_args("Update {name}", &[("name", &name)])
                            ),
                        },
                        true,
                    ),
                    Some(false) => (
                        "modals/settings/circle-check.svg",
                        Some(p.muted),
                        match version.as_deref() {
                            Some(version) => ghostex_i18n::tr_args(
                                "{name} v{version} is up to date. Click to check again.",
                                &[("name", &name), ("version", version)],
                            ),
                            None => ghostex_i18n::tr_args(
                                "{name} is up to date. Click to check again.",
                                &[("name", &name)],
                            ),
                        },
                        false,
                    ),
                    None => (
                        "modals/settings/cloud-search.svg",
                        None,
                        match text(tool, "checkError") {
                            Some(error) => ghostex_i18n::tr_args(
                                "Couldn't check for {name} updates: {error} Click to try again.",
                                &[("name", &name), ("error", error)],
                            ),
                            None => format!(
                                "{}{installed_suffix}",
                                ghostex_i18n::tr_args(
                                    "Check for {name} updates",
                                    &[("name", &name)]
                                )
                            ),
                        },
                        false,
                    ),
                };
                let click_key = key.clone();
                controls.push(settings_square_button(
                    p,
                    SharedString::from(format!("tool-{key}-update")),
                    if running.as_deref() == Some("update") || checking {
                        SPINNER
                    } else {
                        icon_path
                    },
                    color,
                    SizedButtonVariant::Ghost,
                    32.0,
                    Some(tooltip.into()),
                    held.or(busy || checking),
                    (busy || checking).then(|| {
                        if checking {
                            ghostex_i18n::tr_args(
                                "Checking for {name} updates…",
                                &[("name", &name)],
                            )
                            .into()
                        } else {
                            busy_reason.clone()
                        }
                    }),
                    move |page: &mut Self, _window, cx| {
                        if is_update {
                            page.start_managed_tool(click_key.clone(), "update", cx);
                        } else {
                            page.check_managed_tool(click_key.clone(), cx);
                        }
                    },
                    cx,
                ));
            }
            if can(tool, "reinstall") {
                let click_key = key.clone();
                controls.push(settings_square_button(
                    p,
                    SharedString::from(format!("tool-{key}-reinstall")),
                    if running.as_deref() == Some("reinstall") {
                        SPINNER
                    } else {
                        "modals/settings/refresh.svg"
                    },
                    None,
                    SizedButtonVariant::Ghost,
                    32.0,
                    Some(
                        format!(
                            "{}{installed_suffix}",
                            ghostex_i18n::tr_args(
                                "Reinstall the latest {name}",
                                &[("name", &name)]
                            )
                        )
                        .into(),
                    ),
                    held.or(busy),
                    busy.then(|| busy_reason.clone()),
                    move |page: &mut Self, _window, cx| {
                        page.start_managed_tool(click_key.clone(), "reinstall", cx);
                    },
                    cx,
                ));
            }
            if can(tool, "uninstall") {
                let click_key = key.clone();
                controls.push(settings_square_button(
                    p,
                    SharedString::from(format!("tool-{key}-uninstall")),
                    if running.as_deref() == Some("uninstall") {
                        SPINNER
                    } else {
                        "modals/settings/trash.svg"
                    },
                    None,
                    SizedButtonVariant::Ghost,
                    32.0,
                    Some(ghostex_i18n::tr_args("Uninstall {name}", &[("name", &name)]).into()),
                    held.or(busy),
                    busy.then_some(busy_reason),
                    move |page: &mut Self, _window, cx| {
                        page.managed.confirm_uninstall = if page
                            .managed
                            .confirm_uninstall
                            .as_deref()
                            == Some(click_key.as_str())
                        {
                            None
                        } else {
                            Some(click_key.clone())
                        };
                        cx.notify();
                    },
                    cx,
                ));
            }
        }
        // Run in terminal beside a failed install, when that computer's gxserver offers it
        // (server/src/shown_commands/installs.rs).
        if !busy
            && let Some(command_id) = tool["job"]
                .get("runInTerminal")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
        {
            let run = run_in_terminal_button(
                p,
                SharedString::from(format!("tool-{key}-run-in-terminal")),
                &self.store,
                command_id.to_string(),
                self.shown_machine.clone(),
                cx,
            );
            controls.push(
                div()
                    .flex_shrink_0()
                    .child(run)
                    .when(held.dimmed(), |run| run.opacity(0.5))
                    .when(held.locked(), |run| run.relative().child(locked_cover()))
                    .into_any_element(),
            );
        }
        let explained = key == super::gemini_api::TOOL;
        let group = SharedString::from(format!("tool-{key}-row"));
        let title = if explained {
            h_flex()
                .items_center()
                .gap(px(6.0))
                .child(name.clone())
                .child(self.gemini_api_info_button(p, &group, cx))
                .into_any_element()
        } else {
            div().child(name.clone()).into_any_element()
        };
        let row = settings_list_item(
            p,
            Some(status),
            Some(settings_icon(icon(&key), 17.0, p.muted).into_any_element()),
            title,
            Some(div().child(row_detail(tool)).into_any_element()),
            (!controls.is_empty()).then(|| {
                h_flex()
                    .items_center()
                    .gap(px(8.0))
                    .children(controls)
                    .into_any_element()
            }),
        );
        if explained {
            div()
                .id(ElementId::Name(group.clone()))
                .group(group)
                .w_full()
                .child(row)
                .into_any_element()
        } else {
            row.into_any_element()
        }
    }
}

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod tests {
    use super::super::super::super::model::SettingsTabId;
    use super::super::super::super::store::SettingsStore;
    use super::super::super::sync::tests::{Host, settings};
    use super::*;
    use gpui::{AppContext as _, Entity, TestAppContext};
    use std::cell::RefCell;
    use std::rc::Rc;

    fn open(store: &Entity<SettingsStore>, cx: &mut TestAppContext) -> Entity<IntegrationsTab> {
        let store = store.clone();
        let page = cx
            .update(|cx| cx.new(|cx| IntegrationsTab::new(store, SettingsTabId::Integrations, cx)));
        cx.run_until_parked();
        page
    }

    /// Answers the oldest open question about the tools.
    fn answer(host: &Rc<RefCell<Host>>, result: Result<Value, String>, cx: &mut TestAppContext) {
        let at = (host.borrow().asked.iter()).position(|(path, _)| path == "/api/managedTools");
        let (_, reply) = (host.borrow_mut().asked).remove(at.expect("the tools were asked for"));
        cx.update(|cx| reply(result, cx));
        cx.run_until_parked();
    }

    fn off(page: &Entity<IntegrationsTab>, cx: &mut TestAppContext) -> Off {
        page.read_with(cx, |page, cx| page.managed.off(cx))
    }

    #[gpui::test]
    fn the_tools_stand_the_next_time_but_wait_for_their_own_answer(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        let page = open(&store, cx);
        assert!(!page.read_with(cx, |page, _| page.managed.has_tools()));
        let tools = json!({ "tools": [
            { "id": "uv", "supported": true, "job": { "status": "failed", "output": "s3cret", "error": "s3cret", "runInTerminal": "toolInstall:uv" } },
            { "id": "node", "supported": true, "job": { "status": "running", "output": "s3cret" } },
        ] });
        answer(&host, Ok(tools.clone()), cx);
        assert_eq!(off(&page, cx), Off::No);
        drop(page);

        host.borrow_mut().asked.clear();
        let again = open(&store, cx);
        again.read_with(cx, |page, cx| {
            let known = page.listed_tools(cx);
            assert_eq!(known.iter().map(id).collect::<Vec<_>>(), ["node", "uv"]);
            assert!(!known.iter().any(|tool| tool.to_string().contains("s3cret")));
            assert!(known.iter().all(|tool| active_job(tool).is_none()));
            assert_eq!(known[1]["job"]["runInTerminal"], "toolInstall:uv");
        });
        assert_eq!(off(&again, cx), Off::Waits);
        // A read that fails leaves them there, off.
        answer(&host, Err("no answer".to_string()), cx);
        assert!(again.read_with(cx, |page, _| page.managed.has_tools()));
        assert_eq!(off(&again, cx), Off::Yes);

        again.update(cx, |page, cx| page.load_managed_tools(cx));
        answer(&host, Ok(tools), cx);
        assert_eq!(off(&again, cx), Off::No);
    }

    #[gpui::test]
    fn another_computers_tools_are_its_own(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        let page = open(&store, cx);
        answer(&host, Ok(json!({ "tools": [{ "id": "uv" }] })), cx);
        page.update(cx, |_, cx| {
            assert!(ManagedToolsState::last_known(None, cx).has_tools());
            assert!(!ManagedToolsState::last_known(Some("other"), cx).has_tools());
        });
    }
}
