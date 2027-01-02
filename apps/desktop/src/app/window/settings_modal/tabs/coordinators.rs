//! Settings > Coordinators: the setup every coordinator shares (the agent, model and effort its
//! threads use by kind of work, what happens when usage runs low, the computers threads may run
//! on), and the playbook rows that lived on the Chat page. The setup is gxserver's (`/api/readCoordinatorSettings`,
//! `/api/setCoordinatorSettings`, server/src/coordinators/settings.rs), read when the page opens,
//! every 15 seconds while it is the open page, and after each change. With another computer picked
//! at the top (machine_picker.rs) the setup rows read and save that computer's setup through its
//! gxserver (`store_machine_gxserver_rpc`, remote_conn/settings_rpc.rs).
//!
//! CDXC:Coordinators 2026-12-18 DECISION:
//! User (issue #1814, Live page Q1932 "picker=all"): the computer picker goes on every per-computer Settings page, Coordinators first (since 2026-12-28 in the page's title: CDXC:Settings in ../computer_title.rs), so the setup a coordinator on another computer follows can be changed from here. Supersedes the same day's line that only named this computer. The Playbook rows are this computer's own Settings, so with another computer picked the page says where to change them instead of showing this computer's.
//!
//! CDXC:Coordinators 2026-12-08 DECISION:
//! User (Q401, Q402): a Coordinators page in Settings under Agents and accounts with Thread models (agent, model and effort for large, focused and simple work), When usage runs low (switch agent, ask me or wait), which computers threads may run on, and the playbook, effort level, board and Quiet View rows moved here from the Chat page. (Q405) How coordinators work is a link here, never pushed into Needs you. Which accounts threads may use stays on the Accounts page; this page only links to it. Since 2026-12-08 (user: "remove this section please", "remove this setting we dont need it, lets adhere to the rules of coordinator v2") the page has no Your coordinators list with Tell it to re-read (Q400, superseded) and no Answers as Live pages switch. (The weekly cap was removed on 2026-12-24 at the user's request: server/src/ghostex_cli/coordinator/thread_account.rs.)
//! SEE-ALSO: packages/settings-catalog/src/pages/coordinators.rs (its search rows), server/src/ghostex_cli/coordinator/work_pick.rs (what `start-thread` does with it).
use super::super::catalog::{SettingOption, module, settings_catalog};
use super::super::fields::notice::{is_service_unreachable, service_unreachable_state};
use super::super::fields::{
    ButtonVariant, FieldStates, RowSpec, SettingsPage, keep_answer, last_answer, reset_key,
    say_unread, segmented_field, select_field, setting_row, settings_button, settings_section,
    static_note, switch_control, toggle_field, toggle_field_with, unread_line,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::palette::SettingsPalette;
use super::super::rail::{rail_pages, render_no_matches};
use super::super::saves::Notice;
use super::super::store::store_machine_gxserver_rpc;
use super::super::store::{SettingsStore, store_gxserver_rpc};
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
use std::collections::{HashMap, VecDeque};

use super::super::super::work_kinds::{
    CARRY_ON, CLOSE_FINISHED, CONTINUE_WORKERS, KINDS, KindRow, LOW_USAGE, RULES,
    SWITCH_TO as SWITCH_TO_ROW, WorkKinds, WorkKindsEvent, WorkKindsLook, agent_name,
    computer_options, kinds_of, low_usage_words, names_several,
};
use super::super::fields::model_picker::PickerHost;
use super::super::fields::{ButtonSize, icon, settings_button_sized};

mod copy_from;
use gpui_component::h_flex;
use serde_json::{Value, json};
use std::time::Duration;

const CALL_TIMEOUT: Duration = Duration::from_secs(10);
/// The page's name for the answers it keeps while the app runs (fields/steady.rs).
const PAGE: &str = "coordinators";
/// The rows that only some setups have, for their skeletons (`SettingsStore::skeleton_rows`).
pub(crate) const COMPUTERS: &str = "coordinators/computers";
pub(crate) const AWAY_AFTER: &str = "coordinators/awayAfter";
pub(crate) const SWITCH_TO: &str = "coordinators/switchTo";
/// What gxserver says about them before the page was ever opened (first_shapes.rs).
pub(crate) const SHAPE: &str = "/api/readCoordinatorShape";
/// How often the open page reads the coordinator setup again (computers come and go).
const REFRESH_EVERY: Duration = Duration::from_secs(15);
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
    /// The Thread models rows (window/work_kinds.rs).
    kinds: Entity<WorkKinds>,
    /// The last `/api/readCoordinatorSettings` answer.
    view: Option<Value>,
    /// `view` is this visit's own answer, not what an earlier one read.
    own_answer: bool,
    /// The computer the page shows (`None` is this computer) and its name.
    machine: Option<String>,
    machine_name: Option<String>,
    /// Why the last change wasn't saved, or that the background service isn't reachable at all.
    error: Option<String>,
    /// Why the setup couldn't be read, said in one line under the page's title.
    unread: Option<String>,
    /// A read is on its way.
    reading: bool,
    /// Changes not yet saved; a read that lands meanwhile keeps the page as it is.
    saving: usize,
    // Whole kind edits must reach each computer in order even when its answers are slow.
    writes: HashMap<Option<String>, VecDeque<Value>>,
    read_number: u64,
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
    fn holds_unsaved_input(&self, cx: &App) -> bool {
        self.customize.is_open() || self.kinds.read(cx).is_editing()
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

/// The rows only some setups have, for this visit's own answer and for [`shape`].
fn rows_of(computers: usize, away: bool, switches: bool) -> [(&'static str, usize); 3] {
    [
        (COMPUTERS, computers),
        (AWAY_AFTER, usize::from(away)),
        (SWITCH_TO, usize::from(switches)),
    ]
}

/// The rows [`SHAPE`] tells of; nothing of an answer that has no number.
pub(crate) fn shape(answer: &Value) -> Option<[(&'static str, usize); 3]> {
    let computers = usize::try_from(answer["computers"].as_u64()?).ok()?;
    Some(rows_of(
        computers,
        answer["waitsForAway"] == true,
        answer["switchesAgent"] == true,
    ))
}

/// Whether some computer waits until the user is away, so I'm away after shows.
fn waits_for_away(view: &Value) -> bool {
    view["waits"] == true
        || view["computers"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| row["rule"] == "away"))
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

impl CoordinatorsTab {
    fn new(store: Entity<SettingsStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |page: &mut Self, store, cx| {
            let active = store.read(cx).active_tab() == SettingsTabId::Coordinators;
            if active && !page.was_active {
                machine_picker::request_machine_states(&page.store, cx);
                page.own_answer = false;
                page.reload(cx);
            }
            if !active && page.was_active {
                page.leave_copy();
                page.kinds.update(cx, |kinds, cx| kinds.close(cx));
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
        let host = PickerHost::Settings(store.clone());
        let kinds = cx.new(|cx| WorkKinds::new(host, false, cx));
        cx.observe(&kinds, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&kinds, |page: &mut Self, _, event, cx| {
            page.change_kinds(event, cx)
        })
        .detach();
        Self {
            store,
            fields: FieldStates::default(),
            customize: Default::default(),
            copy: Default::default(),
            kinds,
            view: last_answer(PAGE, None, "setup"),
            own_answer: false,
            machine: None,
            machine_name: None,
            error: None,
            unread: None,
            reading: false,
            saving: 0,
            writes: HashMap::new(),
            read_number: 0,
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
        // With the models that have no room now.
        self.call("/api/readCoordinatorSettings", json!({ "room": true }), cx);
    }

    /// Takes a saved change's answer as the page. Only a read says which models have no room
    /// ([`Self::reload`]), so what the last one said stays until the next.
    fn take_view(&mut self, mut answer: Value) {
        if answer["noRoom"].is_null()
            && let Some(known) = self.view.as_ref().map(|view| view["noRoom"].clone())
        {
            answer["noRoom"] = known;
        }
        self.view = Some(answer);
    }

    /// Saves what the Thread models rows say.
    fn change_kinds(&mut self, event: &WorkKindsEvent, cx: &mut Context<Self>) {
        let change = match event {
            WorkKindsEvent::Put { kind, work } => {
                let Some(view) = self.view.as_mut() else {
                    return;
                };
                let id = text(kind, "id");
                let Some(kinds) = view["setup"]["allKinds"].as_array_mut() else {
                    // From before own kinds of work.
                    if let Some(work) = work {
                        self.set(json!({ "work": work }), cx);
                    }
                    return;
                };
                let known = kinds.iter_mut().find(|known| known["id"] == id);
                if let Some(known) = known.filter(|_| !id.is_empty()) {
                    // Shown before it is saved.
                    *known = kind.clone();
                }
                let mut sent = kind.clone();
                if KINDS.iter().any(|(key, ..)| *key == id)
                    && let Some(sent) = sent.as_object_mut()
                {
                    // What the fixed ones don't have.
                    sent.retain(|key, _| {
                        !["name", "when", "otherProvider"].contains(&key.as_str())
                    });
                }
                json!({ "kind": sent })
            }
            WorkKindsEvent::Remove(id) => json!({ "removeKind": id }),
            WorkKindsEvent::UseSettings(_) => return,
            WorkKindsEvent::Page(page) => {
                self.take_view(page.clone());
                self.error = None;
                self.reload(cx);
                return;
            }
            WorkKindsEvent::Failed(error) => {
                self.error = Some(error.clone());
                cx.notify();
                return;
            }
        };
        self.set(change, cx);
        cx.notify();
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
        let machine = self.machine.clone();
        if path == "/api/readCoordinatorSettings" {
            self.reading = true;
        } else {
            let queue = self.writes.entry(machine.clone()).or_default();
            queue.push_back(params.clone());
            self.saving = queue.len();
            if self.saving > 1 {
                return;
            }
        }
        self.send_next(machine, path, params, cx);
    }

    fn send_next(
        &mut self,
        machine: Option<String>,
        path: &'static str,
        params: Value,
        cx: &mut Context<Self>,
    ) {
        let read = path == "/api/readCoordinatorSettings";
        if self.machine == machine {
            self.read_number += 1;
            self.reading = read;
        }
        let number = self.read_number;
        let adding = params["kind"].is_object() && params["kind"]["id"].is_null();
        let draft = adding.then(|| params["kind"].clone());
        let known = machine.clone();
        let answered =
            move |page: &mut Self, result: Result<Value, String>, cx: &mut Context<Self>| {
                if read {
                    page.reading = false;
                }
                match result {
                    // An answer from before a change that is still on its way.
                    Ok(_) if page.saving > 0 => {}
                    Ok(answer) => {
                        keep_answer(PAGE, known.as_deref(), "setup", answer.clone());
                        page.remember_rows(&answer, cx);
                        page.take_view(answer);
                        page.own_answer = true;
                        if !read || page.error.as_deref().is_some_and(is_service_unreachable) {
                            page.error = None;
                        }
                        page.unread = None;
                        if !read {
                            // Whether a new model has room.
                            page.reload(cx);
                        }
                    }
                    Err(error) if read && !is_service_unreachable(&error) => {
                        // An earlier visit's setup makes way for skeletons: it may be old.
                        if !page.own_answer {
                            page.view = None;
                        }
                        page.unread = Some(error);
                    }
                    Err(error) => {
                        if read && !page.own_answer {
                            page.view = None;
                        }
                        page.error = Some(error);
                        if let Some(draft) = draft {
                            page.kinds
                                .update(cx, |kinds, cx| kinds.restore_add(draft, cx));
                        }
                        if !read {
                            page.reload(cx);
                        }
                    }
                }
            };
        let notice = (!read).then(|| Notice::new(&self.store, machine.as_deref(), cx));
        let page = cx.weak_entity();
        // A closed window can still have an edit waiting for the previous save.
        let keep_alive = (!read).then(|| cx.entity());
        let target = machine.clone();
        store_machine_gxserver_rpc(
            &self.store,
            machine.as_deref(),
            path,
            params,
            CALL_TIMEOUT,
            move |result, cx| {
                let _keep_alive = keep_alive;
                let error = result.as_ref().err().cloned();
                let shown = page.update(cx, |page, cx| {
                    let here = page.machine == target;
                    if read && (!here || page.read_number != number) {
                        return false;
                    }
                    if !read && let Some(queue) = page.writes.get_mut(&target) {
                        queue.pop_front();
                        if here {
                            page.saving = queue.len();
                        }
                        if let Some(next) = queue.front().cloned() {
                            page.send_next(target, path, next, cx);
                        }
                    }
                    if here {
                        answered(page, result, cx);
                        cx.notify();
                    }
                    here
                });
                if let (Some(notice), Some(error)) = (notice, error) {
                    notice.say_unless_seen(shown.unwrap_or(false), &error, cx);
                }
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
                        page.error = Some(ghostex_i18n::tr_args(
                            "Open {path} on the computer to read how coordinators work.",
                            &[("path", &path)],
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

    /// Follows the picker: a newly picked computer shows what is known of it and reads its setup.
    fn follow_picked_machine(&mut self, cx: &mut Context<Self>) {
        let choice = machine_picker::picked_machine_choice(&self.store, cx);
        let machine = choice.as_ref().and_then(|choice| choice.machine_id.clone());
        self.machine_name = choice.map(|choice| choice.name);
        if machine == self.machine {
            return;
        }
        self.machine = machine.clone();
        self.view = last_answer(PAGE, machine.as_deref(), "setup");
        self.own_answer = false;
        // The other one's saves go on, but this one's answers don't wait for them.
        self.saving = self.writes.get(&machine).map_or(0, VecDeque::len);
        self.error = None;
        self.unread = None;
        self.reset_copy();
        self.kinds
            .update(cx, |kinds, _| kinds.set_machine(machine.clone()));
        self.reload(cx);
    }

    /// Copy from another computer (coordinators/copy_from.rs), while there is one.
    fn copy_block(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<PageBlock> {
        // With one computer there is none to copy from, also when Sync still names a main one.
        if machine_picker::store_choices(self.store.read(cx)).len() < 2 {
            return None;
        }
        let action = self.copy_action(p, window, cx);
        let mut rows = Vec::new();
        if let Some(action) = action {
            rows.push(setting_row::<Self>(
                p,
                "coordinator-copy-row",
                RowSpec::new("Copy another computer's setup").description(
                    "A coordinator uses the setup of the computer it runs on. This takes over another computer's, and shows what changes first.",
                ),
                None,
                action,
                cx,
            ));
        }
        rows.extend(self.copy_rows(p, cx));
        settings_section(p, "", None, None, rows)
            .map(|section| PageBlock::plain(section.into_any_element()))
    }

    /// The setup the page draws, and whether it is still to come: then only the likely one, whose
    /// controls stand there as skeletons. The number of computers and whether I'm away after shows
    /// are the last time's.
    fn view_or_likely(&self, cx: &App) -> Option<(Value, bool)> {
        if let Some(view) = &self.view {
            return Some((view.clone(), false));
        }
        if self.error.as_deref().is_some_and(is_service_unreachable) {
            return None;
        }
        let store = self.store.read(cx);
        let known = machine_picker::store_choices(store).len().max(1);
        let computers = vec![json!({ "rule": "always" }); store.skeleton_rows(COMPUTERS, known)];
        let away = store.skeleton_rows(AWAY_AFTER, 0) > 0;
        // Switch agent is what a coordinator does until the user picks something else.
        let switches = store.skeleton_rows(SWITCH_TO, 1) > 0;
        let likely = json!({
            "setup": { "lowUsage": { "choice": if switches { "switch" } else { "ask" } } },
            "computers": computers,
            "waits": away,
            "awayAfterMinutes": 10,
            "keepFree": { "memoryGb": 0, "storageGb": 0 },
        });
        Some((likely, true))
    }

    /// What the next visit's skeletons need of this computer's setup: only how many rows it has.
    fn remember_rows(&self, view: &Value, cx: &mut App) {
        if self.machine.is_some() {
            return;
        }
        let rows = rows_of(
            view["computers"].as_array().map_or(0, Vec::len),
            waits_for_away(view),
            view["setup"]["lowUsage"]["choice"] == "switch",
        );
        self.store.update(cx, |store, cx| {
            for (list, count) in rows {
                store.remember_rows(list, count, cx);
            }
        });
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
        let (view, coming) = self.view_or_likely(cx)?;
        let search = self.store.read(cx).tab_search(SettingsTabId::Coordinators);
        let kinds = kinds_of(&view["setup"]);
        let own_kinds = view["setup"]["allKinds"].is_array();
        let several = names_several(&kinds);
        let look = WorkKindsLook {
            palette: *p,
            rows: kinds
                .into_iter()
                .map(|kind| KindRow {
                    kind,
                    ..KindRow::default()
                })
                .collect(),
            agents: self.agents(),
            no_room: view["noRoom"].clone(),
            computers: computer_options(&view["computers"]),
            own_kinds,
            lists: own_kinds || coming || view["setup"]["then"].is_object(),
            coming,
        };
        let shows_own = search.row_visible("models", "coordinatorOwnKinds");
        let mut rows = self.kinds.update(cx, |kinds, cx| {
            kinds.show(look);
            kinds.rows(
                |word| match word {
                    "large" | "focused" | "simple" => {
                        search.row_visible("models", &format!("coordinatorWork-{word}"))
                    }
                    _ => shows_own,
                },
                cx,
            )
        });
        let mut add = (own_kinds && shows_own).then(|| {
            h_flex().w_full().justify_end().child(settings_button_sized(
                p,
                "coordinator-add-kind",
                "Add kind of work",
                Some(icon::PLUS),
                ButtonVariant::Outline,
                ButtonSize::Sm,
                false,
                None,
                |page: &mut Self, window, cx| {
                    page.kinds.update(cx, |kinds, cx| kinds.add(window, cx));
                },
                cx,
            ))
        });
        if rows.is_empty()
            && let Some(button) = add.take()
        {
            rows.push(button.into_any_element());
        }
        settings_section(
            p,
            "Thread models",
            Some(if several {
                "What a coordinator starts a thread on for each kind of work. The first model with room gets it. A coordinator uses another only when you ask it to.".into()
            } else {
                "What a coordinator starts a thread on for each kind of work. A coordinator uses another only when you ask it to.".into()
            }),
            None,
            rows,
        )
        .map(|section| PageBlock::section("models", section.children(add)))
    }

    fn low_usage_section(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<PageBlock> {
        let (view, coming) = self.view_or_likely(cx)?;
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
        let setup = &view["setup"];
        // Only a list of models has a next one.
        if names_several(&kinds_of(setup)) && visible("coordinatorCarryOn") {
            rows.push(toggle_field_with(
                p,
                row_id("coordinatorCarryOn", "coordinatorCarryOn-remote"),
                RowSpec::new(CARRY_ON.0).description(CARRY_ON.1),
                setup["carryOn"] != false,
                None,
                |page: &mut Self, on, _window, cx| page.set(json!({ "carryOn": on }), cx),
                cx,
            ));
        }
        if visible("coordinatorLowUsage") {
            rows.push(segmented_field(
                p,
                row_id("coordinatorLowUsage", "coordinatorLowUsage-remote"),
                RowSpec::new("When an agent runs low")
                    .description(low_usage_words(choice))
                    .coming(coming),
                None,
                &LOW_USAGE.map(|(value, label)| option(label, value)),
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
                        ghostex_i18n::tr_args(
                            "{agent}, matched by kind",
                            &[("agent", &agent_name(text(agent, "name")))],
                        ),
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
                RowSpec::new(SWITCH_TO_ROW.0)
                    .description(SWITCH_TO_ROW.1)
                    .dependent()
                    .coming(coming),
                None,
                &options,
                text(&low, "otherAgent"),
                Some(240.0),
                |page: &mut Self, next, _window, cx| page.set(json!({ "otherAgent": next }), cx),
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
        let (view, coming) = self.view_or_likely(cx)?;
        let search = self.store.read(cx).tab_search(SettingsTabId::Coordinators);
        let mut rows = Vec::new();
        let computers = if search.row_visible("computers", "coordinatorComputers") {
            view["computers"].as_array().cloned().unwrap_or_default()
        } else {
            Vec::new()
        };
        for (index, computer) in computers.into_iter().enumerate() {
            let name = if coming {
                format!("coming-{index}")
            } else {
                text(&computer, "name").to_string()
            };
            let allowed = computer["allowed"] != false;
            let label = if computer["local"] == true {
                ghostex_i18n::tr_args("{name} (this computer)", &[("name", &name)])
            } else {
                name.clone()
            };
            let id = SharedString::from(format!("coordinator-computer-{name}"));
            if let Some(rule) = computer["rule"].as_str() {
                let server = computer["serverId"].clone();
                let mut spec = if coming {
                    RowSpec::coming_row(index)
                } else {
                    RowSpec::named(label)
                };
                if computer["offline"] == true {
                    spec = spec.description("Not connected now.");
                }
                rows.push(select_field(
                    self,
                    p,
                    id,
                    spec,
                    None,
                    &RULES.map(|(value, label)| option(label, value)),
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
            rows.push(setting_row(p, id, RowSpec::named(label), None, control, cx));
        }
        let remote = self.machine.is_some();
        let row_id = |local: &'static str, other: &'static str| if remote { other } else { local };
        // "I'm away after" matters only while a computer waits for it (AGENTS.md, Q3107).
        let waits = waits_for_away(&view);
        if let Some(minutes) = view["awayAfterMinutes"]
            .as_u64()
            .filter(|_| waits && search.row_visible("computers", "coordinatorAwayAfter"))
        {
            let options = number_options(&[5, 10, 15, 30, 60], minutes, |n| {
                ghostex_i18n::tr_args("{count} minutes", &[("count", &n.to_string())])
            });
            rows.push(select_field(
                self,
                p,
                row_id("coordinatorAwayAfter", "coordinatorAwayAfter-remote"),
                RowSpec::new("I'm away after")
                    .description("Without mouse or keyboard input. After less than a minute of use, 2 minutes are enough. A locked or sleeping screen counts at once.")
                    .dependent()
                    .coming(coming),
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
                n => ghostex_i18n::tr_args("{size} GB", &[("size", &n.to_string())]),
            });
            rows.push(select_field(
                self,
                p,
                id,
                RowSpec::new(title)
                    .description("No thread starts on a computer with less than this left.")
                    .coming(coming),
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
        if visible("coordinatorContinueWorkersAfterRestart") {
            rows.push(toggle_field(
                self,
                p,
                "coordinatorContinueWorkersAfterRestart",
                RowSpec::new(CONTINUE_WORKERS.0)
                    .description(CONTINUE_WORKERS.1)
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
                RowSpec::new(CLOSE_FINISHED.0)
                    .description(CLOSE_FINISHED.1)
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
        if let Some(error) = self.unread.clone() {
            let line = unread_line(
                &p,
                "coordinators-unread",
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
        if !search.tab.is_searching {
            blocks.extend(self.copy_block(&p, window, cx));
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
        let shown = |section: &str| {
            let result = search.section(section);
            !result.is_searching || result.has_visible()
        };
        let playbook = shown("playbook");
        if shown("models") {
            blocks.extend(self.thread_models_section(&p, cx));
        }
        if shown("lowUsage") {
            blocks.extend(self.low_usage_section(&p, window, cx));
        }
        if shown("computers") {
            blocks.extend(self.computers_section(&p, window, cx));
        }
        if let Some(name) = self.machine_name.clone().filter(|_| self.machine.is_some()) {
            if playbook {
                blocks.push(PageBlock::plain(static_note(
                    &p,
                    ghostex_i18n::tr_args("The Playbook settings are kept by each computer. Change them in Settings on {name}.", &[("name", &name)]),
                    false,
                )));
            }
        } else if playbook {
            blocks.extend(self.playbook_section(&p, cx));
        }
        let customize_sheet = render_customize_sheet(self, &p, window, cx);
        let kind_dialog = self.kinds.update(cx, |kinds, cx| kinds.dialog(window, cx));
        div()
            .size_full()
            .child(settings_page(&self.store, tab, &p, blocks, cx))
            .children(customize_sheet)
            .children(kind_dialog)
    }
}

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod tests {
    use super::super::sync::tests::settings;
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn the_first_visit_waits_with_the_rows_of_the_last_time(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (store, _host) = settings(cx);
        let page = cx.update(|cx| cx.new(|cx| CoordinatorsTab::new(store, cx)));
        page.update(cx, |page, cx| {
            let answer = json!({
                "setup": { "lowUsage": { "choice": "switch" } },
                "computers": [{ "rule": "always" }, { "rule": "away" }, { "rule": "never" }],
            });
            page.remember_rows(&answer, cx);
            let (likely, coming) = page.view_or_likely(cx).unwrap();
            assert!(coming && waits_for_away(&likely));
            assert_eq!(likely["computers"].as_array().unwrap().len(), 3);
            assert_eq!(likely["setup"]["lowUsage"]["choice"], "switch");

            page.view = Some(answer.clone());
            assert_eq!(page.view_or_likely(cx), Some((answer, false)));
            // A failed read leaves the skeletons where they are.
            page.view = None;
            page.unread = Some("no answer".to_string());
            assert_eq!(page.view_or_likely(cx), Some((likely, true)));
        });
    }

    #[gpui::test]
    fn the_first_visit_has_the_rows_gxserver_told(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (store, _host) = settings(cx);
        let page = cx.update(|cx| cx.new(|cx| CoordinatorsTab::new(store, cx)));
        page.update(cx, |page, cx| {
            // Before anything is known, what a new computer does.
            let (likely, _) = page.view_or_likely(cx).unwrap();
            assert_eq!(likely["setup"]["lowUsage"]["choice"], "switch");

            let told =
                shape(&json!({ "computers": 2, "waitsForAway": true, "switchesAgent": false }));
            let told = told.unwrap();
            assert_eq!(told, [(COMPUTERS, 2), (AWAY_AFTER, 1), (SWITCH_TO, 0)]);
            page.remember_rows(
                &json!({
                    "setup": { "lowUsage": { "choice": "ask" } },
                    "computers": [{ "rule": "always" }, { "rule": "away" }],
                }),
                cx,
            );
            let store = page.store.read(cx);
            for (list, rows) in told {
                assert_eq!(store.known_rows(list), Some(rows), "{list}");
            }
        });
        assert_eq!(shape(&json!({})), None);
    }

    #[gpui::test]
    fn edits_to_the_same_kind_arrive_in_order(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (store, host) = settings(cx);
        let page = cx.update(|cx| cx.new(|cx| CoordinatorsTab::new(store, cx)));
        cx.run_until_parked();
        host.borrow_mut().asked.clear();
        host.borrow_mut().sent.clear();
        page.update(cx, |page, cx| {
            for most in [true, false] {
                page.set(json!({"kind":{"id":"hard","mostLeft":most}}), cx);
            }
        });
        assert_eq!(host.borrow().asked.len(), 1);
        assert_eq!(host.borrow().sent[0]["kind"]["mostLeft"], true);
        let (_, first) = host.borrow_mut().asked.pop().unwrap();
        cx.update(|cx| first(Ok(json!({})), cx));
        assert_eq!(host.borrow().asked.len(), 1);
        assert_eq!(host.borrow().sent[1]["kind"]["mostLeft"], false);
    }

    #[gpui::test]
    fn a_save_on_the_last_computer_does_not_hold_up_this_one(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (store, host) = settings(cx);
        let page = cx.update(|cx| cx.new(|cx| CoordinatorsTab::new(store.clone(), cx)));
        cx.run_until_parked();
        host.borrow_mut().asked.clear();
        page.update(cx, |page, cx| {
            page.call("/api/setCoordinatorSettings", json!({}), cx);
            assert_eq!(page.saving, 1);
        });
        let (_, reply) = host.borrow_mut().asked.pop().unwrap();
        store.update(cx, |store, cx| {
            store.update_setting("remoteMachines", json!([{ "id": "b", "name": "Beta" }]), cx);
            store.set_picked_machine(Some("b".to_string()), cx);
        });
        page.update(cx, |page, cx| {
            page.follow_picked_machine(cx);
            assert_eq!(page.machine.as_deref(), Some("b"));
            assert_eq!(page.saving, 0);
        });
        cx.update(|cx| reply(Err("no answer".to_string()), cx));
        page.read_with(cx, |page, _| assert!(page.error.is_none()));
        assert_eq!(host.borrow().told, ["This computer: no answer"]);
    }
}
