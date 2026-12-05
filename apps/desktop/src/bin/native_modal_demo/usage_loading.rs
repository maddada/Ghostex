//! Preview of Usage's Cost view while its computers are read (app/window/usage_window/render.rs
//! and data.rs, drawn from the app's own files): three computers, Macbook 16 (this one),
//! M7-Desktop and m7-arch. `GHOSTEX_NATIVE_MODAL_DEMO_STATE` picks the moment: `reading` (none has
//! answered and nothing is saved), `some` (Macbook 16 counted, M7-Desktop still read and showing
//! its figures saved 3 hours ago, m7-arch too old to count), `problem` (M7-Desktop didn't answer,
//! m7-arch too old), `stuck` (no computer could be counted) or `all` (every computer counted). `GHOSTEX_NATIVE_MODAL_DEMO_USAGE_LIST` set
//! opens the top bar's list of computers as if the pointer were over its reading status. Clicks
//! print what the app would run.
use std::collections::BTreeSet;

use gpui::{
    AnyElement, App, AppContext as _, Context, FocusHandle, IntoElement as _, KeyDownEvent, Window,
    div,
};
use gpui_component::input::InputState;
use serde_json::{Value, json};

#[path = "../../app/window/usage_window/data.rs"]
mod data;
#[path = "../../app/window/usage_window/render.rs"]
mod render;

use data::{Breakdown, Computer, ComputerState, Metric, Period, Saved};

/// The app's saved.rs: the preview keeps nothing on disk, only the clock is needed.
mod saved {
    pub(super) fn now_ms() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis() as i64)
    }
}

pub(crate) struct UpdateButton {
    pub label: String,
    pub op: &'static str,
    pub busy: bool,
}

pub(crate) struct PricesEditor {
    pub model: String,
    pub fields: [gpui::Entity<InputState>; 4],
    pub error: Option<String>,
    pub saving: bool,
}

/// The app's `UsageWindowRoot` (usage_window/mod.rs) with the fields render.rs reads; the answers
/// are set by hand instead of asked of gxserver.
pub(crate) struct UsageWindowRoot {
    pub(crate) focus: FocusHandle,
    pub(crate) period: Period,
    pub(crate) metric: Metric,
    pub(crate) breakdown: Breakdown,
    pub(crate) computers: Vec<Computer>,
    pub(crate) chosen_computers: BTreeSet<String>,
    pub(crate) hidden_agents: BTreeSet<String>,
    pub(crate) computer_menu: bool,
    pub(crate) agent_menu: bool,
    pub(crate) model_detail: Option<(String, String)>,
    pub(crate) prices: Option<PricesEditor>,
    pub(crate) hovered_bucket: Option<usize>,
    pub(crate) accounts: Vec<Value>,
    pub(crate) retrying: BTreeSet<String>,
    pub(crate) reading_status_hovered: bool,
    pub(crate) reading_list_hovered: bool,
}

/// Five agents, so the Agents list runs taller than the chart's least height and the chart
/// stretches to meet it.
const AGENTS: [(&str, &str, &str, &str, &str, f64); 5] = [
    ("claude", "Claude", "#d97757", "#b85a3a", "claude", 0.6),
    ("codex", "Codex", "#8cbbe8", "#285b8c", "codex", 0.3),
    (
        "antigravity",
        "Antigravity",
        "#5bbf7a",
        "#2f8a4e",
        "antigravity-cli",
        0.05,
    ),
    (
        "grok",
        "Grok Build",
        "#e2c46b",
        "#9a7b1f",
        "grok-build",
        0.03,
    ),
    (
        "opencode", "OpenCode", "#b48ead", "#7a4f73", "opencode", 0.02,
    ),
];

fn sum_for(cost: f64) -> Value {
    let tokens = cost * 930_000.0;
    json!({
        "input": tokens * 0.04, "cacheRead": tokens * 0.86, "cacheWrite": tokens * 0.07,
        "output": tokens * 0.03, "costInput": cost * 0.18, "costCacheRead": cost * 0.3,
        "costCacheWrite": cost * 0.27, "costOutput": cost * 0.25, "savings": cost * 2.1,
        "unpriced": 0,
    })
}

