//! Settings > Background model: the dedicated sub-page under Agents for the small, fast model
//! Ghostex uses for automatic and on-demand background jobs (naming sessions & coordinators,
//! Generate name, Git commit messages, Catch Me Up, untitled board items, GBot memory reflection,
//! and script extensions).
//!
//! Includes:
//! - A `Mode` segmented control (`Auto | Pick model | Off`) with a quiet daily activity line
//!   ("14 runs today · No errors" or last error).
//! - A cascading `Model` row with the pure agent/model picker (no Auto/Off/Custom rows stacked
//!   inside) + a `Test` button that runs a 1-line check and reports speed or the exact CLI error,
//!   plus any active auto-fallback notice or heavy-model warning.
//! - Per-job toggles ("What it runs") so users can disable silent background calls without turning
//!   off on-demand Generate name or Catch Me Up.
//! - Custom background command inside Power User Flags (with a toggle to enable it, and inline
//!   while active).

use super::super::super::native_modal_kit::{MODAL_RADIUS_CONTROL, hsla};
use super::super::catalog::{SettingOption, settings_catalog};
use super::super::fields::model_picker::{ModelPickerConfig, ModelPickerEvent, ModelPickerField};
use super::super::fields::{
    ButtonVariant, CONTROL_HEIGHT, FieldStates, PageAction, RowSpec, SettingsPage, custom_note,
    keep_answer, last_answer, push_power_user_flags, reset_key, segmented_field, setting_row,
    settings_button, settings_section, settings_section_standing, skeleton, text_field,
    toggle_field, toggle_field_with,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::palette::SettingsPalette;
use super::super::rail::{rail_pages, render_no_matches};
use super::super::search::{RowTier, TabSearch, should_show_section, should_show_setting};
use super::super::store::{SettingsStore, store_gxserver_rpc};
use super::agents::model::{
    agents_from_hud, resolve_title_generation_command, title_generation_options,
    title_generation_preview,
};
use ghostex_gx_core::background_model::heavy_pick_warning;
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Div, Entity, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Window, div, px, rgb, svg,
};
use gpui_component::h_flex;
use serde_json::{Value, json};
use std::rc::Rc;
use std::time::Duration;

const TITLE_AGENT: &str = "sessionTitleGenerationAgent";
const TITLE_MODEL: &str = "sessionTitleGenerationModel";
const TITLE_EFFORT: &str = "sessionTitleGenerationEffort";
const CUSTOM_COMMAND: &str = "customSessionTitleGenerationCommand";

const JOB_AUTO_NAME_SESSIONS: &str = "backgroundModelAutoNameSessions";
const JOB_NAME_BOARD_ITEMS: &str = "backgroundModelNameBoardItems";
const JOB_GBOT_MEMORY: &str = "backgroundModelGbotMemory";
const JOB_COMMIT_MESSAGES: &str = "backgroundModelCommitMessages";

const QUICK_TASKS_OFF: &str = "off";
const BACKGROUND_MODEL_AUTO: &str = "auto";
const MODE_MANUAL: &str = "manual";

/// Its name for `keep_answer`.
const PAGE: &str = "backgroundModel";
const ENDPOINT: &str = "/api/titleAgentMenu";
const CALL_TIMEOUT: Duration = Duration::from_secs(10);
const TEST_TIMEOUT: Duration = Duration::from_secs(30);

const SECTION_MODEL: &str = "backgroundModel";
const SECTION_JOBS: &str = "backgroundModelJobs";
const SECTION_CUSTOM: &str = "backgroundModelCustom";

pub(crate) fn background_model_tab_view(
    store: &Entity<SettingsStore>,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    cx.new(|cx| BackgroundModelTab::new(store.clone(), window, cx))
        .into()
}

#[derive(Clone, Debug)]
enum TestOutcome {
    Ok {
        duration_ms: u64,
        agent_label: String,
        fallback_used: bool,
    },
    Err(String),
}

pub(crate) struct BackgroundModelTab {
    store: Entity<SettingsStore>,
    fields: FieldStates,
    active: bool,
    picker: Entity<ModelPickerField>,
    /// The saved pick (`agent|model|effort`) and gxserver's label for it.
    label: Option<(String, Value)>,
    asking_label: Option<String>,
    /// The last key we attempted to fetch a label for, so a failed RPC doesn't retry on every paint.
    label_tried: Option<String>,
    picker_error: Option<String>,
    /// Daily activity counter from gxserver (`runsToday`, `errorsToday`, `lastError`, ...).
    activity: Option<Value>,
    /// This visit's read of it came back without one.
    activity_failed: bool,
    status_asked: bool,
    /// In-flight and most recent Test button result.
    testing: bool,
    test_result: Option<TestOutcome>,
    /// Remembers the last built-in `(agent, model, effort)` so switching Auto/Off and back to
    /// Pick model restores it immediately.
    last_picked: Option<(String, String, String)>,
    row_tier: Option<RowTier>,
}

