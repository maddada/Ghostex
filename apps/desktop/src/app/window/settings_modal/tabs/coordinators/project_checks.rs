//! The Coordinators page's Power User Flags: per project, the Reply-length check (with its own
//! line and character limits, shown only while the check is on) and Coordinator reminders, saved
//! in `coordinatorChecksByProject` and read by gxserver on every use
//! (server/src/coordinators/project_checks.rs, which holds the user's decision). A project back on
//! every default is removed from the map, so the section folds away again for someone who is not
//! on Advanced.
use super::super::super::catalog::SettingOption;
use super::super::super::fields::{RowSpec, select_field, setting_row, switch_control};
use super::super::super::model::SettingsTabId;
use super::super::super::page::PageBlock;
use super::super::super::palette::SettingsPalette;
use super::CoordinatorsTab;
use gpui::{AnyElement, Context, SharedString, Window};
use serde_json::{Map, Value, json};

const SETTING_KEY: &str = "coordinatorChecksByProject";
/// Ghostex's own limits (server/src/coordinators/stop_guard.rs): 8 lines; 1,000 visible
/// characters on Coordinator v2, 600 on v1.
const LINE_CHOICES: [u64; 6] = [8, 12, 16, 24, 40, 60];
const CHAR_CHOICES: [u64; 7] = [600, 1_000, 1_500, 2_000, 3_000, 5_000, 8_000];

