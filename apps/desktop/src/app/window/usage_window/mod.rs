//! Usage: each agent's usage (Claude, Codex and the others gxserver counts) from every connected
//! computer, in tokens or in cost at API
//! prices, with the accounts' limits. It is the rail's takeover in the sessions column's place
//! (claude_web/place.rs `TakeoverPage::Usage`), with the sidebar kept as it was
//! (`TakeoverPage::keeps_sidebar`): the rail's Usage button, Commands (Open Usage) and its hotkey
//! (none by default, Q5951) turn it on, and the same three, Escape, another rail page or opening
//! a session turn it off again.
//!
//! CDXC:AgentProviders 2026-12-04 DECISION:
//! User (Q5826 "window"): "See the one in [the other agent GUI] we need a button in the rail to show
//! same thing basically with all the features there". Q5827 "api prices": Cost on a subscription is
//! what the same tokens would cost at API prices, labelled so. Q5864, every part: "core" (periods
//! Today, 7, 30 and 90 days down the left, Cost and Tokens, the total with its sessions, a row per
//! agent and per computer, a line per agent on the chart, hourly for Today, computer and agent
//! filters), "totals" (processed tokens, cached and uncached input, output, cache savings, and
//! cost or tokens by type), "breakdown" (by model, day or computer), "limits" (the Limits view),
//! "model details" (a model's card on click), "own prices" (prices for a model the list lacks),
//! "keys" (L, C and T switch Limits, Cost and Tokens; Q5951 "No shortcut by default" left the
//! Open Usage hotkey unset until the user picks one in Hotkeys). User (Q393 Yes, 2026-12-04):
//! "Limits should be first tab cuz ppl care about this most": the views read Limits, Cost,
//! Tokens and Usage opens on Limits, as on the phone. User (Q397 "Hide them", Q442 "B, Cards,
//! closest first"): while Limits is open the periods and the computer choice are hidden, and
//! Limits shows every computer's accounts as cards (limits.rs). Q5865 "same window": with
//! CLIProxyAPI the same Usage opens; the hub's accounts show under Limits. User (2026-12-04): "no
//! fam i want usage to be a full screen thing like agents hub is please fix this": Usage fills the
//! main window as the rail's takeover, like the Agents Hub, instead of the 1060x820 window of its
//! own it opened on 2026-12-03, which is gone (no fallback to it); every part above stays. User
//! (2026-12-05): "when i click on usage in the rail please show it in the main chat area without a
//! sidepanel there but keep the sidebar please dont hide the sidebar": the takeover keeps the
//! sidebar for Usage (claude_web/place.rs `keeps_sidebar`), superseding the sidebar stepping aside.
//! User (2026-12-05) on Limits: "show only once latest one pls" (limits_accounts.rs).
//! SEE-ALSO: server/src/accounts/usage_summary.rs (each computer's numbers),
//! server/src/accounts/usage_prices.rs (API prices and the user's own), sidebar_rail (the button),
//! claude_web/takeover.rs (the takeover it shares with the Agents Hub).

mod data;
mod limits;
mod limits_accounts;
mod limits_drag;
mod limits_resets;
mod render;
mod saved;

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use gpui::{AppContext as _, Context, Entity, FocusHandle, KeyDownEvent, WeakEntity, Window};
use gpui_component::input::InputState;
use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::claude_web::TakeoverPage;
use crate::app::helpers::{gpui_gxserver_rpc_result, gpui_remote_gxserver_rpc_result};
use data::{Breakdown, Computer, ComputerState, Metric, Period, Phase, Saved};

/// A Computers card row's Update button for a computer whose Ghostex is too old to count: its
/// label, the `remoteAppUpdate` op it sends, and whether an update or a check runs there now.
pub(crate) struct UpdateButton {
    pub label: String,
    pub op: &'static str,
    pub busy: bool,
}

/// The first ask of a computer waits for its first scan (usage_summary.rs `WAIT_FOR_SCAN`).
const SUMMARY_TIMEOUT: Duration = Duration::from_secs(45);
/// While a computer is still reading its records, it is asked again after this long.
const RETRY_WHILE_SCANNING: Duration = Duration::from_secs(3);

/// The prices editor: the model, its four fields and the computers it is saved to.
pub(crate) struct PricesEditor {
    pub model: String,
    pub fields: [gpui::Entity<InputState>; 4],
    pub error: Option<String>,
    pub saving: bool,
}

