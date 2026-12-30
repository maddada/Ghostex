//! The Integrations page (packages/core-ui/settings-modal/tabs/integrations.tsx (deleted 2026-10-01) and
//! integration-skills.tsx (deleted 2026-10-01)): the Ghostex CLI, the bundled agent skills, one section per
//! computer or browser tool with its install and skills (tool_sections.rs), the
//! Tools and App Shots. Every action posts the message the React page posted
//! (`installGhostexCli`, `install*Skill`, `*CuaDriver`, `uninstallBundledAgentSkill(s)`, ...) and
//! the app answers each with a fresh `ghostexCliStatus`, which ends the page's checking state.
//! With a remote machine picked at the top (machine_picker.rs) the page shows that machine's
//! integrations instead (integrations/remote_machine.rs).
use super::super::super::native_modal_kit::*;
use super::super::catalog::settings_catalog;
use super::super::fields::toggle_from_row;
use super::super::fields::{
    ButtonVariant, FieldStates, ListItemStatus, Off, RowCardTone, SettingsPage, Wait, keep_answer,
    last_answer, local_tool_install_id, row_card, row_card_dismiss, row_card_folded,
    row_card_reopen, row_issue_icon, run_in_terminal_button, say_unread, settings_button,
    settings_icon, settings_section, settings_section_unread, skeleton, switch_control,
    tooltip_text, unread_line, waiting_bar, waiting_card, waiting_name, with_row_card,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::palette::SettingsPalette;
use super::super::rail::{rail_pages, render_no_matches};
use super::super::search::TabSearch;
use super::super::store::{
    SettingsStore, SettingsStoreEvent, post_store_message, store_copy_to_clipboard,
};
use super::agents::model::agents_from_hud;
use super::{machine_picker, windows_link_notice};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyView, App, AppContext as _, ClickEvent, Context, ElementId, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Rgba, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, Window, div, px, rgb,
};
use gpui::{Bounds, Pixels};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

mod gemini_api;
mod mac_permissions_line;
mod open_code_browse;
mod remote_machine;
mod skill_agents;
mod spaceo;
mod still;
mod tool_sections;
mod tools;
mod trycua_info;
mod updates;

use still::controls_to_come;
pub(crate) use still::{SKILL_AGENTS, TOOLS, skill_rows_of};
pub(crate) use tools::tool_rows_of;

const SKILLS_MODULE: &str = super::super::catalog::module::AGENT_SKILLS;

const ICON_TERMINAL: &str = "modals/settings/terminal-2.svg";
const ICON_DOWNLOAD: &str = "modals/settings/download.svg";
const ICON_REFRESH: &str = "modals/settings/refresh.svg";
const ICON_DEVICE_DESKTOP: &str = "modals/settings/device-desktop.svg";
const ICON_DEVICE_LAPTOP: &str = "modals/settings/device-laptop.svg";
const ICON_SETTINGS: &str = "modals/settings/settings.svg";
const ICON_TRASH: &str = "modals/settings/trash.svg";
const ICON_COPY: &str = "modals/settings/copy.svg";
const ICON_CIRCLE_CHECK: &str = "modals/settings/circle-check.svg";
const ICON_CIRCLE_CHECK_FILLED: &str = "modals/settings/circle-check-filled.svg";
const ICON_CIRCLE_ARROW_UP: &str = "modals/settings/circle-arrow-up.svg";
const ICON_CLOUD_SEARCH: &str = "modals/settings/cloud-search.svg";
const ICON_INFO_CIRCLE: &str = "modals/settings/info-circle.svg";
const ICON_LOADER: &str = "modals/settings/loader-2.svg";

/// `copied` stays on for 1.2s after a copy, as the React copy buttons did.
const COPIED_FEEDBACK: Duration = Duration::from_millis(1200);

/// `BUNDLED_AGENT_SKILL_ICONS`.
fn skill_icon(skill_id: &str) -> &'static str {
    match skill_id {
        "browserUse" | "embeddedBrowserUse" => "modals/settings/browser.svg",
        "cli" => ICON_TERMINAL,
        "computerUse" => ICON_DEVICE_DESKTOP,
        "spaceo" => ICON_DEVICE_LAPTOP,
        "agentsOrchestration" => "modals/settings/sitemap.svg",
        "generateTitle" => "modals/settings/pencil.svg",
        "help" => "modals/settings/help-circle.svg",
        "manageBeads" => "modals/settings/layout-kanban.svg",
        "moveCodexSession" => "modals/settings/git-pull-request.svg",
        "visuals" => "modals/settings/chart-bar.svg",
        "secrets" => "modals/settings/key.svg",
        _ => ICON_TERMINAL,
    }
}

/// The install message of each bundled skill (`onInstallSkill` in integrations.tsx (deleted 2026-10-01)).
fn skill_install_message(skill_id: &str) -> Option<&'static str> {
    Some(match skill_id {
        "cli" => "installCliSkill",
        "browserUse" => "installBrowserUseSkill",
        "computerUse" => "installComputerUseSkill",
        "spaceo" => "installSpaceoSkill",
        "embeddedBrowserUse" => "installBrowserControl",
        "agentsOrchestration" => "installAgentsOrchestrationSkill",
        "manageBeads" => "installManageBeadsSkill",
        "generateTitle" => "installGenerateTitleSkill",
        "moveCodexSession" => "installMoveCodexSessionSkill",
        "help" => "installHelpSkill",
        "agentGuide" => "installAgentGuideSkill",
        "visuals" => "installVisualsSkill",
        "secrets" => "installSecretsSkill",
        _ => return None,
    })
}

/// The key of the app's CLI status (`ghostexCliStatus`, built in `helpers/os_cli/cli_status.rs`)
/// that says whether a bundled skill is installed.
fn skill_status_key(skill_id: &str) -> Option<&'static str> {
    Some(match skill_id {
        "browserUse" => "browserSkillInstalled",
        "embeddedBrowserUse" => "embeddedBrowserSkillInstalled",
        "computerUse" => "computerUseSkillInstalled",
        "spaceo" => "spaceoSkillInstalled",
        "cli" => "cliSkillInstalled",
        "agentsOrchestration" => "agentsOrchestrationSkillInstalled",
        "manageBeads" => "manageBeadsSkillInstalled",
        "generateTitle" => "generateTitleSkillInstalled",
        "moveCodexSession" => "moveCodexSessionSkillInstalled",
        "help" => "helpSkillInstalled",
        "agentGuide" => "agentGuideSkillInstalled",
        "visuals" => "visualsSkillInstalled",
        "secrets" => "secretsSkillInstalled",
        _ => return None,
    })
}

/// `isBundledGhostexAgentSkillInstalled`.
fn skill_installed(skill_id: &str, status: Option<&Value>) -> bool {
    skill_status_key(skill_id).is_some_and(|key| flag(status, key) == Some(true))
}

fn flag(status: Option<&Value>, key: &str) -> Option<bool> {
    status
        .and_then(|status| status.get(key))
        .and_then(Value::as_bool)
}

fn text<'a>(status: Option<&'a Value>, key: &str) -> Option<&'a str> {
    status
        .and_then(|status| status.get(key))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
}

/// One `VISIBLE_BUNDLED_GHOSTEX_AGENT_SKILLS` entry.
struct Skill {
    id: String,
    name: String,
    /// The folder name agents invoke it by, as `$<skill_name>`.
    skill_name: String,
    description: String,
    command: String,
    tier: String,
    requires_cua_driver: bool,
    requires_spaceo: bool,
}

fn visible_skills() -> Vec<Skill> {
    catalog_skills(cfg!(target_os = "macos"))
}