/// A project the page offers: its id and name (worktrees follow the checkout they came from).
fn projects(hud: Option<&Value>) -> Vec<(String, String)> {
    hud.and_then(|hud| hud.get("projectSettingsProjects"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|project| {
            project
                .get("worktreeParentProjectId")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
        })
        .filter_map(|project| {
            let id = project.get("projectId")?.as_str()?.to_string();
            let name = project
                .get("name")
                .and_then(Value::as_str)
                .filter(|name| !name.is_empty())
                .unwrap_or(&id)
                .to_string();
            (!id.is_empty()).then_some((id, name))
        })
        .collect()
}

fn with_commas(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// The limit choices, with a value set elsewhere (`ghostex settings`) kept in the list.
fn limit_options(choices: &[u64], current: Option<u64>, unit: &str) -> Vec<SettingOption> {
    let mut values: Vec<u64> = choices.to_vec();
    if let Some(current) = current.filter(|value| !values.contains(value)) {
        values.push(current);
        values.sort_unstable();
    }
    let mut options = vec![SettingOption {
        label: "Ghostex's limit".to_string(),
        value: "default".to_string(),
    }];
    options.extend(values.into_iter().map(|value| SettingOption {
        label: format!("{} {unit}", with_commas(value)),
        value: value.to_string(),
    }));
    options
}

impl CoordinatorsTab {
    /// The project the rows change: the one picked here, else the opening window's (or the
    /// checkout it is a worktree of), else the first.
    fn checks_project(&self, projects: &[(String, String)], cx: &Context<Self>) -> Option<String> {
        let has = |id: &str| projects.iter().any(|(project, _)| project == id);
        if has(&self.checks_project) {
            return Some(self.checks_project.clone());
        }
        let store = self.store.read(cx);
        let opening = store
            .request()
            .initial_project_id
            .clone()
            .unwrap_or_default();
        let owner = store
            .hud()
            .and_then(|hud| hud.get("projectSettingsProjects"))
            .and_then(Value::as_array)
            .and_then(|all| {
                all.iter().find(|project| {
                    project.get("projectId").and_then(Value::as_str) == Some(opening.as_str())
                })
            })
            .and_then(|project| project.get("worktreeParentProjectId"))
            .and_then(Value::as_str)
            .filter(|parent| !parent.is_empty())
            .map(str::to_string)
            .unwrap_or(opening);
        if has(&owner) {
            return Some(owner);
        }
        projects.first().map(|(id, _)| id.clone())
    }

    /// Sets (or with `None` removes) one field of `project`'s entry, dropping an entry left on
    /// every default.
    fn set_project_check(
        &mut self,
        project: &str,
        field: &str,
        value: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        let store = self.store.clone();
        let mut all = store
            .read(cx)
            .values()
            .value(SETTING_KEY)
            .as_object()
            .cloned()
            .unwrap_or_default();
        let mut entry: Map<String, Value> = all
            .get(project)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        match value {
            Some(value) => {
                entry.insert(field.to_string(), value);
            }
            None => {
                entry.remove(field);
            }
        }
        entry.retain(|key, value| match key.as_str() {
            "replyLengthCheck" | "reminders" => value != &Value::Bool(true),
            _ => !value.is_null(),
        });
        if entry.is_empty() {
            all.remove(project);
        } else {
            all.insert(project.to_string(), Value::Object(entry));
        }
        store.update(cx, |store, cx| {
            store.update_setting(SETTING_KEY, Value::Object(all), cx)
        });
    }

    /// The Checks per project section, or `None` when no row of it is visible.
    pub(super) fn project_checks_section(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<PageBlock> {
        let (values, search, hud) = {
            let store = self.store.read(cx);
            (
                store.values(),
                store.tab_search(SettingsTabId::Coordinators),
                store.hud().cloned(),
            )
        };
        let visible = |key: &str| search.row_visible("projectChecks", key);
        let projects = projects(hud.as_ref());
        let project = self.checks_project(&projects, cx)?;
        let all = values.value(SETTING_KEY);
        let entry = all.get(&project).cloned().unwrap_or(Value::Null);
        let flag = |key: &str| entry.get(key).and_then(Value::as_bool).unwrap_or(true);
        let limit = |key: &str| {
            entry
                .get(key)
                .and_then(Value::as_f64)
                .filter(|value| *value >= 1.0)
                .map(|value| value.round() as u64)
        };
        let length_check = flag("replyLengthCheck");
        let reminders = flag("reminders");
        let mut rows: Vec<AnyElement> = Vec::new();
        if visible("coordinatorChecksByProject") {
            let options: Vec<SettingOption> = projects
                .iter()
                .map(|(id, name)| SettingOption {
                    label: name.clone(),
                    value: id.clone(),
                })
                .collect();
            rows.push(select_field(
                self,
                p,
                "coordinatorChecksByProject",
                RowSpec::new("Project").description(
                    "The project whose coordinator checks the rows below change. Its worktrees follow it.",
                ),
                None,
                &options,
                &project,
                Some(240.0),
                |page: &mut Self, next, _window, cx| {
                    page.checks_project = next;
                    cx.notify();
                },
                window,
                cx,
            ));
        }
        if visible("coordinatorReplyLengthCheck") {
            let id = SharedString::from("coordinatorReplyLengthCheck");
            let target = project.clone();
            let control = switch_control(
                p,
                SharedString::from("coordinatorReplyLengthCheck-switch"),
                "Reply-length check",
                length_check,
                false,
                None,
                move |page: &mut Self, next, _window, cx| {
                    page.set_project_check(&target, "replyLengthCheck", Some(json!(next)), cx);
                },
                cx,
            );
            rows.push(setting_row(
                p,
                id,
                RowSpec::new("Reply-length check")
                    .description("Ghostex asks a coordinator and its threads to shorten a long reply or put it on a Live page. On is recommended; turn it off only when this project's own rules decide how long replies are.")
                    .modified(!length_check),
                None,
                control,
                cx,
            ));
        }
        // CDXC:Settings 2026-11-14 DECISION (AGENTS.md, Q3107): the limits matter only while the
        // check is on, so they are hidden otherwise.
        if length_check {
            for (key, field, title, choices, unit, description) in [
                (
                    "coordinatorReplyMaxLines",
                    "replyMaxLines",
                    "Most lines",
                    &LINE_CHOICES[..],
                    "lines",
                    "How many lines a reply may have before the check asks to shorten it. Ghostex's limit is 8.",
                ),
                (
                    "coordinatorReplyMaxChars",
                    "replyMaxChars",
                    "Most characters",
                    &CHAR_CHOICES[..],
                    "characters",
                    "How many visible characters a reply may have before the check asks to shorten it. Ghostex's limit is 1,000 (600 on Coordinator v1). With a limit of your own, tables count only by their lines and characters.",
                ),
            ] {
                if !visible(key) {
                    continue;
                }
                let current = limit(field);
                let options = limit_options(choices, current, unit);
                let target = project.clone();
                rows.push(select_field(
                    self,
                    p,
                    key,
                    RowSpec::new(title)
                        .description(description)
                        .dependent()
                        .modified(current.is_some()),
                    None,
                    &options,
                    &current.map_or_else(|| "default".to_string(), |value| value.to_string()),
                    Some(200.0),
                    move |page: &mut Self, next, _window, cx| {
                        let value = next.parse::<u64>().ok().map(|value| json!(value));
                        page.set_project_check(&target, field, value, cx);
                    },
                    window,
                    cx,
                ));
            }
        }
        if visible("coordinatorReminders") {
            let target = project.clone();
            let control = switch_control(
                p,
                SharedString::from("coordinatorReminders-switch"),
                "Coordinator reminders",
                reminders,
                false,
                None,
                move |page: &mut Self, next, _window, cx| {
                    page.set_project_check(&target, "reminders", Some(json!(next)), cx);
                },
                cx,
            );
            rows.push(setting_row(
                p,
                SharedString::from("coordinatorReminders"),
                RowSpec::new("Coordinator reminders")
                    .description("The reminders Ghostex adds under your messages to a coordinator (open questions to close, pages to link, slips from its playbook) and the R# log of your requests. On is recommended; turn it off only when this project's own rules decide how the coordinator works.")
                    .modified(!reminders),
                None,
                control,
                cx,
            ));
        }
        super::super::super::fields::settings_section(
            p,
            "Checks per project",
            Some("What Ghostex adds on top of a project's own rules. The defaults are recommended; change them only for a project whose rules already cover this.".into()),
            None,
            rows,
        )
        .map(|section| PageBlock::section("projectChecks", section))
    }
}
