//! The Usage window: Claude and Codex usage from every connected computer, in tokens or in cost at
//! API prices, with the accounts' limits. Opened from the rail's Usage button, Commands (Open
//! Usage) and its hotkey (none by default, Q5951); the same three close it again.
//!
//! CDXC:AgentProviders 2026-12-03 DECISION:
//! User (Q5826 "window"): "See the one in [the other agent GUI] we need a button in the rail to show
//! same thing basically with all the features there". Q5827 "api prices": Cost on a subscription is
//! what the same tokens would cost at API prices, labelled so. Q5864, every part: "core" (periods
//! Today, 7, 30 and 90 days down the left, Cost and Tokens, the total with its sessions, a row per
//! agent and per computer, a line per agent on the chart, hourly for Today, computer and agent
//! filters), "totals" (processed tokens, cached and uncached input, output, cache savings, and
//! cost or tokens by type), "breakdown" (by model, day or computer), "limits" (the Limits view),
//! "model details" (a model's card on click), "own prices" (prices for a model the list lacks),
//! "keys" (C, T and L switch Cost, Tokens and Limits; Q5951 "No shortcut by default" left the
//! window's own hotkey unset until the user picks one in Hotkeys). Q5865 "same
//! window": with CLIProxyAPI the same window opens; the hub's accounts show under Limits.
//! SEE-ALSO: server/src/accounts/usage_summary.rs (each computer's numbers),
//! server/src/accounts/usage_prices.rs (API prices and the user's own), sidebar_rail (the button).

mod data;
mod render;

use std::collections::BTreeSet;
use std::time::Duration;

use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Context, FocusHandle, KeyDownEvent, Pixels,
    Styled as _, TitlebarOptions, WeakEntity, Window, WindowBounds, WindowOptions, px, size,
};
use gpui_component::Root;
use gpui_component::input::InputState;
use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::helpers::{
    gpui_gxserver_rpc_result, gpui_remote_gxserver_rpc_result,
    live_glass_window_creation_background, set_own_glass_window,
};
use data::{Breakdown, Computer, ComputerState, Metric, Period};

const USAGE_WINDOW_WIDTH: f32 = 1060.0;
const USAGE_WINDOW_HEIGHT: f32 = 820.0;
const USAGE_WINDOW_MIN_WIDTH: f32 = 760.0;
const USAGE_WINDOW_MIN_HEIGHT: f32 = 520.0;
/// The first ask of a computer waits for its first scan (usage_summary.rs `WAIT_FOR_SCAN`).
const SUMMARY_TIMEOUT: Duration = Duration::from_secs(45);
/// While a computer is still reading its records, it is asked again after this long.
const RETRY_WHILE_SCANNING: Duration = Duration::from_secs(3);

/// The window while it is open.
#[derive(Default)]
pub(crate) struct UsageWindowState {
    window: Option<AnyWindowHandle>,
}

/// The prices editor: the model, its four fields and the computers it is saved to.
pub(crate) struct PricesEditor {
    pub model: String,
    pub fields: [gpui::Entity<InputState>; 4],
    pub error: Option<String>,
    pub saving: bool,
}

/// The window's root: what it shows and what each computer answered.
pub(crate) struct UsageWindowRoot {
    app: WeakEntity<GhostexGpuiApp>,
    pub(crate) focus: FocusHandle,
    pub(crate) period: Period,
    pub(crate) metric: Metric,
    pub(crate) breakdown: Breakdown,
    pub(crate) computers: Vec<Computer>,
    pub(crate) chosen_computers: BTreeSet<String>,
    pub(crate) chosen_agents: BTreeSet<&'static str>,
    pub(crate) computer_menu: bool,
    pub(crate) agent_menu: bool,
    /// The model whose card is open: (agent, model).
    pub(crate) model_detail: Option<(&'static str, String)>,
    pub(crate) prices: Option<PricesEditor>,
    /// The chart's hovered bucket.
    pub(crate) hovered_bucket: Option<usize>,
    /// Each ask carries this; an answer to an older ask is dropped.
    generation: u64,
    /// The app's account limits, copied when the window draws.
    pub(crate) accounts: Vec<Value>,
}

impl UsageWindowRoot {
    fn new(app: WeakEntity<GhostexGpuiApp>, cx: &mut Context<Self>) -> Self {
        Self {
            app,
            focus: cx.focus_handle(),
            period: Period::Month,
            metric: Metric::Cost,
            breakdown: Breakdown::Model,
            computers: Vec::new(),
            chosen_computers: BTreeSet::new(),
            chosen_agents: data::AGENTS.into_iter().collect(),
            computer_menu: false,
            agent_menu: false,
            model_detail: None,
            prices: None,
            hovered_bucket: None,
            generation: 0,
            accounts: Vec::new(),
        }
    }

