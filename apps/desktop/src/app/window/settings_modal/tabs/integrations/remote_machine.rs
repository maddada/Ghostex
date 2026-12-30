//! The Integrations page with a remote machine picked (../machine_picker.rs): that machine's
//! Ghostex CLI and bundled agent skills from its gxserver's `/api/machineIntegrations`, its Tools
//! from its `/api/managedTools` (tools.rs), Fast Computer Use and SpaceO among them, each
//! in its own section with its skills (tool_sections.rs; CDXC:ManagedTools 2026-10-26 in
//! server/src/managed_tools/desktop_control.rs: Macs only, and an install without its macOS grants
//! says who must allow them). Skills install and uninstall through that gxserver; a skill the machine's platform can't run says so instead
//! of offering an install.
use super::super::super::super::native_modal_kit::{NoticeCard, bind_press};
use super::super::super::fields::action_words::failed_words;
use super::super::super::fields::notice::settings_notice_colors;
use super::super::super::fields::{
    ButtonVariant, ListItemStatus, Off, Wait, say_unread, settings_button, settings_section,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::saves::{Call, Notice, send};
use super::super::super::store::post_store_message;
use super::tool_sections::{self, SkillHome, skill_home};
use super::{
    ICON_DOWNLOAD, ICON_REFRESH, ICON_TERMINAL, ICON_TRASH, IntegrationsTab, RowTitle,
    SKILL_MAIN_BUTTON_WIDTH, Skill, catalog_skills, controls_to_come, ghost_icon_button,
    integration_row, skill_icon, skill_invocation, trycua_name,
};
use gpui::{
    AnyElement, App, Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px,
};
use gpui_component::v_flex;
use serde_json::{Value, json};
use std::time::Duration;

const ENDPOINT: &str = "/api/machineIntegrations";
/// An install downloads the skill from GitHub first.
const TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(super) struct RemoteIntegrations {
    /// The machine's last `status` answer.
    pub(super) status: Option<Value>,
    /// `status` is this visit's own answer.
    own_answer: bool,
    pub(super) error: Option<String>,
    pub(super) loading: bool,
    /// Since when the read under way is waited for.
    wait: Wait,
    /// The skill whose install or uninstall is in flight, or `<skill>:<agent>` for a Fix.
    pub(super) busy_skill: Option<String>,
}

/// A `status` answer like most, which only gives the skeletons their size until the real one.
fn likely_status() -> Value {
    let skills: Vec<Value> = catalog_skills(true)
        .iter()
        .map(|skill| json!({ "skillName": skill.skill_name, "installed": true }))
        .collect();
    json!({ "ghostexCli": { "installed": true }, "skills": skills })
}

/// One skill row's state on the machine.
fn remote_skill<'a>(status: Option<&'a Value>, skill_name: &str) -> Option<&'a Value> {
    status?
        .get("skills")?
        .as_array()?
        .iter()
        .find(|skill| skill.get("skillName").and_then(Value::as_str) == Some(skill_name))
}

impl RemoteIntegrations {
    /// What an earlier visit read of this computer (`None`) or `machine`.
    pub(super) fn last_known(machine: Option<&str>) -> Self {
        Self {
            status: super::last_answer(super::PAGE, machine, "status"),
            ..Default::default()
        }
    }