/// A computer's `usageSummary` answer for 30 days: `total` dollars over `sessions` sessions.
fn answer(total: f64, sessions: f64, seed: u64) -> Value {
    let mut state = seed;
    let mut random = move || {
        state = (state * 9301 + 49297) % 233280;
        state as f64 / 233280.0
    };
    let today = chrono::Local::now().date_naive();
    let buckets: Vec<String> = (0..30)
        .map(|i| (today - chrono::Duration::days(29 - i)).to_string())
        .collect();
    let mut agents = Vec::new();
    let mut models = Vec::new();
    for (id, name, color, light, icon, weight) in AGENTS {
        let shares: Vec<f64> = buckets.iter().map(|_| 0.4 + random()).collect();
        let whole: f64 = shares.iter().sum();
        let cost = total * weight;
        let per_bucket: Vec<Value> = shares.iter().map(|s| sum_for(cost * s / whole)).collect();
        let agent_sessions = (sessions * weight).round();
        agents.push(json!({
            "provider": id, "name": name, "color": color, "colorLight": light, "icon": icon,
            "sum": sum_for(cost), "sessions": agent_sessions as u64, "perBucket": per_bucket,
        }));
        let list: &[(&str, f64)] = match id {
            "claude" => &[("claude-opus-4-5", 0.7), ("claude-sonnet-4-5", 0.3)],
            "codex" => &[("gpt-5.1-codex", 1.0)],
            _ => &[("gemini-3-pro", 1.0)],
        };
        for (model, part) in list {
            models.push(json!({
                "provider": id, "model": model, "sum": sum_for(cost * part),
                "sessions": (agent_sessions * part).round() as u64,
                "perBucket": shares.iter().map(|s| sum_for(cost * part * s / whole)).collect::<Vec<_>>(),
                "priced": true,
                "listPrice": {"input": 3, "output": 15, "cacheRead": 0.3, "cacheWrite": 3.75},
            }));
        }
    }
    json!({
        "buckets": buckets, "resolution": "day", "status": "ready",
        "totals": {"agents": agents, "models": models}, "prices": {"own": {}},
    })
}

fn computers(state: &str) -> Vec<Computer> {
    let computer = |id: &str, name: &str, this_computer: bool, state: ComputerState| Computer {
        id: id.into(),
        name: name.into(),
        this_computer,
        state,
        saved: None,
    };
    let counted = |total, sessions, seed| ComputerState::Ready(answer(total, sessions, seed));
    match state {
        "some" => {
            let mut desktop = computer("m2", "M7-Desktop", false, ComputerState::Loading);
            desktop.saved = Some(Saved {
                answer: answer(55.4, 71.0, 2),
                at_ms: saved::now_ms() - 3 * 3_600_000,
            });
            vec![
                computer("local", "Macbook 16", true, counted(42.18, 61.0, 1)),
                desktop,
                computer("m3", "m7-arch", false, ComputerState::Outdated),
            ]
        }
        "problem" => vec![
            computer("local", "Macbook 16", true, counted(42.18, 61.0, 1)),
            computer(
                "m2",
                "M7-Desktop",
                false,
                ComputerState::Failed("The computer did not answer in time.".into()),
            ),
            computer("m3", "m7-arch", false, ComputerState::Outdated),
        ],
        "stuck" => vec![
            computer(
                "local",
                "Macbook 16",
                true,
                ComputerState::Failed("The computer did not answer in time.".into()),
            ),
            computer("m3", "m7-arch", false, ComputerState::Outdated),
        ],
        "all" => vec![
            computer("local", "Macbook 16", true, counted(42.18, 61.0, 1)),
            computer("m2", "M7-Desktop", false, counted(58.9, 76.0, 2)),
            computer("m3", "m7-arch", false, counted(17.32, 27.0, 3)),
        ],
        _ => vec![
            computer("local", "Macbook 16", true, ComputerState::Loading),
            computer("m2", "M7-Desktop", false, ComputerState::Loading),
            computer("m3", "m7-arch", false, ComputerState::Loading),
        ],
    }
}

impl UsageWindowRoot {
    fn demo(state: &str, cx: &mut Context<Self>) -> Self {
        let computers = computers(state);
        Self {
            focus: cx.focus_handle(),
            period: Period::Month,
            metric: Metric::Cost,
            breakdown: Breakdown::Model,
            chosen_computers: computers.iter().map(|c| c.id.clone()).collect(),
            computers,
            hidden_agents: BTreeSet::new(),
            computer_menu: false,
            agent_menu: false,
            model_detail: None,
            prices: None,
            hovered_bucket: None,
            accounts: Vec::new(),
            retrying: BTreeSet::new(),
            reading_status_hovered: std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_USAGE_LIST").is_ok(),
            reading_list_hovered: false,
        }
    }