    /// The computers to ask: this one, then each connected computer (not a connection back to
    /// this one, whose records are this computer's), named as in Settings > Remote.
    fn current_computers(
        &self,
        cx: &gpui::App,
    ) -> Vec<(Computer, Option<crate::GpuiRemoteGxserverRequestTarget>)> {
        let mut list = vec![(
            Computer {
                id: "local".into(),
                name: crate::host_name::local_computer_name(),
                this_computer: true,
                platform: std::env::consts::OS,
                state: ComputerState::Loading,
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
                            platform: match connection.execution_target {
                                crate::app::helpers::GpuiRemoteExecutionTarget::WindowsPowerShell => {
                                    "windows"
                                }
                                _ => "",
                            },
                            state: ComputerState::Loading,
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
        self.computers = targets
            .iter()
            .map(|(computer, _)| {
                let mut computer = computer.clone();
                // The last answer stays on screen until the new one arrives.
                if let Some(old) = previous.iter().find(|c| c.id == computer.id) {
                    if matches!(old.state, ComputerState::Ready(_)) {
                        computer.state = old.state.clone();
                    }
                }
                computer
            })
            .collect();
        let offset = chrono::Local::now().offset().local_minus_utc() / 60;
        let params = json!({
            "operation": "usageSummary",
            "days": self.period.days(),
            "utcOffsetMinutes": offset,
            "refresh": refresh,
        });
        for (computer, target) in targets {
            self.ask(computer.id, target, params.clone(), generation, cx);
        }
        cx.notify();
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
                        Ok(answer) => ComputerState::Ready(answer),
                        Err(error) if error.contains("Unknown account operation") => {
                            ComputerState::Outdated
                        }
                        Err(error) => ComputerState::Failed(error),
                    };
                    let scanning = matches!(&state, ComputerState::Ready(answer)
                        if matches!(answer["status"].as_str(), Some("scanning" | "refreshing")));
                    if let Some(computer) = this.computers.iter_mut().find(|c| c.id == id) {
                        computer.state = state;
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
        self.metric = metric;
        if metric == Metric::Limits {
            // The Limits view shows the app's last account readings; this asks for new ones.
            if let Some(app) = self.app.upgrade() {
                app.update(cx, |app, cx| app.refresh_titlebar_accounts(cx));
            }
        }
        cx.notify();
    }

    pub(crate) fn toggle_computer(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.chosen_computers.remove(id) {
            self.chosen_computers.insert(id.to_string());
        }
        cx.notify();
    }

    pub(crate) fn choose_all_computers(&mut self, cx: &mut Context<Self>) {
        self.chosen_computers = self.computers.iter().map(|c| c.id.clone()).collect();
        cx.notify();
    }

    pub(crate) fn toggle_agent(&mut self, agent: &'static str, cx: &mut Context<Self>) {
        if !self.chosen_agents.remove(agent) {
            self.chosen_agents.insert(agent);
        }
        cx.notify();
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

    /// C, T and L switch the view; Escape closes a card or menu. Typing in the prices editor is left
    /// to its fields.
    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if keystroke.key == "escape" {
            if self.prices.take().is_some()
                || self.model_detail.take().is_some()
                || std::mem::take(&mut self.computer_menu)
                || std::mem::take(&mut self.agent_menu)
            {
                cx.stop_propagation();
                cx.notify();
            }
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
            self.accounts = app.read(cx).titlebar_accounts.clone();
        }
    }
}

impl gpui::Focusable for UsageWindowRoot {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

fn usage_window_bounds(main: Bounds<Pixels>) -> Bounds<Pixels> {
    let width = USAGE_WINDOW_WIDTH.min(f32::from(main.size.width).max(USAGE_WINDOW_MIN_WIDTH));
    let height = USAGE_WINDOW_HEIGHT.min(f32::from(main.size.height).max(USAGE_WINDOW_MIN_HEIGHT));
    Bounds::centered_at(main.center(), size(px(width), px(height)))
}

impl GhostexGpuiApp {
    /// Whether the Usage window is open.
    pub(crate) fn usage_window_open(&self) -> bool {
        self.usage_window.window.is_some()
    }

    /// The rail's Usage button, Open Usage in Commands and the Usage hotkey: opens the window, or
    /// closes it when it is open.
    pub(crate) fn toggle_usage_window(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.usage_window.window.take() {
            set_own_glass_window(handle.window_id(), false);
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            });
            cx.notify();
            return;
        }
        self.open_usage_window(cx);
    }

    fn open_usage_window(&mut self, cx: &mut Context<Self>) {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(usage_window_bounds(
                self.main_window_bounds,
            ))),
            display_id: self.main_window_display_id,
            titlebar: Some(TitlebarOptions {
                title: Some("Usage".into()),
                appears_transparent: cfg!(target_os = "macos"),
                traffic_light_position: cfg!(target_os = "macos")
                    .then(|| gpui::point(px(11.0), px(11.5))),
            }),
            #[cfg(target_os = "macos")]
            app_owns_titlebar_drag: true,
            window_background: live_glass_window_creation_background(),
            window_min_size: Some(size(
                px(USAGE_WINDOW_MIN_WIDTH),
                px(USAGE_WINDOW_MIN_HEIGHT),
            )),
            app_id: crate::gpui_platform_window_app_id(),
            icon: crate::gpui_platform_window_icon(),
            focus: crate::app::window_activation::may_take_keyboard(cx),
            show: true,
            ..Default::default()
        };
        let app = cx.entity();
        // Deferred: the click arrives inside a window update, where opening a window is refused.
        cx.defer(move |cx| {
            if app.read(cx).usage_window.window.is_some() {
                return;
            }
            let weak = app.downgrade();
            let on_close = app.downgrade();
            let opened = cx.open_window(options, move |window, cx| {
                window.set_window_title("Usage");
                let root = cx.new(|cx: &mut Context<UsageWindowRoot>| {
                    let mut root = UsageWindowRoot::new(weak.clone(), cx);
                    root.load(false, cx);
                    // The Limits view follows the app's account readings.
                    if let Some(app) = weak.upgrade() {
                        cx.observe(&app, |root: &mut UsageWindowRoot, app, cx| {
                            if root.metric == Metric::Limits
                                && root.accounts != app.read(cx).titlebar_accounts
                            {
                                cx.notify();
                            }
                        })
                        .detach();
                    }
                    root
                });
                let focus = root.read(cx).focus.clone();
                window.focus(&focus, cx);
                let window_id = window.window_handle().window_id();
                window.on_window_should_close(cx, move |_, cx| {
                    set_own_glass_window(window_id, false);
                    let on_close = on_close.clone();
                    cx.defer(move |cx| {
                        let _ = on_close.update(cx, |app, cx| {
                            if app
                                .usage_window
                                .window
                                .is_some_and(|w| w.window_id() == window_id)
                            {
                                app.usage_window.window = None;
                                cx.notify();
                            }
                        });
                    });
                    true
                });
                cx.new(|cx| Root::new(root, window, cx).bg(gpui::transparent_black()))
            });
            let Ok(handle) = opened else {
                return;
            };
            let handle: AnyWindowHandle = handle.into();
            set_own_glass_window(handle.window_id(), true);
            app.update(cx, |app, cx| {
                app.usage_window.window = Some(handle);
                cx.notify();
            });
        });
    }
}
