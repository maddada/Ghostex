//! Settings > Coordinators: the setup every coordinator shares (the agent, model and effort its
//! threads use by kind of work, what happens when usage runs low, the computers threads may run
//! on), and the playbook rows that lived on the Chat page. The setup is gxserver's (`/api/readCoordinatorSettings`,
//! `/api/setCoordinatorSettings`, server/src/coordinators/settings.rs), read when the page opens,
//! every 15 seconds while it is the open page, and after each change. With another computer picked
//! at the top (machine_picker.rs) the setup rows read and save that computer's setup through its
//! gxserver (`store_machine_gxserver_rpc`, remote_conn/settings_rpc.rs).
//!
//! CDXC:Coordinators 2026-12-18 DECISION:
//! User (issue #1814, Live page Q1932 "picker=all"): the "Editing settings for" computer picker goes on every per-computer Settings page, Coordinators first, so the setup a coordinator on another computer follows can be changed from here. Supersedes the same day's line that only named this computer. The Playbook rows are this computer's own Settings, so with another computer picked the page says where to change them instead of showing this computer's.
//!
//! CDXC:Coordinators 2026-12-08 DECISION:
//! User (Q401, Q402): a Coordinators page in Settings under Agents and accounts with Thread models (agent, model and effort for large, focused and simple work), When usage runs low (switch agent, ask me or wait, plus the weekly cap), which computers threads may run on, and the playbook, effort level, board and Quiet View rows moved here from the Chat page. (Q405) How coordinators work is a link here, never pushed into Needs you. Which accounts threads may use stays on the Accounts page; this page only links to it. Since 2026-12-08 (user: "remove this section please", "remove this setting we dont need it, lets adhere to the rules of coordinator v2") the page has no Your coordinators list with Tell it to re-read (Q400, superseded) and no Answers as Live pages switch.
//! SEE-ALSO: packages/settings-catalog/src/pages/coordinators.rs (its search rows), server/src/ghostex_cli/coordinator/work_pick.rs (what `start-thread` does with it).
use super::super::catalog::{SettingOption, module, settings_catalog};
use super::super::fields::notice::{is_service_unreachable, service_unreachable_state};
use super::super::fields::{
    ButtonVariant, FieldStates, RowSpec, SettingsPage, reset_key, segmented_field, select_field,
    setting_row, settings_button, settings_section, static_note, switch_control, toggle_field,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::palette::SettingsPalette;
use super::super::rail::{rail_pages, render_no_matches};
use super::super::store::{SettingsStore, store_gxserver_rpc, store_machine_gxserver_rpc};
use super::customize_coordinator_modal::{
    CoordinatorModeKind, CustomizeCoordinatorState, HasCustomizeCoordinator,
    customize_coordinator_control, ensure_summary_loaded, open_customize_sheet, preview_arm_switch,
    preview_opens_customize, render_customize_sheet,
};
use super::{HoldsUnsavedInput, machine_picker};
use gpui::{
    AnyView, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Task, Window, div, px,
};

mod copy_from;
mod work_picker;
use gpui_component::h_flex;
use serde_json::{Value, json};
use std::time::Duration;

const CALL_TIMEOUT: Duration = Duration::from_secs(10);
/// How often the open page reads the coordinator setup again (computers come and go).
const REFRESH_EVERY: Duration = Duration::from_secs(15);
/// The kinds of work: the setup's key, what the page sends, the row's title.
const KINDS: [(&str, &str, &str); 3] = [
    ("large", "large", "Large and complex work"),
    ("hard", "focused", "Hard, focused work"),
    ("simple", "simple", "Simple work"),
];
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
    customize: CustomizeCoordinatorState,
    /// Copy from <main> (coordinators/copy_from.rs).
    copy: copy_from::CopyState,
    /// The Thread models rows' pickers (coordinators/work_picker.rs).
    work_pickers: work_picker::WorkPickers,
    /// The last `/api/readCoordinatorSettings` answer.
    view: Option<Value>,
    /// The computer the page shows (`None` is this computer) and its name.
    machine: Option<String>,
    machine_name: Option<String>,
    error: Option<String>,
    /// Changes not yet saved; a read that lands meanwhile keeps the page as it is.
    saving: usize,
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

impl HasCustomizeCoordinator for CoordinatorsTab {
    fn customize_coordinator(&mut self) -> &mut CustomizeCoordinatorState {
        &mut self.customize
    }
}

impl HoldsUnsavedInput for CoordinatorsTab {
    fn holds_unsaved_input(&self, _cx: &App) -> bool {
        self.customize.is_open()
    }
}

fn option(label: impl Into<String>, value: impl Into<String>) -> SettingOption {
    SettingOption {
        label: label.into(),
        value: value.into(),
    }
}

/// Choices of a number, with the saved one among them when it isn't one of the usual.
fn number_options(usual: &[u64], saved: u64, label: impl Fn(u64) -> String) -> Vec<SettingOption> {
    let mut numbers = usual.to_vec();
    if !numbers.contains(&saved) {
        numbers.push(saved);
        numbers.sort_unstable();
    }
    numbers
        .into_iter()
        .map(|number| option(label(number), number.to_string()))
        .collect()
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
                machine_picker::request_machine_states(&page.store, cx);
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
        let work_pickers = work_picker::work_pickers(&store, cx);
        Self {
            store,
            fields: FieldStates::default(),
            customize: Default::default(),
            copy: Default::default(),
            work_pickers,
            view: None,
            machine: None,
            machine_name: None,
            error: None,
            saving: 0,
            was_active: true,
            _refresh: Some(refresh),
        }
    }

    /// The preview binary's `orchestrator-playbook…` states open the Customize Coordinator modal
    /// (in Ghostex, Custom, Guards, or Preview view).
    fn open_preview_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.store.read(cx).request().preview_state.clone() else {
            return;
        };
        if !preview_opens_customize(&state) {
            return;
        }
        let initial_mode = if state.ends_with("-custom") {
            Some(CoordinatorModeKind::Custom)
        } else {
            None
        };
        let open_preview_tab = state.ends_with("-view");
        let open_guards_tab = state.ends_with("-guards");
        open_customize_sheet(
            self,
            initial_mode,
            open_preview_tab,
            open_guards_tab,
            window,
            cx,
        );
        if state.ends_with("-armed") {
            preview_arm_switch(self);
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
        if self.machine.is_none()
            && super::follow_main::refuses_while_main_offline(
                &self.store,
                &["coordinatorWork-large", "coordinatorLowUsage"],
                cx,
            )
        {
            cx.notify();
            return;
        }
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
        let machine = self.machine.clone();
        store_machine_gxserver_rpc(
            &self.store.clone(),
            self.machine.clone().as_deref(),
            path,
            params,
            CALL_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if !read {
                        page.saving = page.saving.saturating_sub(1);
                    }
                    // An answer from the computer shown before the picker changed.
                    if page.machine != machine {
                        return;
                    }
                    match result {
                        Ok(_) if read && page.saving > 0 => {}
                        Ok(answer) => {
                            page.view = Some(answer);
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
                    #[cfg(not(ghostex_web))]
                    if let Ok(url) =
                        gpui::http_client::Url::from_file_path(std::path::Path::new(&path))
                    {
                        cx.open_url(url.as_str());
                    }
                    // A browser page cannot open a file on the computer that runs gxserver.
                    #[cfg(ghostex_web)]
                    let _ = this.update(cx, |page, cx| {
                        page.error = Some(format!(
                            "Open {path} on the computer to read how coordinators work."
                        ));
                        cx.notify();
                    });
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

    /// Follows the picker: a newly picked computer clears the page and reads its setup.
    fn follow_picked_machine(&mut self, cx: &mut Context<Self>) {
        let choice = machine_picker::picked_machine_choice(&self.store, cx);
        let machine = choice.as_ref().and_then(|choice| choice.machine_id.clone());
        self.machine_name = choice.map(|choice| choice.name);
        if machine == self.machine {
            return;
        }
        self.machine = machine.clone();
        self.view = None;
        self.error = None;
        self.reset_copy();
        for picker in self.work_pickers.clone() {
            picker.update(cx, |picker, _| picker.set_machine(machine.clone()));
        }
        self.reload(cx);
    }

    fn picker_block(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<PageBlock> {
        let actions = self.copy_action(p, window, cx);
        let rows = self.copy_rows(p, cx);
        let picker = machine_picker::render_machine_picker_with(
            self,
            p,
            &self.store.clone(),
            |shown| {
                match shown {
                Some(name) => format!(
                    "Showing the coordinator setup on {name}. Coordinators running on {name} start threads with it."
                ),
                None => "A coordinator uses the setup of the computer it runs on. Pick a connected computer to change its setup.".to_string(),
            }
            },
            actions,
            rows,
            window,
            cx,
        )?;
        Some(PageBlock::plain(picker))
    }

    fn agents(&self) -> Vec<Value> {
        self.view
            .as_ref()
            .and_then(|view| view["agents"].as_array().cloned())
            .unwrap_or_default()
    }

    fn thread_models_section(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<PageBlock> {
        let view = self.view.clone()?;
        let search = self.store.read(cx).tab_search(SettingsTabId::Coordinators);
        let mut rows = Vec::new();
        for (index, (key, kind, title)) in KINDS.into_iter().enumerate() {
            if !search.row_visible("models", &format!("coordinatorWork-{kind}")) {
                continue;
            }
            let pick = view["setup"]["work"][key].clone();
            rows.push(self.work_pick_row(p, index, kind, title, &pick, cx));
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
        // Another computer's rows carry other ids, so this computer's "From <main>" line
        // (fields/primary_line.rs) stays off them.
        let remote = self.machine.is_some();
        let row_id = |local: &'static str, other: &'static str| if remote { other } else { local };
        let mut rows = Vec::new();
        if visible("coordinatorLowUsage") {
            rows.push(segmented_field(
            p,
            row_id("coordinatorLowUsage", "coordinatorLowUsage-remote"),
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
                row_id(
                    "coordinatorLowUsageAgent",
                    "coordinatorLowUsageAgent-remote",
                ),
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
            row_id("coordinatorWeeklyCap", "coordinatorWeeklyCap-remote"),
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

    /// Where threads run: a rule per computer, when the user counts as away, and what stays free.
    ///
    /// CDXC:FreeComputers 2026-12-23 DECISION:
    /// User, answering "Knowing which computers are free for agents": each computer is Always, Only when I'm away or Never ("When agents may start work on each computer"), with "I'm away after" and what to keep free of memory and storage. They replace the on/off switch a computer had here; a connected computer on an older Ghostex, whose setup this page can show, still gets its switches.
    /// SEE-ALSO: server/src/free_computers/rules.rs
    fn computers_section(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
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
            if let Some(rule) = computer["rule"].as_str() {
                let server = computer["serverId"].clone();
                let mut spec = RowSpec::new(label);
                if computer["offline"] == true {
                    spec = spec.description("Not connected now.");
                }
                rows.push(select_field(
                    self,
                    p,
                    id,
                    spec,
                    None,
                    &[
                        option("Always", "always"),
                        option("Only when I'm away", "away"),
                        option("Never", "never"),
                    ],
                    rule,
                    Some(200.0),
                    move |page: &mut Self, next, _window, cx| {
                        page.set(
                            json!({ "computer": { "serverId": server.clone(), "name": name.clone(), "rule": next } }),
                            cx,
                        );
                    },
                    window,
                    cx,
                ));
                continue;
            }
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
        let remote = self.machine.is_some();
        let row_id = |local: &'static str, other: &'static str| if remote { other } else { local };
        // "I'm away after" matters only while a computer waits for it (AGENTS.md, Q3107).
        let waits = view["computers"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| row["rule"] == "away"));
        if let Some(minutes) = view["awayAfterMinutes"]
            .as_u64()
            .filter(|_| waits && search.row_visible("computers", "coordinatorAwayAfter"))
        {
            let options = number_options(&[5, 10, 15, 30, 60], minutes, |n| format!("{n} minutes"));
            rows.push(select_field(
                self,
                p,
                row_id("coordinatorAwayAfter", "coordinatorAwayAfter-remote"),
                RowSpec::new("I'm away after")
                    .description("Without mouse or keyboard input. A locked or sleeping screen counts at once.")
                    .dependent(),
                None,
                &options,
                &minutes.to_string(),
                Some(200.0),
                |page: &mut Self, next, _window, cx| {
                    if let Ok(minutes) = next.parse::<u64>() {
                        page.set(json!({ "awayAfterMinutes": minutes }), cx);
                    }
                },
                window,
                cx,
            ));
        }
        for (key, id, title, field, choices) in [
            (
                "coordinatorKeepMemoryFree",
                row_id(
                    "coordinatorKeepMemoryFree",
                    "coordinatorKeepMemoryFree-remote",
                ),
                "Keep memory free",
                "memoryGb",
                [0, 2, 4, 8, 16],
            ),
            (
                "coordinatorKeepStorageFree",
                row_id(
                    "coordinatorKeepStorageFree",
                    "coordinatorKeepStorageFree-remote",
                ),
                "Keep storage free",
                "storageGb",
                [0, 10, 20, 50, 100],
            ),
        ] {
            let Some(now) = view["keepFree"][field]
                .as_u64()
                .filter(|_| search.row_visible("computers", key))
            else {
                continue;
            };
            let options = number_options(&choices, now, |n| match n {
                0 => "Nothing".to_string(),
                n => format!("{n} GB"),
            });
            rows.push(select_field(
                self,
                p,
                id,
                RowSpec::new(title)
                    .description("No thread starts on a computer with less than this left."),
                None,
                &options,
                &now.to_string(),
                Some(200.0),
                move |page: &mut Self, next, _window, cx| {
                    if let Ok(gb) = next.parse::<u64>() {
                        page.set(json!({ "keepFree": { (field): gb } }), cx);
                    }
                },
                window,
                cx,
            ));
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
            Some("When agents may start work on each computer. Connected computers show here once their agents are shared.".into()),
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
                    .description("New coordinators start on Coordinator v2: work items, an Inbox for what needs you, and Live pages for status. Off, they start on v1. Coordinators you already have keep their version; while this is on, a v1 coordinator shows Coordinator v2 is out! above its chat box.")
                    .keyed(&values, "coordinatorUseV2"),
                values.bool("coordinatorUseV2"),
                cx,
            ));
        }
        if visible("coordinatorContinueWorkersAfterRestart") {
            rows.push(toggle_field(
                self,
                p,
                "coordinatorContinueWorkersAfterRestart",
                RowSpec::new("Continue worker threads after Ghostex closes")
                    .description("Worker threads that were working when Ghostex or the computer closed continue by themselves when it starts again, compacting long ones first. Off, their coordinator asks you first with Continue and Not now.")
                    .keyed(&values, "coordinatorContinueWorkersAfterRestart"),
                values.bool("coordinatorContinueWorkersAfterRestart"),
                cx,
            ));
        }
        if visible("closeFinishedWorkers") {
            rows.push(toggle_field(
                self,
                p,
                "closeFinishedWorkers",
                RowSpec::new("Close finished workers")
                    .description("A worker's chat closes by itself two hours after it finishes. Anything it still needs from you goes to your Inbox first. Pinned chats and chats with unmerged work stay open, and a closed chat opens again with its history.")
                    .keyed(&values, "closeFinishedWorkers"),
                values.bool("closeFinishedWorkers"),
                cx,
            ));
        }
        if visible("orchestratorPlaybook") {
            let summary = ensure_summary_loaded(self, cx);
            let rpc_available = self.rpc_available(cx);
            let control = customize_coordinator_control(
                p,
                "orchestrator-playbook",
                summary.as_deref(),
                rpc_available,
                cx,
            );
            rows.push(setting_row(
                p,
                "orchestratorPlaybook",
                RowSpec::new("Customize coordinator").description(
                    "Switch between Ghostex Coordinator v2 and a Custom Coordinator, edit playbook sections, worker rules and guards per project, or edit as markdown files.",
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
        if visible("coordinatorBoardView") {
            let options = catalog.options(module::SETTINGS, "COORDINATOR_BOARD_VIEW_OPTIONS");
            let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
            let value = values.choice("coordinatorBoardView", &allowed);
            rows.push(segmented_field(
                p,
                "coordinatorBoardView",
                RowSpec::new("Coordinator board opens as")
                    .description("What the Work button at the top of the window opens for a coordinator: its lines of work as a list beside the chat, or as columns over the chat, one per group. The switch at the top of either view changes this too.")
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
        settings_section(p, "Playbook", None, None, rows)
            .map(|section| PageBlock::section("playbook", section))
    }
}

impl CoordinatorsTab {
    /// On the main computer, with another computer picked that follows it (follow_main.rs).
    fn picked_follows_this(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let name = super::machine_picker::picked_machine_choice(&self.store.clone(), cx)?.name;
        super::follow_main::picked_follows_this_section(
            self,
            p,
            "syncCoordinator",
            "Thread models, When usage runs low and the playbook",
            &name,
            cx,
        )
    }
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
        self.follow_picked_machine(cx);
        let mut blocks: Vec<PageBlock> = Vec::new();
        if !search.tab.is_searching {
            blocks.extend(self.picker_block(&p, window, cx));
            if self.machine.is_none()
                && let Some(row) = super::follow_main::follow_main_section(
                    self,
                    &p,
                    "syncCoordinator",
                    "Thread models, When usage runs low and the playbook",
                    cx,
                )
            {
                blocks.push(PageBlock::section("followMain", row));
            }
            if self.machine.is_some()
                && let Some(note) = self.picked_follows_this(&p, cx)
            {
                blocks.push(PageBlock::section("followMain", note));
            }
        }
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
                blocks.extend(self.thread_models_section(&p, cx));
            }
            if shown("lowUsage") {
                blocks.extend(self.low_usage_section(&p, window, cx));
            }
            if shown("computers") {
                blocks.extend(self.computers_section(&p, window, cx));
            }
        }
        if let Some(name) = self.machine_name.clone().filter(|_| self.machine.is_some()) {
            if shown("playbook") {
                blocks.push(PageBlock::plain(static_note(
                    &p,
                    format!("The Playbook settings are kept by each computer. Change them in Settings on {name}."),
                    false,
                )));
            }
        } else if shown("playbook") {
            blocks.extend(self.playbook_section(&p, cx));
        }
        let customize_sheet = render_customize_sheet(self, &p, window, cx);
        div()
            .size_full()
            .child(settings_page(&self.store, tab, &p, blocks, cx))
            .children(customize_sheet)
    }
}