    fn sync_accounts(&mut self, _cx: &App) {}

    fn on_key_down(&mut self, _: &KeyDownEvent, _: &mut Window, _: &mut Context<Self>) {}

    fn render_limits(&self, _p: render::Ink, _cx: &mut Context<Self>) -> AnyElement {
        div().into_any_element()
    }

    pub(crate) fn set_period(&mut self, period: Period, cx: &mut Context<Self>) {
        self.period = period;
        cx.notify();
    }

    pub(crate) fn set_metric(&mut self, metric: Metric, cx: &mut Context<Self>) {
        self.metric = metric;
        cx.notify();
    }

    pub(crate) fn load(&mut self, refresh: bool, _cx: &mut Context<Self>) {
        eprintln!("load refresh={refresh}");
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

    pub(crate) fn toggle_agent(&mut self, agent: &str, cx: &mut Context<Self>) {
        if !self.hidden_agents.remove(agent) {
            self.hidden_agents.insert(agent.to_owned());
        }
        cx.notify();
    }

    pub(crate) fn retry_computer(&mut self, id: &str, _cx: &mut Context<Self>) {
        eprintln!("ask {id} again");
    }

    /// The app reads this from Settings > Remote's update state; the preview's older computer has
    /// an update waiting.
    pub(crate) fn update_button(&self, computer: &Computer) -> Option<UpdateButton> {
        (!computer.this_computer).then(|| UpdateButton {
            label: "Update".into(),
            op: "install",
            busy: false,
        })
    }

    pub(crate) fn update_computer(&mut self, id: &str, op: &'static str, _cx: &mut Context<Self>) {
        eprintln!("remoteAppUpdate {op} on {id}");
    }

    pub(crate) fn open_prices(
        &mut self,
        model: String,
        _view: &data::View,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        eprintln!("open prices of {model}");
    }

    pub(crate) fn save_prices(&mut self, remove: bool, _cx: &mut Context<Self>) {
        eprintln!("save prices remove={remove}");
    }
}

/// At least the 1650x962 the screenshots are checked at.
const WIDTH: f32 = 1650.0;
const HEIGHT: f32 = 962.0;

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let state = demo.state.clone();
    let snapshot = std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_SNAPSHOT").unwrap_or_default();
    if !snapshot.trim().is_empty() {
        open_snapshot(state, snapshot.trim().to_string(), cx);
        return;
    }
    super::open_modal_window(
        WIDTH,
        HEIGHT,
        move |_, cx| cx.new(|cx| UsageWindowRoot::demo(&state, cx)),
        cx,
    );
}

/// Draws the preview in a window far off every screen, then writes the frame to `path` and quits.
#[cfg(feature = "modal-demo-snapshot")]
fn open_snapshot(state: String, path: String, cx: &mut App) {
    use gpui::{Bounds, WindowBounds, WindowOptions, point, px, size};
    use std::time::Duration;

    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(-10000.0), px(-10000.0)),
            size(px(WIDTH), px(HEIGHT)),
        ))),
        focus: false,
        show: true,
        titlebar: None,
        ..Default::default()
    };
    let window = cx
        .open_window(options, move |window, cx| {
            let view = cx.new(|cx| UsageWindowRoot::demo(&state, cx));
            cx.new(|cx| gpui_component::Root::new(view, window, cx))
        })
        .expect("open the snapshot window");
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(900))
            .await;
        let _ = window.update(cx, |_, window, _| window.refresh());
        cx.background_executor()
            .timer(Duration::from_millis(300))
            .await;
        let _ = window.update(cx, |_, window, _| match window.render_to_image() {
            Ok(image) => match image.save(&path) {
                Ok(()) => eprintln!("wrote {path}"),
                Err(error) => eprintln!("couldn't write {path}: {error}"),
            },
            Err(error) => eprintln!("couldn't draw the snapshot: {error}"),
        });
        let _ = cx.update(|cx| cx.quit());
    })
    .detach();
}

#[cfg(not(feature = "modal-demo-snapshot"))]
fn open_snapshot(_state: String, _path: String, cx: &mut App) {
    eprintln!("snapshots need: cargo build --bin native-modal-demo --features modal-demo-snapshot");
    cx.quit();
}