/// Usage's view in the takeover: what it shows and what each computer answered.
pub(crate) struct UsageWindowRoot {
    app: WeakEntity<GhostexGpuiApp>,
    pub(crate) focus: FocusHandle,
    pub(crate) period: Period,
    pub(crate) metric: Metric,
    pub(crate) breakdown: Breakdown,
    pub(crate) computers: Vec<Computer>,
    pub(crate) chosen_computers: BTreeSet<String>,
    /// The agents turned off in the agent filter; every other agent a computer sends is counted,
    /// so an agent new to this window shows without being picked.
    pub(crate) hidden_agents: BTreeSet<String>,
    pub(crate) computer_menu: bool,
    pub(crate) agent_menu: bool,
    /// The model whose card is open: (agent id, model).
    pub(crate) model_detail: Option<(String, String)>,
    pub(crate) prices: Option<PricesEditor>,
    /// The chart's hovered bucket.
    pub(crate) hovered_bucket: Option<usize>,
    /// Each ask carries this; an answer to an older ask is dropped.
    generation: u64,
    /// The app's account limits, copied when Usage draws.
    pub(crate) accounts: Vec<Value>,
    /// The Limits cards' saved order (the app's `titlebar_limits_order`), None while this computer
    /// can't save one, which leaves the cards where they are.
    pub(crate) limits_order: Option<Vec<String>>,
    /// Accounts whose limits Try again is reading (their `titlebarKey`).
    pub(crate) retrying: BTreeSet<String>,
    /// Plain explanation from the last Try again click when usage could not be refreshed.
    pub(crate) retry_errors: BTreeMap<String, String>,
    /// Limits' reset lists: which are open, the one asking "Use this reset now?" and the claims.
    pub(crate) resets: limits_resets::ResetState,
    /// Limits' width and widest texts as last measured (limits.rs `LimitsFit`).
    pub(crate) limits_fit: std::rc::Rc<std::cell::Cell<limits::LimitsFit>>,
    /// The pointer is over the top bar's reading status, or over the list of computers that floats
    /// under it (render/computers_card.rs); either keeps the list open.
    pub(crate) reading_status_hovered: bool,
    pub(crate) reading_list_hovered: bool,
    /// Each computer's last counted answer per period (its id and the days), as saved.rs keeps it.
    last_answers: BTreeMap<(String, i64), Saved>,
    /// The Update buttons as last drawn (`update_buttons_shown`).
    update_buttons_seen: Vec<(String, String, bool)>,
    /// Bumped whenever `computers`, `chosen_computers`, `hidden_agents` or `metric` changes so
    /// `render` reuses the last aggregated `data::View` across hover and scroll frames.
    view_revision: u64,
    cached_view: Option<(u64, std::rc::Rc<data::View>)>,
}

impl UsageWindowRoot {
    fn new(app: WeakEntity<GhostexGpuiApp>, cx: &mut Context<Self>) -> Self {
        Self {
            app,
            focus: cx.focus_handle(),
            period: Period::Month,
            metric: Metric::Limits,
            breakdown: Breakdown::Model,
            computers: Vec::new(),
            chosen_computers: BTreeSet::new(),
            hidden_agents: BTreeSet::new(),
            computer_menu: false,
            agent_menu: false,
            model_detail: None,
            prices: None,
            hovered_bucket: None,
            generation: 0,
            accounts: Vec::new(),
            limits_order: None,
            retrying: BTreeSet::new(),
            retry_errors: BTreeMap::new(),
            resets: limits_resets::ResetState::default(),
            limits_fit: Default::default(),
            reading_status_hovered: false,
            reading_list_hovered: false,
            last_answers: BTreeMap::new(),
            update_buttons_seen: Vec::new(),
            view_revision: 0,
            cached_view: None,
        }
    }

    pub(crate) fn invalidate_view(&mut self) {
        self.view_revision = self.view_revision.wrapping_add(1);
        self.cached_view = None;
    }

    pub(crate) fn cached_or_build_view(&mut self) -> std::rc::Rc<data::View> {
        if let Some((revision, view)) = &self.cached_view
            && *revision == self.view_revision
        {
            return view.clone();
        }
        let view = std::rc::Rc::new(data::build(
            &self.computers,
            &self.chosen_computers,
            &self.hidden_agents,
            self.metric,
        ));
        self.cached_view = Some((self.view_revision, view.clone()));
        view
    }

