//! Preview of Usage's Cost view while its computers are read (app/window/usage_window/render.rs
//! and data.rs, drawn from the app's own files): three computers, Macbook 16 (this one),
//! M7-Desktop and m7-arch. `GHOSTEX_NATIVE_MODAL_DEMO_STATE` picks the moment: `reading` (none has
//! answered and nothing is saved), `some` (Macbook 16 counted, M7-Desktop still read and showing
//! its figures saved 3 hours ago, m7-arch too old to count), `problem` (M7-Desktop didn't answer,
//! m7-arch too old), `stuck` (no computer could be counted), `all` (every computer counted) or
//! `limits` (the Limits view with three made-up accounts, from the app's limits.rs) or
//! `limits-mixed` (seven accounts of mixed heights) or `limits-moved` (those seven in an order the
//! user dragged them into: the least used first) or `limits-confirm` (`limits` with Personal's
//! Fable-only reset asking "Use this Fable reset now?"). `GHOSTEX_NATIVE_MODAL_DEMO_USAGE_LIST` set
//! opens the top bar's list of computers as if the pointer were over its reading status. Clicks
//! print what the app would run.
use std::collections::BTreeSet;

use gpui::{App, AppContext as _, Context, FocusHandle, KeyDownEvent, Window};
use gpui_component::input::InputState;
use serde_json::{Value, json};

#[path = "../../app/window/usage_window/data.rs"]
mod data;
#[path = "../../app/window/usage_window/limits.rs"]
mod limits;
#[path = "../../app/window/usage_window/limits_accounts.rs"]
mod limits_accounts;
#[path = "../../app/window/usage_window/limits_drag.rs"]
mod limits_drag;
#[path = "../../app/window/usage_window/limits_resets.rs"]
mod limits_resets;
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
    pub(crate) limits_order: Option<Vec<String>>,
    pub(crate) retrying: BTreeSet<String>,
    pub(crate) resets: limits_resets::ResetState,
    pub(crate) limits_fit: std::rc::Rc<std::cell::Cell<limits::LimitsFit>>,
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

/// Made-up accounts for the Limits view: Personal (Claude) has a limit used up and one reset,
/// Work (Claude) has three limits and three resets, Team (Codex) two limits and two resets.
fn limits_accounts_fixture() -> Vec<Value> {
    let now = saved::now_ms();
    let at = |minutes: i64| {
        chrono::DateTime::from_timestamp_millis(now + minutes * 60_000)
            .map(|date| date.to_rfc3339())
            .unwrap_or_default()
    };
    let window = |id: &str, used: f64, seconds: u64, minutes: i64| json!({"id": id, "usedPercent": used, "limitWindowSeconds": seconds, "resetsAt": at(minutes)});
    let fable = |used: f64, minutes: i64| {
        json!({"id": "sevenDayFable", "model": "Fable", "usedPercent": used,
               "limitWindowSeconds": 604_800, "resetsAt": at(minutes)})
    };
    let account =
        |key: &str, provider: &str, name: &str, plan: &str, resets: Value, usage: Value| {
            let count = resets.as_array().map_or(0, Vec::len);
            json!({"id": key, "titlebarKey": key, "titlebarMachine": "local", "provider": provider,
               "name": name, "email": format!("{}@example.com", name.to_lowercase()),
               "plan": plan, "status": "ready", "registered": true, "resetCredits": count,
               "resetCreditDetails": resets, "usage": usage})
        };
    let grant = |id: &str, days: i64, clears: &[&str]| json!({"id": id, "expiresAt": at(days * 1_440 + 250), "clears": clears});
    vec![
        account(
            "work",
            "claude",
            "Work",
            "Max",
            json!([
                grant("grant_summer", 13, &["five_hour", "seven_day"]),
                json!({"id": "grant_spring", "expiresAt": at(6 * 1_440 + 250),
                       "clears": ["five_hour", "seven_day"],
                       "note": "Only works once you reach a usage limit."}),
                grant(
                    "grant_winter",
                    20,
                    &["five_hour", "seven_day", "seven_day_overage_included"]
                )
            ]),
            json!([
                window("fiveHour", 12.0, 18_000, 190),
                window("sevenDay", 31.0, 604_800, 1_560),
                fable(1.0, 1_560)
            ]),
        ),
        account(
            "team",
            "codex",
            "Team",
            "Plus",
            json!([
                json!({"id": "credit_one", "expiresAt": at(9 * 1_440)}),
                json!({"id": "credit_two", "expiresAt": at(23 * 1_440)})
            ]),
            json!([
                window("fiveHour", 0.0, 18_000, 298),
                window("sevenDay", 31.0, 604_800, 5_820)
            ]),
        ),
        account(
            "personal",
            "claude",
            "Personal",
            "Max",
            // GitHub #1656: the week used up, Fable not, and a reset that only covers Fable
            // (gxserver labels it `scope: "Fable"`) beside one that covers all usage.
            json!([
                json!({"id": "grant_fable", "expiresAt": at(2 * 1_440 + 250),
                       "clears": ["seven_day_overage_included"], "scope": "Fable"}),
                grant(
                    "grant_autumn",
                    5,
                    &["five_hour", "seven_day", "seven_day_overage_included"]
                )
            ]),
            json!([window("sevenDay", 100.0, 604_800, 1_049), fable(0.0, 1_049)]),
        ),
    ]
}