    /// Takes the machine's answer. What an earlier visit read stays when this one can't, with its
    /// buttons off (`off`).
    fn take(&mut self, result: Result<Value, String>) {
        self.loading = false;
        match result {
            Ok(status) => {
                self.status = Some(status);
                self.own_answer = true;
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    /// Whether the buttons are off: a read or a change is under way, or this visit's couldn't be
    /// read.
    pub(super) fn off(&self, cx: &App) -> Off {
        let failed = self.error.is_some();
        let answered = self.own_answer && !self.loading;
        let reading = self.wait.off(answered, failed, cx);
        reading.or(self.busy_skill.is_some())
    }

    /// The machine's platform from its last answer (`windows`, `macos`, `linux`).
    pub(super) fn platform(&self) -> Option<String> {
        self.status
            .as_ref()?
            .get("platform")?
            .as_str()
            .map(str::to_string)
    }

    /// Whether the machine's last answer says it can already create symbolic links (`Some(true)`);
    /// `None` without an answer: the Developer Mode notice would push the page down.
    pub(super) fn can_create_symlinks(&self) -> Option<bool> {
        self.status
            .as_ref()
            .map(super::super::windows_link_notice::can_create_symlinks)
    }
}

impl IntegrationsTab {
    /// `failed` is the notice's title when this can't be told any more; `None` for a read.
    pub(super) fn remote_request(
        &mut self,
        params: Value,
        failed: Option<String>,
        on_done: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let machine = self.shown_machine.clone();
        self.remote.loading = true;
        cx.notify();
        let notice = |title: String| {
            Notice::new(&self.store, machine.as_deref(), cx)
                .titled(title)
                .when_the_page_cannot()
        };
        let call = Call {
            store: &self.store,
            machine: machine.as_deref(),
            path: ENDPOINT,
            params,
            timeout: TIMEOUT,
            notice: failed.map(notice),
        };
        let (shown, asked) = (machine.clone(), machine.clone());
        send(
            cx.weak_entity(),
            call,
            move |page| page.shown_machine == shown,
            move |page, result, cx| {
                if let Ok(status) = &result {
                    super::keep_answer(super::PAGE, asked.as_deref(), "status", status.clone());
                }
                page.remote.take(result);
                page.remember_lists(cx);
                on_done(page, cx);
            },
            cx,
        );
    }

    /// A picked machine's integrations, or this computer's own answer, which the Developer Mode
    /// notice on Windows (`can_create_symlinks`) and the agent lines under each skill
    /// (skill_agents.rs) read.
    pub(super) fn load_remote_integrations(&mut self, cx: &mut Context<Self>) {
        if !self.remote.loading {
            self.remote.wait = Wait::begin(cx);
        }
        self.remote_request(json!({ "action": "status" }), None, |_, _| {}, cx);
    }

    fn remote_skill_action(
        &mut self,
        action: &'static str,
        skill: String,
        name: String,
        cx: &mut Context<Self>,
    ) {
        self.remote.busy_skill = Some(skill.clone());
        let machine = self.shown_machine_label();
        let failed = match action {
            "installSkill" => failed_words("install", &name),
            _ => failed_words("uninstall", &name),
        };
        self.remote_request(
            json!({ "action": action, "skillName": skill }),
            Some(failed.clone()),
            move |page, cx| {
                page.remote.busy_skill = None;
                let (level, title, description) = match (&page.remote.error, action) {
                    (Some(error), _) => ("warning", failed, error.clone()),
                    (None, "installSkill") => (
                        "success",
                        ghostex_i18n::tr_args("{name} installed", &[("name", &name)]),
                        ghostex_i18n::tr_args(
                            "Agents on {computer} can use it now.",
                            &[("computer", &machine)],
                        ),
                    ),
                    (None, _) => (
                        "success",
                        ghostex_i18n::tr_args("{name} uninstalled", &[("name", &name)]),
                        ghostex_i18n::tr_args(
                            "Removed from {computer}.",
                            &[("computer", &machine)],
                        ),
                    ),
                };
                page.store
                    .update(cx, |store, cx| store.toast(level, &title, &description, cx));
            },
            cx,
        );
    }

    pub(super) fn shown_machine_label(&self) -> String {
        self.shown_machine_name
            .clone()
            .unwrap_or_else(|| ghostex_i18n::tr("the remote machine").to_string())
    }

    /// The sections of a picked remote machine, before its Tools.
    pub(super) fn remote_sections(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Vec<(&'static str, AnyElement)> {
        let machine = self.shown_machine_label();
        // Until the answer: a likely one, with skeletons for what it says.
        let coming = self.remote.status.is_none();
        let status = &self.remote.status.clone().unwrap_or_else(likely_status);
        let mut sections = Vec::new();
        if let Some(line) = self.integrations_unread_line(p, cx) {
            say_unread(line, cx);
        }
        // Ghostex CLI: installed with the machine's Ghostex, so there is nothing to repair from here.
        let cli = status.get("ghostexCli");
        let installed = cli
            .and_then(|cli| cli.get("installed"))
            .and_then(Value::as_bool)
            == Some(true);
        let path = cli
            .and_then(|cli| cli.get("path"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let row = integration_row(
            p,
            "remote-ghostex-cli",
            Some(if coming {
                ListItemStatus::Neutral
            } else if installed {
                ListItemStatus::Success
            } else {
                ListItemStatus::Warning
            }),
            Some(ICON_TERMINAL),
            RowTitle {
                label: "Command line tool".to_string(),
                description: if coming {
                    "Checking…".to_string()
                } else if installed {
                    ghostex_i18n::tr_args(
                        "New terminals on {computer} run {path}.",
                        &[("computer", &machine), ("path", &path)],
                    )
                } else {
                    ghostex_i18n::tr_args(
                        "New terminals on {computer} don't find a ghostex command. Ghostex links it when it installs there; reconnect from Settings > Devices to set it up again.",
                        &[("computer", &machine)],
                    )
                },
                badge: None,
                pill: (!installed).then(|| "Not found".to_string()),
                link: None,
            },
            vec![settings_button(
                p,
                "remote-ghostex-cli-refresh",
                "Refresh",
                Some(ICON_REFRESH),
                ButtonVariant::Ghost,
                self.remote.loading && self.remote.off(cx).dimmed(),
                Some("Checking…".into()),
                |page: &mut Self, _window, cx| page.load_remote_integrations(cx),
                cx,
            )],
        );
        sections.extend(
            settings_section(p, "Ghostex CLI", None, None, vec![row])
                .map(|section| ("ghostexCli", section.into_any_element())),
        );
        if let Some(skills) = self.remote_skills_section(p, Some(status), &machine, cx) {
            sections.push(("agentSkills", skills));
        }
        // The managed tools with their own sections (server/src/managed_tools/desktop_control.rs).
        let mut trycua_rows = self.managed_rows_for(p, &["trycua"], cx);
        let mut spaceo_rows = self.managed_rows_for(p, &["spaceo"], cx);
        // A gxserver from before these tools lists the others without them.
        if trycua_rows.is_empty() && spaceo_rows.is_empty() && self.managed.has_tools() {
            let card = NoticeCard::new(
                "remote-desktop-control-old",
                "titlebar/download.svg",
                ghostex_i18n::tr_args("Update Ghostex on {computer}", &[("computer", &machine)]),
            )
            .body(ghostex_i18n::tr_args(
                "Its Ghostex is too old to install {name} or SpaceO from here.",
                &[("name", &trycua_name())],
            ));
            // Without the machine's id there is nothing to send an update to: the card only says why.
            let card = match self.shown_machine.clone() {
                Some(machine_id) => crate::app::remote_conn::app_update::with_remote_update_action(
                    card,
                    &machine_id,
                    &machine,
                    |op| {
                        let machine_id = machine_id.clone();
                        bind_press(cx, move |page: &mut Self, _window, cx| {
                            post_store_message(
                                &page.store,
                                json!({
                                    "type": "remoteAppUpdate",
                                    "op": op,
                                    "remoteMachineId": machine_id,
                                }),
                                cx,
                            );
                        })
                    },
                ),
                None => card,
            }
            .render(&settings_notice_colors(p));
            sections.push(("remoteGhostexOld", card));
        }
        let grants_note = ghostex_i18n::tr_args(
            "Only someone at {computer} can allow Accessibility and Screen Recording after an install. Macs only.",
            &[("computer", &machine)],
        );
        trycua_rows.extend(self.remote_skill_rows(
            p,
            SkillHome::ComputerBrowserUse,
            Some(status),
            &machine,
            cx,
        ));
        sections.extend(
            settings_section(
                p,
                tool_sections::COMPUTER_BROWSER_USE_TITLE,
                Some(grants_note.clone().into()),
                None,
                trycua_rows,
            )
            .map(|section| ("computerBrowserUse", section.into_any_element())),
        );
        spaceo_rows.extend(self.remote_skill_rows(
            p,
            SkillHome::HiddenScreen,
            Some(status),
            &machine,
            cx,
        ));
        sections.extend(
            settings_section(
                p,
                tool_sections::HIDDEN_SCREEN_TITLE,
                Some(grants_note.into()),
                None,
                spaceo_rows,
            )
            .map(|section| ("hiddenScreen", section.into_any_element())),
        );
        let embedded_rows =
            self.remote_skill_rows(p, SkillHome::EmbeddedBrowser, Some(status), &machine, cx);
        sections.extend(
            settings_section(
                p,
                tool_sections::EMBEDDED_BROWSER_TITLE,
                None,
                None,
                embedded_rows,
            )
            .map(|section| ("embeddedBrowser", section.into_any_element())),
        );
        sections
    }

    /// The rows of the bundled skills that sit in `home` and that this machine's answer lists.
    fn remote_skill_rows(
        &mut self,
        p: &SettingsPalette,
        home: SkillHome,
        status: Option<&Value>,
        machine: &str,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        for skill in catalog_skills(true) {
            if skill_home(&skill.id) != home {
                continue;
            }
            let Some(remote) = remote_skill(status, &skill.skill_name) else {
                continue;
            };
            rows.push(self.remote_skill_row(p, &skill, remote, machine, cx));
        }
        rows
    }

    fn remote_skill_row(
        &mut self,
        p: &SettingsPalette,
        skill: &Skill,
        remote: &Value,
        machine: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = self.remote.off(cx);
        let installed = remote.get("installed").and_then(Value::as_bool) == Some(true);
        let unavailable = remote
            .get("unavailableReason")
            .and_then(Value::as_str)
            .map(str::to_string);
        let mut controls = Vec::new();
        if unavailable.is_none() {
            if installed {
                let skill_name = skill.skill_name.clone();
                let name = skill.name.clone();
                controls.push(ghost_icon_button(
                    p,
                    SharedString::from(format!("remote-skill-uninstall-{}", skill.id)),
                    ICON_TRASH,
                    p.foreground,
                    ghostex_i18n::tr_args(
                        "Uninstall {name} from {computer}",
                        &[("name", &skill.name), ("computer", &machine)],
                    ),
                    busy,
                    "Wait for the current change to finish.".to_string(),
                    move |page, _window, cx| {
                        page.remote_skill_action(
                            "uninstallSkill",
                            skill_name.clone(),
                            name.clone(),
                            cx,
                        )
                    },
                    cx,
                ));
            }
            let skill_name = skill.skill_name.clone();
            let name = skill.name.clone();
            let working = self.remote.busy_skill.as_deref() == Some(skill.skill_name.as_str());
            controls.push(
                v_flex()
                    .flex_shrink_0()
                    .w(px(SKILL_MAIN_BUTTON_WIDTH))
                    .child(settings_button(
                        p,
                        SharedString::from(format!("remote-skill-install-{}", skill.id)),
                        if working {
                            "Working…"
                        } else if installed {
                            "Reinstall"
                        } else {
                            "Install"
                        },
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
                        busy,
                        Some("Wait for the current change to finish.".into()),
                        move |page: &mut Self, _window, cx| {
                            page.remote_skill_action(
                                "installSkill",
                                skill_name.clone(),
                                name.clone(),
                                cx,
                            )
                        },
                        cx,
                    ))
                    .into_any_element(),
            );
        }
        let coming = self.skills_coming();
        let controls = controls_to_come(p, coming, controls);
        let agent_lines = self.skill_agent_lines(p, skill, installed, cx);
        let row = integration_row(
            p,
            &format!("remote-skill-{}", skill.id),
            Some(if installed && !coming {
                ListItemStatus::Success
            } else {
                ListItemStatus::Neutral
            }),
            Some(skill_icon(&skill.id)),
            RowTitle {
                link: (installed && !skill.skill_name.is_empty())
                    .then(|| skill_invocation(p, &skill.skill_name, coming)),
                label: skill.name.clone(),
                description: format!("{}\n\n{}", skill.description, skill.command),
                badge: None,
                pill: unavailable.or_else(|| {
                    skill.requires_cua_driver.then(|| {
                        ghostex_i18n::tr_args("Needs {name} there", &[("name", &trycua_name())])
                    })
                }),
            },
            controls,
        );
        v_flex()
            .w_full()
            .child(row)
            .children(agent_lines)
            .into_any_element()
    }

    fn remote_skills_section(
        &mut self,
        p: &SettingsPalette,
        status: Option<&Value>,
        machine: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let rows = self.remote_skill_rows(p, SkillHome::AgentSkills, status, machine, cx);
        settings_section(
            p,
            "Agent skills",
            Some(
                format!(
                    "{} {}",
                    ghostex_i18n::tr_args(
                        "Installed for every agent on {computer}.",
                        &[("computer", &machine)]
                    ),
                    ghostex_i18n::tr(tool_sections::TOOL_SKILLS_POINTER)
                )
                .into(),
            ),
            None,
            rows.into_iter()
                .map(|row| div().w_full().child(row).into_any_element())
                .collect(),
        )
        .map(IntoElement::into_any_element)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_integrations_stay_when_the_first_read_fails() {
        let known = || RemoteIntegrations {
            status: Some(json!({ "platform": "linux" })),
            ..Default::default()
        };
        let mut page = known();
        page.take(Err("no answer".to_string()));
        assert_eq!(page.platform().as_deref(), Some("linux"));
        assert!(!page.own_answer && page.error.is_some());

        // A failed install later leaves what this visit read.
        let mut page = known();
        page.take(Ok(json!({ "platform": "macos" })));
        page.take(Err("no answer".to_string()));
        assert_eq!(page.platform().as_deref(), Some("macos"));
        assert!(page.own_answer);
    }

    #[test]
    fn a_skill_row_reads_its_own_entry() {
        let status = json!({
            "platform": "linux",
            "skills": [
                { "skillName": "ghostex-cli", "installed": true, "unavailableReason": null },
                { "skillName": "ghostex-spaceo", "installed": false, "unavailableReason": "SpaceO is only available on macOS." },
            ],
        });
        assert_eq!(
            remote_skill(Some(&status), "ghostex-cli")
                .and_then(|skill| skill["installed"].as_bool()),
            Some(true)
        );
        assert_eq!(
            remote_skill(Some(&status), "ghostex-spaceo")
                .and_then(|skill| skill["unavailableReason"].as_str()),
            Some("SpaceO is only available on macOS.")
        );
        assert!(remote_skill(Some(&status), "ghostex-help").is_none());
    }
}