    /// The computers to ask: this one, then each connected computer (not a connection back to
    /// this one, whose records are this computer's), named as in Settings > Devices.
    fn current_computers(
        &self,
        cx: &gpui::App,
    ) -> Vec<(Computer, Option<crate::GpuiRemoteGxserverRequestTarget>)> {
        let mut list = vec![(
            Computer {
                id: "local".into(),
                name: crate::host_name::local_computer_name(),
                this_computer: true,
                state: ComputerState::Loading,
                saved: None,
            },
            None,
        )];
        if let Some(app) = self.app.upgrade() {
            let app = app.read(cx);
            let mut remotes: Vec<_> = app
                .remote_gxserver_connections
                .iter()
                .filter(|(_, connection)| !connection.this_computer)
                .map(|(id, connection)| {
                    (
                        Computer {
                            id: id.clone(),
                            name: crate::app::titlebar::account_usage::machine_label(id),
                            this_computer: false,
                            state: ComputerState::Loading,
                            saved: None,
                        },
                        Some(connection.request_target()),
                    )
                })
                .collect();
            remotes.sort_by(|a, b| a.0.name.cmp(&b.0.name));
            list.extend(remotes);
        }
        list
    }

    /// Asks every computer for the chosen period; `refresh` makes each read its records again now.
    pub(crate) fn load(&mut self, refresh: bool, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        let targets = self.current_computers(cx);
        let previous = std::mem::take(&mut self.computers);
        let known: BTreeSet<String> = previous.iter().map(|c| c.id.clone()).collect();
        for (computer, _) in &targets {
            // A computer seen for the first time is chosen; one the user left out stays out.
            if !known.contains(&computer.id) {
                self.chosen_computers.insert(computer.id.clone());
            }
        }
        // Every computer is read again; until it answers, its last counted answer for this period
        // (this run's, else the one saved before) shows with a note that it is not the latest.
        let days = self.period.days();
        self.last_answers.retain(|_, saved| saved::fresh(saved));
        self.computers = targets
            .iter()
            .map(|(computer, _)| {
                let mut computer = computer.clone();
                computer.saved = self.last_answers.get(&(computer.id.clone(), days)).cloned();
                computer
            })
            .collect();
        let unread: Vec<String> = self
            .computers
            .iter()
            .filter(|c| c.saved.is_none())
            .map(|c| c.id.clone())
            .collect();
        if !unread.is_empty() {
            self.read_saved(unread, days, generation, cx);
        }
        // The status line under the pointer may go away with a new reading, before the pointer leaves it.
        self.reading_status_hovered = false;
        self.reading_list_hovered = false;
        let offset = chrono::Local::now().offset().local_minus_utc() / 60;
        let params = json!({
            "operation": "usageSummary",
            "days": self.period.days(),
            "utcOffsetMinutes": offset,
            "refresh": refresh,
            // Only `totals`: the 12.9 `rows` are for older desktops.
            "rows": false,
        });
        for (computer, target) in targets {
            self.ask(computer.id, target, params.clone(), generation, cx);
        }
        self.invalidate_view();
        cx.notify();
    }