impl SettingsPage for BackgroundModelTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

fn pick_key(agent: &str, model: &str, effort: &str) -> String {
    format!("{agent}|{model}|{effort}")
}

fn default_text(key: &str) -> String {
    settings_catalog()
        .default_value(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// The Mode row's line about today's runs.
fn activity_hint(activity: Option<&Value>, failed: bool) -> String {
    match activity {
        Some(activity) => format_activity_line(activity),
        None if failed => "Can't be read right now".to_string(),
        None => "Reading…".to_string(),
    }
}

fn format_activity_line(activity: &Value) -> String {
    let runs = activity["runsToday"].as_u64().unwrap_or(0);
    // Broadcast mode masks what the error says.
    let last_error = activity["lastError"]
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(crate::app::screenshot_mode::mask_for_screen);
    let last_error_job = activity["lastErrorJob"]
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty());
    if runs == 0 && last_error.is_none() {
        return "No runs yet today".to_string();
    }
    let today = if runs == 1 {
        ghostex_i18n::tr("1 run today").to_string()
    } else {
        ghostex_i18n::tr_args("{count} runs today", &[("count", &runs.to_string())])
    };
    match (last_error, last_error_job) {
        (Some(error), Some(job)) => {
            format!(
                "{today} · {}",
                ghostex_i18n::tr_args(
                    "Last error ({job}): {error}",
                    &[("job", job), ("error", &error)]
                )
            )
        }
        (Some(error), None) => format!(
            "{today} · {}",
            ghostex_i18n::tr_args("Last error: {error}", &[("error", &error)])
        ),
        (None, _) => format!("{today} · {}", ghostex_i18n::tr("No errors")),
    }
}

fn format_test_outcome(outcome: &TestOutcome) -> String {
    match outcome {
        TestOutcome::Ok {
            duration_ms,
            agent_label,
            fallback_used,
        } => {
            let secs = (*duration_ms as f64) / 1000.0;
            if *fallback_used {
                ghostex_i18n::tr_args(
                    "Working · {seconds}s (via {agent})",
                    &[("seconds", &format!("{secs:.1}")), ("agent", &agent_label)],
                )
            } else {
                ghostex_i18n::tr_args(
                    "Working · {seconds}s",
                    &[("seconds", &format!("{secs:.1}"))],
                )
            }
        }
        TestOutcome::Err(error) => ghostex_i18n::tr_args(
            "Test failed: {error}",
            &[(
                "error",
                &crate::app::screenshot_mode::mask_for_screen(error),
            )],
        ),
    }
}

fn mode_options() -> [SettingOption; 3] {
    [
        SettingOption {
            label: "Auto".to_string(),
            value: BACKGROUND_MODEL_AUTO.to_string(),
        },
        SettingOption {
            label: "Pick model".to_string(),
            value: MODE_MANUAL.to_string(),
        },
        SettingOption {
            label: "Off".to_string(),
            value: QUICK_TASKS_OFF.to_string(),
        },
    ]
}

fn is_manual_agent(agent: &str) -> bool {
    !agent.is_empty()
        && agent != BACKGROUND_MODEL_AUTO
        && agent != QUICK_TASKS_OFF
        && agent != "custom"
}

fn resolved_agent_badge(p: &SettingsPalette, icon_id: Option<&str>, label: &str) -> AnyElement {
    let mut row = h_flex()
        .h(px(CONTROL_HEIGHT))
        .px(px(10.0))
        .gap(px(6.0))
        .items_center()
        .rounded(px(MODAL_RADIUS_CONTROL))
        .border_1()
        .border_color(hsla(p.hairline))
        .bg(hsla(p.foreground_alpha(0.04)))
        .text_size(px(13.0))
        .text_color(hsla(p.foreground));
    if let Some(icon) = icon_id.filter(|icon| !icon.is_empty()) {
        let color = crate::app::helpers::workspace_tab_agent_icon_accent_color(icon);
        let color = if p.light && matches!(color, 0xffffff | 0xedecec) {
            0x27272a
        } else {
            color
        };
        row = row.child(
            svg()
                .path(format!("agent-icons/{icon}.svg"))
                .size(px(14.0))
                .flex_shrink_0()
                .text_color(rgb(color)),
        );
    }
    row.child(label.to_string()).into_any_element()
}

impl BackgroundModelTab {
    fn new(store: Entity<SettingsStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_in(&store, window, |page: &mut Self, _, _window, cx| {
            page.sync_active(cx);
            cx.notify();
        })
        .detach();

        let picker = cx.new(|_| {
            ModelPickerField::new(
                store.clone(),
                ModelPickerConfig {
                    id: "background-model".into(),
                    endpoint: ENDPOINT,
                    menu_op: "menu",
                    pick_op: "pick",
                    extra: None,
                },
            )
            .with_no_agent_hint(
                "No models available. Sign in to your agent in the terminal or turn on another agent in Settings > Agents.",
            )
        });

        cx.subscribe(
            &picker,
            |page: &mut Self, _, event: &ModelPickerEvent, cx| {
                match event {
                    ModelPickerEvent::Picked(answer) => {
                        let pick = &answer["pick"];
                        let text = |key: &str| pick[key].as_str().unwrap_or_default().to_string();
                        let (agent, model, effort) = (text("agent"), text("model"), text("effort"));
                        if agent.is_empty() {
                            return;
                        }
                        page.picker_error = None;
                        page.test_result = None;
                        if is_manual_agent(&agent) {
                            page.last_picked = Some((agent.clone(), model.clone(), effort.clone()));
                        }
                        if answer["label"].is_object() {
                            if answer["label"]["activity"].is_object() {
                                page.activity = Some(answer["label"]["activity"].clone());
                            }
                            let key = pick_key(&agent, &model, &effort);
                            page.know_label(key, answer["label"].clone());
                        }
                        page.save(TITLE_AGENT, json!(agent), cx);
                        page.save(TITLE_MODEL, json!(model), cx);
                        page.save(TITLE_EFFORT, json!(effort), cx);
                    }
                    ModelPickerEvent::Failed(error) => {
                        page.picker_error = Some(error.clone());
                    }
                    ModelPickerEvent::Action(_) => {}
                }
                cx.notify();
            },
        )
        .detach();

        let mut page = Self {
            store,
            fields: FieldStates::default(),
            active: false,
            picker,
            label: last_answer(PAGE, None, "label"),
            asking_label: None,
            label_tried: None,
            picker_error: None,
            activity: last_answer(PAGE, None, "activity"),
            activity_failed: false,
            status_asked: false,
            testing: false,
            test_result: None,
            last_picked: None,
            row_tier: None,
        };
        page.sync_active(cx);
        page
    }

    fn save(&self, key: &str, value: Value, cx: &mut Context<Self>) {
        self.store
            .update(cx, |store, cx| store.update_setting(key, value, cx));
    }

    fn remember_current_manual(&mut self, cx: &Context<Self>) {
        let values = self.store.read(cx).values();
        let options = title_generation_options();
        let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
        let agent = values.choice(TITLE_AGENT, &allowed);
        if is_manual_agent(&agent) {
            let (model, effort) = if values.string(TITLE_AGENT) == agent {
                (values.string(TITLE_MODEL), values.string(TITLE_EFFORT))
            } else {
                (String::new(), String::new())
            };
            self.last_picked = Some((agent, model, effort));
        }
    }

    fn apply_mode(&mut self, mode: &str, cx: &mut Context<Self>) {
        self.remember_current_manual(cx);
        self.picker_error = None;
        self.test_result = None;
        self.label_tried = None;
        match mode {
            BACKGROUND_MODEL_AUTO => {
                self.save(TITLE_AGENT, json!(BACKGROUND_MODEL_AUTO), cx);
                self.save(TITLE_MODEL, json!(""), cx);
                self.save(TITLE_EFFORT, json!(""), cx);
            }
            QUICK_TASKS_OFF => {
                self.save(TITLE_AGENT, json!(QUICK_TASKS_OFF), cx);
                self.save(TITLE_MODEL, json!(""), cx);
                self.save(TITLE_EFFORT, json!(""), cx);
            }
            "custom" => {
                self.save(TITLE_AGENT, json!("custom"), cx);
                self.save(TITLE_MODEL, json!(""), cx);
                self.save(TITLE_EFFORT, json!(""), cx);
            }
            _ => {
                let (agent, model, effort) = self.last_picked.clone().unwrap_or_else(|| {
                    let resolved = self
                        .label
                        .as_ref()
                        .and_then(|(_, label)| label["resolvedAgent"].as_str())
                        .filter(|id| is_manual_agent(id))
                        .map(str::to_owned)
                        .unwrap_or_else(|| {
                            let default_agent = default_text(TITLE_AGENT);
                            if is_manual_agent(&default_agent) {
                                default_agent
                            } else {
                                "claude".to_string()
                            }
                        });
                    (resolved, String::new(), String::new())
                });
                self.save(TITLE_AGENT, json!(agent), cx);
                self.save(TITLE_MODEL, json!(model), cx);
                self.save(TITLE_EFFORT, json!(effort), cx);
            }
        }
        cx.notify();
    }

    fn sync_active(&mut self, cx: &mut Context<Self>) {
        let active = self.store.read(cx).active_tab() == SettingsTabId::BackgroundModel;
        if active == self.active {
            return;
        }
        self.active = active;
        if active {
            self.status_asked = false;
            self.label_tried = None;
            self.refresh_status(cx);
        }
    }

    fn refresh_status(&mut self, cx: &mut Context<Self>) {
        if self.status_asked {
            return;
        }
        self.status_asked = true;
        self.activity_failed = false;
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            ENDPOINT,
            json!({ "op": "status" }),
            CALL_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    // What the last visit knew makes way too: it may be another day's.
                    page.activity = result
                        .as_ref()
                        .ok()
                        .map(|answer| answer["activity"].clone())
                        .filter(Value::is_object);
                    page.activity_failed = page.activity.is_none();
                    cx.notify();
                    if let Ok(answer) = result
                        && answer.is_object()
                    {
                        let agent = answer["agent"].as_str().unwrap_or_default();
                        let model = answer["model"].as_str().unwrap_or_default();
                        let effort = answer["effort"].as_str().unwrap_or_default();
                        if !agent.is_empty() && answer["label"].is_object() {
                            let key = pick_key(agent, model, effort);
                            page.know_label(key, answer["label"].clone());
                        }
                    }
                });
            },
            cx,
        );
    }

    /// The next visit begins with it (`keep_answer`), until its own answer is there.
    fn know_label(&mut self, key: String, label: Value) {
        let label = (key, label);
        keep_answer(PAGE, None, "label", label.clone());
        self.label = Some(label);
    }

    /// The pick's label is on its way, so its button doesn't say half of it meanwhile.
    fn label_coming(&self, key: &str) -> bool {
        self.asking_label.as_deref() == Some(key)
            && self.label.as_ref().is_none_or(|(known, _)| known != key)
    }

    fn ask_label(&mut self, agent: &str, model: &str, effort: &str, cx: &mut Context<Self>) {
        let key = pick_key(agent, model, effort);
        if self.label.as_ref().is_some_and(|(known, _)| *known == key)
            || self.asking_label.as_deref() == Some(key.as_str())
            || self.label_tried.as_deref() == Some(key.as_str())
        {
            return;
        }
        self.asking_label = Some(key.clone());
        self.label_tried = Some(key.clone());
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            ENDPOINT,
            json!({ "op": "label", "agent": agent, "model": model, "effort": effort }),
            CALL_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if page.asking_label.as_deref() == Some(key.as_str()) {
                        page.asking_label = None;
                    }
                    if let Ok(label) = result
                        && label.is_object()
                    {
                        if label["activity"].is_object() {
                            page.activity = Some(label["activity"].clone());
                        }
                        page.know_label(key, label);
                        cx.notify();
                    }
                });
            },
            cx,
        );
    }

    fn run_test(&mut self, cx: &mut Context<Self>) {
        if self.testing {
            return;
        }
        let values = self.store.read(cx).values();
        let options = title_generation_options();
        let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
        let agent = values.choice(TITLE_AGENT, &allowed);
        let (model, effort) = if values.string(TITLE_AGENT) == agent {
            (values.string(TITLE_MODEL), values.string(TITLE_EFFORT))
        } else {
            (String::new(), String::new())
        };
        let custom = values.string(CUSTOM_COMMAND);

        self.testing = true;
        self.test_result = None;
        self.picker_error = None;
        cx.notify();

        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            ENDPOINT,
            json!({
                "op": "test",
                "agent": agent,
                "model": model,
                "effort": effort,
                "customCommand": custom,
            }),
            TEST_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    page.testing = false;
                    match result {
                        Ok(answer) if answer["ok"] == true => {
                            let duration_ms = answer["durationMs"].as_u64().unwrap_or(0);
                            let agent_label =
                                answer["agentLabel"].as_str().unwrap_or("Model").to_string();
                            let fallback_used = answer["fallbackUsed"] == true;
                            if answer["activity"].is_object() {
                                page.activity = Some(answer["activity"].clone());
                            }
                            page.test_result = Some(TestOutcome::Ok {
                                duration_ms,
                                agent_label,
                                fallback_used,
                            });
                        }
                        Ok(answer) => {
                            let message = answer["error"]
                                .as_str()
                                .unwrap_or("Test failed.")
                                .to_string();
                            page.test_result = Some(TestOutcome::Err(message));
                        }
                        Err(error) => {
                            page.test_result = Some(TestOutcome::Err(error));
                        }
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    fn render_model_card(
        &mut self,
        p: &SettingsPalette,
        search: &TabSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let section = search.section(SECTION_MODEL);
        let (values, agents) = {
            let store = self.store.read(cx);
            (store.values(), agents_from_hud(store.hud()))
        };
        let options = title_generation_options();
        let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
        let agent = values.choice(TITLE_AGENT, &allowed);
        let agent_name = options
            .iter()
            .find(|option| option.value == agent)
            .map(|option| option.label.clone())
            .unwrap_or_else(|| agent.clone());
        let is_off = agent == QUICK_TASKS_OFF;
        let is_auto = agent == BACKGROUND_MODEL_AUTO;
        let is_custom = agent == "custom";
        let (model, effort) = if values.string(TITLE_AGENT) == agent {
            (values.string(TITLE_MODEL), values.string(TITLE_EFFORT))
        } else {
            (String::new(), String::new())
        };
        if is_manual_agent(&agent) {
            self.last_picked = Some((agent.clone(), model.clone(), effort.clone()));
        }
        let custom = values.string(CUSTOM_COMMAND);

        let mut rows: Vec<AnyElement> = Vec::new();
        if should_show_setting(&section, "titleGenerationAgent", self.row_tier) {
            self.ask_label(&agent, &model, &effort, cx);
            let key = pick_key(&agent, &model, &effort);
            let known = self
                .label
                .as_ref()
                .filter(|(known, _)| *known == key)
                .map(|(_, label)| label.clone());
            let label_coming = self.label_coming(&key);

            let summary = "Runs small automatic and on-demand jobs: naming sessions & coordinators, Generate name, Git commit messages, Catch Me Up, untitled board items, GBot memory reflection and script extensions.";
            let mode_description = if is_off {
                format!(
                    "{}\n\n{}",
                    ghostex_i18n::tr(summary),
                    ghostex_i18n::tr(
                        "Off: sessions keep the names their agents give them, and on-demand jobs ask you to turn Background model back on."
                    )
                )
            } else if is_auto {
                format!(
                    "{}\n\n{}",
                    ghostex_i18n::tr(summary),
                    ghostex_i18n::tr(
                        "Auto picks the first enabled and installed supported agent on each computer."
                    )
                )
            } else if is_custom {
                format!(
                    "{}\n\n{}",
                    ghostex_i18n::tr(summary),
                    ghostex_i18n::tr(
                        "Custom command runs Custom background command with the prompt on stdin."
                    )
                )
            } else {
                summary.to_string()
            };

            let mut mode_spec = RowSpec::new("Mode").description(mode_description).modified(
                agent != default_text(TITLE_AGENT) || !model.is_empty() || !effort.is_empty(),
            );
            if let Some(activity) = self.activity.as_ref() {
                keep_answer(PAGE, None, "activity", activity.clone());
            }
            mode_spec = mode_spec.hint(activity_hint(self.activity.as_ref(), self.activity_failed));

            let reset: PageAction<Self> = Rc::new(|page: &mut Self, _window, cx| {
                page.test_result = None;
                page.picker_error = None;
                page.label_tried = None;
                for key in [TITLE_AGENT, TITLE_MODEL, TITLE_EFFORT] {
                    let default = settings_catalog()
                        .default_value(key)
                        .cloned()
                        .unwrap_or(Value::Null);
                    page.save(key, default, cx);
                }
            });

            let mode_selected = if is_auto {
                Some(BACKGROUND_MODEL_AUTO)
            } else if is_off {
                Some(QUICK_TASKS_OFF)
            } else if is_custom {
                None
            } else {
                Some(MODE_MANUAL)
            };

            let mode_opts = mode_options();
            rows.push(segmented_field(
                p,
                "titleGenerationAgent",
                mode_spec,
                Some(reset),
                &mode_opts,
                mode_selected,
                is_custom.then(|| custom_note(p)),
                |page: &mut Self, selected, _window, cx| {
                    page.apply_mode(&selected, cx);
                },
                cx,
            ));

            let test_btn = settings_button(
                p,
                "background-model-test",
                if self.testing { "Testing…" } else { "Test" },
                None,
                ButtonVariant::Outline,
                self.testing || is_off,
                is_off.then(|| "Turn Background model on to test it.".into()),
                |page: &mut Self, _window, cx| page.run_test(cx),
                cx,
            );

            if is_manual_agent(&agent) {
                let button_label = known
                    .as_ref()
                    .and_then(|label| label["label"].as_str().map(str::to_owned))
                    .unwrap_or_else(|| agent_name.clone());
                let icon = Some(
                    known
                        .as_ref()
                        .and_then(|label| label["icon"].as_str().map(str::to_owned))
                        .unwrap_or_else(|| agent.clone()),
                );

                let command = resolve_title_generation_command(&agent, &agents, &custom);
                let preview = title_generation_preview(&agent, command.as_deref(), &model, &effort);
                let model_description = ghostex_i18n::tr_args(
                    "Command Ghostex sends:\n{preview}",
                    &[("preview", &preview)],
                );

                let fallback_message = known
                    .as_ref()
                    .and_then(|label| label["fallback"]["message"].as_str().map(str::to_owned));
                // Before the answer by the same rule, so the row doesn't grow when it comes.
                let warning = match &known {
                    Some(label) => label["warning"].as_str().map(str::to_owned),
                    None => heavy_pick_warning(&model, &effort)
                        .map(|warning| ghostex_i18n::tr(warning).to_owned()),
                };

                let mut model_hints: Vec<String> = Vec::new();
                if let Some(error) = self.picker_error.clone() {
                    model_hints.push(crate::app::screenshot_mode::masked_string(error));
                } else if let Some(outcome) = self.test_result.as_ref() {
                    model_hints.push(format_test_outcome(outcome));
                } else if let Some(fallback) = fallback_message {
                    model_hints.push(fallback);
                } else if let Some(warning) = warning {
                    model_hints.push(warning);
                }

                let mut model_spec = RowSpec::new("Model")
                    .dependent()
                    .description(model_description);
                if !model_hints.is_empty() {
                    model_spec = model_spec.hint(model_hints.join("\n"));
                }

                let params = json!({ "agent": agent, "model": model, "effort": effort });
                let picker = self.picker.clone();
                picker.update(cx, |field, _| {
                    field.wait_for_label(label_coming);
                    field.sync(p, button_label, icon, params, false)
                });

                let control = h_flex()
                    .max_w_full()
                    .flex_wrap()
                    .justify_end()
                    .items_center()
                    .gap(px(8.0))
                    .child(picker)
                    .child(test_btn)
                    .into_any_element();

                rows.push(setting_row(
                    p,
                    "titleGenerationModelPicker",
                    model_spec,
                    None,
                    control,
                    cx,
                ));
            } else if is_auto {
                let resolved_id = known
                    .as_ref()
                    .and_then(|label| label["resolvedAgent"].as_str())
                    .filter(|id| !id.is_empty());
                let resolved_name = known
                    .as_ref()
                    .and_then(|label| label["resolvedAgentName"].as_str())
                    .unwrap_or("First available agent");
                let badge = if label_coming {
                    let likely = resolved_agent_badge(p, Some("claude"), "Claude Code");
                    skeleton(p, likely).into_any_element()
                } else {
                    resolved_agent_badge(p, resolved_id, resolved_name)
                };

                let mut auto_spec = RowSpec::new("Model").dependent().description(
                    "Uses the first enabled and installed supported agent on each computer.",
                );
                if let Some(outcome) = self.test_result.as_ref() {
                    auto_spec = auto_spec.hint(format_test_outcome(outcome));
                }

                let control = h_flex()
                    .max_w_full()
                    .flex_wrap()
                    .justify_end()
                    .items_center()
                    .gap(px(8.0))
                    .child(badge)
                    .child(test_btn)
                    .into_any_element();

                rows.push(setting_row(
                    p,
                    "titleGenerationModelAuto",
                    auto_spec,
                    None,
                    control,
                    cx,
                ));
            } else if is_custom && self.row_tier != Some(RowTier::PowerUserFlags) {
                rows.push(self.render_custom_command_row(p, &values, true, window, cx));
                let mut check_spec = RowSpec::new("Test custom command")
                    .dependent()
                    .description("Send a 1-line prompt to your custom background command.");
                if let Some(outcome) = self.test_result.as_ref() {
                    check_spec = check_spec.hint(format_test_outcome(outcome));
                }
                rows.push(setting_row(
                    p,
                    "backgroundModelCustomTest",
                    check_spec,
                    None,
                    test_btn,
                    cx,
                ));
            }
        }

        if rows.is_empty() {
            return None;
        }
        settings_section(p, "Model", None, None, rows)
    }

    fn render_custom_command_row(
        &mut self,
        p: &SettingsPalette,
        values: &super::super::store::SettingsValues,
        dependent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let value = values.string(CUSTOM_COMMAND);
        let description = if ghostex_gx_core::title_command_runs_agy(&value) {
            format!(
                "{}\n\n{}",
                ghostex_i18n::tr(
                    "Run this command with the prompt on stdin when Background model is set to Custom command. It should print only the answer."
                ),
                ghostex_i18n::tr(ghostex_gx_core::TITLE_COMMAND_AGY_REFUSAL)
            )
        } else {
            "Run this command with the prompt on stdin when Background model is set to Custom command. It should print only the answer."
                .to_string()
        };
        let mut spec = RowSpec::new("Custom background command")
            .description(description)
            .modified(value != default_text(CUSTOM_COMMAND));
        if dependent {
            spec = spec.dependent();
        }
        text_field(
            self,
            p,
            CUSTOM_COMMAND,
            spec,
            Some(reset_key::<Self>(CUSTOM_COMMAND)),
            &value,
            Some("my-background-model"),
            None,
            None,
            window,
            cx,
        )
    }

    fn render_jobs_card(
        &mut self,
        p: &SettingsPalette,
        search: &TabSearch,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let section = search.section(SECTION_JOBS);
        let values = self.store.read(cx).values();
        let mut rows: Vec<AnyElement> = Vec::new();

        if should_show_setting(&section, JOB_AUTO_NAME_SESSIONS, self.row_tier) {
            rows.push(toggle_field(
                self,
                p,
                JOB_AUTO_NAME_SESSIONS,
                RowSpec::new("Auto-name sessions & coordinators")
                    .description(
                        "Automatically name sessions when their agent doesn't, and name coordinators from their first request. On-demand Generate name still works while this is off.",
                    )
                    .keyed(&values, JOB_AUTO_NAME_SESSIONS),
                values.bool(JOB_AUTO_NAME_SESSIONS),
                cx,
            ));
        }

        if should_show_setting(&section, JOB_NAME_BOARD_ITEMS, self.row_tier) {
            rows.push(toggle_field(
                self,
                p,
                JOB_NAME_BOARD_ITEMS,
                RowSpec::new("Name untitled board items")
                    .description(
                        "Generate a short task title when you create a board or Beads item without one.",
                    )
                    .keyed(&values, JOB_NAME_BOARD_ITEMS),
                values.bool(JOB_NAME_BOARD_ITEMS),
                cx,
            ));
        }

        if should_show_setting(&section, JOB_GBOT_MEMORY, self.row_tier) {
            rows.push(toggle_field(
                self,
                p,
                JOB_GBOT_MEMORY,
                RowSpec::new("GBot memory reflection")
                    .description(
                        "A few minutes after a GBot finishes a turn, reflect on the conversation and save up to three lasting notes.",
                    )
                    .keyed(&values, JOB_GBOT_MEMORY),
                values.bool(JOB_GBOT_MEMORY),
                cx,
            ));
        }

        if should_show_setting(&section, JOB_COMMIT_MESSAGES, self.row_tier) {
            rows.push(toggle_field(
                self,
                p,
                JOB_COMMIT_MESSAGES,
                RowSpec::new("Git commit messages")
                    .description(
                        "Write commit messages with the Background model when you commit without typing one. Off uses the agent for Ghostex's own prompts instead.",
                    )
                    .keyed(&values, JOB_COMMIT_MESSAGES),
                values.bool(JOB_COMMIT_MESSAGES),
                cx,
            ));
        }

        if rows.is_empty() {
            return None;
        }
        let is_off = values.string(TITLE_AGENT) == QUICK_TASKS_OFF;
        let note = is_off.then(|| {
            SharedString::from(
                "Background model is off above. Turn it back on for automatic naming, board item names and GBot memory reflection to run.",
            )
        });
        settings_section_standing(p, "What it runs", None, note, None, rows)
    }

    fn render_custom_flags_card(
        &mut self,
        p: &SettingsPalette,
        search: &TabSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let section = search.section(SECTION_CUSTOM);
        if !should_show_setting(&section, "customTitleCommand", self.row_tier) {
            return None;
        }
        let values = self.store.read(cx).values();
        let is_custom = values.string(TITLE_AGENT) == "custom";
        let mut rows: Vec<AnyElement> = Vec::new();
        rows.push(toggle_field_with(
            p,
            "useCustomBackgroundCommand",
            RowSpec::new("Use custom background command").description(
                "Run a custom shell command instead of a built-in agent. Turning this off returns to your picked model.",
            ),
            is_custom,
            None,
            |page: &mut Self, enabled, _window, cx| {
                page.apply_mode(if enabled { "custom" } else { MODE_MANUAL }, cx);
            },
            cx,
        ));
        // Already shown inline in the Model card when Custom command is active.
        if !is_custom || search.tab.is_searching {
            rows.push(self.render_custom_command_row(p, &values, true, window, cx));
        }
        settings_section(p, "Custom command", None, None, rows)
    }
}

impl Render for BackgroundModelTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = SettingsTabId::BackgroundModel;
        let (p, search, matching_pages) = {
            let store = self.store.read(cx);
            let search = store.tab_search(tab);
            let matching: Vec<SettingsTabId> =
                rail_pages(store).into_iter().map(|page| page.tab).collect();
            (store.palette(), search, matching)
        };
        let mut blocks: Vec<PageBlock> = Vec::new();
        if search.tab.is_searching && !search.tab.has_visible() {
            let store = self.store.clone();
            blocks.push(PageBlock::plain(render_no_matches(
                &p,
                tab,
                &matching_pages,
                move |tab, _window, cx| {
                    store.update(cx, |store, cx| store.set_active_tab(tab, cx));
                },
            )));
        }
        if !search.tab.is_searching
            && let Some(row) = super::follow_main::follow_main_section(
                self,
                &p,
                "syncAgentDefaults",
                "The background model and the other agent defaults",
                cx,
            )
        {
            blocks.push(PageBlock::section("followMain", row));
        }
        self.row_tier = Some(RowTier::Everyday);
        if should_show_section(&search.section(SECTION_MODEL), None)
            && let Some(section) = self.render_model_card(&p, &search, window, cx)
        {
            blocks.push(PageBlock::section(SECTION_MODEL, section));
        }
        if should_show_section(&search.section(SECTION_JOBS), None)
            && let Some(section) = self.render_jobs_card(&p, &search, cx)
        {
            blocks.push(PageBlock::section(SECTION_JOBS, section));
        }

        if search.tab.is_searching {
            self.row_tier = None;
            if should_show_section(&search.section(SECTION_CUSTOM), None)
                && let Some(section) = self.render_custom_flags_card(&p, &search, window, cx)
            {
                blocks.push(PageBlock::section(SECTION_CUSTOM, section));
            }
        } else {
            self.row_tier = Some(RowTier::PowerUserFlags);
            let mut flag_blocks: Vec<PageBlock> = Vec::new();
            if let Some(section) = self.render_custom_flags_card(&p, &search, window, cx) {
                flag_blocks.push(PageBlock::section(SECTION_CUSTOM, section));
            }
            push_power_user_flags(&self.store, &p, tab, &mut blocks, flag_blocks, cx);
        }
        self.row_tier = None;

        div()
            .size_full()
            .child(settings_page(&self.store, tab, &p, blocks, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::activity_hint;
    use serde_json::json;

    #[test]
    fn the_mode_row_reads_only_until_the_answer() {
        assert_eq!(activity_hint(None, false), "Reading…");
        assert_eq!(activity_hint(None, true), "Can't be read right now");
        let activity = json!({ "runsToday": 2 });
        assert_eq!(
            activity_hint(Some(&activity), false),
            "2 runs today · No errors"
        );
    }

    #[cfg(feature = "modal-demo-snapshot")]
    #[gpui::test]
    fn the_button_waits_for_its_label_on_the_first_visit_only(cx: &mut gpui::TestAppContext) {
        use super::{BackgroundModelTab, pick_key};
        use gpui::AppContext as _;
        let (store, host) = super::super::sync::tests::settings(cx);
        let cx = cx.add_empty_window();
        let key = pick_key("claude", "haiku", "low");
        let open = |cx: &mut gpui::VisualTestContext| {
            let page = cx.update(|window, cx| {
                cx.new(|cx| BackgroundModelTab::new(store.clone(), window, cx))
            });
            page.update(cx, |page, cx| page.ask_label("claude", "haiku", "low", cx));
            page
        };
        let first = open(cx);
        let waits = |page: &gpui::Entity<BackgroundModelTab>, cx: &mut gpui::VisualTestContext| {
            page.read_with(cx, |page, _| page.label_coming(&key))
        };
        assert!(waits(&first, cx));
        let (_, reply) = host
            .borrow_mut()
            .asked
            .pop()
            .expect("the label was asked for");
        cx.update(|_, cx| reply(Ok(json!({ "label": "Claude Haiku Low" })), cx));
        assert!(!waits(&first, cx));
        let next = open(cx);
        assert!(!waits(&next, cx));
    }
}
