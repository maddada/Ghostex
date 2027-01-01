//! Usage's numbers: every computer's own sums (`totals` in server/src/accounts/usage_summary.rs)
//! added together for the chosen computers and agents. Pure, so the view only draws.
//!
//! CDXC:AgentProviders 2026-12-04 WHY:
//! Each computer adds up its own records once, in gxserver, so this window and the phone
//! (src/usage/costSummary.ts) show the same numbers; this file only adds computers and the chosen
//! agents together. A computer without `totals` (12.9.x) is `ComputerState::Outdated`.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

/// The window's periods, down its left side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Period {
    Today,
    Week,
    Month,
    Quarter,
}

impl Period {
    pub const ALL: [Period; 4] = [Period::Today, Period::Week, Period::Month, Period::Quarter];

    pub fn days(self) -> i64 {
        match self {
            Period::Today => 1,
            Period::Week => 7,
            Period::Month => 30,
            Period::Quarter => 90,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Period::Today => "Today",
            Period::Week => "7 days",
            Period::Month => "30 days",
            Period::Quarter => "90 days",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Metric {
    Cost,
    Tokens,
    Limits,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Breakdown {
    Model,
    Day,
    Computer,
}

/// An agent Cost and Tokens show: its provider id and what the computer says to draw it with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Agent {
    pub id: String,
    pub name: String,
    /// Its line, dot and bar colour: (dark theme, light theme); None draws it in the muted ink.
    pub line: Option<(u32, u32)>,
    /// Its logo, as the agent icon ids name it (`agent-icons/<icon>.svg`).
    pub icon: String,
}

/// What a computer from before 2026-12-05 (which sends only the provider id) is drawn with.
///
/// CDXC:AgentProviders 2026-12-04 DECISION:
/// User approved Antigravity as a third agent in Usage's Cost and Tokens (Q264 "Computer and
/// phone"): a row under Agents, a line on the chart, an entry in the agent filter and its own
/// models in the breakdown, with its logo as Limits draws it and its line in #5bbf7a, here and on
/// the phone (src/usage/costSummary.ts). Limits is unchanged: Antigravity accounts keep their
/// limits there.
fn known_agent(id: &str) -> Option<(&'static str, (u32, u32), &'static str)> {
    match id {
        "claude" => Some(("Claude", (0xd97757, 0xb85a3a), "claude")),
        "codex" => Some(("Codex", (0x8cbbe8, 0x285b8c), "codex")),
        "antigravity" => Some(("Antigravity", (0x5bbf7a, 0x2f8a4e), "antigravity-cli")),
        _ => None,
    }
}

fn hex_color(value: &Value) -> Option<u32> {
    let text = value.as_str()?.strip_prefix('#')?;
    (text.len() == 6)
        .then(|| u32::from_str_radix(text, 16).ok())
        .flatten()
}

/// One `totals.agents` entry as an agent, with the name, colours and logo the computer sent
/// (2026-12-05 on), or the ones this app knows for an older computer's ids.
fn agent_from(entry: &Value) -> Option<Agent> {
    let id = entry["provider"].as_str().filter(|id| !id.is_empty())?;
    let known = known_agent(id);
    let name = entry["name"]
        .as_str()
        .filter(|name| !name.trim().is_empty())
        .map(str::to_owned)
        .or_else(|| known.map(|(name, _, _)| name.to_owned()))
        .unwrap_or_else(|| {
            let mut chars = id.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        });
    let line = match (hex_color(&entry["color"]), hex_color(&entry["colorLight"])) {
        (Some(dark), light) => Some((dark, light.unwrap_or(dark))),
        _ => known.map(|(_, line, _)| line),
    };
    let icon = entry["icon"]
        .as_str()
        .filter(|icon| !icon.is_empty())
        .map(str::to_owned)
        .or_else(|| known.map(|(_, _, icon)| icon.to_owned()))
        .unwrap_or_else(|| id.to_owned());
    Some(Agent {
        id: id.to_owned(),
        name,
        line,
        icon,
    })
}

/// Every agent the computers that answered sent, in the computers' own order (each sends its
/// agents in gxserver's order; one only another computer has slots in after the agent before it).
///
/// CDXC:AgentProviders 2026-12-05 WHY:
/// The agents are not a list in this app any more: the computers send theirs, with names and
/// colours, so a new agent gxserver counts shows here without an app change.
pub(crate) fn agents(computers: &[Computer]) -> Vec<Agent> {
    let mut list: Vec<Agent> = Vec::new();
    for computer in computers {
        let Some((answer, _)) = computer.figures() else {
            continue;
        };
        let mut after: Option<usize> = None;
        for agent in answer["totals"]["agents"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(agent_from)
        {
            match list.iter().position(|known| known.id == agent.id) {
                Some(at) => after = Some(at),
                None => {
                    let at = after.map_or(0, |at| at + 1);
                    list.insert(at, agent);
                    after = Some(at);
                }
            }
        }
    }
    list
}

/// One computer's answer, as the window keeps it.
#[derive(Clone, Debug)]
pub(crate) enum ComputerState {
    Loading,
    Ready(Value),
    /// Its Ghostex has no Usage yet, or one that does not add up its own usage (12.9.x).
    Outdated,
    Failed(String),
}

#[derive(Clone, Debug)]
pub(crate) struct Computer {
    pub id: String,
    pub name: String,
    pub this_computer: bool,
    pub state: ComputerState,
    /// Its last counted answer for the chosen period (saved.rs), shown while it is read again.
    pub saved: Option<Saved>,
}

/// A computer's last counted answer and when it came (epoch ms).
#[derive(Clone, Debug)]
pub(crate) struct Saved {
    pub answer: Value,
    pub at_ms: i64,
}

/// Where a computer is, as the Computers card shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    /// Not answered yet, or still reading its records for the first time.
    Reading,
    Counted,
    Outdated,
    Failed,
}

impl Computer {
    pub fn phase(&self) -> Phase {
        match &self.state {
            ComputerState::Loading => Phase::Reading,
            ComputerState::Ready(answer) if answer["status"] == "scanning" => Phase::Reading,
            ComputerState::Ready(_) => Phase::Counted,
            ComputerState::Outdated => Phase::Outdated,
            ComputerState::Failed(_) => Phase::Failed,
        }
    }

    /// The answer its figures come from, and whether it is the saved one: its own answer once
    /// counted; while it is still being read, the last one saved for this period (if any).
    ///
    /// CDXC:AgentProviders 2026-12-05 DECISION:
    /// User, on the Usage loading look (option C): "show last cached data while loading pls but say
    /// it's no latest". A computer still being read adds its last saved figures (a note says they
    /// are not the latest); grey placeholders show only when nothing is saved. One that did not
    /// answer or needs an update adds nothing.
    pub fn figures(&self) -> Option<(&Value, bool)> {
        match (&self.state, self.phase()) {
            (ComputerState::Ready(answer), Phase::Counted) => Some((answer, false)),
            (_, Phase::Reading) => self.saved.as_ref().map(|saved| (&saved.answer, true)),
            _ => None,
        }
    }
}

/// A sum of tokens by type and their cost.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Sum {
    pub input: f64,
    pub cache_read: f64,
    pub cache_write: f64,
    pub output: f64,
    pub cost_input: f64,
    pub cost_cache_read: f64,
    pub cost_cache_write: f64,
    pub cost_output: f64,
    pub savings: f64,
    pub unpriced: f64,
}

impl Sum {
    /// A sum as a computer sends it; a figure left out is zero.
    fn from_json(sum: &Value) -> Sum {
        let mut out = Sum::default();
        out.add_row(sum);
        out
    }

    fn add_row(&mut self, row: &Value) {
        let n = |key: &str| row[key].as_f64().unwrap_or(0.0);
        self.input += n("input");
        self.cache_read += n("cacheRead");
        self.cache_write += n("cacheWrite");
        self.output += n("output");
        self.cost_input += n("costInput");
        self.cost_cache_read += n("costCacheRead");
        self.cost_cache_write += n("costCacheWrite");
        self.cost_output += n("costOutput");
        self.savings += n("savings");
        self.unpriced += n("unpriced");
    }

    pub fn add(&mut self, other: &Sum) {
        self.input += other.input;
        self.cache_read += other.cache_read;
        self.cache_write += other.cache_write;
        self.output += other.output;
        self.cost_input += other.cost_input;
        self.cost_cache_read += other.cost_cache_read;
        self.cost_cache_write += other.cost_cache_write;
        self.cost_output += other.cost_output;
        self.savings += other.savings;
        self.unpriced += other.unpriced;
    }

    pub fn tokens(&self) -> f64 {
        self.input + self.cache_read + self.cache_write + self.output
    }

    pub fn cost(&self) -> f64 {
        self.cost_input + self.cost_cache_read + self.cost_cache_write + self.cost_output
    }

    /// The figure the window shows in `metric` (Tokens, or Cost for both other views).
    pub fn value(&self, metric: Metric) -> f64 {
        if metric == Metric::Tokens {
            self.tokens()
        } else {
            self.cost()
        }
    }

    /// Cache reads over all input, cache writes included.
    pub fn cache_hit(&self) -> f64 {
        let input = self.input + self.cache_read + self.cache_write;
        if input > 0.0 {
            self.cache_read / input
        } else {
            0.0
        }
    }

    /// The four types in the window's order, as (label, cost, tokens).
    pub fn by_type(&self) -> [(&'static str, f64, f64); 4] {
        [
            ("Cache read", self.cost_cache_read, self.cache_read),
            ("Output", self.cost_output, self.output),
            ("Cache write", self.cost_cache_write, self.cache_write),
            ("Input", self.cost_input, self.input),
        ]
    }
}

/// Everything the window draws for the chosen period, computers and agents.
#[derive(Clone, Debug, Default)]
pub(crate) struct View {
    pub total: Sum,
    pub sessions: u64,
    pub buckets: Vec<String>,
    /// Every agent the computers sent (`agents`), shown or not, for the agent filter.
    pub catalog: Vec<Agent>,
    /// Per shown agent in `catalog` order: its sum, its sessions and one sum per bucket.
    pub agents: Vec<(Agent, (Sum, u64, Vec<Sum>))>,
    /// Per computer id, in the computers' order.
    pub computers: Vec<(String, Sum)>,
    /// Per (agent, model), largest first in the current metric when sorted by the view.
    pub models: Vec<ModelRow>,
    /// Per bucket and agent id.
    pub days: Vec<(String, BTreeMap<String, Sum>)>,
    /// Models with no known price and the user's own prices, for the prices editor.
    pub own_prices: BTreeMap<String, Value>,
    pub list_prices: BTreeMap<String, Value>,
    pub hourly: bool,
    /// A chosen computer still being read adds its saved figures, which are not the latest.
    pub includes_saved: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ModelRow {
    pub agent: Agent,
    pub model: String,
    pub sum: Sum,
    pub sessions: u64,
    pub per_bucket: Vec<Sum>,
    pub priced: bool,
}

/// Adds up the chosen computers' answers for every agent but the hidden ones. `buckets` come from
/// the first answer (every computer is asked with the same days and time zone, so they agree).
pub(crate) fn build(
    computers: &[Computer],
    chosen_computers: &BTreeSet<String>,
    hidden_agents: &BTreeSet<String>,
    metric: Metric,
) -> View {
    let mut view = View {
        catalog: agents(computers),
        ..View::default()
    };
    let shown = |id: &str| !hidden_agents.contains(id);
    let answers: Vec<(&Computer, &Value)> = computers
        .iter()
        .filter(|c| chosen_computers.contains(&c.id))
        .filter_map(|c| {
            let (answer, saved) = c.figures()?;
            view.includes_saved |= saved;
            Some((c, answer))
        })
        .collect();
    // The days come from a fresh answer before a saved one, which may be from an earlier day.
    let mut all_answers: Vec<(&Value, bool)> =
        computers.iter().filter_map(Computer::figures).collect();
    all_answers.sort_by_key(|(_, saved)| *saved);
    let all_answers: Vec<&Value> = all_answers.into_iter().map(|(answer, _)| answer).collect();
    view.buckets = all_answers
        .first()
        .and_then(|a| a["buckets"].as_array())
        .map(|b| {
            b.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    view.hourly = all_answers
        .first()
        .is_some_and(|a| a["resolution"] == "hour");
    let index: BTreeMap<&str, usize> = view
        .buckets
        .iter()
        .enumerate()
        .map(|(i, b)| (b.as_str(), i))
        .collect();
    let slots = view.buckets.len();
    view.agents = view
        .catalog
        .iter()
        .filter(|agent| shown(&agent.id))
        .map(|agent| {
            (
                agent.clone(),
                (Sum::default(), 0, vec![Sum::default(); slots]),
            )
        })
        .collect();
    let catalog = view.catalog.clone();
    let agent_of = |entry: &Value| {
        let id = entry["provider"].as_str()?;
        catalog.iter().find(|agent| agent.id == id).cloned()
    };
    let mut models: BTreeMap<(String, String), ModelRow> = BTreeMap::new();
    for (computer, answer) in &answers {
        let totals = &answer["totals"];
        // A computer's per-bucket sums line up with its own `buckets`.
        let slots_of: Vec<Option<usize>> = answer["buckets"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|b| b.as_str().and_then(|b| index.get(b).copied()))
            .collect();
        let add_buckets = |into: &mut Vec<Sum>, per_bucket: &Value| {
            for (i, sum) in per_bucket.as_array().into_iter().flatten().enumerate() {
                if let Some(Some(slot)) = slots_of.get(i) {
                    into[*slot].add(&Sum::from_json(sum));
                }
            }
        };
        let mut computer_sum = Sum::default();
        for entry in totals["agents"].as_array().into_iter().flatten() {
            let Some(agent) = agent_of(entry) else {
                continue;
            };
            if !shown(&agent.id) {
                continue;
            }
            let sum = Sum::from_json(&entry["sum"]);
            let sessions = entry["sessions"].as_u64().unwrap_or(0);
            view.total.add(&sum);
            view.sessions += sessions;
            computer_sum.add(&sum);
            if let Some((_, (agent_sum, count, per))) =
                view.agents.iter_mut().find(|(a, _)| a.id == agent.id)
            {
                agent_sum.add(&sum);
                *count += sessions;
                add_buckets(per, &entry["perBucket"]);
            }
        }
        for entry in totals["models"].as_array().into_iter().flatten() {
            let Some(agent) = agent_of(entry) else {
                continue;
            };
            let name = entry["model"].as_str().unwrap_or("unknown").to_string();
            if !entry["listPrice"].is_null() {
                view.list_prices
                    .insert(name.clone(), entry["listPrice"].clone());
            }
            if !shown(&agent.id) {
                continue;
            }
            let row = models
                .entry((agent.id.clone(), name.clone()))
                .or_insert_with(|| ModelRow {
                    agent,
                    model: name,
                    priced: true,
                    per_bucket: vec![Sum::default(); slots],
                    ..ModelRow::default()
                });
            row.sum.add(&Sum::from_json(&entry["sum"]));
            row.sessions += entry["sessions"].as_u64().unwrap_or(0);
            row.priced &= entry["priced"] != false;
            add_buckets(&mut row.per_bucket, &entry["perBucket"]);
        }
        if let Some(own) = answer["prices"]["own"].as_object() {
            for (model, price) in own {
                view.own_prices.insert(model.clone(), price.clone());
            }
        }
        view.computers.push((computer.id.clone(), computer_sum));
    }
    // The Day breakdown: newest first, buckets with no usage left out.
    view.days = view
        .buckets
        .iter()
        .enumerate()
        .filter_map(|(slot, bucket)| {
            let by_agent: BTreeMap<String, Sum> = view
                .agents
                .iter()
                .map(|(agent, (_, _, per))| (agent.id.clone(), per[slot]))
                .filter(|(_, sum)| sum.tokens() > 0.0)
                .collect();
            (!by_agent.is_empty()).then(|| (bucket.clone(), by_agent))
        })
        .rev()
        .collect();
    let mut models: Vec<ModelRow> = models.into_values().collect();
    models.sort_by(|a, b| {
        b.sum
            .value(metric)
            .partial_cmp(&a.sum.value(metric))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(b.sum.tokens().total_cmp(&a.sum.tokens()))
    });
    view.models = models;
    view
}

/// "$1,284", "$41.20", "$0.54" or "$0".
pub(crate) fn money(value: f64) -> String {
    if value >= 1000.0 {
        let whole = value.round() as u64;
        let text = whole.to_string();
        let mut out = String::new();
        for (i, ch) in text.chars().enumerate() {
            if i > 0 && (text.len() - i) % 3 == 0 {
                out.push(',');
            }
            out.push(ch);
        }
        format!("${out}")
    } else if value >= 100.0 {
        format!("${}", value.round() as u64)
    } else if value > 0.0 {
        format!("${value:.2}")
    } else {
        "$0".into()
    }
}

/// "2.6B", "96M", "14K", "512".
pub(crate) fn tokens(value: f64) -> String {
    let (div, unit) = if value >= 1e9 {
        (1e9, "B")
    } else if value >= 1e6 {
        (1e6, "M")
    } else if value >= 1e3 {
        (1e3, "K")
    } else {
        return format!("{}", value.round() as u64);
    };
    let scaled = value / div;
    if scaled >= 100.0 {
        format!("{}{unit}", scaled.round() as u64)
    } else {
        format!("{:.1}{unit}", scaled).replace(".0", "")
    }
}

/// The figure in `metric`.
pub(crate) fn figure(value: f64, metric: Metric) -> String {
    if metric == Metric::Tokens {
        tokens(value)
    } else {
        money(value)
    }
}

/// "Nov 4" for a day bucket, "2:00 PM" for an hour bucket.
pub(crate) fn bucket_label(bucket: &str) -> String {
    if let Some((_, hour)) = bucket.split_once('T') {
        return crate::app::helpers::clock::shown(&format!("{hour}:00"));
    }
    chrono::NaiveDate::parse_from_str(bucket, "%Y-%m-%d")
        .map(|d| d.format("%b %-d").to_string())
        .unwrap_or_else(|_| bucket.to_string())
}

/// "Nov 4 to Dec 3", or the day for Today.
pub(crate) fn range_label(buckets: &[String]) -> String {
    let first = buckets.first().map(String::as_str).unwrap_or("");
    let last = buckets.last().map(String::as_str).unwrap_or("");
    let day = |b: &str| bucket_label(b.split('T').next().unwrap_or(b));
    if first.contains('T') || first == last {
        day(first)
    } else {
        format!("{} to {}", day(first), day(last))
    }
}

/// The dates `period` covers ending today, as `range_label` writes them, for before any computer
/// has answered with its buckets: the top bar then shows its dates at once, so the reading status
/// after them is already where it stays.
pub(crate) fn period_range_label(period: Period) -> String {
    let today = chrono::Local::now().date_naive();
    let first = today - chrono::Duration::days(period.days() - 1);
    range_label(&[first.to_string(), today.to_string()])
}

/// "Saved just now", "Saved 5 min ago", "Saved 3 hours ago", "Saved 2 days ago": how old a
/// computer's saved figures are (the phone's `savedAgo` in src/copy.ts says the same).
pub(crate) fn saved_ago(at_ms: i64, now_ms: i64) -> String {
    let minutes = (now_ms - at_ms).max(0) / 60_000;
    let plural = |n: i64, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    match minutes {
        0 => "Saved just now".into(),
        1..=59 => format!("Saved {minutes} min ago"),
        60..=2_879 => format!("Saved {} ago", plural(minutes / 60, "hour")),
        _ => format!("Saved {} ago", plural(minutes / 1_440, "day")),
    }
}

/// The share of `part` in `whole` as "63%".
pub(crate) fn share(part: f64, whole: f64) -> String {
    if whole <= 0.0 {
        return "0%".into();
    }
    let percent = part / whole * 100.0;
    if percent > 0.0 && percent < 1.0 {
        "<1%".into()
    } else {
        format!("{}%", percent.round() as u64)
    }
}