    /// Reads the saved answers this run does not hold yet off the UI thread (the storage file can be
    /// busy with another write), then shows each on its computer while that one is still read. An
    /// answer counted meanwhile is newer and stays.
    fn read_saved(&mut self, ids: Vec<String>, days: i64, generation: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let found: Vec<(String, Saved)> = cx
                .background_executor()
                .spawn(async move {
                    ids.into_iter()
                        .filter_map(|id| saved::read(&id, days).map(|saved| (id, saved)))
                        .collect()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                for (id, saved) in found {
                    let saved = this
                        .last_answers
                        .entry((id.clone(), days))
                        .or_insert(saved)
                        .clone();
                    if this.generation != generation {
                        continue;
                    }
                    if let Some(computer) = this.computers.iter_mut().find(|c| c.id == id) {
                        if computer.saved.is_none() {
                            computer.saved = Some(saved);
                            this.invalidate_view();
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn ask(
        &mut self,
        id: String,
        target: Option<crate::GpuiRemoteGxserverRequestTarget>,
        params: Value,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let request = params.clone();
            let request_target = target.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    match request_target {
                        Some(target) => gpui_remote_gxserver_rpc_result(
                            &target,
                            "/api/agentAccounts",
                            &request,
                            SUMMARY_TIMEOUT,
                        ),
                        None => gpui_gxserver_rpc_result(
                            "/api/agentAccounts",
                            &request,
                            SUMMARY_TIMEOUT,
                        ),
                    }
                })
                .await;
            let again = this
                .update(cx, |this, cx| {
                    if this.generation != generation {
                        return false;
                    }
                    let state = match result {
                        // A 12.9.x computer answers without `totals`: it is counted only once it
                        // adds up its own usage (see data.rs), never added up here instead.
                        Ok(answer) if !answer.get("totals").is_some_and(Value::is_object) => {
                            ComputerState::Outdated
                        }
                        Ok(answer) => ComputerState::Ready(answer),
                        Err(error) if error.contains("Unknown account operation") => {
                            ComputerState::Outdated
                        }
                        Err(error) => ComputerState::Failed(error),
                    };
                    let scanning = matches!(&state, ComputerState::Ready(answer)
                        if matches!(answer["status"].as_str(), Some("scanning" | "refreshing")));
                    let days = params["days"].as_i64().unwrap_or(30);
                    if let Some(computer) = this.computers.iter_mut().find(|c| c.id == id) {
                        computer.state = state;
                        // A counted answer is the one shown next time while this computer is read.
                        if let (Phase::Counted, ComputerState::Ready(answer)) =
                            (computer.phase(), &computer.state)
                        {
                            let saved = Saved {
                                answer: answer.clone(),
                                at_ms: saved::now_ms(),
                            };
                            this.last_answers.insert((id.clone(), days), saved.clone());
                            let id = id.clone();
                            cx.background_executor()
                                .spawn(async move { saved::write(&id, days, &saved) })
                                .detach();
                        }
                        this.invalidate_view();
                    }
                    cx.notify();
                    scanning
                })
                .unwrap_or(false);
            if again {
                cx.background_executor().timer(RETRY_WHILE_SCANNING).await;
                let _ = this.update(cx, |this, cx| {
                    if this.generation == generation {
                        let mut params = params;
                        params["refresh"] = json!(false);
                        this.ask(id, target, params, generation, cx);
                    }
                });
            }
        })
        .detach();
    }

    pub(crate) fn set_period(&mut self, period: Period, cx: &mut Context<Self>) {
        if self.period != period {
            self.period = period;
            self.hovered_bucket = None;
            self.load(false, cx);
        }
    }

    pub(crate) fn set_metric(&mut self, metric: Metric, cx: &mut Context<Self>) {
        if self.metric != metric {
            self.metric = metric;
            self.invalidate_view();
        }
        if metric == Metric::Limits {
            // Its computer and agent choices are not shown on Limits.
            self.computer_menu = false;
            self.agent_menu = false;
            // The Limits view shows the app's last account readings; this asks for new ones.
            if let Some(app) = self.app.upgrade() {
                app.update(cx, |app, cx| app.refresh_titlebar_accounts(cx));
            }
        }
        cx.notify();
    }

    /// Try again on an account whose limits could not be read: reads that account again on the
    /// computer it belongs to, then every account's limits.
    pub(crate) fn read_account_again(&mut self, key: String, cx: &mut Context<Self>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        self.retrying.insert(key.clone());
        self.retry_errors.remove(&key);
        let root = cx.weak_entity();
        let done_key = key.clone();
        app.update(cx, |app, cx| {
            app.refresh_account_usage_now(&key, cx, move |result, cx| {
                let _ = root.update(cx, |root, cx| {
                    root.retrying.remove(&done_key);
                    match result {
                        Ok(()) => {
                            root.retry_errors.remove(&done_key);
                        }
                        Err(message) => {
                            root.retry_errors.insert(done_key, message);
                        }
                    }
                    cx.notify();
                });
            })
        });
        cx.notify();
    }

    pub(crate) fn toggle_computer(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.chosen_computers.remove(id) {
            self.chosen_computers.insert(id.to_string());
        }
        self.invalidate_view();
        cx.notify();
    }

    pub(crate) fn choose_all_computers(&mut self, cx: &mut Context<Self>) {
        self.chosen_computers = self.computers.iter().map(|c| c.id.clone()).collect();
        self.invalidate_view();
        cx.notify();
    }

    pub(crate) fn toggle_agent(&mut self, agent: &str, cx: &mut Context<Self>) {
        if !self.hidden_agents.remove(agent) {
            self.hidden_agents.insert(agent.to_owned());
        }
        self.invalidate_view();
        cx.notify();
    }

    /// Try again on a computer that did not answer: asks that one computer again.
    pub(crate) fn retry_computer(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some((_, target)) = self
            .current_computers(cx)
            .into_iter()
            .find(|(computer, _)| computer.id == id)
        else {
            return;
        };
        if let Some(computer) = self.computers.iter_mut().find(|c| c.id == id) {
            computer.state = ComputerState::Loading;
            self.invalidate_view();
        }
        let params = json!({
            "operation": "usageSummary",
            "days": self.period.days(),
            "utcOffsetMinutes": chrono::Local::now().offset().local_minus_utc() / 60,
            "refresh": false,
            "rows": false,
        });
        self.ask(id.to_string(), target, params, self.generation, cx);
        cx.notify();
    }

    /// The Update button of a connected computer whose Ghostex is too old to count, from the same
    /// answer Settings > Devices's Update button reads; none for this computer, or when that
    /// computer cannot be updated from here.
    pub(crate) fn update_button(&self, computer: &Computer) -> Option<UpdateButton> {
        if computer.this_computer {
            return None;
        }
        let button =
            crate::app::remote_conn::app_update::remote_update_notice_button(&computer.id, "");
        let busy = button.busy;
        match button.action {
            Some((_, op)) => Some(UpdateButton {
                label: match op {
                    "install" => "Update",
                    "check" => "Check for updates",
                    _ => "Try again",
                }
                .into(),
                op,
                busy,
            }),
            None if busy => Some(UpdateButton {
                label: "Updating…".into(),
                op: "refresh",
                busy,
            }),
            None => None,
        }
    }

    /// What the Computers card's Update buttons say now (computer, label, busy), so the app's
    /// changes redraw Usage only when one of them changed.
    fn update_buttons_shown(&self) -> Vec<(String, String, bool)> {
        self.computers
            .iter()
            .filter(|c| c.phase() == Phase::Outdated)
            .filter_map(|c| {
                self.update_button(c)
                    .map(|button| (c.id.clone(), button.label, button.busy))
            })
            .collect()
    }

    /// Update on a computer whose Ghostex is too old: checks for or installs its update as
    /// Settings > Devices does; the row shows the progress, and Refresh counts it once updated.
    pub(crate) fn update_computer(&mut self, id: &str, op: &'static str, cx: &mut Context<Self>) {
        let mut command = serde_json::Map::new();
        command.insert("op".into(), json!(op));
        command.insert("remoteMachineId".into(), json!(id));
        let _ = self.app.update(cx, |app, cx| {
            app.handle_remote_app_update_command(&command, cx)
        });
    }

    /// Opens the prices editor on `model`, filled with its own prices (or the list's, or empty).
    pub(crate) fn open_prices(
        &mut self,
        model: String,
        view: &data::View,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = view
            .own_prices
            .get(&model.to_ascii_lowercase())
            .or_else(|| view.list_prices.get(&model))
            .cloned()
            .unwrap_or(Value::Null);
        let field = |key: &str, window: &mut Window, cx: &mut Context<Self>| {
            let value = current[key]
                .as_f64()
                .map(|v| format!("{}", (v * 10_000.0).round() / 10_000.0))
                .unwrap_or_default();
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("0.00")
                    .default_value(value)
            })
        };
        let fields = [
            field("input", window, cx),
            field("output", window, cx),
            field("cacheRead", window, cx),
            field("cacheWrite", window, cx),
        ];
        self.model_detail = None;
        self.prices = Some(PricesEditor {
            model,
            fields,
            error: None,
            saving: false,
        });
        cx.notify();
    }

