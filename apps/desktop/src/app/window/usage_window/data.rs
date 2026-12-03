//! The Usage window's numbers: every computer's answer (server/src/accounts/usage_summary.rs)
//! added together for the chosen computers and agents. Pure, so the view only draws.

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

pub(crate) const AGENTS: [&str; 2] = ["claude", "codex"];

pub(crate) fn agent_name(agent: &str) -> &'static str {
    if agent == "codex" { "Codex" } else { "Claude" }
}

/// One computer's answer, as the window keeps it.
#[derive(Clone, Debug)]
pub(crate) enum ComputerState {
    Loading,
    Ready(Value),
    /// Its Ghostex has no Usage window yet.
    Outdated,
    Failed(String),
}

#[derive(Clone, Debug)]
pub(crate) struct Computer {
    pub id: String,
    pub name: String,
    pub this_computer: bool,
    pub platform: &'static str,
    pub state: ComputerState,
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
    /// Per agent: its sum, its sessions and one sum per bucket.
    pub agents: BTreeMap<&'static str, (Sum, u64, Vec<Sum>)>,
    /// Per computer id, in the computers' order.
    pub computers: Vec<(String, Sum)>,
    /// Per (agent, model), largest first in the current metric when sorted by the view.
    pub models: Vec<ModelRow>,
    /// Per bucket and agent.
    pub days: Vec<(String, BTreeMap<&'static str, Sum>)>,
    /// Models with no known price and the user's own prices, for the prices editor.
    pub own_prices: BTreeMap<String, Value>,
    pub list_prices: BTreeMap<String, Value>,
    pub hourly: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ModelRow {
    pub agent: &'static str,
    pub model: String,
    pub sum: Sum,
    pub sessions: u64,
    pub per_bucket: Vec<Sum>,
    pub priced: bool,
}

fn agent_key(provider: &str) -> Option<&'static str> {
    match provider {
        "claude" => Some("claude"),
        "codex" => Some("codex"),
        _ => None,
    }
}

/// Adds up the chosen computers' answers for the chosen agents. `buckets` come from the first
/// answer (every computer is asked with the same days and time zone, so they agree).
pub(crate) fn build(
    computers: &[Computer],
    chosen_computers: &BTreeSet<String>,
    chosen_agents: &BTreeSet<&'static str>,
    metric: Metric,
) -> View {
    let mut view = View::default();
    let answers: Vec<(&Computer, &Value)> = computers
        .iter()
        .filter(|c| chosen_computers.contains(&c.id))
        .filter_map(|c| match &c.state {
            ComputerState::Ready(answer) => Some((c, answer)),
            _ => None,
        })
        .collect();
    let all_answers: Vec<&Value> = computers
        .iter()
        .filter_map(|c| match &c.state {
            ComputerState::Ready(answer) => Some(answer),
            _ => None,
        })
        .collect();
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
    for agent in chosen_agents {
        view.agents
            .insert(*agent, (Sum::default(), 0, vec![Sum::default(); slots]));
    }
    let mut models: BTreeMap<(&'static str, String), ModelRow> = BTreeMap::new();
    let mut days: BTreeMap<String, BTreeMap<&'static str, Sum>> = BTreeMap::new();
    for (computer, answer) in &answers {
        let mut computer_sum = Sum::default();
        for row in answer["rows"].as_array().into_iter().flatten() {
            let Some(agent) = agent_key(row["provider"].as_str().unwrap_or("")) else {
                continue;
            };
            if !chosen_agents.contains(agent) {
                continue;
            }
            let mut sum = Sum::default();
            sum.add_row(row);
            let bucket = row["bucket"].as_str().unwrap_or("");
            let slot = index.get(bucket).copied();
            view.total.add(&sum);
            computer_sum.add(&sum);
            if let Some((agent_sum, _, per)) = view.agents.get_mut(agent) {
                agent_sum.add(&sum);
                if let Some(slot) = slot {
                    per[slot].add(&sum);
                }
            }
            let model = row["model"].as_str().unwrap_or("unknown").to_string();
            let entry = models
                .entry((agent, model.clone()))
                .or_insert_with(|| ModelRow {
                    agent,
                    model,
                    priced: true,
                    per_bucket: vec![Sum::default(); slots],
                    ..ModelRow::default()
                });
            entry.sum.add(&sum);
            if let Some(slot) = slot {
                entry.per_bucket[slot].add(&sum);
            }
            days.entry(bucket.to_string())
                .or_default()
                .entry(agent)
                .or_default()
                .add(&sum);
        }
        for model in answer["models"].as_array().into_iter().flatten() {
            let Some(agent) = agent_key(model["provider"].as_str().unwrap_or("")) else {
                continue;
            };
            let name = model["model"].as_str().unwrap_or("unknown").to_string();
            if let Some(row) = models.get_mut(&(agent, name.clone())) {
                row.sessions += model["sessions"].as_u64().unwrap_or(0);
                row.priced &= model["priced"] != false;
            }
            if !model["listPrice"].is_null() {
                view.list_prices
                    .insert(name.clone(), model["listPrice"].clone());
            }
        }
        for agent in chosen_agents {
            let sessions = answer["sessions"][*agent].as_u64().unwrap_or(0);
            view.sessions += sessions;
            if let Some((_, count, _)) = view.agents.get_mut(agent) {
                *count += sessions;
            }
        }
        if let Some(own) = answer["prices"]["own"].as_object() {
            for (model, price) in own {
                view.own_prices.insert(model.clone(), price.clone());
            }
        }
        view.computers.push((computer.id.clone(), computer_sum));
    }
    let mut models: Vec<ModelRow> = models.into_values().collect();
    models.sort_by(|a, b| {
        b.sum
            .value(metric)
            .partial_cmp(&a.sum.value(metric))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(b.sum.tokens().total_cmp(&a.sum.tokens()))
    });
    view.models = models;
    view.days = days.into_iter().rev().collect();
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

/// "Nov 4" for a day bucket, "14:00" for an hour bucket.
pub(crate) fn bucket_label(bucket: &str) -> String {
    if let Some((_, hour)) = bucket.split_once('T') {
        return format!("{hour}:00");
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
