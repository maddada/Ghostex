//! Settings > Autopilot: the switch, which sessions it covers, what it does while you are away,
//! the supervisor, and what it did (autopilot_log.rs). Everything here is gxserver's (`/api/autopilot`,
//! server/src/server/autopilot_http.rs), read when the page opens, every 15 seconds while it is
//! the open page, and after each change; a change shows at once and is saved in the background.
//! With another computer picked at the top (machine_picker.rs) every call goes to that computer's
//! gxserver (remote_conn/settings_rpc.rs), so its Autopilot is shown and changed.
//!
//! CDXC:Autopilot 2026-12-19 SEE-ALSO: the computer picker on every per-computer Settings page is the user's decision CDXC:Coordinators 2026-12-18 in tabs/coordinators.rs (issue #1814, Q1932).
//!
//! CDXC:Autopilot 2026-11-07 DECISION:
//! User: "we should have settings area for autopilot specifically", with every hard limit as its own toggle ("add all those as toggles in the page in settings for autopilot please"), the auto-answer toggle with its 5/10/15-minute wait, the approval-cards toggle, the supervisor model ("Opus 5.5 medium" or "sol 6.1 high"), a sweep slider, and "Summary and log: in the autopilot page in settings pls. make that page intuitive please i trust u. it should have log there."
//!
//! CDXC:Permissions 2026-12-06 DECISION: User: "keep autopilot just for few things that it makes sense to keep it for (stuff that needs turning it off and on when i go to sleep for example". The page keeps an On/Off switch, Which sessions, When it asks a question, the limit resets, the supervisor and What it did. The Off/Careful/Full/Custom presets, When it asks permission, Removals Claude flags as dangerous, Let read-only threads leave plan mode, the hard limits and GitHub commands left it: the level on Settings > Permissions answers permission prompts, and the last three moved there (tabs/permissions.rs). gxserver still keeps and honours the old choices, so a phone's Autopilot page works as before. Supersedes the 2026-11-14 decisions on this page about the presets and the permission row (Q3030, Q3031, Q3033).
//!
//! CDXC:Autopilot 2026-12-24 DECISION: User, approving the help check's finding that this page never said Autopilot answers approval cards, with "Add one sentence and a switch": the page says so and has the switch "Answer approval cards" again, on by default (the 2026-11-13 decision in config.rs). Turning it off leaves every card for the user; which cards a hard limit holds stays on Settings > Agent Permissions. Supersedes only the part of 2026-12-06 that took this choice off the page; the presets and the level stay gone.
//! SEE-ALSO: server/src/autopilot/config.rs (the choices and their defaults), packages/settings-catalog/src/pages/autopilot.rs (its search rows).
use super::super::super::native_modal_kit::{MODAL_MONO_FONT, looks_like_path, path_link};
use super::super::catalog::SettingOption;
use super::super::fields::notice::{is_service_unreachable, service_unreachable_state};
use super::super::fields::{
    ButtonVariant, FieldStates, Off, ROW_PADDING_X, ROW_PADDING_Y, RowSpec, SettingsPage,
    SliderBinding, SliderSaver, Wait, advanced_fold_header, keep_answer, last_answer, say_unread,
    segmented_field, select_field, settings_button, settings_section, slider_number_field_with,
    static_note, toggle_field_with, unread_line, waiting_bar,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::palette::SettingsPalette;
use super::super::rail::{rail_pages, render_no_matches};
use super::super::store::{SettingsStore, post_store_message, store_machine_gxserver_rpc};
pub(crate) use super::autopilot_log::SUMMARY_ROWS;
use super::autopilot_log::summary_rows;
use super::machine_picker;
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Div, Entity, IntoElement,
    ParentElement as _, Render, Styled as _, Task, Window, div, px,
};
use gpui_component::h_flex;
use serde_json::{Value, json};
use std::time::Duration;

mod supervisor_picker;

/// The page's name for the answers it keeps while the app runs (fields/steady.rs).
const PAGE: &str = "autopilot";
/// The most sessions left for the user the summary lists.
pub(super) const PARKED: usize = 5;
const SWEEP: &str = "autopilotSweepMinutes";
const CALL_TIMEOUT: Duration = Duration::from_secs(10);
/// How often the open page reads the log and the summary again.
const REFRESH_EVERY: Duration = Duration::from_secs(15);
/// Log lines read at first; Show more adds this many.
pub(super) const LOG_PAGE: u64 = 50;
/// How many rows stood there the last time, for their skeletons (`SettingsStore::skeleton_rows`):
/// under the switch (none while Autopilot is off), and under the supervisor's settings.
pub(crate) const SCOPE_ROWS: &str = "autopilot/scope";
pub(crate) const SUPERVISOR_LINES: &str = "autopilot/supervisorLines";

pub(crate) fn autopilot_tab_view(store: &Entity<SettingsStore>, cx: &mut App) -> AnyView {
    cx.new(|cx| AutopilotTab::new(store.clone(), cx)).into()
}

pub(crate) struct AutopilotTab {
    pub(super) store: Entity<SettingsStore>,
    fields: FieldStates,
    /// The last `/api/autopilot` answer, with this page's unsaved changes applied. Until this
    /// visit's own came (`fresh`) it is what an earlier visit drew ([`to_keep`]), to look at only.
    pub(super) view: Option<Value>,
    pub(super) fresh: bool,
    /// Since when this visit waits for its own answer.
    wait: Wait,
    /// Why the last change wasn't saved, or that the background service isn't reachable at all.
    pub(super) error: Option<String>,
    /// Why Autopilot couldn't be read, said in one line under the page's title.
    unread: Option<String>,
    /// A read is on its way.
    reading: bool,
    /// Log lines asked for.
    pub(super) log_limit: u64,
    /// The log's dialog while it is open (autopilot_log.rs).
    pub(super) log_dialog: Option<super::super::fields::LogDialogHandle>,
    /// Changes not yet saved; a read that lands meanwhile keeps them.
    saving: usize,
    was_active: bool,
    /// The "Supervisor model" and "When it's at its limit" pickers (supervisor_picker.rs).
    pickers: supervisor_picker::SupervisorPickers,
    /// The computer shown (`None` is this computer).
    machine: Option<String>,
    _refresh: Option<Task<()>>,
}

impl SettingsPage for AutopilotTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