    /// Saves the editor's prices (or, `remove`, goes back to the list's) on every computer, so
    /// every computer prices the model the same way, then asks them all again.
    pub(crate) fn save_prices(&mut self, remove: bool, cx: &mut Context<Self>) {
        let Some(editor) = self.prices.as_mut() else {
            return;
        };
        let mut params = json!({"operation": "usageSetPrice", "model": editor.model.clone()});
        if remove {
            params["remove"] = json!(true);
        } else {
            let keys = ["input", "output", "cacheRead", "cacheWrite"];
            for (key, field) in keys.iter().zip(editor.fields.iter()) {
                let text = field.read(cx).value().trim().to_string();
                if text.is_empty() {
                    continue;
                }
                match text.trim_start_matches('$').parse::<f64>() {
                    Ok(value) if value >= 0.0 => params[*key] = json!(value),
                    _ => {
                        editor.error = Some("Prices are numbers, such as 3 or 0.30.".into());
                        cx.notify();
                        return;
                    }
                }
            }
            if params["input"].is_null() || params["output"].is_null() {
                editor.error = Some("Enter the input and output prices.".into());
                cx.notify();
                return;
            }
        }
        editor.saving = true;
        editor.error = None;
        let targets: Vec<_> = self
            .current_computers(cx)
            .into_iter()
            .filter(|(computer, _)| {
                self.computers
                    .iter()
                    .any(|c| c.id == computer.id && matches!(c.state, ComputerState::Ready(_)))
            })
            .map(|(_, target)| target)
            .collect();
        cx.spawn(async move |this, cx| {
            let results = cx
                .background_executor()
                .spawn(async move {
                    targets
                        .into_iter()
                        .map(|target| match target {
                            Some(target) => gpui_remote_gxserver_rpc_result(
                                &target,
                                "/api/agentAccounts",
                                &params,
                                Duration::from_secs(15),
                            ),
                            None => gpui_gxserver_rpc_result(
                                "/api/agentAccounts",
                                &params,
                                Duration::from_secs(15),
                            ),
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match results.into_iter().find_map(Result::err) {
                    Some(error) => {
                        if let Some(editor) = this.prices.as_mut() {
                            editor.saving = false;
                            editor.error = Some(error);
                        }
                        cx.notify();
                    }
                    None => {
                        this.prices = None;
                        this.load(false, cx);
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// L, C and T switch the view; Escape closes a card or menu, and with none open leaves Usage
    /// the way the Agents Hub's Escape leaves its takeover. Typing in the prices editor is left to
    /// its fields.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if keystroke.key == "escape" {
            cx.stop_propagation();
            if self.prices.take().is_some() {
                // Its fields had the keyboard and are gone: Usage takes it back, so the next
                // Escape or L, C and T work without a click.
                window.focus(&self.focus, cx);
                cx.notify();
                return;
            }
            if self.model_detail.take().is_some()
                || std::mem::take(&mut self.computer_menu)
                || std::mem::take(&mut self.agent_menu)
            {
                cx.notify();
                return;
            }
            let app = self.app.clone();
            cx.defer(move |cx| {
                let _ = app.update(cx, |app, cx| {
                    if app.takeover_page_on() == Some(TakeoverPage::Usage) {
                        app.turn_claude_off(cx);
                    }
                });
            });
            return;
        }
        if self.prices.is_some()
            || modifiers.platform
            || modifiers.control
            || modifiers.alt
            || modifiers.function
        {
            return;
        }
        let metric = match keystroke.key.as_str() {
            "c" => Metric::Cost,
            "t" => Metric::Tokens,
            "l" => Metric::Limits,
            _ => return,
        };
        cx.stop_propagation();
        self.set_metric(metric, cx);
    }

    /// The app's account limits, for the Limits view (titlebar/account_usage.rs keeps them fresh).
    fn sync_accounts(&mut self, cx: &gpui::App) {
        if let Some(app) = self.app.upgrade() {
            let app = app.read(cx);
            if self.accounts != app.titlebar_accounts {
                self.accounts = app.titlebar_accounts.clone();
            }
            if self.limits_order != app.titlebar_limits_order {
                self.limits_order = app.titlebar_limits_order.clone();
            }
        }
    }

    /// A Limits card dropped on another (limits_drag.rs): drawn in its new place at once and saved
    /// on this computer's gxserver, which keeps it for every client (`setLimitsOrder`).
    pub(crate) fn save_limits_order(&mut self, shown: Vec<String>, cx: &mut Context<Self>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let saved = self.limits_order.clone().unwrap_or_default();
        let order = limits_drag::merged_order(&saved, &shown);
        self.limits_order = Some(order.clone());
        app.update(cx, |app, _| app.titlebar_limits_order = Some(order));
        cx.notify();
        let app = app.downgrade();
        cx.spawn(async move |_, cx| {
            let params = json!({"operation": "setLimitsOrder", "order": shown});
            let result = cx
                .background_executor()
                .spawn(async move {
                    gpui_gxserver_rpc_result("/api/agentAccounts", &params, Duration::from_secs(30))
                })
                .await;
            // gxserver's answer is the order every client now reads; a refusal puts back the
            // order it still has on the next accounts read.
            let _ = app.update(cx, |app, cx| match result {
                Ok(answer) => {
                    if let Some(keys) = answer["limitsOrder"].as_array() {
                        app.titlebar_limits_order = Some(
                            keys.iter()
                                .filter_map(|key| key.as_str().map(str::to_string))
                                .collect(),
                        );
                        cx.notify();
                    }
                }
                Err(_) => app.refresh_titlebar_accounts(cx),
            });
        })
        .detach();
    }

    /// A reset the user confirmed on a Limits card: claimed on the computer that owns the account,
    /// its outcome handed back to the card (`limits::finish_reset`).
    pub(crate) fn redeem_limit_reset(
        &mut self,
        titlebar_key: String,
        credit_id: String,
        request_id: String,
        cx: &mut Context<Self>,
    ) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let root = cx.weak_entity();
        app.update(cx, |app, cx| {
            app.redeem_account_reset_then(
                &titlebar_key,
                credit_id,
                request_id,
                move |outcome, message, cx| {
                    let _ = root.update(cx, |root, cx| root.finish_reset(&outcome, message, cx));
                },
                cx,
            )
        });
    }

    /// Limits' empty card: Settings > Accounts, where an account is added.
    pub(crate) fn open_accounts_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.app.update(cx, |app, cx| {
            app.open_gpui_settings_accounts_page(Some(window), cx);
        });
    }
}

impl gpui::Focusable for UsageWindowRoot {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl GhostexGpuiApp {
    /// The rail's Usage button, Open Usage in Commands and the Open Usage hotkey: Usage takes the
    /// main window over, or leaves it when it is on (claude_web/takeover.rs).
    pub(crate) fn toggle_usage_takeover(&mut self, cx: &mut Context<Self>) {
        if self.takeover_page_on() == Some(TakeoverPage::Usage) {
            self.turn_claude_off(cx);
        } else {
            self.show_takeover_page(TakeoverPage::Usage, cx);
        }
    }

    /// Usage drawn in the sessions column while its takeover is on, made in the main window the
    /// first time it draws (its prices fields belong to that window), and asking every computer.
    pub(crate) fn usage_takeover_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<UsageWindowRoot> {
        if let Some(view) = self.usage_takeover.clone() {
            return view;
        }
        let app = cx.entity();
        let weak = app.downgrade();
        let view = cx.new(|cx: &mut Context<UsageWindowRoot>| {
            let root = UsageWindowRoot::new(weak, cx);
            // The Limits view follows the app's account readings, and a Computers card row's
            // Update button the computer's update as it checks, downloads and installs.
            cx.observe(&app, |root: &mut UsageWindowRoot, app, cx| {
                if app.read(cx).takeover_page_on() != Some(TakeoverPage::Usage) {
                    return;
                }
                let limits_changed = root.metric == Metric::Limits
                    && (root.accounts != app.read(cx).titlebar_accounts
                        || root.limits_order != app.read(cx).titlebar_limits_order);
                let buttons = if root.metric == Metric::Limits {
                    Vec::new()
                } else {
                    root.update_buttons_shown()
                };
                let updating = buttons != root.update_buttons_seen;
                root.update_buttons_seen = buttons;
                if limits_changed || updating {
                    cx.notify();
                }
            })
            .detach();
            root
        });
        // Asked after this draw: listing the computers reads the app, which is drawing now.
        let first_load = view.downgrade();
        cx.defer(move |cx| {
            let _ = first_load.update(cx, |root, cx| {
                root.load(false, cx);
                // Usage opens on Limits: ask for fresh account readings as picking Limits does.
                if root.metric == Metric::Limits {
                    root.set_metric(Metric::Limits, cx);
                }
            });
        });
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        self.usage_takeover = Some(view.clone());
        view
    }
}