/// Seven made-up accounts of mixed heights for `limits-mixed`: two limits used up and no resets,
/// one Cursor month, an Antigravity account with long model names, and a three-limit card.
fn mixed_limits_fixture() -> Vec<Value> {
    let now = saved::now_ms();
    let at = |minutes: i64| {
        chrono::DateTime::from_timestamp_millis(now + minutes * 60_000)
            .map(|date| date.to_rfc3339())
            .unwrap_or_default()
    };
    let window = |id: &str, used: f64, seconds: u64, minutes: Option<i64>| {
        let mut window = json!({"id": id, "usedPercent": used, "limitWindowSeconds": seconds});
        if let Some(minutes) = minutes {
            window["resetsAt"] = json!(at(minutes));
        }
        window
    };
    let model = |model: &str, used: f64, seconds: u64, minutes: Option<i64>| {
        let mut window = window(&format!("{model}-{seconds}"), used, seconds, minutes);
        window["model"] = json!(model);
        window
    };
    let account = |key: &str,
                   provider: &str,
                   name: &str,
                   plan: &str,
                   resets: Option<u64>,
                   usage: Value| {
        let mut account = json!({"id": key, "titlebarKey": key, "titlebarMachine": "local",
            "provider": provider, "name": name,
            "email": format!("{}@example.com", name.to_lowercase()), "plan": plan,
            "status": "ready", "registered": true, "usage": usage});
        if let Some(resets) = resets {
            account["resetCredits"] = json!(resets);
            account["resetCreditDetails"] = json!((0..resets)
                .map(|n| json!({"id": format!("grant_{key}_{n}"), "expiresAt": at((n as i64 + 3) * 1_440)}))
                .collect::<Vec<_>>());
        }
        account
    };
    vec![
        account(
            "ivy",
            "claude",
            "Ivy",
            "",
            Some(0),
            json!([
                window("sevenDay", 100.0, 604_800, Some(558)),
                model("Fable", 100.0, 604_800, Some(558)),
            ]),
        ),
        account(
            "juno",
            "codex",
            "Juno",
            "",
            Some(2),
            json!([
                window("fiveHour", 11.0, 18_000, Some(233)),
                window("sevenDay", 49.0, 604_800, Some(5_340)),
            ]),
        ),
        account(
            "kai",
            "claude",
            "Kai",
            "",
            Some(3),
            json!([
                window("sevenDay", 36.0, 604_800, Some(1_098)),
                model("Fable", 1.0, 604_800, Some(1_098)),
            ]),
        ),
        account(
            "studio",
            "cursor",
            "Studio",
            "Premium",
            None,
            json!([window("month", 15.0, 2_592_000, Some(1_740)),]),
        ),
        account(
            "lark",
            "claude",
            "Lark",
            "",
            Some(0),
            json!([
                window("sevenDay", 8.0, 604_800, Some(9_300)),
                model("Fable", 0.0, 604_800, Some(9_300)),
            ]),
        ),
        account(
            "moss",
            "antigravity",
            "Moss",
            "",
            None,
            json!([
                window("fiveHour", 0.0, 18_000, Some(215)),
                window("sevenDay", 8.0, 604_800, Some(8_580)),
                model("Claude/GPT", 0.0, 18_000, None),
                model("Claude/GPT", 0.0, 604_800, None),
            ]),
        ),
        account(
            "sp",
            "claude",
            "SP",
            "",
            Some(3),
            json!([
                window("fiveHour", 0.0, 18_000, None),
                window("sevenDay", 2.0, 604_800, Some(7_560)),
                model("Fable", 0.0, 604_800, Some(7_560)),
            ]),
        ),
    ]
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
            metric: if state.starts_with("limits") {
                Metric::Limits
            } else {
                Metric::Cost
            },
            breakdown: Breakdown::Model,
            chosen_computers: computers.iter().map(|c| c.id.clone()).collect(),
            computers,
            hidden_agents: BTreeSet::new(),
            computer_menu: false,
            agent_menu: false,
            model_detail: None,
            prices: None,
            hovered_bucket: None,
            accounts: match state {
                "limits" | "limits-confirm" => limits_accounts_fixture(),
                "limits-mixed" | "limits-moved" => mixed_limits_fixture(),
                _ => Vec::new(),
            },
            // A computer that keeps an order; `limits-moved` has one saved, the reverse of the
            // closest-to-a-limit order the others open in.
            limits_order: Some(if state == "limits-moved" {
                let accounts = mixed_limits_fixture();
                let rows = limits_accounts::limits_accounts(&accounts, saved::now_ms());
                ghostex_gx_chat_core::menus::limits_cards::limits_cards(&rows, saved::now_ms())
                    .into_iter()
                    .rev()
                    .map(|card| card.key)
                    .collect()
            } else {
                Vec::new()
            }),
            retrying: BTreeSet::new(),
            resets: if state == "limits-confirm" {
                limits_resets::ResetState::asking("personal".into(), "grant_fable#1".into())
            } else {
                limits_resets::ResetState::default()
            },
            limits_fit: Default::default(),
            reading_status_hovered: std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_USAGE_LIST").is_ok(),
            reading_list_hovered: false,
        }
    }

    fn sync_accounts(&mut self, _cx: &App) {}

    pub(crate) fn cached_or_build_view(&mut self) -> std::rc::Rc<data::View> {
        std::rc::Rc::new(data::build(
            &self.computers,
            &self.chosen_computers,
            &self.hidden_agents,
            self.metric,
        ))
    }

    /// A card dropped on another: the preview keeps the order and prints what the app would save.
    pub(crate) fn save_limits_order(&mut self, shown: Vec<String>, cx: &mut Context<Self>) {
        eprintln!("setLimitsOrder {shown:?}");
        let saved = self.limits_order.clone().unwrap_or_default();
        self.limits_order = Some(limits_drag::merged_order(&saved, &shown));
        cx.notify();
    }

    fn on_key_down(&mut self, _: &KeyDownEvent, _: &mut Window, _: &mut Context<Self>) {}

    pub(crate) fn open_accounts_settings(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        eprintln!("open Settings > Accounts");
    }

    pub(crate) fn read_account_again(&mut self, key: String, _cx: &mut Context<Self>) {
        eprintln!("readUsageNow {key}");
    }

    /// The preview answers a claim at once, as the computer would on success.
    pub(crate) fn redeem_limit_reset(
        &mut self,
        titlebar_key: String,
        credit_id: String,
        request_id: String,
        cx: &mut Context<Self>,
    ) {
        eprintln!("redeemReset {titlebar_key} {credit_id} {request_id}");
        self.finish_reset(
            "success",
            "Reset used. Your limits are fresh again.".into(),
            cx,
        );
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

    /// The app reads this from Settings > Devices's update state; the preview's older computer has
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
    // `limits` takes the shared snapshot, which also runs GHOSTEX_NATIVE_MODAL_DEMO_CLICKS (the
    // reset list's chevron, Use and Reset).
    if !snapshot.trim().is_empty() && !state.starts_with("limits") {
        open_snapshot(state, snapshot.trim().to_string(), cx);
        return;
    }
    // GHOSTEX_NATIVE_MODAL_DEMO_USAGE_WIDTH=<points> draws it narrower, for Limits' fewer columns.
    let width = std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_USAGE_WIDTH")
        .ok()
        .and_then(|width| width.trim().parse().ok())
        .unwrap_or(WIDTH);
    super::open_modal_window(
        width,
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