impl AutopilotTab {
    fn new(store: Entity<SettingsStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |page: &mut Self, store, cx| {
            let active = store.read(cx).active_tab() == SettingsTabId::Autopilot;
            if active && !page.was_active {
                machine_picker::request_machine_states(&page.store, cx);
                page.fresh = false;
                page.wait = Wait::begin(cx);
                page.reload(cx);
            }
            page.was_active = active;
            cx.notify();
        })
        .detach();
        let refresh = cx.spawn(async move |page, cx| {
            loop {
                let _ = page.update(cx, |page, cx| {
                    if page.store.read(cx).active_tab() == SettingsTabId::Autopilot {
                        page.reload(cx);
                    }
                });
                cx.background_executor().timer(REFRESH_EVERY).await;
            }
        });
        let pickers = supervisor_picker::supervisor_pickers(&store, cx);
        Self {
            store,
            fields: FieldStates::default(),
            view: last_answer(PAGE, None, "view"),
            fresh: false,
            wait: Wait::begin(cx),
            error: None,
            unread: None,
            reading: false,
            log_limit: LOG_PAGE,
            log_dialog: None,
            saving: 0,
            was_active: true,
            pickers,
            machine: None,
            _refresh: Some(refresh),
        }
    }

    fn rpc_available(&self, cx: &App) -> bool {
        self.store.read(cx).request().gxserver_rpc_available
    }

    /// Whether what changes a setting is off: what it shows is from an earlier visit.
    pub(super) fn holds(&self, cx: &App) -> Off {
        let failed = self.unread.is_some() || self.error.is_some();
        self.wait.off(self.fresh, failed, cx)
    }

    /// Takes the shown computer's own answer.
    pub(super) fn take(&mut self, answer: Value) {
        keep_answer(PAGE, self.machine.as_deref(), "view", to_keep(&answer));
        self.view = Some(answer);
        self.fresh = true;
        self.error = None;
        self.unread = None;
    }

    pub(super) fn reload(&mut self, cx: &mut Context<Self>) {
        self.call(json!({ "op": "read" }), cx);
    }

    /// Sends one `/api/autopilot` call; its answer is the page's new state.
    pub(super) fn call(&mut self, mut params: Value, cx: &mut Context<Self>) {
        if !self.rpc_available(cx) {
            self.error = Some("Ghostex's background service is not reachable.".to_string());
            cx.notify();
            return;
        }
        let read = params["op"] == "read";
        if !read && self.holds(cx).locked() {
            // Changed with the keys before this visit's own answer: the slider goes back.
            self.fields.sliders.remove(SWEEP);
            cx.notify();
            return;
        }
        let shared_change = params["op"] == "set"
            && params["patch"]
                .as_object()
                .is_some_and(|patch| patch.keys().any(|key| key != "enabled"));
        if self.machine.is_none()
            && shared_change
            && super::follow_main::refuses_while_main_offline(&self.store, &["autopilotShared"], cx)
        {
            cx.notify();
            return;
        }
        params["limit"] = json!(self.log_limit);
        if read {
            self.reading = true;
        } else {
            self.saving += 1;
        }
        let this = cx.weak_entity();
        let machine = self.machine.clone();
        store_machine_gxserver_rpc(
            &self.store.clone(),
            self.machine.clone().as_deref(),
            "/api/autopilot",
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
                    if read {
                        page.reading = false;
                    }
                    match result {
                        // A read that lands while a change is saving would undo it on screen.
                        Ok(_) if read && page.saving > 0 => {}
                        Ok(answer) => page.take(answer),
                        Err(error) if read && !is_service_unreachable(&error) => {
                            page.unread = Some(error);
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
    fn set(&mut self, patch: Value, cx: &mut Context<Self>) {
        let held = self.holds(cx).locked();
        if let (false, Some(config), Some(patch_fields)) = (
            held,
            self.view
                .as_mut()
                .and_then(|view| view.get_mut("config"))
                .and_then(Value::as_object_mut),
            patch.as_object(),
        ) {
            for (key, value) in patch_fields {
                if key == "limits" {
                    if let (Some(limits), Some(changes)) = (
                        config.get_mut("limits").and_then(Value::as_object_mut),
                        value.as_object(),
                    ) {
                        for (limit, on) in changes {
                            limits.insert(limit.clone(), on.clone());
                        }
                    }
                } else {
                    config.insert(key.clone(), value.clone());
                }
            }
        }
        cx.notify();
        self.call(json!({ "op": "set", "patch": patch }), cx);
    }

    /// Follows the computer picker: a newly picked computer shows what an earlier visit read of it,
    /// if any did, and reads its Autopilot.
    fn follow_picked_machine(&mut self, cx: &mut Context<Self>) {
        let machine = machine_picker::picked_machine_choice(&self.store, cx)
            .and_then(|choice| choice.machine_id);
        if machine == self.machine {
            return;
        }
        self.machine = machine.clone();
        self.view = last_answer(PAGE, self.machine.as_deref(), "view");
        self.fresh = false;
        self.wait = Wait::begin(cx);
        self.error = None;
        self.unread = None;
        for picker in self.pickers.clone() {
            picker.update(cx, |picker, _| picker.set_machine(machine.clone()));
        }
        self.reload(cx);
    }

    /// What the page draws, and whether it is still to come: then only the likely answer, whose
    /// controls stand there as skeletons. Whether Autopilot is on decides which rows there are, so
    /// they are the last time's.
    fn view_or_likely(&self, cx: &App) -> (Value, bool) {
        if let Some(view) = &self.view {
            return (view.clone(), false);
        }
        // Before there is a last time, whoever has used it most likely has it on.
        let store = self.store.read(cx);
        let used = store.set_up_here(SettingsTabId::Autopilot);
        let on = store.skeleton_rows(SCOPE_ROWS, usize::from(used)) > 0;
        let likely = json!({
            "config": { "enabled": on, "scope": "all" },
            "supervisorLabels": {},
        });
        (likely, true)
    }

    /// Keeps how many rows `list` has on this computer, for the next visit's skeletons.
    pub(super) fn remember(&self, list: &str, rows: usize, cx: &mut Context<Self>) {
        if self.machine.is_none() {
            self.store
                .update(cx, |store, cx| store.remember_rows(list, rows, cx));
        }
    }

    fn switch_section(
        &mut self,
        p: &SettingsPalette,
        view: &Value,
        coming: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let held = self.holds(cx);
        let config = view["config"].clone();
        let on = config["enabled"].as_bool() == Some(true);
        let covered = view["watching"]["covered"].as_u64().unwrap_or(0);
        let status = if on {
            match covered {
                1 => ghostex_i18n::tr_args(
                    "On since {when}, keeping 1 session going. Turn it off here, from a coordinator's chat, or with ghostex autopilot off.",
                    &[("when", &when(config["enabledAt"].as_str()))],
                ),
                count => ghostex_i18n::tr_args(
                    "On since {when}, keeping {count} sessions going. Turn it off here, from a coordinator's chat, or with ghostex autopilot off.",
                    &[
                        ("when", &when(config["enabledAt"].as_str())),
                        ("count", &count.to_string()),
                    ],
                ),
            }
        } else {
            "Turn it on when you go to sleep or step away. It carries on a session that stopped while its background job finished or mid-task, interrupts one stuck on a hung command, reloads one that stays frozen, moves one at a usage limit to an account with room, and restarts one whose terminal ended. It also answers approval cards, which you can turn off here once Autopilot is on. The hard limits it keeps to are under Settings > Agent Permissions.".to_string()
        };
        let mut rows = vec![toggle_field_with(
            p,
            "autopilotEnabled",
            RowSpec::new("Autopilot")
                .description(status)
                .coming(coming)
                .held(held),
            on,
            None,
            |page: &mut Self, checked, _, cx| page.set(json!({ "enabled": checked }), cx),
            cx,
        )];
        // CDXC:Settings 2026-11-14 DECISION (AGENTS.md, Q3107): while Autopilot is off its page is
        // this one choice (and what it did); every choice under it shows once it is on.
        if !on {
            return settings_section(p, "", None, None, rows);
        }
        let scope = config["scope"].as_str().unwrap_or("all").to_string();
        rows.push(segmented_field(
            p,
            "autopilotScope",
            RowSpec::new("Which sessions").description(match scope.as_str() {
                "projects" => "Only the projects switched on below, with their worktrees. A session's Autopilot pill takes it out or puts it back.",
                "sessions" => "Only sessions you put in one by one, with the Autopilot pill in their chat.",
                _ => "Every session, coordinators and threads included. A project's right-click menu (More > Autopilot) or a session's Autopilot pill takes it out; what is left out is listed below.",
            })
            .coming(coming)
            .held(held),
            None,
            &[
                option("Every session", "all"),
                option("Projects I pick", "projects"),
                option("Sessions I pick", "sessions"),
            ],
            Some(scope.as_str()),
            None,
            |page: &mut Self, value, _, cx| page.set(json!({ "scope": value }), cx),
            cx,
        ));
        let projects = listed_projects(view);
        let named = |name: &str| {
            list(view, "projects")
                .iter()
                .filter(|project| text(project, "name").eq_ignore_ascii_case(name))
                .count()
        };
        for project in &projects {
            let project_id = text(project, "projectId");
            let name = text(project, "name");
            let inside = project["in"].as_bool() == Some(true);
            let id = row_id(format!("autopilot-project-{project_id}"));
            let mut spec = RowSpec::named(name.clone()).dependent().held(held);
            // Two projects with one name ("Ghostex", "ghostex") show their folders.
            if named(&name) > 1 {
                spec = spec.description(home_relative(&text(project, "path")));
            } else if scope == "all" {
                spec = spec.description(left_out_note(true));
            }
            rows.push(toggle_field_with(
                p,
                id,
                spec,
                inside,
                None,
                move |page: &mut Self, checked, _, cx| page.set_project(&project_id, checked, cx),
                cx,
            ));
        }
        // A session set one by one shows in every scope: in Every session that is one taken out.
        for session in list(view, "sessions") {
            let project_id = text(&session, "projectId");
            let session_id = text(&session, "sessionId");
            let session_on = session["on"].as_bool() == Some(true);
            let id = row_id(format!("autopilot-session-{project_id}-{session_id}"));
            rows.push(toggle_field_with(
                p,
                id,
                RowSpec::named(format!(
                    "{} ({})",
                    text(&session, "title"),
                    text(&session, "project")
                ))
                .description(if scope == "all" && !session_on {
                    left_out_note(false)
                } else {
                    "Set from its chat's Autopilot pill."
                })
                .dependent()
                .held(held),
                session_on,
                None,
                move |page: &mut Self, checked, _, cx| {
                    page.call(
                        json!({
                            "op": "setSession",
                            "projectId": project_id,
                            "sessionId": session_id,
                            "on": checked,
                        }),
                        cx,
                    )
                },
                cx,
            ));
        }
        if coming {
            let listed = self.store.read(cx).skeleton_rows(SCOPE_ROWS, 1);
            for index in 1..listed {
                rows.push(toggle_field_with(
                    p,
                    row_id(format!("autopilot-coming-{index}")),
                    RowSpec::coming_row(index).dependent(),
                    false,
                    None,
                    |_: &mut Self, _, _, _| {},
                    cx,
                ));
            }
        }
        settings_section(p, "", None, None, rows)
    }

    fn set_project(&mut self, project_id: &str, on: bool, cx: &mut Context<Self>) {
        let held = self.holds(cx).locked();
        if let Some(projects) = self
            .view
            .as_mut()
            .filter(|_| !held)
            .and_then(|view| view.get_mut("projects"))
            .and_then(Value::as_array_mut)
        {
            for project in projects.iter_mut() {
                if project["projectId"] == project_id {
                    project["in"] = json!(on);
                }
            }
        }
        cx.notify();
        self.call(
            json!({ "op": "setProject", "projectId": project_id, "on": on }),
            cx,
        );
    }

    /// What it does while you are away: stuck sessions (always), questions, approval cards, limit
    /// resets.
    fn allowed_section(
        &mut self,
        p: &SettingsPalette,
        view: &Value,
        coming: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let held = self.holds(cx);
        let config = view["config"].clone();
        let mut rows = vec![padded_text(
            p,
            &[(
                "Stuck sessions: it carries on, interrupts a hung command, reloads, switches account and restarts an ended terminal. Always.",
                false,
            )],
        )];
        let question = question_choice(&config);
        rows.push(segmented_field(
            p,
            "autopilotAnswerQuestions",
            RowSpec::new("When it asks a question").coming(coming).held(held).description(match question.as_str() {
                "wait" => "Normal questions and Ghostex forms wait for you. Live pages have their own setting below.".to_string(),
                "0" => "As soon as a normal question or Ghostex form shows, it picks each question's recommended choice and badges the answer as Autopilot. A question with none goes to the supervisor. Live pages have their own setting below.".to_string(),
                minutes => if minutes == "1" { ghostex_i18n::tr("After 1 minute without your answer, it picks each normal question or Ghostex form's recommended choice and badges the answer as Autopilot. A question with none goes to the supervisor. Live pages have their own setting below.").to_string() } else { ghostex_i18n::tr_args("After {count} minutes without your answer, it picks each normal question or Ghostex form's recommended choice and badges the answer as Autopilot. A question with none goes to the supervisor. Live pages have their own setting below.", &[("count", minutes)]) },
            }),
            None,
            &[
                option("Wait for me", "wait"),
                option("Right away", "0"),
                option("5 min", "5"),
                option("10 min", "10"),
                option("15 min", "15"),
            ],
            Some(question.as_str()),
            None,
            |page: &mut Self, value, _, cx| page.set(question_patch(&value), cx),
            cx,
        ));
        let live_pages = live_page_choice(&config);
        rows.push(segmented_field(
            p,
            "autopilotAnswerLivePages",
            RowSpec::new("When it shows a Live page").coming(coming).held(held).description(match live_pages.as_str() {
                "wait" => "Live pages wait for you, even when normal questions are answered automatically.".to_string(),
                "0" => "As soon as a Live page with questions shows, it picks each question's recommended choice and badges the answer as Autopilot (coordinators build on a draft PR only, never merging without you).".to_string(),
                minutes => if minutes == "1" { ghostex_i18n::tr("After 1 minute without your answer, it picks each Live page question's recommended choice and badges the answer as Autopilot (coordinators build on a draft PR only, never merging without you).").to_string() } else { ghostex_i18n::tr_args("After {count} minutes without your answer, it picks each Live page question's recommended choice and badges the answer as Autopilot (coordinators build on a draft PR only, never merging without you).", &[("count", minutes)]) },
            }),
            None,
            &[
                option("Wait for me", "wait"),
                option("Right away", "0"),
                option("5 min", "5"),
                option("10 min", "10"),
                option("15 min", "15"),
            ],
            Some(live_pages.as_str()),
            None,
            |page: &mut Self, value, _, cx| page.set(live_page_patch(&value), cx),
            cx,
        ));
        let answers_cards = config["answerApprovals"].as_bool() == Some(true);
        rows.push(toggle_field_with(
            p,
            "autopilotAnswerApprovals",
            RowSpec::new("Answer approval cards").coming(coming).held(held).description(
                match (answers_cards, config["tier"].as_str()) {
                    (false, _) => "Approval cards wait for you.",
                    // Safe steps, chosen on an older Ghostex or a phone of one.
                    (true, Some("decide")) => {
                        "Autopilot approves only safe steps inside the project, such as edits, tests and local commits. It declines hard limits, and other cards wait for you."
                    }
                    (true, _) => {
                        "Autopilot approves what an agent asks for as soon as the card shows. It declines the hard limits you haven't turned on in Settings > Agent Permissions."
                    }
                },
            ),
            answers_cards,
            None,
            |page: &mut Self, checked, _, cx| page.set(json!({ "answerApprovals": checked }), cx),
            cx,
        ));
        // CDXC:Autopilot 2026-11-21 in server/src/autopilot/config.rs (`use_limit_resets`): off by
        // default, and only this page, your terminal or your phone turns it on.
        rows.push(toggle_field_with(
            p,
            "autopilotUseLimitResets",
            RowSpec::new("Use a limit reset when an account hits its limit").coming(coming).held(held).description(
                "When a session Autopilot covers waits on its Claude account's usage limit and no other account has room, Autopilot uses one of that account's limit resets: the soonest-expiring one that clears the limit, once Anthropic confirms the account is at that limit. It waits if the limit lifts on its own within 30 minutes. Each use is in the Activity log and the bell. Off by default; only you can turn it on.",
            ),
            config["useLimitResets"].as_bool() == Some(true),
            None,
            |page: &mut Self, checked, _, cx| page.set(json!({ "useLimitResets": checked }), cx),
            cx,
        ));
        settings_section(p, "While you are away", None, None, rows)
    }

    fn supervisor_section(
        &mut self,
        p: &SettingsPalette,
        view: &Value,
        coming: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let held = self.holds(cx);
        let config = view["config"].clone();
        let supervisor = config["supervisor"]
            .as_str()
            .unwrap_or("opusMedium")
            .to_string();
        // CDXC:Autopilot 2026-11-26 SEE-ALSO: tabs/autopilot/supervisor_picker.rs (issue #765:
        // the row opens the new session's picker; Q5009 adds the fallback row). An older gxserver
        // sends no `supervisorLabels`, so its two choices stay a dropdown.
        let pickers = view["supervisorLabels"].is_object();
        let stand_in = view["supervisor"]["standIn"]
            .as_str()
            .map(ghostex_i18n::tr_sent);
        let mut rows = if pickers {
            let automatic = view["supervisorLabels"]["fallback"].is_null();
            vec![
                self.supervisor_pick_row(
                    p,
                    supervisor_picker::Slot::Supervisor,
                    // The hint says what it uses instead of the pick, and why, only while it does; its
                    // line keeps its height, so nothing moves when it comes or goes.
                    RowSpec::new("Supervisor model").coming(coming).held(held).description(
                        "The agent that wakes only for judgment calls. It runs commands without asking and starts on whichever of your accounts has room.",
                    ).hint(stand_in.unwrap_or_else(|| "\u{a0}".to_string())),
                    window,
                    cx,
                ),
                self.supervisor_pick_row(
                    p,
                    supervisor_picker::Slot::Fallback,
                    RowSpec::new("When it's at its limit").coming(coming).held(held).description(if automatic {
                        "Opus 5.6 or GPT 6.2 Sol, whichever has room."
                    } else {
                        "Then Opus 5.6 or GPT 6.2 Sol."
                    }),
                    window,
                    cx,
                ),
            ]
        } else {
            vec![select_field(
                self,
                p,
                "autopilotSupervisor",
                RowSpec::new("Supervisor model").held(held).description(
                    "The agent that wakes only for judgment calls. It starts on whichever of your accounts has room.",
                ),
                None,
                &[
                    option("Claude Opus 5.6 · Medium", "opusMedium"),
                    option("Codex GPT 6.2 Sol · High", "solHigh"),
                ],
                supervisor.as_str(),
                Some(240.0),
                |page: &mut Self, value, _, cx| page.set(json!({ "supervisor": value }), cx),
                window,
                cx,
            )]
        };
        // CDXC:Autopilot 2026-11-18 SEE-ALSO: server/src/autopilot/config.rs (`checkup_minutes`, the user's words).
        let checkup = config["checkupMinutes"].as_u64().unwrap_or(10).to_string();
        rows.push(select_field(
            self,
            p,
            "autopilotCheckup",
            RowSpec::new("Supervisor check-up").coming(coming).held(held).description(
                "Ghostex looks for sessions that seem stuck in ways its rules don't settle, and wakes the supervisor only when it finds one.",
            ),
            None,
            &[
                option("Off", "0"),
                option("Every 10 minutes", "10"),
                option("Every 20 minutes", "20"),
                option("Every 30 minutes", "30"),
                option("Every hour", "60"),
            ],
            checkup.as_str(),
            Some(240.0),
            |page: &mut Self, value, _, cx| {
                let minutes = value.parse::<u64>().unwrap_or(10);
                page.set(json!({ "checkupMinutes": minutes }), cx)
            },
            window,
            cx,
        ));
        let minutes = (config["sweepSeconds"].as_f64().unwrap_or(120.0) / 60.0).round();
        let page = cx.weak_entity();
        let saver: SliderSaver = std::rc::Rc::new(move |_store, value, commit, cx| {
            if !commit {
                return;
            }
            let seconds = (value.round().clamp(1.0, 10.0) * 60.0) as u64;
            let page = page.clone();
            cx.defer(move |cx| {
                let _ = page.update(cx, |page, cx| {
                    page.set(json!({ "sweepSeconds": seconds }), cx)
                });
            });
        });
        rows.push(slider_number_field_with(
            self,
            p,
            RowSpec::new("Look at every session every (minutes)").coming(coming).held(held).description(
                "A session whose turn ends is looked at right away; the sweep catches the rest, like a command that hangs.",
            ),
            None,
            SliderBinding {
                key: SWEEP,
                min: 1.0,
                max: 10.0,
                step: 1.0,
            },
            minutes,
            saver,
            window,
            cx,
        ));
        if coming {
            let last_time = self.store.read(cx).skeleton_rows(SUPERVISOR_LINES, 2);
            for index in 0..last_time {
                rows.push(
                    div()
                        .w_full()
                        .px(px(ROW_PADDING_X))
                        .py(px(ROW_PADDING_Y + 2.0))
                        .child(waiting_bar(p, 420.0 - 80.0 * index as f32, 19.0))
                        .into_any_element(),
                );
            }
            return settings_section(p, "Supervisor", None, None, rows);
        }
        let supervisor = &view["supervisor"];
        let status = match supervisor["agent"].as_str() {
            // User, on the old "It hasn't been needed yet" line: "why has this never been
            // needed??" It wakes only for what the rules can't settle, so the line says which.
            None => format!(
                "{}{}",
                ghostex_i18n::tr(
                    "Not started yet. It wakes only for what Autopilot's rules can't settle: a session still frozen after an interrupt and a reload, or (unless When it asks a question is on Wait for me) a question with no recommended choice. Until then the rules handle everything. Once started, Open supervisor here opens its chat."
                ),
                if question_choice(&config) == "wait" {
                    format!(
                        " {}",
                        ghostex_i18n::tr("Questions wait for you, so they stay with you.")
                    )
                } else {
                    String::new()
                }
            ),
            Some(agent) => {
                let wakes = supervisor["wakes"].as_u64().unwrap_or(0);
                let waiting = supervisor["waiting"].as_u64().unwrap_or(0);
                // Issue #765: the agent and model it really runs on ("Antigravity, Orchestrator
                // (Neon)"), from gxserver; an older one sends only the agent's id.
                let label = supervisor["label"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        if agent == "codex" { "Codex" } else { "Claude" }.to_string()
                    });
                {
                    let woken = match (supervisor["lastWakeAt"].as_str(), wakes) {
                        (Some(at), 1) => ghostex_i18n::tr_args(
                            "Runs on {label}. Woken 1 time, last at {when}.",
                            &[("label", &label), ("when", &when(Some(at)))],
                        ),
                        (Some(at), count) => ghostex_i18n::tr_args(
                            "Runs on {label}. Woken {count} times, last at {when}.",
                            &[
                                ("label", &label),
                                ("count", &count.to_string()),
                                ("when", &when(Some(at))),
                            ],
                        ),
                        (None, 1) => ghostex_i18n::tr_args(
                            "Runs on {label}. Woken 1 time.",
                            &[("label", &label)],
                        ),
                        (None, count) => ghostex_i18n::tr_args(
                            "Runs on {label}. Woken {count} times.",
                            &[("label", &label), ("count", &count.to_string())],
                        ),
                    };
                    if waiting > 0 {
                        format!(
                            "{woken} {}",
                            ghostex_i18n::tr_args(
                                "{count} waiting for it.",
                                &[("count", &waiting.to_string())]
                            )
                        )
                    } else {
                        woken
                    }
                }
            }
        };
        let status = padded_text(p, &[(status.as_str(), false)]);
        // "Open supervisor" once it has a session: its project starts hidden (CDXC:Autopilot
        // 2026-11-18 in server/src/autopilot/supervisor.rs). Before that the line above says it
        // hasn't been needed yet.
        let session = supervisor["projectId"]
            .as_str()
            .zip(supervisor["sessionId"].as_str())
            .map(|(project_id, session_id)| {
                // The supervisor runs on the computer the page shows.
                match self.machine.as_deref() {
                    Some(machine) => {
                        ghostex_gx_core::SessionKey::remote(machine, project_id, session_id)
                    }
                    None => ghostex_gx_core::SessionKey::local(project_id, session_id),
                }
                .to_sidebar_session_id()
            });
        rows.push(match session {
            Some(session) => {
                let open = settings_button(
                    p,
                    "autopilot-open-supervisor",
                    "Open supervisor",
                    Some("modals/settings/arrow-up-right.svg"),
                    ButtonVariant::Outline,
                    false,
                    None,
                    move |page: &mut Self, _window, cx| {
                        post_store_message(
                            &page.store,
                            json!({ "type": "focusSession", "sessionId": session }),
                            cx,
                        );
                    },
                    cx,
                );
                h_flex()
                    .w_full()
                    .gap(px(12.0))
                    .items_center()
                    .pr(px(ROW_PADDING_X))
                    .child(div().flex_1().min_w_0().child(status))
                    .child(open)
                    .into_any_element()
            }
            None => status,
        });
        let notes = supervisor["notesDir"]
            .as_str()
            .map(home_relative)
            .unwrap_or_default();
        if !notes.is_empty() {
            rows.push(padded_text(
                p,
                &[
                    ("Each wake reads its notes first: ", false),
                    (notes.as_str(), true),
                    (".", false),
                ],
            ));
        }
        settings_section(p, "Supervisor", None, None, rows)
    }
}

/// The projects under Which sessions: Projects I pick lists every project with its switch; Every
/// session lists only the ones taken out (CDXC:Autopilot 2026-11-14 on `left_out_note`).
fn listed_projects(view: &Value) -> Vec<Value> {
    let scope = view["config"]["scope"].as_str().unwrap_or("all");
    list(view, "projects")
        .into_iter()
        .filter(|project| scope == "projects" || (scope == "all" && project["in"] == false))
        .collect()
}

/// How many rows an `/api/autopilot` answer gives the page's lists; nothing of one that doesn't say
/// whether Autopilot is on. The app also asks before the page was ever opened (first_shapes.rs).
pub(crate) fn rows_of(view: &Value) -> Option<[(&'static str, usize); 3]> {
    let scope = if view["config"]["enabled"].as_bool()? {
        // Which sessions, and what is listed under it.
        1 + listed_projects(view).len() + list(view, "sessions").len()
    } else {
        0
    };
    let notes = !text(&view["supervisor"], "notesDir").is_empty();
    Some([
        (SCOPE_ROWS, scope),
        (SUPERVISOR_LINES, 1 + usize::from(notes)),
        (SUMMARY_ROWS, summary_rows(view)),
    ])
}

/// What the page draws of an answer, for the next visit. A note says what Autopilot saw, which can be
/// a command: only its length is kept, for the room of its line. Of the log it is the newest title.
fn to_keep(answer: &Value) -> Value {
    let part = |of: &Value, keys: &[&str]| {
        let kept = keys.iter().filter_map(|key| {
            let value = of.get(*key)?;
            Some((key.to_string(), value.clone()))
        });
        Value::Object(kept.collect())
    };
    let config = part(
        &answer["config"],
        &[
            "answerAfterMinutes",
            "answerApprovals",
            "answerLivePages",
            "answerLivePagesAfterMinutes",
            "answerQuestions",
            "checkupMinutes",
            "enabled",
            "enabledAt",
            "scope",
            "supervisor",
            "sweepSeconds",
            "tier",
            "useLimitResets",
        ],
    );
    let mut summary = part(
        &answer["summary"],
        &["actions", "keptMoving", "parkedCount", "failed"],
    );
    let parked = list(&answer["summary"], "parked").into_iter().take(PARKED);
    summary["parked"] = (parked.map(|session| {
        let mut kept = part(&session, &["title", "project", "at"]);
        kept["noteLength"] = json!(text(&session, "note").chars().count());
        kept
    }))
    .collect();
    let newest = list(answer, "log").into_iter().take(1);
    let mut kept = part(
        answer,
        &["projects", "sessions", "watching", "supervisorLabels"],
    );
    kept["config"] = config;
    kept["summary"] = summary;
    kept["log"] = newest.map(|entry| part(&entry, &["title", "at"])).collect();
    kept["supervisor"] = part(
        &answer["supervisor"],
        &[
            "agent",
            "label",
            "lastWakeAt",
            "notesDir",
            "projectId",
            "sessionId",
            "waiting",
            "wakes",
        ],
    );
    kept
}

/// When it asks a question: `wait`, or the minutes it waits before answering. An old saved Heal
/// level answers nothing (gxserver reads it that way too).
fn question_choice(config: &Value) -> String {
    if config["answerQuestions"].as_bool() != Some(true) || config["tier"] == "heal" {
        return "wait".to_string();
    }
    match config["answerAfterMinutes"].as_u64() {
        Some(minutes @ (0 | 5 | 15)) => minutes.to_string(),
        _ => "10".to_string(),
    }
}

fn question_patch(choice: &str) -> Value {
    match choice.parse::<u64>() {
        Ok(minutes) => json!({ "answerQuestions": true, "answerAfterMinutes": minutes }),
        Err(_) => json!({ "answerQuestions": false }),
    }
}

/// When it shows a Live page: `wait`, or the minutes it waits before answering (separate from
/// normal questions and Ghostex forms).
fn live_page_choice(config: &Value) -> String {
    if config["answerLivePages"].as_bool() != Some(true) || config["tier"] == "heal" {
        return "wait".to_string();
    }
    match config["answerLivePagesAfterMinutes"].as_u64() {
        Some(minutes @ (0 | 5 | 15)) => minutes.to_string(),
        _ => "10".to_string(),
    }
}

fn live_page_patch(choice: &str) -> Value {
    match choice.parse::<u64>() {
        Ok(minutes) => json!({ "answerLivePages": true, "answerLivePagesAfterMinutes": minutes }),
        Err(_) => json!({ "answerLivePages": false }),
    }
}

/// The line under a project or session that Every session leaves out.
///
/// CDXC:Autopilot 2026-11-14 DECISION: user (Q3036, "list"): on Every session the page lists the projects and sessions taken out (from a project's sidebar menu or a session's chat pill), each with a switch to put it back, so nothing left out is hidden.
fn left_out_note(project: bool) -> &'static str {
    if project {
        "Left out, with its worktrees. Switch on to put it back."
    } else {
        "Left out from its chat's Autopilot pill. Switch on to put it back."
    }
}

/// A row id for a project's or a session's switch. Rows need `'static` ids, so each one is made
/// once per page process and kept, not once per frame.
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

/// A line of text inside a section's card, with a row's padding; `(text, true)` parts are code.
pub(super) fn padded_text(p: &SettingsPalette, parts: &[(&str, bool)]) -> AnyElement {
    // Plain text alone wraps inside the row (a long one in the flex row below stays on one line,
    // cut off at the right edge).
    if parts.iter().all(|(_, code)| !code) {
        let text: String = (parts.iter())
            .map(|(part, _)| ghostex_i18n::tr(part))
            .collect();
        return div()
            .w_full()
            .px(px(ROW_PADDING_X))
            .py(px(ROW_PADDING_Y + 2.0))
            .text_size(px(13.0))
            .text_color(p.muted)
            .child(text)
            .into_any_element();
    }
    let mut line = h_flex().flex_wrap().items_baseline();
    for (part, code) in parts {
        line = line.child(if *code {
            let chip = div()
                .px(px(4.0))
                .rounded(px(4.0))
                .bg(p.raised_hover)
                .text_color(p.foreground)
                .font_family(MODAL_MONO_FONT)
                .text_size(px(12.5))
                .child(crate::app::screenshot_mode::masked_string(part.to_string()));
            // A path is a link: it opens in Files (CDXC:PathLinks 2026-11-08).
            if looks_like_path(part) {
                path_link(format!("padded-text-{part}"), part.to_string(), chip).into_any_element()
            } else {
                chip.into_any_element()
            }
        } else {
            div()
                .child(ghostex_i18n::tr(part).to_string())
                .into_any_element()
        });
    }
    div()
        .w_full()
        .px(px(ROW_PADDING_X))
        .py(px(ROW_PADDING_Y + 2.0))
        .text_size(px(13.0))
        .text_color(p.muted)
        .child(line)
        .into_any_element()
}

/// A folder as the page shows it, the home folder as `~`.
fn home_relative(path: &str) -> String {
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && path.starts_with(&home) => {
            format!("~{}", &path[home.len()..])
        }
        _ => path.to_string(),
    }
}

fn option(label: &str, value: &str) -> SettingOption {
    SettingOption {
        label: label.to_string(),
        value: value.to_string(),
    }
}

pub(super) fn list(value: &Value, key: &str) -> Vec<Value> {
    value
        .get(key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

pub(super) fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// A time as the page says it: "14:02" today, "Mon 14:02" this week, else the date.
pub(super) fn when(at: Option<&str>) -> String {
    let Some(at) = at.and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok()) else {
        return ghostex_i18n::tr("now").to_string();
    };
    let local = at.with_timezone(&chrono::Local);
    let now = chrono::Local::now();
    if local.date_naive() == now.date_naive() {
        local.format("%H:%M").to_string()
    } else if (now - local).num_days() < 6 {
        format!(
            "{} {}",
            crate::app::window::settings_modal::fields::dates::weekday(local),
            local.format("%H:%M")
        )
    } else {
        crate::app::window::settings_modal::fields::dates::date(local, "%b %-d, %H:%M")
    }
}

impl Render for AutopilotTab {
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
                store.tab_search(SettingsTabId::Autopilot),
                matching,
            )
        };
        self.follow_picked_machine(cx);
        if let Some(error) = self.unread.clone() {
            let line = unread_line(
                &p,
                "autopilot-unread",
                &error,
                self.reading,
                |page: &mut Self, _window, cx| {
                    page.reload(cx);
                    cx.notify();
                },
                cx,
            );
            say_unread(line, cx);
        }
        let mut blocks: Vec<PageBlock> = Vec::new();
        if !search.tab.is_searching
            && let Some(name) =
                super::machine_picker::picked_machine_choice(&self.store.clone(), cx)
                    .map(|c| c.name)
            && let Some(note) = super::follow_main::picked_follows_this_section(
                self,
                &p,
                "syncAutopilot",
                "Autopilot's answers, limits and supervisor",
                &name,
                cx,
            )
        {
            blocks.push(PageBlock::section("followMain", note));
        }
        if self.machine.is_none()
            && !search.tab.is_searching
            && let Some(row) = super::follow_main::follow_main_section(
                self,
                &p,
                "syncAutopilot",
                "Autopilot's answers, limits and supervisor",
                cx,
            )
        {
            blocks.push(PageBlock::section("followMain", row));
        }
        if search.tab.is_searching && !search.tab.has_visible() {
            let store = self.store.clone();
            blocks.push(PageBlock::plain(render_no_matches(
                &p,
                SettingsTabId::Autopilot,
                &matching,
                move |tab, _window, cx| store.update(cx, |store, cx| store.set_active_tab(tab, cx)),
            )));
            return settings_page(&self.store, SettingsTabId::Autopilot, &p, blocks, cx);
        }
        let unreachable = self.error.as_deref().is_some_and(is_service_unreachable);
        if unreachable {
            blocks.push(PageBlock::plain(service_unreachable_state(
                &p,
                "autopilot-unreachable",
                |page: &mut Self, _window, cx| page.reload(cx),
                cx,
            )));
        }
        if let Some(error) = self
            .error
            .clone()
            .filter(|error| !is_service_unreachable(error))
        {
            let retry = settings_button(
                &p,
                "autopilot-retry",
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
                    .flex_wrap()
                    .justify_end()
                    .gap(px(12.0))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .flex_basis(px(200.0))
                            .min_w_0()
                            .child(static_note(&p, error, true)),
                    )
                    .child(retry),
            ));
        }
        // Autopilot's shared settings aren't Settings rows: the page counts them for its banner.
        if self.machine.is_none() {
            let _ = super::super::fields::primary_line::followed_marker("autopilotShared", cx);
        }
        // What an earlier visit knew doesn't stand under a service that isn't there.
        if !self.fresh && unreachable {
            return settings_page(&self.store, SettingsTabId::Autopilot, &p, blocks, cx);
        }
        let (view, coming) = self.view_or_likely(cx);
        if !coming {
            for (list, rows) in rows_of(&view).into_iter().flatten() {
                self.remember(list, rows, cx);
            }
        }
        let enabled = view["config"]["enabled"].as_bool() == Some(true);
        let shown = |section: &str| {
            let result = search.section(section);
            !result.is_searching || result.has_visible()
        };
        if shown("switch")
            && let Some(section) = self.switch_section(&p, &view, coming, cx)
        {
            let mut block = PageBlock::section("switch", section);
            block.margin_top += 20.0;
            blocks.push(block);
        }
        if shown("activity")
            && let Some(section) = self.summary_section(&p, &view, coming, cx)
        {
            blocks.push(PageBlock::section("summary", section));
        }
        if enabled
            && shown("allowed")
            && let Some(section) = self.allowed_section(&p, &view, coming, cx)
        {
            blocks.push(PageBlock::section("allowed", section));
        }
        // The supervisor and the sweep sit in the collapsed Advanced fold above the log, or in
        // place while a search matches them (CDXC:Autopilot 2026-11-14 in
        // packages/settings-catalog/src/pages/autopilot.rs). CDXC:Autopilot 2026-11-17
        // DECISION: user, "put advanced above logs": Advanced sits above the Log.
        if enabled {
            let tab = SettingsTabId::Autopilot;
            if search.tab.is_searching {
                if shown("supervisor")
                    && let Some(section) = self.supervisor_section(&p, &view, coming, window, cx)
                {
                    blocks.push(PageBlock::section("supervisor", section));
                }
            } else {
                // A deep link to the section opens the fold, as Appearance's does.
                let pending = self.store.update(cx, |store, _| {
                    store.tracker(tab).borrow().pending_scroll.clone()
                });
                if pending.as_deref() == Some("supervisor") {
                    self.store
                        .update(cx, |store, _| store.open_advanced_fold(tab));
                }
                let open = self.store.read(cx).advanced_fold_open(tab);
                blocks.push(PageBlock::section(
                    "advancedFold",
                    advanced_fold_header(
                        &p,
                        open,
                        move |page: &mut Self, _window, cx| {
                            let store = page.store.clone();
                            store.update(cx, |store, cx| store.toggle_advanced_fold(tab, cx));
                        },
                        cx,
                    ),
                ));
                if open
                    && let Some(section) = self.supervisor_section(&p, &view, coming, window, cx)
                {
                    blocks.push(PageBlock::section("supervisor", section));
                }
            }
        }
        if shown("activity")
            && let Some(section) = self.log_section(&p, &view, coming, cx)
        {
            blocks.push(PageBlock::section("activity", section));
        }
        if let Some(dialog) = self.log_dialog(&p, window, cx) {
            blocks.push(PageBlock::plain(dialog));
        }
        settings_page(&self.store, SettingsTabId::Autopilot, &p, blocks, cx)
    }
}

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod tests {
    use super::super::sync::tests::{Host, settings};
    use super::*;
    use gpui::TestAppContext;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[gpui::test]
    fn the_first_visit_waits_with_the_rows_of_the_last_time(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (store, _host) = settings(cx);
        let page = cx.update(|cx| cx.new(|cx| AutopilotTab::new(store, cx)));
        page.update(cx, |page, cx| {
            // Off, as it is on a new computer: the switch stands alone.
            let (likely, coming) = page.view_or_likely(cx);
            assert!(coming && likely["config"]["enabled"] == false);

            page.remember(SCOPE_ROWS, 3, cx);
            assert_eq!(page.view_or_likely(cx).0["config"]["enabled"], true);

            // Another computer's rows are never kept.
            page.machine = Some("remote-1".to_string());
            page.remember(SCOPE_ROWS, 0, cx);
            assert_eq!(page.store.read(cx).skeleton_rows(SCOPE_ROWS, 0), 3);

            let answer = json!({ "config": { "enabled": false } });
            page.view = Some(answer.clone());
            assert_eq!(page.view_or_likely(cx), (answer, false));
        });
    }

    #[test]
    fn an_answer_gives_the_rows_the_page_draws() {
        let answer = |enabled: bool, scope: &str| {
            json!({
                "config": { "enabled": enabled, "scope": scope },
                "projects": [{ "in": true }, { "in": false }, { "in": true }],
                "sessions": [{ "on": true }],
                "supervisor": { "notesDir": "/notes" },
                "summary": { "parked": [{}, {}] },
                "log": [{}],
            })
        };
        let rows = |scope: usize, supervisor: usize, summary: usize| {
            Some([
                (SCOPE_ROWS, scope),
                (SUPERVISOR_LINES, supervisor),
                (SUMMARY_ROWS, summary),
            ])
        };
        assert_eq!(rows_of(&answer(true, "projects")), rows(5, 2, 3));
        // Every session lists only the project taken out.
        assert_eq!(rows_of(&answer(true, "all")), rows(3, 2, 3));
        assert_eq!(rows_of(&answer(true, "sessions")), rows(2, 2, 3));
        // Off, with something done in the last day, and never used.
        assert_eq!(rows_of(&answer(false, "all")), rows(0, 2, 3));
        let never = json!({ "config": { "enabled": false } });
        assert_eq!(rows_of(&never), rows(0, 1, 0));
        assert_eq!(rows_of(&json!({})), None);
    }

    fn open(store: &Entity<SettingsStore>, cx: &mut TestAppContext) -> Entity<AutopilotTab> {
        let page = cx.update(|cx| cx.new(|cx| AutopilotTab::new(store.clone(), cx)));
        cx.run_until_parked();
        page
    }

    /// Answers the oldest open `/api/autopilot` question.
    fn answer(host: &Rc<RefCell<Host>>, result: Result<Value, String>, cx: &mut TestAppContext) {
        let at = (host.borrow().asked.iter()).position(|(path, _)| path == "/api/autopilot");
        let (_, reply) = (host.borrow_mut().asked).remove(at.expect("Autopilot was asked for"));
        cx.update(|cx| reply(result, cx));
        cx.run_until_parked();
    }

    fn holds(page: &Entity<AutopilotTab>, cx: &mut TestAppContext) -> Off {
        page.read_with(cx, |page, cx| page.holds(cx))
    }

    #[gpui::test]
    fn the_next_visit_shows_what_was_known_and_changes_nothing_with_it(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (store, host) = settings(cx);
        store.update(cx, |store, cx| {
            store.set_active_tab(SettingsTabId::Autopilot, cx)
        });
        let page = open(&store, cx);
        let state = json!({
            "config": { "enabled": true, "scope": "all", "rules": "s3cret" },
            "projects": [{ "projectId": "p1", "name": "Atlas", "in": false }],
            "summary": { "actions": 4, "parked": [
                { "title": "Boats", "project": "Atlas", "note": "Asked to run: s3cret" },
            ] },
            "log": [
                { "title": "Boats", "at": "2026-12-30T08:00:00Z", "saw": "s3cret", "did": "s3cret" },
                { "title": "Older" },
            ],
        });
        answer(&host, Ok(state.clone()), cx);
        assert_eq!(holds(&page, cx), Off::No);
        drop(page);

        host.borrow_mut().asked.clear();
        let again = open(&store, cx);
        assert_eq!(holds(&again, cx), Off::Waits);
        again.read_with(cx, |page, cx| {
            let (view, coming) = page.view_or_likely(cx);
            assert!(!coming);
            assert_eq!(view["config"]["enabled"], true);
            assert_eq!(view["projects"], state["projects"]);
            assert_eq!(view["summary"]["parked"][0]["title"], "Boats");
            assert_eq!(view["summary"]["parked"][0]["noteLength"], 20);
            assert_eq!(list(&view, "log").len(), 1);
            assert!(!view.to_string().contains("s3cret"));
        });

        // Neither a switch nor a project changes, and nothing is sent.
        let sent = host.borrow().sent.len();
        again.update(cx, |page, cx| {
            page.set(json!({ "enabled": false }), cx);
            page.set_project("p1", true, cx);
            let (view, _) = page.view_or_likely(cx);
            assert_eq!(view["config"]["enabled"], true);
            assert_eq!(view["projects"], state["projects"]);
        });
        assert_eq!(host.borrow().sent.len(), sent);

        // A read that fails leaves it there, off.
        answer(&host, Err("no answer".to_string()), cx);
        assert_eq!(holds(&again, cx), Off::Yes);
        assert!(again.read_with(cx, |page, _| page.view.is_some()));

        again.update(cx, |page, cx| page.reload(cx));
        answer(&host, Ok(state), cx);
        assert_eq!(holds(&again, cx), Off::No);
        again.update(cx, |page, cx| page.set(json!({ "enabled": false }), cx));
        assert_eq!(host.borrow().sent.len(), sent + 2);
    }
}