/// The bundled skills Settings lists; `with_macos_only` keeps the ones that run only on macOS (a
/// remote machine's own gxserver says whether they can be installed there).
fn catalog_skills(with_macos_only: bool) -> Vec<Skill> {
    settings_catalog()
        .module_value(SKILLS_MODULE, "VISIBLE_BUNDLED_GHOSTEX_AGENT_SKILLS")
        .and_then(Value::as_array)
        .map(|skills| {
            skills
                .iter()
                .filter(|skill| {
                    with_macos_only || skill.get("macOSOnly").and_then(Value::as_bool) != Some(true)
                })
                .filter_map(|skill| {
                    let text = |key: &str| skill.get(key)?.as_str().map(str::to_string);
                    Some(Skill {
                        id: text("id")?,
                        name: text("name")?,
                        skill_name: text("skillName").unwrap_or_default(),
                        description: text("description").unwrap_or_default(),
                        command: text("command").unwrap_or_default(),
                        tier: text("tier").unwrap_or_default(),
                        requires_cua_driver: skill
                            .get("requiresCuaDriver")
                            .and_then(Value::as_bool)
                            == Some(true),
                        requires_spaceo: skill.get("requiresSpaceo").and_then(Value::as_bool)
                            == Some(true),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `trycuaJobView` (packages/core-ui/trycua-job.ts (deleted 2026-10-01)): the background job the desktop app runs for
/// a tool's Install, Update, Reinstall and Uninstall (Trycua's, SpaceO's), as the rows show it.
struct InstallJob {
    running: bool,
    /// The running job's operation.
    operation: Option<String>,
    /// Progress while running, or why the last one failed.
    detail: Option<String>,
    /// Its recent output, for the progress row's hover.
    output: String,
    running_reason: Option<String>,
    plan: Option<String>,
    blocked_reason: Option<String>,
    /// The last install did not finish, so the install command row offers Run in terminal.
    install_failed: bool,
}

fn trycua_job(status: Option<&Value>) -> InstallJob {
    install_job(
        status,
        &trycua_name(),
        "cuaDriverJob",
        "cuaDriverInstallPlan",
        Some("cuaDriverApplicationsBlockedReason"),
    )
}

/// The job, plan and blocked reason a tool's status fields carry.
fn install_job(
    status: Option<&Value>,
    name: &str,
    job_key: &str,
    plan_key: &str,
    blocked_key: Option<&str>,
) -> InstallJob {
    let job = status
        .and_then(|status| status.get(job_key))
        .filter(|job| job.is_object());
    let field = |key: &str| job.and_then(|job| job.get(key)).and_then(Value::as_str);
    let running = field("status") == Some("running");
    let operation = field("operation").unwrap_or("install").to_string();
    let doing = match operation.as_str() {
        "update" => ghostex_i18n::tr_args("Updating {name}…", &[("name", name)]),
        "reinstall" => ghostex_i18n::tr_args("Reinstalling {name}…", &[("name", name)]),
        "uninstall" => ghostex_i18n::tr_args("Uninstalling {name}…", &[("name", name)]),
        "repair" => ghostex_i18n::tr_args("Repairing {name}…", &[("name", name)]),
        _ => ghostex_i18n::tr_args("Installing {name}…", &[("name", name)]),
    };
    let output = field("output").unwrap_or_default().to_string();
    let progress = output
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string);
    let detail = if running {
        Some(format!(
            "{doing}{}",
            progress
                .as_ref()
                .map(|line| format!(" {line}"))
                .unwrap_or_default()
        ))
    } else if field("status") == Some("failed") {
        let why = field("error")
            .filter(|error| !error.is_empty())
            .map(str::to_string)
            .or(progress)
            .unwrap_or_else(|| ghostex_i18n::tr("no output").to_string());
        Some(match operation.as_str() {
            "update" => ghostex_i18n::tr_args(
                "The last update did not finish: {error}",
                &[("error", &why)],
            ),
            "reinstall" => ghostex_i18n::tr_args(
                "The last reinstall did not finish: {error}",
                &[("error", &why)],
            ),
            "uninstall" => ghostex_i18n::tr_args(
                "The last uninstall did not finish: {error}",
                &[("error", &why)],
            ),
            "repair" => ghostex_i18n::tr_args(
                "The last repair did not finish: {error}",
                &[("error", &why)],
            ),
            _ => ghostex_i18n::tr_args(
                "The last install did not finish: {error}",
                &[("error", &why)],
            ),
        })
    } else {
        None
    };
    let install_failed = field("status") == Some("failed") && operation == "install";
    InstallJob {
        running,
        operation: running.then_some(operation),
        detail,
        output,
        running_reason: running.then(|| doing.clone()),
        plan: text(status, plan_key).map(str::to_string),
        blocked_reason: blocked_key
            .and_then(|key| text(status, key))
            .map(str::to_string),
        install_failed,
    }
}

/// `GHOSTEX_TRYCUA_REPOSITORY_LABEL` and `GHOSTEX_TRYCUA_REPOSITORY_URL`: the link after the name.
fn trycua_repository() -> (String, String) {
    let catalog = settings_catalog();
    (
        catalog.text(SKILLS_MODULE, "GHOSTEX_TRYCUA_REPOSITORY_LABEL"),
        catalog.text(SKILLS_MODULE, "GHOSTEX_TRYCUA_REPOSITORY_URL"),
    )
}

/// `GHOSTEX_TRYCUA_PRODUCT_NAME`.
fn trycua_name() -> String {
    let name = settings_catalog().text(SKILLS_MODULE, "GHOSTEX_TRYCUA_PRODUCT_NAME");
    if name.is_empty() {
        "Fast Computer Use".to_string()
    } else {
        name
    }
}

/// The `IntegrationStatusPill` / badge colours: `border-<hue>-500/40 bg-<hue>-500/10 text-<hue>-200`,
/// with the light theme's darker text (styles/settings-light.css (deleted 2026-11-06)).
fn tinted_label(
    p: &SettingsPalette,
    hue: u32,
    text_dark: u32,
    text_light: u32,
    label: &str,
) -> AnyElement {
    div()
        .flex_shrink_0()
        .px(px(8.0))
        .py(px(2.0))
        .border_1()
        .border_color(hsla(css_fade(rgb(hue), 0.4)))
        .bg(hsla(css_fade(rgb(hue), 0.1)))
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(hsla(rgb(if p.light { text_light } else { text_dark })))
        .child(crate::app::window::native_modal_kit::tr_text(
            label.to_string(),
        ))
        .into_any_element()
}

/// CDXC:Settings 2026-10-06 DECISION:
/// User: every skill row shows the command that runs it ("`$ghostex-computer-use` for example"), but "only show the command to run it if it's installed".
///
/// `coming`: whether it is installed isn't known yet.
fn skill_invocation(p: &SettingsPalette, skill_name: &str, coming: bool) -> AnyElement {
    if coming {
        // A sign of the 13px code font is 7.8px wide.
        let width = (skill_name.chars().count() + 1) as f32 * 7.8;
        return waiting_bar(p, width, 18.9).into_any_element();
    }
    div()
        .flex_shrink_0()
        .font_family(MODAL_MONO_FONT)
        .text_size(px(13.0))
        .line_height(px(18.9))
        .text_color(hsla(p.muted))
        .child(format!("${skill_name}"))
        .into_any_element()
}

/// `amber-500`: a pill that needs attention.
const AMBER_500: u32 = 0xf59e0b;
const AMBER_200: u32 = 0xfde68a;
const AMBER_LIGHT_TEXT: u32 = 0x92400e;
const SKY_400: u32 = 0x38bdf8;

/// Integrations, Browser Use or Computer Use (`tab`): one page type, since the two use pages were
/// split out of Integrations and share its status, install jobs and rows (CDXC:Settings 2026-12-09
/// at `SettingsTabId::RAIL_ORDER`).
pub(crate) fn integrations_tab_view(
    store: &Entity<SettingsStore>,
    tab: SettingsTabId,
    cx: &mut App,
) -> AnyView {
    cx.new(|cx| IntegrationsTab::new(store.clone(), tab, cx))
        .into()
}

/// The page's name for the answers it keeps while the app runs (fields/steady.rs).
const PAGE: &str = "integrations";

pub(crate) struct IntegrationsTab {
    store: Entity<SettingsStore>,
    /// Which page this is: Integrations, Browser Use or Computer Use.
    tab: SettingsTabId,
    fields: FieldStates,
    /// `ghostexCliStatusLoading`: set when a request or action is posted, cleared by the answer.
    loading: bool,
    /// The check that opening the page started hasn't answered; `wait` is since when.
    first_check: bool,
    wait: Wait,
    /// The app's status isn't known yet: what is drawn is a likely one, with skeletons (still.rs).
    coming: bool,
    /// Which copy button shows its `copied` state, and the task that turns it off.
    copied: Option<&'static str>,
    copied_task: Option<Task<()>>,
    /// The Tools section (tools.rs).
    managed: tools::ManagedToolsState,
    /// Keeps the macOS permissions line current (mac_permissions_line.rs).
    _mac_permissions: Option<Task<()>>,
    /// The remote machine the page shows (the machine picker's pick); `None` is this computer.
    shown_machine: Option<String>,
    shown_machine_name: Option<String>,
    /// That machine's integrations (integrations/remote_machine.rs).
    remote: remote_machine::RemoteIntegrations,
    /// Fast Computer Use's how-to popup (trycua_info.rs) and where its info icon sits.
    trycua_info_open: bool,
    trycua_info_trigger: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl IntegrationsTab {
    fn new(store: Entity<SettingsStore>, tab: SettingsTabId, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |page: &mut Self, _, cx| {
            page.follow_machine(cx);
            cx.notify();
        })
        .detach();
        cx.subscribe(
            &store,
            |page: &mut Self, _, event: &SettingsStoreEvent, cx| {
                let SettingsStoreEvent::HostPayload(kind) = event;
                if kind == "ghostexCliStatus" {
                    page.loading = false;
                    page.first_check = false;
                    if let Some(status) = page.store.read(cx).host_payload(kind) {
                        keep_answer(PAGE, None, "cliStatus", status.clone());
                    }
                    page.remember_lists(cx);
                    // An install, uninstall or Refresh here changes which agents see each skill.
                    if page.shown_machine.is_none() && !page.remote.loading {
                        page.load_remote_integrations(cx);
                    }
                    cx.notify();
                } else if kind == "macPermissions" {
                    page.remember_permissions(cx);
                }
            },
        )
        .detach();
        // Integrations probes the CLI, skills and Trycua only while it is open, and only when no
        // status has arrived yet (after the window being built reaches its host).
        let missing = store.read(cx).host_payload("ghostexCliStatus").is_none();
        if missing {
            cx.spawn(async move |page, cx| {
                let _ = page.update(cx, |page, cx| page.post("requestGhostexCliStatus", cx));
            })
            .detach();
        }
        cx.spawn(async move |page, cx| {
            let _ = page.update(cx, |page, cx| {
                // A Settings opened on a remote machine reads its Tools as it follows it.
                if page.tab != SettingsTabId::Integrations {
                    return;
                }
                if !page.follow_machine(cx) {
                    page.load_managed_tools(cx);
                    page.load_remote_integrations(cx);
                }
                machine_picker::request_machine_states(&page.store, cx);
            });
        })
        .detach();
        let mut page = Self {
            store,
            tab,
            fields: FieldStates::default(),
            loading: missing,
            first_check: missing,
            wait: Wait::begin(cx),
            coming: missing,
            copied: None,
            copied_task: None,
            managed: tools::ManagedToolsState::last_known(None, cx),
            _mac_permissions: None,
            shown_machine: None,
            shown_machine_name: None,
            remote: remote_machine::RemoteIntegrations::last_known(None),
            trycua_info_open: false,
            trycua_info_trigger: Rc::new(Cell::new(None)),
        };
        page._mac_permissions = page.watch_mac_permissions(cx);
        page
    }

    /// Follows the machine picker: another machine drops the last one's answers and reads the new
    /// machine's integrations and Tools. Says whether the machine changed.
    fn follow_machine(&mut self, cx: &mut Context<Self>) -> bool {
        // Integrations, Browser Use and Computer Use all have the computer picker (issue #1814).
        let choice = machine_picker::picked_machine_choice(&self.store, cx);
        let machine = choice.as_ref().and_then(|choice| choice.machine_id.clone());
        self.shown_machine_name = choice.map(|choice| choice.name);
        if machine == self.shown_machine {
            return false;
        }
        self.shown_machine = machine;
        self.remote = remote_machine::RemoteIntegrations::last_known(self.shown_machine.as_deref());
        self.managed = tools::ManagedToolsState::last_known(self.shown_machine.as_deref(), cx);
        self.load_remote_integrations(cx);
        self.load_managed_tools(cx);
        true
    }

    /// Posts `{ type }` with the checking state on, as every React handler did.
    fn post(&mut self, kind: &str, cx: &mut Context<Self>) {
        self.post_message(json!({ "type": kind }), cx);
    }

    /// Nothing but a check goes out before the first answer: the buttons look as always until that
    /// takes long (`Off` in fields/steady.rs).
    fn post_message(&mut self, message: Value, cx: &mut Context<Self>) {
        if self.first_check && message["type"] != "requestGhostexCliStatus" {
            return;
        }
        self.loading = true;
        post_store_message(&self.store, message, cx);
        cx.notify();
    }

    /// `CopyCommandButton`: the command to the clipboard with the copy feedback.
    fn copy_command(&mut self, button: &'static str, command: String, cx: &mut Context<Self>) {
        store_copy_to_clipboard(&self.store, command, cx);
        self.copied = Some(button);
        self.copied_task = Some(cx.spawn(async move |page, cx| {
            cx.background_executor().timer(COPIED_FEEDBACK).await;
            let _ = page.update(cx, |page, cx| {
                page.copied = None;
                cx.notify();
            });
        }));
        cx.notify();
    }
}

impl super::HoldsUnsavedInput for IntegrationsTab {
    /// An Uninstall confirmation is open.
    fn holds_unsaved_input(&self, cx: &gpui::App) -> bool {
        let beads_on = self
            .store
            .read(cx)
            .built_in_extension_on(ghostex_settings_catalog::built_in_extensions::BEADS);
        self.managed.confirming_uninstall(beads_on)
    }
}

impl SettingsPage for IntegrationsTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

/// What an Integrations row shows in its title line.
struct RowTitle {
    label: String,
    /// The hover info icon's tooltip (`SettingDescriptionTooltip`).
    description: String,
    /// A product-state badge such as Beta.
    badge: Option<&'static str>,
    /// A dependency note such as Needs Trycua.
    pill: Option<String>,
    /// An element after the label: the tool's repository link, or an installed skill's `$name`.
    link: Option<AnyElement>,
}

/// CDXC:Settings 2026-09-09 DECISION:
/// User: rows do not spell out Installed or Permissions Allowed in a pill. State is a small dot before the icon, the way the Extensions page marks enabled views.
/// `SettingsListItem` with `IntegrationRowTitle`: the status dot, the 32px icon, the label with its
/// badge, pill and hover info icon, and the controls; the info icon shows while the row is hovered.
fn integration_row(
    p: &SettingsPalette,
    id: &str,
    status: Option<ListItemStatus>,
    icon: Option<&'static str>,
    title: RowTitle,
    controls: Vec<AnyElement>,
) -> AnyElement {
    integration_row_with_info(p, id, status, icon, title, None, controls)
}

/// [`integration_row`] whose title ends in `info` (an always-visible info button that opens a
/// popup) instead of the hover-only info icon with the description's tooltip.
fn integration_row_with_info(
    p: &SettingsPalette,
    id: &str,
    status: Option<ListItemStatus>,
    icon: Option<&'static str>,
    title: RowTitle,
    info: Option<AnyElement>,
    controls: Vec<AnyElement>,
) -> AnyElement {
    let group: SharedString = format!("integration-row-{id}").into();
    let label_line = h_flex()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .min_w_0()
                .text_size(px(14.0))
                .line_height(px(18.9))
                .text_color(hsla(p.foreground))
                .child(crate::app::window::native_modal_kit::tr_text(
                    title.label.clone(),
                )),
        )
        .children(title.link)
        // A product-state badge (Beta) is the Settings row badge (`setting_row` in fields/row.rs): a
        // hairline outline and the quiet text colour, never a coloured border on the glass
        // (CDXC:Settings 2026-11-10 on `settings_note_row` in fields/row.rs).
        .children(title.badge.map(|badge| {
            div()
                .ml(px(6.0))
                .flex_shrink_0()
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(hsla(p.hairline))
                .text_size(px(11.0))
                .line_height(px(14.0))
                .text_color(hsla(p.muted))
                .child(badge.to_string())
        }))
        .children(title.pill.map(|pill| {
            div().ml(px(6.0)).child(tinted_label(
                p,
                AMBER_500,
                AMBER_200,
                AMBER_LIGHT_TEXT,
                &pill,
            ))
        }))
        .child(info.unwrap_or_else(|| {
            div()
                .id(ElementId::Name(format!("integration-row-{id}-info").into()))
                .flex_shrink_0()
                .size(px(18.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .opacity(0.0)
                .group_hover(group.clone(), |this| this.opacity(1.0))
                .tooltip_stays_on_press()
                .tooltip(tooltip_text(title.description))
                .child(settings_icon(ICON_INFO_CIRCLE, 15.0, p.muted))
                .into_any_element()
        }));
    // The status dot and the icon stay beside the text when the controls go under them.
    let leading = status.map_or(0.0, |_| 6.0 + 24.0) + icon.map_or(0.0, |_| 32.0 + 24.0);
    h_flex()
        .id(ElementId::Name(group.clone()))
        .group(group)
        .w_full()
        .min_h(px(52.0))
        .px(px(20.0))
        .py(px(10.0))
        .flex_wrap()
        .gap_x(px(24.0))
        .gap_y(px(8.0))
        .items_center()
        .justify_between()
        .child(
            h_flex()
                .flex_1()
                .flex_basis(px(150.0 + leading))
                .min_w_0()
                .gap(px(24.0))
                .items_center()
                .children(status.map(|status| {
                    div()
                        .flex_shrink_0()
                        .size(px(6.0))
                        .rounded_full()
                        .bg(hsla(status.dot_color(p)))
                }))
                .children(icon.map(|icon| {
                    div()
                        .flex_shrink_0()
                        .size(px(32.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(settings_icon(icon, 18.0, p.muted))
                }))
                .child(v_flex().flex_1().min_w_0().gap(px(4.0)).child(label_line)),
        )
        .when(!controls.is_empty(), |this| {
            this.child(
                h_flex()
                    .flex_shrink_0()
                    .max_w_full()
                    .ml_auto()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .children(controls),
            )
        })
        .into_any_element()
}

/// Width of an Agent skills row's Install / Reinstall button; fits the longer label.
const SKILL_MAIN_BUTTON_WIDTH: f32 = 112.0;

/// A 32px ghost icon button with a tooltip (`SettingButton size='icon' variant='ghost'` in an
/// `AppTooltip`), in `color` (the update button is sky-400).
#[allow(clippy::too_many_arguments)]
fn ghost_icon_button(
    p: &SettingsPalette,
    id: impl Into<ElementId>,
    icon: &'static str,
    color: Rgba,
    tooltip: String,
    disabled: impl Into<Off>,
    disabled_reason: String,
    on_click: impl Fn(&mut IntegrationsTab, &mut Window, &mut Context<IntegrationsTab>) + 'static,
    cx: &mut Context<IntegrationsTab>,
) -> AnyElement {
    let hover = if p.light {
        rgb(0xf1f1f1)
    } else {
        css_fade(rgb(0x262626), 0.5)
    };
    let off = disabled.into();
    div()
        .id(id)
        .flex_shrink_0()
        .size(px(32.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(MODAL_RADIUS_CONTROL))
        .when(off.dimmed(), |this| {
            this.opacity(0.5).tooltip(tooltip_text(disabled_reason))
        })
        .when(!off.dimmed(), |this| {
            this.cursor_pointer()
                .hover(move |this| this.bg(hsla(hover)))
                .tooltip(tooltip_text(tooltip))
                .on_click(cx.listener(move |page, _: &ClickEvent, window, cx| {
                    if !off.waits() {
                        on_click(page, window, cx);
                    }
                }))
        })
        .child(settings_icon(icon, 16.0, color))
        .into_any_element()
}

impl IntegrationsTab {
    fn cli_section(
        &mut self,
        p: &SettingsPalette,
        status: Option<&Value>,
        checking: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let cli_ready = flag(status, "installed") == Some(true);
        let (label, tone) = if checking || self.coming {
            ("Checking", ListItemStatus::Neutral)
        } else if cli_ready {
            ("Installed", ListItemStatus::Success)
        } else {
            ("Not installed", ListItemStatus::Warning)
        };
        let reason: SharedString = "CLI status is being checked.".into();
        let controls = vec![
            settings_button(
                p,
                "integrations-cli-repair",
                "Repair",
                Some(ICON_DOWNLOAD),
                ButtonVariant::Outline,
                checking,
                Some(reason.clone()),
                |page: &mut Self, _window, cx| page.post("installGhostexCli", cx),
                cx,
            ),
            settings_button(
                p,
                "integrations-cli-refresh",
                "Refresh",
                Some(ICON_REFRESH),
                ButtonVariant::Ghost,
                checking,
                Some(reason),
                |page: &mut Self, _window, cx| page.post("requestGhostexCliStatus", cx),
                cx,
            ),
        ];
        // What is wrong and how to fix it, from the CLI status (`gpui_cli_problem`). It stays while
        // a check runs.
        let problem = (!cli_ready)
            .then(|| text(status, "cliProblem"))
            .flatten()
            .map(str::to_string);
        const CARD_KEY: &str = "integrations-cli-problem";
        let folded = problem.is_some() && row_card_folded(&self.store, CARD_KEY, cx);
        let mut controls = controls;
        if folded && let Some(problem) = &problem {
            controls.insert(
                0,
                row_issue_icon(
                    p,
                    "ghostex-cli",
                    problem.clone().into(),
                    Some(row_card_reopen(&self.store, CARD_KEY)),
                ),
            );
        }
        let row = integration_row(
            p,
            "ghostex-cli",
            Some(tone),
            Some(ICON_TERMINAL),
            RowTitle {
                link: None,
                label: "Command line tool".to_string(),
                description: format!(
                    "{}. {}",
                    ghostex_i18n::tr(label),
                    ghostex_i18n::tr(
                        "Ghostex keeps the app-bundled ghostex command linked automatically for mobile apps and CLI-backed integration setup. gx is linked when that alias is available and not taken by another command."
                    )
                ),
                badge: None,
                pill: None,
            },
            controls,
        );
        let card = match problem {
            Some(problem) if !folded => Some(self.cli_problem_card(
                p,
                problem,
                text(status, "cliFixCommand").map(str::to_string),
                CARD_KEY,
                cx,
            )),
            _ => None,
        };
        let rows = vec![with_row_card(row, card)];
        settings_section(p, "Ghostex CLI", None, None, rows).map(IntoElement::into_any_element)
    }

    /// CDXC:Cli 2026-10-28 WHY:
    /// The Command line tool row only turned amber when `ghostex` could not be found, and its
    /// tooltip kept the fixed description, so nothing said why or what to do. This card says it in
    /// plain words and, when the fix is a PATH line, shows it under the card with a copy button.
    fn cli_problem_card(
        &mut self,
        p: &SettingsPalette,
        problem: String,
        fix_command: Option<String>,
        key: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const COPY_BUTTON: &str = "integrations-cli-copy-path-fix";
        let card = row_card(
            "ghostex-cli-problem",
            RowCardTone::Warning,
            "Command line tool needs a fix",
        )
        .body(problem)
        .action(row_card_dismiss(&self.store, key, cx))
        .render(p);
        let Some(command) = fix_command else {
            return card;
        };
        let copied = self.copied == Some(COPY_BUTTON);
        let command_for_copy = command.clone();
        let fix = h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .flex_shrink_1()
                    .min_w_0()
                    .max_w(px(416.0))
                    .px(px(10.0))
                    .py(px(4.8))
                    .rounded(px(MODAL_RADIUS_CONTROL))
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .bg(hsla(p.surface))
                    .font_family(MODAL_MONO_FONT)
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .text_color(hsla(p.muted))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(command),
            )
            .child(ghost_icon_button(
                p,
                COPY_BUTTON,
                if copied {
                    ICON_CIRCLE_CHECK_FILLED
                } else {
                    ICON_COPY
                },
                p.foreground,
                if copied { "Copied" } else { "Copy command" }.to_string(),
                false,
                String::new(),
                move |page, _window, cx| {
                    page.copy_command(COPY_BUTTON, command_for_copy.clone(), cx)
                },
                cx,
            ));
        v_flex()
            .w_full()
            .gap(px(8.0))
            .child(card)
            .child(fix)
            .into_any_element()
    }

    /// `TrycuaInstalledActions`.
    ///
    /// CDXC:Settings 2026-09-26 DECISION:
    /// An installed Trycua row gets one-click Update, an "up to date" state, Reinstall and Uninstall (which keeps the system permissions), as icon-only buttons so the Desktop control area stays quiet; versions live in the tooltips, not in row text.
    fn trycua_installed_actions(
        &mut self,
        p: &SettingsPalette,
        status: Option<&Value>,
        checking: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let name = trycua_name();
        let current = text(status, "cuaDriverVersion");
        let installed_suffix = current
            .map(|current| {
                format!(
                    " {}",
                    ghostex_i18n::tr_args("(installed v{version})", &[("version", &current)])
                )
            })
            .unwrap_or_default();
        let job = trycua_job(status);
        let checking_reason = job.running_reason.clone().unwrap_or_else(|| {
            ghostex_i18n::tr_args("{name} status is being checked.", &[("name", &name)])
        });
        let busy = checking || job.running;
        let running = |operations: &[&str]| {
            job.operation
                .as_deref()
                .is_some_and(|operation| operations.contains(&operation))
        };
        let mut actions = Vec::new();
        if flag(status, "cuaDriverManagedUpdatesSupported") == Some(true) {
            let button = updates::UpdateButton {
                id: "integrations-trycua-update",
                name: name.clone(),
                prefix: "cuaDriver",
                update_message: "installCuaDriver",
                check_message: "checkCuaDriverUpdate",
                update_note: None,
                updating: running(&["update"]),
                disabled: busy,
                disabled_reason: checking_reason.clone(),
            };
            actions.push(self.update_button(p, status, button, cx));
        }
        actions.push(ghost_icon_button(
            p,
            "integrations-trycua-reinstall",
            if running(&["reinstall", "install"]) {
                ICON_LOADER
            } else {
                ICON_REFRESH
            },
            p.foreground,
            format!(
                "{}{installed_suffix}. {}",
                ghostex_i18n::tr_args("Reinstall the latest {name}", &[("name", &name)]),
                job.plan.clone().unwrap_or_default()
            )
            .trim()
            .to_string(),
            busy || job.blocked_reason.is_some(),
            if busy {
                checking_reason.clone()
            } else {
                job.blocked_reason.clone().unwrap_or_default()
            },
            |page, _window, cx| page.post("reinstallCuaDriver", cx),
            cx,
        ));
        actions.push(ghost_icon_button(
            p,
            "integrations-trycua-uninstall",
            if running(&["uninstall"]) {
                ICON_LOADER
            } else {
                ICON_TRASH
            },
            p.foreground,
            ghostex_i18n::tr_args(
                "Uninstall {name} (keeps Accessibility and Screen Recording permissions)",
                &[("name", &name)],
            ),
            busy,
            checking_reason,
            |page, _window, cx| page.post("uninstallCuaDriver", cx),
            cx,
        ));
        actions
    }

    /// The `trycua/cua ↗` link after the product name, opening the repository in the browser.
    fn trycua_repository_link(&self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        let (label, url) = trycua_repository();
        div()
            .id("integrations-trycua-repository")
            .flex_shrink_0()
            .cursor_pointer()
            .text_size(px(14.0))
            .line_height(px(18.9))
            .text_color(hsla(p.primary))
            .hover(|this| this.underline())
            .tooltip(tooltip_text(url.clone()))
            .on_click(cx.listener(move |page, _: &ClickEvent, _window, cx| {
                post_store_message(
                    &page.store,
                    json!({ "type": "openExternalUrl", "url": url }),
                    cx,
                );
            }))
            .child(label)
            .into_any_element()
    }

    /// The Install skill button an installed driver shows until its Cua Driver skill is installed;
    /// installing Ghostex Computer Use or Ghostex Browser Use installs the same skill.
    fn cua_driver_skill_install_button(
        &mut self,
        p: &SettingsPalette,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let button = settings_button(
            p,
            "integrations-trycua-install-skill",
            "Install skill",
            Some(ICON_DOWNLOAD),
            ButtonVariant::Outline,
            disabled,
            Some("Fast Computer Use is busy.".into()),
            |page: &mut Self, _window, cx| page.post("installCuaDriverSkill", cx),
            cx,
        );
        if disabled {
            return button;
        }
        div()
            .id("integrations-trycua-install-skill-tooltip")
            .tooltip(tooltip_text(
                "Install the Cua Driver skill (cua-driver skills install) so your agents know the driver's commands.",
            ))
            .child(button)
            .into_any_element()
    }

    /// `DesktopControlSection`'s Trycua rows: the install row, its job progress and its install command.
    fn trycua_rows(
        &mut self,
        p: &SettingsPalette,
        status: Option<&Value>,
        checking: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let name = trycua_name();
        let installed = flag(status, "cuaDriverInstalled") == Some(true);
        let version = text(status, "cuaDriverVersion");
        let install_command = text(status, "cuaDriverInstallCommand").map(str::to_string);
        let job = trycua_job(status);
        let mut rows = Vec::new();
        let controls = if installed {
            let mut controls = Vec::new();
            if flag(status, "cuaDriverSkillInstalled") == Some(false) {
                controls.push(self.cua_driver_skill_install_button(p, checking || job.running, cx));
            }
            controls.extend(self.trycua_installed_actions(p, status, checking, cx));
            controls
        } else {
            let disabled = checking || job.running || job.blocked_reason.is_some();
            let reason = if checking {
                ghostex_i18n::tr_args("{name} status is being checked.", &[("name", &name)])
            } else {
                job.running_reason
                    .clone()
                    .or(job.blocked_reason.clone())
                    .unwrap_or_default()
            };
            let button = settings_button(
                p,
                "integrations-trycua-install",
                if job.running {
                    ghostex_i18n::tr_args("Installing {name}…", &[("name", &name)])
                } else {
                    ghostex_i18n::tr_args("Install {name}", &[("name", &name)])
                },
                Some(if job.running {
                    ICON_LOADER
                } else {
                    ICON_DOWNLOAD
                }),
                ButtonVariant::Outline,
                disabled,
                Some(reason.into()),
                |page: &mut Self, _window, cx| page.post("installCuaDriver", cx),
                cx,
            );
            // The plan is the enabled button's tooltip; a disabled one shows its reason.
            vec![match job.plan.clone().filter(|_| !disabled) {
                Some(plan) => div()
                    .id("integrations-trycua-install-plan")
                    .tooltip(tooltip_text(plan))
                    .child(button)
                    .into_any_element(),
                None => button,
            }]
        };
        let controls = controls_to_come(p, self.coming, controls);
        let installed_prefix = if installed && !self.coming {
            match version {
                Some(version) => format!(
                    "{} ",
                    ghostex_i18n::tr_args("Version {version} installed.", &[("version", version)])
                ),
                None => format!("{} ", ghostex_i18n::tr("Installed.")),
            }
        } else {
            String::new()
        };
        // CDXC:ManagedTools 2026-12-08 DECISION: Q845 "plus wording": before Install, the row says
        // that Cua Driver's own setup window comes next on a Mac, so it is no surprise.
        let next_step = if !installed && cfg!(target_os = "macos") {
            format!(
                " {}",
                ghostex_i18n::tr(
                    "Installing it opens Cua Driver's own setup window, where you allow Accessibility and Screen Recording."
                )
            )
        } else {
            String::new()
        };
        let info = self.trycua_info_button(p, next_step.trim(), cx);
        rows.push(integration_row_with_info(
            p,
            "trycua",
            Some(if checking || self.coming {
                ListItemStatus::Neutral
            } else if installed {
                ListItemStatus::Success
            } else {
                ListItemStatus::Warning
            }),
            Some(ICON_DEVICE_DESKTOP),
            RowTitle {
                link: Some(self.trycua_repository_link(p, cx)),
                label: name.clone(),
                description: format!("{installed_prefix}{}{next_step}", ghostex_i18n::tr_args("{name} is Trycua's open-source driver that lets any agent control your machine and browsers: clicking, typing, and seeing what is on screen. Its cua-driver skill teaches agents the driver's commands.", &[("name", &name)])),
                badge: None,
                pill: None,
            },
            Some(info),
            controls,
        ));
        if let Some(detail) = job.detail.clone() {
            let output = job.output.trim();
            rows.push(integration_row(
                p,
                "trycua-job",
                None,
                None,
                RowTitle {
                    link: None,
                    label: detail,
                    description: if output.is_empty() {
                        job.plan.clone().unwrap_or_default()
                    } else {
                        output
                            .lines()
                            .rev()
                            .take(12)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect::<Vec<_>>()
                            .join("\n")
                    },
                    badge: None,
                    pill: None,
                },
                Vec::new(),
            ));
        }
        if !installed && let Some(command) = install_command {
            let copied = self.copied == Some("integrations-trycua-copy-command");
            let command_for_copy = command.clone();
            let code = div()
                .flex_shrink_1()
                .min_w_0()
                .max_w(px(416.0))
                .px(px(10.0))
                .py(px(4.8))
                .rounded(px(MODAL_RADIUS_CONTROL))
                .border_1()
                .border_color(hsla(p.hairline))
                .bg(hsla(p.surface))
                .font_family(MODAL_MONO_FONT)
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(hsla(p.muted))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(command)
                .into_any_element();
            let copy = ghost_icon_button(
                p,
                "integrations-trycua-copy-command",
                if copied {
                    ICON_CIRCLE_CHECK_FILLED
                } else {
                    ICON_COPY
                },
                p.foreground,
                if copied { "Copied" } else { "Copy command" }.to_string(),
                false,
                String::new(),
                move |page, _window, cx| {
                    page.copy_command(
                        "integrations-trycua-copy-command",
                        command_for_copy.clone(),
                        cx,
                    )
                },
                cx,
            );
            let mut controls = vec![code, copy];
            if job.install_failed
                && let Some(command_id) = local_tool_install_id("trycua")
            {
                controls.push(run_in_terminal_button(
                    p,
                    "integrations-trycua-run-in-terminal",
                    &self.store,
                    command_id,
                    None,
                    cx,
                ));
            }
            let controls = controls_to_come(p, self.coming, controls);
            rows.push(integration_row(
                p,
                "trycua-install-command",
                None,
                None,
                RowTitle {
                    link: None,
                    label: "Install command".to_string(),
                    description: ghostex_i18n::tr_args("Install {name} runs this command in the background and shows its progress here. You can also run it yourself.", &[("name", &name)]),
                    badge: None,
                    pill: None,
                },
                controls,
            ));
        }
        rows
    }

    /// `AgentSkillsSection`.
    ///
    /// CDXC:Settings 2026-09-09 DECISION:
    /// User picked the "quiet rows" mockup (docs/2026-09-09/integrations-settings) for the Integrations page: skills are one row each with the description and install command behind the hover info icon, Recommended and Optional are caption rows inside one card, and Refresh plus Uninstall all live in the section header. Its "Trycua is its own Desktop control section" is superseded by the 2026-10-31 decision in tool_sections.rs, which also takes the tools' skills out of this list.
    fn skills_section(
        &mut self,
        p: &SettingsPalette,
        status: Option<&Value>,
        checking: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let cli_ready = flag(status, "installed") == Some(true);
        let driver_installed = flag(status, "cuaDriverInstalled") == Some(true);
        let skills = visible_skills();
        // Uninstall all still removes every bundled skill, the tools' own included.
        let any_installed = skills
            .iter()
            .any(|skill| skill_installed(&skill.id, status));
        let actions = h_flex()
            .items_center()
            .gap(px(8.0))
            .child(settings_button(
                p,
                "integrations-skills-refresh",
                "Refresh",
                Some(ICON_REFRESH),
                ButtonVariant::Ghost,
                checking,
                Some("Skill status is being checked.".into()),
                |page: &mut Self, _window, cx| page.post("requestGhostexCliStatus", cx),
                cx,
            ))
            .child(settings_button(
                p,
                "integrations-skills-uninstall-all",
                machine_picker::label_naming(
                    "Uninstall all",
                    "from",
                    machine_picker::changed_computer(self.store.read(cx)).as_deref(),
                ),
                Some(ICON_TRASH),
                ButtonVariant::Ghost,
                checking || !any_installed,
                Some(
                    if checking {
                        "Skill status is being checked."
                    } else {
                        "No bundled Ghostex skills are installed."
                    }
                    .into(),
                ),
                |page: &mut Self, _window, cx| page.post("uninstallBundledAgentSkills", cx),
                cx,
            ))
            .into_any_element();
        let mut groups: Vec<AnyElement> = Vec::new();
        for (tier, tier_label) in [("recommended", "Recommended"), ("optional", "Optional")] {
            let tier_skills: Vec<&Skill> = skills
                .iter()
                .filter(|skill| {
                    skill.tier == tier
                        && tool_sections::skill_home(&skill.id)
                            == tool_sections::SkillHome::AgentSkills
                })
                .collect();
            if tier_skills.is_empty() {
                continue;
            }
            let hairline = hsla(p.hairline);
            let rows = tier_skills.into_iter().enumerate().map(|(index, skill)| {
                let row =
                    self.skill_row(p, skill, status, checking, cli_ready, driver_installed, cx);
                div()
                    .w_full()
                    .when(index > 0, |this| this.border_t_1().border_color(hairline))
                    .child(row)
            });
            groups.push(
                v_flex()
                    .w_full()
                    .child(
                        div()
                            .px(px(20.0))
                            .pt(px(12.0))
                            .pb(px(6.0))
                            .text_size(px(13.0))
                            .line_height(px(18.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(p.muted))
                            .child(tier_label),
                    )
                    .children(rows)
                    .into_any_element(),
            );
        }
        let unread = self.skills_unread_line(p, cx);
        settings_section_unread(
            p,
            "Agent skills",
            Some(
                format!(
                    "{} {}",
                    ghostex_i18n::tr(tool_sections::TOOL_SKILLS_POINTER),
                    ghostex_i18n::tr("Uninstall all removes those too.")
                )
                .into(),
            ),
            unread,
            Some(actions),
            groups,
        )
        .map(IntoElement::into_any_element)
    }

    /// `AgentSkillRow`.
    #[allow(clippy::too_many_arguments)]
    fn skill_row(
        &mut self,
        p: &SettingsPalette,
        skill: &Skill,
        status: Option<&Value>,
        checking: bool,
        cli_ready: bool,
        driver_installed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let installed = skill_installed(&skill.id, status);
        let needs_trycua = skill.requires_cua_driver && !driver_installed && !checking;
        let needs_spaceo =
            skill.requires_spaceo && flag(status, "spaceoInstalled") != Some(true) && !checking;
        let install_message = skill_install_message(&skill.id);
        let install_disabled = checking || !cli_ready || install_message.is_none();
        let install_reason = if checking {
            "Skill status is being checked."
        } else if !cli_ready {
            "Install or repair the Ghostex CLI first."
        } else {
            "Skill installation isn’t available here."
        };
        let mut install = settings_button(
            p,
            SharedString::from(format!("integrations-skill-install-{}", skill.id)),
            if installed { "Reinstall" } else { "Install" },
            Some(if installed {
                ICON_REFRESH
            } else {
                ICON_DOWNLOAD
            }),
            if installed {
                ButtonVariant::Ghost
            } else {
                ButtonVariant::Outline
            },
            install_disabled,
            Some(install_reason.into()),
            move |page: &mut Self, _window, cx| {
                if let Some(message) = install_message {
                    page.post(message, cx);
                }
            },
            cx,
        );
        if (needs_trycua || needs_spaceo) && !installed && !install_disabled {
            install = div().opacity(0.6).child(install).into_any_element();
        }
        // Install and Reinstall share one width so every row's main button ends at the same edge;
        // a column wrapper stretches the button to it and its label stays centered.
        let install = v_flex()
            .flex_shrink_0()
            .w(px(SKILL_MAIN_BUTTON_WIDTH))
            .child(install)
            .into_any_element();
        let mut controls = Vec::new();
        if installed {
            let skill_id = skill.id.clone();
            controls.push(ghost_icon_button(
                p,
                SharedString::from(format!("integrations-skill-uninstall-{}", skill.id)),
                ICON_TRASH,
                p.foreground,
                ghostex_i18n::tr_args("Uninstall {name}", &[("name", &skill.name)]),
                checking,
                "Skill status is being checked.".to_string(),
                move |page, _window, cx| {
                    page.post_message(
                        json!({ "skillId": skill_id, "type": "uninstallBundledAgentSkill" }),
                        cx,
                    );
                },
                cx,
            ));
        }
        controls.push(install);
        let controls = controls_to_come(p, self.coming, controls);
        let agent_lines = self.skill_agent_lines(p, skill, installed, cx);
        let row = integration_row(
            p,
            &format!("skill-{}", skill.id),
            Some(if installed && !self.coming {
                ListItemStatus::Success
            } else {
                ListItemStatus::Neutral
            }),
            Some(skill_icon(&skill.id)),
            RowTitle {
                link: (installed && !skill.skill_name.is_empty())
                    .then(|| skill_invocation(p, &skill.skill_name, self.coming)),
                label: skill.name.clone(),
                description: format!("{}\n\n{}", skill.description, skill.command),
                badge: None,
                pill: if needs_trycua {
                    Some(ghostex_i18n::tr_args(
                        "Needs {name}",
                        &[("name", &trycua_name())],
                    ))
                } else if needs_spaceo {
                    Some(ghostex_i18n::tr_args(
                        "Needs {name}",
                        &[("name", &spaceo::spaceo_name())],
                    ))
                } else {
                    None
                },
            },
            controls,
        );
        v_flex()
            .w_full()
            .child(row)
            .children(agent_lines)
            .into_any_element()
    }
}

impl IntegrationsTab {
    /// Floating Capture: its hotkeys and its one setting. The button's own on/off is the
    /// Floating Capture built-in extension (Settings > Extensions > Experimental), and this
    /// section shows only while it is on.
    ///
    /// CDXC:GhostexCapture 2026-09-30 DECISION:
    /// User: call it "Floating Capture", put it at the very top of Integrations with text under it that explains what it does, and do not repeat the same name as both the section title and the toggle.
    fn ghostex_capture_section(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let switch_to_session = self
            .store
            .read(cx)
            .values()
            .bool("ghostexCaptureSwitchToSession");
        let hotkey = crate::hotkey_label::terminal_overlay_hotkey_chord_label("cmd+ctrl+shift+s");
        let session_switch = switch_control(
            p,
            "ghostex-capture-switch-to-session",
            "Switch to the session after sending",
            switch_to_session,
            false,
            None,
            |page: &mut Self, checked, _window, cx| {
                save(page, "ghostexCaptureSwitchToSession", json!(checked), cx)
            },
            cx,
        );
        let (session_switch, session_press) = session_switch.into_row_parts();
        let rows = vec![toggle_from_row(
            p,
            "ghostex-capture-switch-to-session-row",
            integration_row(
            p,
            "ghostex-capture-switch-to-session",
            Some(if switch_to_session {
                ListItemStatus::Success
            } else {
                ListItemStatus::Neutral
            }),
            Some(ICON_DEVICE_DESKTOP),
            RowTitle {
                link: None,
                label: "Switch to the session after sending".to_string(),
                description: "After a prompt is sent, the Ghostex window shows the session it went to, without coming in front of the app you are in.".to_string(),
                badge: None,
                pill: None,
            },
            vec![session_switch.into_any_element()],
        ),
            session_press,
        )];
        settings_section(
            p,
            "Floating Capture",
            Some(
                ghostex_i18n::tr_args("A button over every app: screenshot, mark up and send a prompt to any session without switching to Ghostex. {hotkey} opens the button's panel. With the same keys, A captures an area, Space the current app, F the full screen, and T writes a prompt, straight away. Turn it off in Settings > Extensions > Beta.", &[("hotkey", &hotkey)])
                .into(),
            ),
            None,
            rows,
        )
        .map(IntoElement::into_any_element)
    }
}

fn save(
    page: &mut IntegrationsTab,
    key: &'static str,
    value: Value,
    cx: &mut Context<IntegrationsTab>,
) {
    let store = page.store.clone();
    store.update(cx, |store, cx| store.update_setting(key, value, cx));
}

impl Render for IntegrationsTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = self.tab;
        let (p, search, matching, status) = {
            let store = self.store.read(cx);
            let matching: Vec<SettingsTabId> = if store.is_searching() {
                rail_pages(store).into_iter().map(|page| page.tab).collect()
            } else {
                Vec::new()
            };
            (
                store.palette(),
                store.tab_search(tab),
                matching,
                store.host_payload("ghostexCliStatus").cloned(),
            )
        };
        // Until this visit's status comes the last one stands, marked as being checked once that
        // takes long. Without one the page draws a likely one, with skeletons for what it says.
        let status = status.or_else(|| last_answer(PAGE, None, "cliStatus"));
        self.coming = status.is_none();
        let status = status.unwrap_or_else(|| self.likely_status(cx));
        let status = Some(&status);
        let waits = self.first_check && self.wait.off(false, false, cx).waits();
        let checking = self.loading && !waits;
        let mut blocks: Vec<PageBlock> = Vec::new();
        if search.tab.is_searching && !search.tab.has_visible() {
            let store = self.store.clone();
            blocks.push(PageBlock::plain(render_no_matches(
                &p,
                tab,
                &matching,
                move |tab, _window, cx| store.update(cx, |store, cx| store.set_active_tab(tab, cx)),
            )));
        }
        match tab {
            SettingsTabId::ComputerUse | SettingsTabId::BrowserUse
                if self.picked_machine_blocks(&p, &search, tab, &mut blocks, window, cx) => {}
            SettingsTabId::ComputerUse => {
                self.computer_use_blocks(&p, &search, status, checking, &mut blocks, cx)
            }
            SettingsTabId::BrowserUse => {
                self.browser_use_blocks(&p, &search, status, checking, &mut blocks, cx)
            }
            _ => self.integrations_blocks(&p, &search, status, checking, &mut blocks, window, cx),
        }
        // The Gemini API CLI explainer its row's (i) opens, over the whole Settings window.
        if let Some(explainer) = self.gemini_api_explainer(&p, window, cx) {
            blocks.push(PageBlock::plain(explainer));
        }
        settings_page(&self.store, tab, &p, blocks, cx)
    }
}

impl IntegrationsTab {
    /// The computer picker at the top of Browser Use and Computer Use, and, with another computer
    /// picked, that computer's sections of this page from its integrations answer
    /// (remote_machine.rs). Says whether another computer is shown.
    fn picked_machine_blocks(
        &mut self,
        p: &SettingsPalette,
        search: &TabSearch,
        tab: SettingsTabId,
        blocks: &mut Vec<PageBlock>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.shown_machine.is_none() {
            return false;
        }
        let wanted: &[&str] = if tab == SettingsTabId::BrowserUse {
            &["embeddedBrowser"]
        } else {
            &["computerBrowserUse", "hiddenScreen"]
        };
        for (anchor, element) in self.remote_sections(p, cx) {
            if wanted.contains(&anchor) || anchor == "remoteGhostexOld" {
                blocks.push(PageBlock::section(anchor, element));
            }
        }
        // These pages have no Tools list, where a list that couldn't be read says why.
        if self.remote.error.is_none()
            && let Some(line) = self.tools_unread_line(p, cx)
        {
            say_unread(line, cx);
        }
        if tab == SettingsTabId::BrowserUse {
            let name = self.shown_machine_label();
            blocks.push(PageBlock::plain(super::super::fields::static_note(
                p,
                ghostex_i18n::tr_args("OpenCode Browse uses the Chrome on the computer it runs on, so it is set up in Settings on {name}.", &[("name", &name)]),
                false,
            )));
        }
        true
    }

    /// Settings > Computer Use: Fast Computer Use and SpaceO, each with its install rows
    /// (tool_sections.rs), then one line about their macOS permissions (mac_permissions_line.rs).
    fn computer_use_blocks(
        &mut self,
        p: &SettingsPalette,
        search: &TabSearch,
        status: Option<&Value>,
        checking: bool,
        blocks: &mut Vec<PageBlock>,
        cx: &mut Context<Self>,
    ) {
        let section = "computerUse";
        if !search.section(section).has_visible() {
            return;
        }
        let show_driver = search.row_visible(section, "cuaDriver");
        // SpaceO runs only on Apple Silicon Macs with macOS 14 or later; the status says when this one can't.
        let spaceo_possible =
            cfg!(target_os = "macos") && flag(status, "spaceoSupported") != Some(false);
        let show_spaceo = spaceo_possible && search.row_visible(section, "spaceo");
        blocks.extend(
            self.computer_browser_use_section(p, status, checking, show_driver, cx)
                .map(|element| PageBlock::section("computerBrowserUse", element)),
        );
        blocks.extend(
            self.hidden_screen_section(p, status, checking, show_spaceo, show_driver, cx)
                .map(|element| PageBlock::section("hiddenScreen", element)),
        );
        if search.row_visible(section, "computerUsePermissions") {
            blocks.extend(
                self.mac_permissions_line(p, cx)
                    .map(|element| PageBlock::section("macPermissions", element)),
            );
        }
    }

    /// Settings > Browser Use: OpenCode Browse (your own Chrome, open_code_browse.rs) and the
    /// Embedded browser section (tool_sections.rs).
    fn browser_use_blocks(
        &mut self,
        p: &SettingsPalette,
        search: &TabSearch,
        status: Option<&Value>,
        checking: bool,
        blocks: &mut Vec<PageBlock>,
        cx: &mut Context<Self>,
    ) {
        let section = "browserUse";
        if !search.section(section).has_visible() {
            return;
        }
        if search.row_visible(section, "openCodeBrowse") {
            blocks.extend(
                self.open_code_browse_section(p, status, checking, cx)
                    .map(|element| PageBlock::section("openCodeBrowse", element)),
            );
        }
        let show_embedded = search.row_visible(section, "embeddedBrowser");
        blocks.extend(
            self.embedded_browser_section(
                p,
                status,
                checking,
                // The Chromium runtime (CEF) row is on Settings > Browser; this section keeps a
                // line pointing there (tool_sections.rs).
                show_embedded,
                show_embedded,
                cx,
            )
            .map(|element| PageBlock::section("embeddedBrowser", element)),
        );
    }

    /// Settings > Integrations: Floating Capture, the Ghostex CLI, Agent skills and Tools, or a
    /// picked remote machine's integrations.
    #[allow(clippy::too_many_arguments)]
    fn integrations_blocks(
        &mut self,
        p: &SettingsPalette,
        search: &TabSearch,
        status: Option<&Value>,
        checking: bool,
        blocks: &mut Vec<PageBlock>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A remote machine's integrations answer says its platform; this computer's is the build's.
        // The notice waits for that answer, which says when the machine can already make symbolic
        // links (Developer Mode on), so it never flashes before hiding. Where it stood the last time
        // on this computer, its room is there from the first frame.
        let windows = match &self.shown_machine {
            Some(_) => windows_link_notice::is_windows(self.remote.platform().as_deref()),
            None => cfg!(target_os = "windows"),
        };
        let notice_to_come = self.remote.can_create_symlinks().is_none()
            && self.shown_machine.is_none()
            && self.store.read(cx).skeleton_rows(still::LINK_NOTICE, 0) > 0;
        if windows && (notice_to_come || self.remote.can_create_symlinks() == Some(false)) {
            let remote_name = self
                .shown_machine
                .as_ref()
                .map(|_| self.shown_machine_label());
            let machine = self.shown_machine.clone();
            if let Some(notice) = windows_link_notice::render_windows_link_notice(
                p,
                &self.store.clone(),
                machine.as_deref(),
                remote_name.as_deref(),
                cx,
            ) {
                let notice = if notice_to_come {
                    waiting_card(p, notice).into_any_element()
                } else {
                    notice
                };
                blocks.push(PageBlock::section("windowsLinkNotice", notice));
            }
        }
        let section = "integrations";
        if self.shown_machine.is_some() {
            for (anchor, element) in self.remote_sections(p, cx) {
                blocks.push(PageBlock::section(anchor, element));
            }
            blocks.extend(
                self.managed_tools_section(p, cx)
                    .map(|element| PageBlock::section("managedTools", element)),
            );
        } else if search.section(section).has_visible() {
            // Floating Capture's section shows only while its built-in extension is on
            // (CDXC:GhostexCapture 2026-11-18 in official_extensions.rs).
            let capture_on = self.store.read(cx).built_in_extension_on(
                ghostex_settings_catalog::built_in_extensions::FLOATING_CAPTURE,
            );
            if capture_on && search.row_visible(section, "ghostexCapture") {
                blocks.extend(
                    self.ghostex_capture_section(p, cx)
                        .map(|element| PageBlock::section("ghostexCapture", element)),
                );
            }
            if search.row_visible(section, "ghostexCli") {
                blocks.extend(
                    self.cli_section(p, status, checking, cx)
                        .map(|element| PageBlock::section("ghostexCli", element)),
                );
            }
            if search.row_visible(section, "bundledAgentSkills") {
                blocks.extend(
                    self.skills_section(p, status, checking, cx)
                        .map(|element| PageBlock::section("agentSkills", element)),
                );
            }
            // CDXC:Settings 2026-09-30 DECISION: User: "please move the tools list to the bottom of the integrations".
            if search.row_visible(section, "managedTools") {
                blocks.extend(
                    self.managed_tools_section(p, cx)
                        .map(|element| PageBlock::section("managedTools", element)),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detail(job: Value) -> Option<String> {
        install_job(Some(&json!({ "job": job })), "A tool", "job", "plan", None).detail
    }

    /// The reason, else the last line the job wrote, else that it wrote nothing.
    #[test]
    fn a_failed_job_says_why() {
        let failed = |operation: &str, error: &str, output: &str| {
            detail(json!({
                "status": "failed", "operation": operation, "error": error, "output": output,
            }))
        };
        assert_eq!(
            failed("update", "The disk is full", "Downloading\n").as_deref(),
            Some("The last update did not finish: The disk is full"),
        );
        assert_eq!(
            failed("install", "", "Downloading\nUnpacking\n\n").as_deref(),
            Some("The last install did not finish: Unpacking"),
        );
        assert_eq!(
            failed("repair", "", "").as_deref(),
            Some("The last repair did not finish: no output"),
        );
    }
}
