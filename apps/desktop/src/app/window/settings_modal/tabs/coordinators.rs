//! Settings > Coordinators: the setup every coordinator shares (the agent, model and effort its
//! threads use by kind of work, what happens when usage runs low, the computers threads may run
//! on), the playbook rows that lived on the Chat page, and each coordinator with whether it follows
//! the newest rules. The setup is gxserver's (`/api/readCoordinatorSettings`,
//! `/api/setCoordinatorSettings`, server/src/coordinators/settings.rs), read when the page opens,
//! every 15 seconds while it is the open page, and after each change.
//!
//! CDXC:Coordinators 2026-12-04 DECISION:
//! User (Q401, Q402): a Coordinators page in Settings under Agents and accounts with Thread models (agent, model and effort for large, focused and simple work), When usage runs low (switch agent, ask me or wait, plus the weekly cap), which computers threads may run on, the playbook, effort level, board and Quiet View rows moved here from the Chat page, and a list of coordinators showing whether each follows the newest rules, with Tell it to re-read (Q400). (Q405) How coordinators work is a link here, never pushed into Needs you. Which accounts threads may use stays on the Accounts page; this page only links to it.
//! SEE-ALSO: packages/settings-catalog/src/pages/coordinators.rs (its search rows), server/src/ghostex_cli/coordinator/work_pick.rs (what `start-thread` does with it).
use super::super::super::native_modal_kit::hsla;
use super::super::catalog::{SettingOption, module, settings_catalog};
use super::super::fields::notice::{is_service_unreachable, service_unreachable_state};
use super::super::fields::{
    ButtonVariant, FieldStates, RowSpec, SettingsPage, reset_key, segmented_field, select_field,
    setting_row, settings_button, settings_section, settings_select, static_note, switch_control,
    toggle_field,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::palette::SettingsPalette;
use super::super::rail::{rail_pages, render_no_matches};
use super::super::store::{SettingsStore, store_gxserver_rpc};
use super::orchestrator_playbook::{
    HasOrchestratorPlaybook, OrchestratorPlaybookState, open_playbook_sheet, open_playbook_view,
    playbook_control, playbook_overrides, preview_arm_switch, preview_opens_editor,
    render_playbook_sheet, render_playbook_view_sheet,
};
use gpui::{
    AnyView, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Task, Window, div, px,
};
use gpui_component::h_flex;
use serde_json::{Value, json};
use std::time::Duration;

const CALL_TIMEOUT: Duration = Duration::from_secs(10);
/// How often the open page reads the coordinators' rules state again.
const REFRESH_EVERY: Duration = Duration::from_secs(15);
/// The agent and model of a Thread models select's value, `<agent>\u{1f}<model>`.
const PICK_SEPARATOR: char = '\u{1f}';
/// The kinds of work: the setup's key, what the page sends, the row's title.
const KINDS: [(&str, &str, &str); 3] = [
    ("large", "large", "Large and complex work"),
    ("hard", "focused", "Hard, focused work"),
    ("simple", "simple", "Simple work"),
];
/// The Thread models selects' widths: every row's model and effort select line up.
const MODEL_SELECT_WIDTH: f32 = 220.0;
const EFFORT_SELECT_WIDTH: f32 = 140.0;
/// Keep every account under: the weekly caps offered, in percent.
const WEEKLY_CAPS: [u32; 5] = [70, 80, 85, 90, 95];

pub(crate) fn coordinators_tab_view(
    store: &Entity<SettingsStore>,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    cx.new(|cx| {
        let mut page = CoordinatorsTab::new(store.clone(), cx);
        page.open_preview_sheet(window, cx);
        page
    })
    .into()
}

pub(crate) struct CoordinatorsTab {
    store: Entity<SettingsStore>,
    fields: FieldStates,
    orchestrator_playbook: OrchestratorPlaybookState,
    /// The last `/api/readCoordinatorSettings` answer.
    view: Option<Value>,
    error: Option<String>,
    /// Changes not yet saved; a read that lands meanwhile keeps the page as it is.
    saving: usize,
    /// Coordinators told to re-read, each with the rules change it was told about
    /// (`project:session@since`): the button shows it went until the coordinator catches up or the
    /// rules change again.
    told: Vec<String>,
    was_active: bool,
    _refresh: Option<Task<()>>,
}

impl SettingsPage for CoordinatorsTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

impl HasOrchestratorPlaybook for CoordinatorsTab {
    fn orchestrator_playbook(&mut self) -> &mut OrchestratorPlaybookState {
        &mut self.orchestrator_playbook
    }
}

fn option(label: impl Into<String>, value: impl Into<String>) -> SettingOption {
    SettingOption {
        label: label.into(),
        value: value.into(),
    }
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// "Claude" for "Claude CLI".
fn agent_name(name: &str) -> &str {
    name.strip_suffix(" CLI").unwrap_or(name)
}

impl CoordinatorsTab {
    fn new(store: Entity<SettingsStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |page: &mut Self, store, cx| {
            let active = store.read(cx).active_tab() == SettingsTabId::Coordinators;
            if active && !page.was_active {
                page.reload(cx);
            }
            page.was_active = active;
            cx.notify();
        })
        .detach();
        let refresh = cx.spawn(async move |page, cx| {
            loop {
                let _ = page.update(cx, |page, cx| {
                    if page.store.read(cx).active_tab() == SettingsTabId::Coordinators {
                        page.reload(cx);
                    }
                });
                cx.background_executor().timer(REFRESH_EVERY).await;
            }
        });
        Self {
            store,
            fields: FieldStates::default(),
            orchestrator_playbook: Default::default(),
            view: None,
            error: None,
            saving: 0,
            told: Vec::new(),
            was_active: true,
            _refresh: Some(refresh),
        }
    }

    /// The preview binary's `orchestrator-playbook…-edit` and `…-armed` states open the overrides
    /// editor, `…-view` the read-only playbook.
    fn open_preview_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.store.read(cx).request().preview_state.clone() else {
            return;
        };
        if !state.starts_with("orchestrator-playbook") {
            return;
        }
        if preview_opens_editor(&state) {
            open_playbook_sheet(self, window, cx);
            if state.ends_with("-armed") {
                preview_arm_switch(self);
            }
        } else if state.ends_with("-view") {
            open_playbook_view(self, window, cx);
        }
    }

    fn rpc_available(&self, cx: &App) -> bool {
        self.store.read(cx).request().gxserver_rpc_available
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.call("/api/readCoordinatorSettings", json!({}), cx);
    }

    /// One change (server/src/coordinators/settings.rs `apply_change`); the answer is the page.
    fn set(&mut self, change: Value, cx: &mut Context<Self>) {
        self.call("/api/setCoordinatorSettings", change, cx);
    }

    fn call(&mut self, path: &'static str, params: Value, cx: &mut Context<Self>) {
        if !self.rpc_available(cx) {
            self.error = Some("Ghostex's background service is not reachable.".to_string());
            cx.notify();
            return;
        }
        let read = path == "/api/readCoordinatorSettings";
        if !read {
            self.saving += 1;
        }
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            path,
            params,
            CALL_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if !read {
                        page.saving = page.saving.saturating_sub(1);
                    }
                    match result {
                        Ok(_) if read && page.saving > 0 => {}
                        Ok(answer) => {
                            page.view = Some(answer);
                            page.error = None;
                            page.forget_caught_up();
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

    /// Drops "Told" for a coordinator that caught up or whose rules changed again since.
    fn forget_caught_up(&mut self) {
        let behind: Vec<String> = self
            .view
            .as_ref()
            .and_then(|view| view["coordinators"].as_array())
            .into_iter()
            .flatten()
            .filter(|coordinator| text(&coordinator["rules"], "state") != "current")
            .map(|coordinator| {
                format!(
                    "{}:{}@{}",
                    text(coordinator, "projectId"),
                    text(coordinator, "sessionId"),
                    text(&coordinator["rules"], "since")
                )
            })
            .collect();
        self.told.retain(|key| behind.contains(key));
    }

    /// Sends the coordinator a message to re-read its rules.
    fn tell_reread(
        &mut self,
        project_id: String,
        session_id: String,
        told_key: String,
        cx: &mut Context<Self>,
    ) {
        let key = told_key;
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/tellCoordinatorReread",
            json!({ "projectId": project_id, "sessionId": session_id }),
            CALL_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    match result {
                        Ok(_) => page.told.push(key),
                        Err(error) => page.error = Some(error),
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Writes the How coordinators work page Ghostex ships and opens it in the browser.
    fn open_flow_page(&mut self, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/readCoordinatorSettings",
            json!({ "flowPage": true }),
            CALL_TIMEOUT,
            move |result, cx| match result {
                Ok(answer) => {
                    let path = text(&answer, "flowPagePath").to_string();
                    // A proper file URL: Windows drive paths and spaces are escaped.
                    if let Ok(url) =
                        gpui::http_client::Url::from_file_path(std::path::Path::new(&path))
                    {
                        cx.open_url(url.as_str());
                    }
                }
                Err(error) => {
                    let _ = this.update(cx, |page, cx| {
                        page.error = Some(error);
                        cx.notify();
                    });
                }
            },
            cx,
        );
    }

    fn agents(&self) -> Vec<Value> {
        self.view
            .as_ref()
            .and_then(|view| view["agents"].as_array().cloned())
            .unwrap_or_default()
    }

    /// The agent · model select's choices: every model of every agent that can start threads.
    fn model_options(&self) -> Vec<SettingOption> {
        let mut options = Vec::new();
        for agent in self.agents() {
            let name = agent_name(text(&agent, "name"));
            let id = text(&agent, "agentId");
            let models = agent["models"].as_array().cloned().unwrap_or_default();
            if models.is_empty() {
                options.push(option(name, format!("{id}{PICK_SEPARATOR}")));
            }
            for model in models {
                options.push(option(
                    format!("{name} · {}", text(&model, "label")),
                    format!("{id}{PICK_SEPARATOR}{}", text(&model, "value")),
                ));
            }
        }
        options
    }

    /// Every effort the picked model has (gxserver's lineup, setup_options.rs `threadEfforts`).
    fn effort_options(&self, pick: &Value) -> Vec<SettingOption> {
        let agent = self
            .agents()
            .into_iter()
            .find(|agent| text(agent, "agentId") == text(pick, "agent"));
        let Some(model) = agent.and_then(|agent| {
            agent["models"]
                .as_array()
                .and_then(|models| {
                    models
                        .iter()
                        .find(|model| text(model, "value") == text(pick, "model"))
                })
                .cloned()
        }) else {
            return Vec::new();
        };
        model["efforts"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|effort| option(text(effort, "label"), text(effort, "value")))
            .collect()
    }

    fn thread_models_section(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<PageBlock> {
        let view = self.view.clone()?;
        let models = self.model_options();
        let search = self.store.read(cx).tab_search(SettingsTabId::Coordinators);
        let mut rows = Vec::new();
        for (key, kind, title) in KINDS {
            if !search.row_visible("models", &format!("coordinatorWork-{kind}")) {
                continue;
            }
            let pick = view["setup"]["work"][key].clone();
            let value = format!(
                "{}{PICK_SEPARATOR}{}",
                text(&pick, "agent"),
                text(&pick, "model")
            );
            let select = settings_select(
                self,
                p,
                SharedString::from(format!("coordinator-work-{kind}-model")),
                &models,
                &value,
                Some(MODEL_SELECT_WIDTH),
                false,
                None,
                move |page: &mut Self, next, _window, cx| {
                    let (agent, model) = next
                        .split_once(PICK_SEPARATOR)
                        .unwrap_or((next.as_str(), ""));
                    let mut work = json!({ "kind": kind, "agent": agent });
                    if !model.is_empty() {
                        work["model"] = json!(model);
                    }
                    page.set(json!({ "work": work }), cx);
                },
                window,
                cx,
            );
            // CDXC:Coordinators 2026-12-07 DECISION:
            // User: "pls make all these 3 same alignment ... also please make them dropdowns so i can pick any effort i want". Each row's effort is a select listing every level the model has, and both selects keep one width in every row; an agent whose launch takes no effort keeps the effort select's room empty so its model select still lines up. Supersedes the three-level segmented control.
            let efforts = self.effort_options(&pick);
            let effort_control = if efforts.is_empty() {
                div().w(px(EFFORT_SELECT_WIDTH)).into_any_element()
            } else {
                settings_select(
                    self,
                    p,
                    SharedString::from(format!("coordinator-work-{kind}-effort")),
                    &efforts,
                    text(&pick, "effort"),
                    Some(EFFORT_SELECT_WIDTH),
                    false,
                    None,
                    move |page: &mut Self, effort, _window, cx| {
                        page.set(json!({ "work": { "kind": kind, "effort": effort } }), cx);
                    },
                    window,
                    cx,
                )
            };
            let control = h_flex()
                .gap(px(10.0))
                .items_center()
                .child(select)
                .child(effort_control)
                .into_any_element();
            rows.push(setting_row(
                p,
                SharedString::from(format!("coordinatorWork-{kind}")),
                RowSpec::new(title),
                None,
                control,
                cx,
            ));
        }
        settings_section(
            p,
            "Thread models",
            Some("What a coordinator starts a thread on for each kind of work. A coordinator uses another only when you ask it to.".into()),
            None,
            rows,
        )
        .map(|section| PageBlock::section("models", section))
    }

    fn low_usage_section(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<PageBlock> {
        let view = self.view.clone()?;
        let low = view["setup"]["lowUsage"].clone();
        let choice = match text(&low, "choice") {
            "switch" => "switch",
            "stay" => "stay",
            _ => "ask",
        };
        let search = self.store.read(cx).tab_search(SettingsTabId::Coordinators);
        let visible = |key: &str| search.row_visible("lowUsage", key);
        let mut rows = Vec::new();
        if visible("coordinatorLowUsage") {
            rows.push(segmented_field(
            p,
            "coordinatorLowUsage",
            RowSpec::new("When an agent runs low").description(match choice {
                "switch" => "Once every account of an agent has little room left, new threads start on the agent you pick below.",
                "stay" => "New threads stay on the same agent and wait for its usage to reset.",
                _ => "The coordinator asks you once before it starts new threads on another agent.",
            }),
            None,
            &[
                option("Switch agent", "switch"),
                option("Ask me", "ask"),
                option("Wait for reset", "stay"),
            ],
            Some(choice),
            None,
            |page: &mut Self, next, _window, cx| page.set(json!({ "lowUsage": next }), cx),
            cx,
        ));
        }
        // CDXC:Settings 2026-11-14 DECISION (AGENTS.md, Q3107): Switch to matters only while
        // Switch agent is picked, so it is hidden otherwise.
        if choice == "switch" && visible("coordinatorLowUsageAgent") {
            let options: Vec<SettingOption> = self
                .agents()
                .iter()
                .map(|agent| {
                    option(
                        format!("{}, matched by kind", agent_name(text(agent, "name"))),
                        text(agent, "agentId"),
                    )
                })
                .collect();
            rows.push(select_field(
                self,
                p,
                "coordinatorLowUsageAgent",
                RowSpec::new("Switch to")
                    .description(
                        "Each kind of work moves to this agent's model and effort for that kind.",
                    )
                    .dependent(),
                None,
                &options,
                text(&low, "otherAgent"),
                Some(240.0),
                |page: &mut Self, next, _window, cx| page.set(json!({ "otherAgent": next }), cx),
                window,
                cx,
            ));
        }
        if visible("coordinatorWeeklyCap") {
            let cap = view["setup"]["weeklyCap"]
                .as_f64()
                .map(|cap| cap.round() as u32);
            let mut caps: Vec<u32> = WEEKLY_CAPS.to_vec();
            if let Some(cap) = cap.filter(|cap| !caps.contains(cap)) {
                caps.push(cap);
                caps.sort_unstable();
            }
            let mut cap_options = vec![option("No cap", "none")];
            cap_options.extend(
                caps.iter()
                    .map(|cap| option(format!("{cap}% of weekly"), cap.to_string())),
            );
            rows.push(select_field(
            self,
            p,
            "coordinatorWeeklyCap",
            RowSpec::new("Keep every account under").description(
                "A new thread never starts on an account that has used this much of its weekly limit.",
            ),
            None,
            &cap_options,
            &cap.map_or_else(|| "none".to_string(), |cap| cap.to_string()),
            Some(200.0),
            |page: &mut Self, next, _window, cx| {
                let cap = next.parse::<u32>().map_or(Value::Null, |cap| json!(cap));
                page.set(json!({ "weeklyCap": cap }), cx);
            },
            window,
            cx,
        ));
        }
        settings_section(p, "When usage runs low", None, None, rows)
            .map(|section| PageBlock::section("lowUsage", section))
    }

    fn computers_section(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<PageBlock> {
        let view = self.view.clone()?;
        let search = self.store.read(cx).tab_search(SettingsTabId::Coordinators);
        let mut rows = Vec::new();
        let computers = if search.row_visible("computers", "coordinatorComputers") {
            view["computers"].as_array().cloned().unwrap_or_default()
        } else {
            Vec::new()
        };
        for computer in computers {
            let name = text(&computer, "name").to_string();
            let allowed = computer["allowed"] != false;
            let label = if computer["local"] == true {
                format!("{name} (this computer)")
            } else {
                name.clone()
            };
            let id = SharedString::from(format!("coordinator-computer-{name}"));
            let control = switch_control(
                p,
                SharedString::from(format!("{id}-switch")),
                label.clone(),
                allowed,
                false,
                None,
                move |page: &mut Self, next, _window, cx| {
                    page.set(
                        json!({ "computer": { "name": name.clone(), "allowed": next } }),
                        cx,
                    );
                },
                cx,
            );
            rows.push(setting_row(p, id, RowSpec::new(label), None, control, cx));
        }
        if search.row_visible("computers", "coordinatorAccounts") {
            let accounts = settings_button(
                p,
                "coordinator-open-accounts",
                "Open Accounts",
                None,
                ButtonVariant::Outline,
                false,
                None,
                |page: &mut Self, _window, cx| {
                    page.store.update(cx, |store, cx| {
                        store.set_active_tab(SettingsTabId::Accounts, cx)
                    });
                },
                cx,
            );
            rows.push(setting_row(
                p,
                "coordinatorAccounts",
                RowSpec::new("Accounts threads may use")
                    .description("Set on each account in Settings > Accounts."),
                None,
                accounts,
                cx,
            ));
        }
        settings_section(
            p,
            "Where threads run",
            Some("Computers a coordinator may start threads on. Connected computers show here once their agents are shared.".into()),
            None,
            rows,
        )
        .map(|section| PageBlock::section("computers", section))
    }

    fn playbook_section(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<PageBlock> {
        let (values, search) = {
            let store = self.store.read(cx);
            (
                store.values(),
                store.tab_search(SettingsTabId::Coordinators),
            )
        };
        let visible = |key: &str| search.row_visible("playbook", key);
        let catalog = settings_catalog();
        let mut rows = Vec::new();
        // CDXC:Coordinators 2026-12-07 SEE-ALSO: the user's "Use Coordinator v2" decision is on `new_coordinator_generation` in server/src/coordinators/versions.rs; gxserver reads the settings key when a coordinator is created.
        if visible("coordinatorUseV2") {
            rows.push(toggle_field(
                self,
                p,
                "coordinatorUseV2",
                RowSpec::new("Use Coordinator v2")
                    .description("New coordinators start on Coordinator v2: work items, an Inbox for what needs you, and Live pages for status. Off, they start on v1. Coordinators you already have keep their version; while this is on, a v1 coordinator offers Upgrade to v2.")
                    .keyed(&values, "coordinatorUseV2"),
                values.bool("coordinatorUseV2"),
                cx,
            ));
        }
        if visible("orchestratorPlaybook") {
            let known = playbook_overrides(self, cx);
            let rpc_available = self.rpc_available(cx);
            let control = playbook_control(
                p,
                "orchestrator-playbook",
                known.as_ref(),
                rpc_available,
                cx,
            );
            rows.push(setting_row(
                p,
                "orchestratorPlaybook",
                RowSpec::new("Coordinator playbook").description(
                    "How your coordinators work: Ghostex's playbook, then your overrides, which they follow over it.",
                ),
                None,
                control,
                cx,
            ));
        }
        if visible("coordinatorFlowPage") {
            let open = settings_button(
                p,
                "coordinator-flow-page",
                "Open",
                None,
                ButtonVariant::Outline,
                !self.rpc_available(cx),
                None,
                |page: &mut Self, _window, cx| page.open_flow_page(cx),
                cx,
            );
            rows.push(setting_row(
                p,
                "coordinatorFlowPage",
                RowSpec::new("How coordinators work").description(
                    "A short page on what a coordinator does for you, in your browser.",
                ),
                None,
                open,
                cx,
            ));
        }
        if visible("orchestratorAllEfforts") {
            rows.push(toggle_field(
                self,
                p,
                "orchestratorAllEfforts",
                RowSpec::new("Every effort level in coordinator pickers")
                    .description("Also lists the levels above XHigh (Max, Ultra and the like) in the coordinator effort pickers, where the agent has them. Coordinators work best on High or XHigh.")
                    .keyed(&values, "orchestratorAllEfforts"),
                values.bool("orchestratorAllEfforts"),
                cx,
            ));
        }
        if visible("coordinatorBoardView") {
            let options = catalog.options(module::SETTINGS, "COORDINATOR_BOARD_VIEW_OPTIONS");
            let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
            let value = values.choice("coordinatorBoardView", &allowed);
            rows.push(segmented_field(
                p,
                "coordinatorBoardView",
                RowSpec::new("Coordinator board opens as")
                    .description("What the Work items button above a coordinator's chat box opens: its lines of work as a list beside the chat, or as columns over the chat, one per group. The switch at the top of either view changes this too.")
                    .keyed(&values, "coordinatorBoardView"),
                Some(reset_key::<Self>("coordinatorBoardView")),
                &options,
                Some(&value),
                None,
                |page: &mut Self, next, _window, cx| {
                    let store = page.store.clone();
                    store.update(cx, |store, cx| {
                        store.update_setting("coordinatorBoardView", json!(next), cx)
                    });
                },
                cx,
            ));
        }
        // CDXC:SessionChat 2026-11-11 SEE-ALSO: Quiet View's user decision is in packages/gx-chat-core/src/transcript/quiet_view.rs.
        if visible("chatQuietViewCoordinators") {
            rows.push(toggle_field(
                self,
                p,
                "chatQuietViewCoordinators",
                RowSpec::new("Coordinators open in Quiet View")
                    .description("A coordinator's chat shows your messages, its replies, pages and questions, and folds everything between two replies (reports from threads, messages it sent, tool calls) into one line you can click open. A chat's own choice in More actions > View comes first.")
                    .keyed(&values, "chatQuietViewCoordinators"),
                values.bool("chatQuietViewCoordinators"),
                cx,
            ));
        }
        // CDXC:Coordinators 2026-12-06 DECISION: User (Q639 Option A, work-items review Card 3).
        if visible("coordinatorAnswersAsLivePages") {
            rows.push(toggle_field(
                self,
                p,
                "coordinatorAnswersAsLivePages",
                RowSpec::new("Answers as Live pages")
                    .description("Remind coordinators to put long replies and status reports on a Live page instead of writing walls of text in chat.")
                    .keyed(&values, "coordinatorAnswersAsLivePages"),
                values.bool("coordinatorAnswersAsLivePages"),
                cx,
            ));
        }
        settings_section(p, "Playbook", None, None, rows)
            .map(|section| PageBlock::section("playbook", section))
    }

    fn coordinators_section(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<PageBlock> {
        let view = self.view.clone()?;
        let coordinators = view["coordinators"].as_array().cloned().unwrap_or_default();
        if coordinators.is_empty() {
            return settings_section(
                p,
                "Your coordinators",
                None,
                None,
                vec![static_note(
                    p,
                    "No coordinators yet. Start one from a project's New menu.",
                    false,
                )],
            )
            .map(|section| PageBlock::section("coordinators", section));
        }
        let mut rows = Vec::new();
        for coordinator in coordinators {
            let project_id = text(&coordinator, "projectId").to_string();
            let session_id = text(&coordinator, "sessionId").to_string();
            let key = format!("{project_id}:{session_id}");
            let title = match text(&coordinator, "title") {
                "" => "Coordinator",
                title => title,
            }
            .to_string();
            let rules = &coordinator["rules"];
            let behind = text(rules, "state") != "current";
            let state = if !behind {
                "Rules up to date".to_string()
            } else {
                let since = text(rules, "since");
                match (text(rules, "state"), when(since)) {
                    ("unread", _) => "Has not read its rules yet".to_string(),
                    (_, Some(day)) => format!("Rules changed {day}, not read yet"),
                    _ => "Rules changed, not read yet".to_string(),
                }
            };
            // The version is answered by gxserver from 2026-12-07 on (coordinators/versions.rs).
            let state = match text(&coordinator, "version") {
                "" => state,
                version => format!("Coordinator {version} · {state}"),
            };
            let told_key = format!("{key}@{}", text(rules, "since"));
            let told = self.told.contains(&told_key);
            let id = SharedString::from(format!("coordinator-rules-{key}"));
            let mut control = h_flex().gap(px(10.0)).items_center().child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(p.muted))
                    .child(state),
            );
            if behind {
                control = control.child(settings_button(
                    p,
                    SharedString::from(format!("{id}-tell")),
                    if told { "Told" } else { "Tell it to re-read" },
                    None,
                    ButtonVariant::Outline,
                    told,
                    None,
                    move |page: &mut Self, _window, cx| {
                        page.tell_reread(
                            project_id.clone(),
                            session_id.clone(),
                            told_key.clone(),
                            cx,
                        )
                    },
                    cx,
                ));
            }
            rows.push(setting_row(
                p,
                id,
                RowSpec::new(title).readout(text(&coordinator, "project").to_string()),
                None,
                control.into_any_element(),
                cx,
            ));
        }
        settings_section(p, "Your coordinators", None, None, rows)
            .map(|section| PageBlock::section("coordinators", section))
    }
}

/// "2 Dec" for an ISO time.
fn when(iso: &str) -> Option<String> {
    let date = iso.get(..10)?;
    let mut parts = date.split('-');
    let (_, month, day) = (parts.next()?, parts.next()?, parts.next()?);
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .get(month.parse::<usize>().ok()?.checked_sub(1)?)?;
    Some(format!("{} {month}", day.parse::<u32>().ok()?))
}

impl Render for CoordinatorsTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = SettingsTabId::Coordinators;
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
        if search.tab.is_searching && !search.has_matches() {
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
        if self.error.as_deref().is_some_and(is_service_unreachable) {
            blocks.push(PageBlock::plain(service_unreachable_state(
                &p,
                "coordinators-unreachable",
                |page: &mut Self, _window, cx| page.reload(cx),
                cx,
            )));
        } else if let Some(error) = self.error.clone() {
            let retry = settings_button(
                &p,
                "coordinators-retry",
                "Try again",
                Some("modals/settings/refresh.svg"),
                ButtonVariant::Outline,
                false,
                None,
                |page: &mut Self, _window, cx| page.reload(cx),
                cx,
            );
            blocks.push(PageBlock::plain(
                h_flex()
                    .w_full()
                    .gap(px(12.0))
                    .items_center()
                    .child(div().flex_1().min_w_0().child(static_note(&p, error, true)))
                    .child(retry),
            ));
        }
        let shown = |section: &str| {
            let result = search.section(section);
            !result.is_searching || result.has_visible()
        };
        if self.view.is_none() && self.error.is_none() {
            blocks.push(PageBlock::plain(static_note(
                &p,
                "Reading the coordinator setup…",
                false,
            )));
        }
        if self.view.is_some() {
            if shown("models") {
                blocks.extend(self.thread_models_section(&p, window, cx));
            }
            if shown("lowUsage") {
                blocks.extend(self.low_usage_section(&p, window, cx));
            }
            if shown("computers") {
                blocks.extend(self.computers_section(&p, cx));
            }
        }
        if shown("playbook") {
            blocks.extend(self.playbook_section(&p, cx));
        }
        if self.view.is_some() && shown("coordinators") {
            blocks.extend(self.coordinators_section(&p, cx));
        }
        let instructions = render_playbook_sheet(self, &p, window, cx);
        let playbook_view = render_playbook_view_sheet(self, &p, window, cx);
        div()
            .size_full()
            .child(settings_page(&self.store, tab, &p, blocks, cx))
            .children(instructions)
            .children(playbook_view)
    }
}
