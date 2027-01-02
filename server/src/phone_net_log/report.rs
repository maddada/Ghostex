//! Turns the stored timings into what `ghostex phone-log` prints: one waterfall per connection, and
//! the usual and the slow times per step, route and network.

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;
use serde_json::{json, Map, Value};

/// What makes the phone connect or open something: each one begins a waterfall.
const TRIGGERS: &[&str] = &[
    "app.start",
    "app.resume",
    "app.front",
    "net.changed",
    "drop.detected",
    "chat.open",
];
/// Coming back to the front and a new network arrive as several records of one moment.
const SAME_MOMENT_MS: f64 = 1_500.0;
/// A step whose end was never recorded holds its waterfall this long.
const UNENDED_MS: f64 = 60_000.0;
/// What the person waits for, in the order they matter.
const GOALS: &[&str] = &["chat.live", "list.fresh", "chat.painted", "list.painted"];

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub name: String,
    /// After the waterfall's start.
    pub start_ms: f64,
    /// `None`: it never ended.
    pub ms: Option<f64>,
    pub outcome: Option<String>,
    /// Timed by this computer.
    pub computer: bool,
    /// Happened at one moment.
    pub moment: bool,
    pub attrs: Map<String, Value>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    pub phone: String,
    pub run: String,
    /// The app's version, and which build of the test app it was.
    pub app: String,
    /// On this computer's clock.
    pub at: i64,
    pub trigger: String,
    pub network: String,
    pub route: String,
    /// Until the first of what the person waited for, and which that was.
    pub ready_ms: Option<f64>,
    pub ready: Option<String>,
    pub steps: Vec<Step>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usual {
    pub step: String,
    pub route: String,
    pub network: String,
    pub app: String,
    pub count: usize,
    pub failed: usize,
    pub median_ms: f64,
    /// 95 of 100 were quicker.
    pub slow_ms: f64,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub phones: Vec<Value>,
    pub connections: Vec<Connection>,
    pub usual: Vec<Usual>,
    /// Connections that were lost.
    pub drops: Vec<Value>,
    /// Connections the phone itself put a new one in the place of.
    pub moves: Vec<Value>,
}

struct Run {
    phone: String,
    context: Value,
    /// This computer's clock minus the phone's.
    offset_ms: Option<f64>,
    records: BTreeMap<u64, Value>,
}

/// Everything stored since `since_ms` (this computer's clock), oldest first.
pub fn report(entries: &[Value], phone: Option<&str>, since_ms: Option<u64>) -> Report {
    let mut runs: BTreeMap<(String, String), Run> = BTreeMap::new();
    // By phone and the id the phone gave the socket.
    let mut ours: HashMap<(String, String), Vec<&Value>> = HashMap::new();
    for entry in entries {
        let Some(device) = entry["device"].as_str() else {
            continue;
        };
        // An answer over SSH names no phone; its id joins it below.
        if !device.is_empty() && phone.is_some_and(|wanted| !device.starts_with(wanted)) {
            continue;
        }
        if let Some(link) = entry["server"]["link"].as_str() {
            let key = (device.to_string(), link.to_string());
            ours.entry(key).or_default().push(entry);
            continue;
        }
        let Some(id) = entry["run"]["id"].as_str() else {
            continue;
        };
        let run = runs
            .entry((id.to_string(), device.to_string()))
            .or_insert_with(|| Run {
                phone: device.to_string(),
                context: entry["run"].clone(),
                offset_ms: None,
                records: BTreeMap::new(),
            });
        if let Some(offset) = entry["clock"]["offsetMs"].as_f64() {
            run.offset_ms = Some(offset);
        }
        for record in entry["records"].as_array().into_iter().flatten() {
            if let Some(seq) = record["seq"].as_u64() {
                run.records.insert(seq, record.clone());
            }
        }
    }
    let mut report = Report::default();
    for ((id, _), run) in &runs {
        let mut found = connections(id, run, &ours);
        found.retain(|one| since_ms.is_none_or(|since| one.at >= since as i64));
        if found.is_empty() {
            continue;
        }
        let mut about = run.context.clone();
        about["phone"] = Value::from(run.phone.clone());
        about["clockOffsetMs"] = json!(run.offset_ms);
        report.phones.push(about);
        report.connections.append(&mut found);
    }
    report.connections.sort_by_key(|one| one.at);
    report.usual = usual(&report.connections);
    (report.moves, report.drops) = drops(&report.connections)
        .into_iter()
        .partition(|drop| drop["attrs"]["cause"] == "replaced");
    report
}

fn connections(
    id: &str,
    run: &Run,
    ours: &HashMap<(String, String), Vec<&Value>>,
) -> Vec<Connection> {
    let offset = run.offset_ms.unwrap_or(0.0);
    // Ends by span; a step the native side timed is recorded after ones that began later, so the
    // order is the clock's and not the records'.
    let mut ends: HashMap<u64, &Value> = HashMap::new();
    let mut begun: Vec<&Value> = vec![];
    for record in run.records.values() {
        match (record["kind"].as_str(), record["span"].as_u64()) {
            (Some("end"), Some(span)) => {
                ends.insert(span, record);
            }
            _ => begun.push(record),
        }
    }
    let mono = |record: &Value| record["mono"].as_f64().unwrap_or_default();
    begun.sort_by(|a, b| mono(a).total_cmp(&mono(b)));

    let mut found: Vec<Connection> = vec![];
    // The current waterfall's start, and until when a dial of it runs.
    let mut from = 0.0;
    let mut dialling_until = f64::MIN;
    // Until when a check or a dial runs, and until when a dial that takes the old connection's place.
    let mut busy_until = f64::MIN;
    let mut replacing_until = f64::MIN;
    let mut network = "unknown".to_string();
    let mut route = "unknown".to_string();
    for record in begun {
        let (Some(name), at) = (record["name"].as_str(), mono(record)) else {
            continue;
        };
        let end = record["span"].as_u64().and_then(|span| ends.get(&span));
        let mut attrs = record["attrs"].as_object().cloned().unwrap_or_default();
        if let Some(more) = end.and_then(|end| end["attrs"].as_object()) {
            attrs.extend(more.clone());
        }
        if name == "net.kind" {
            network = network_name(&attrs);
            if let Some(one) = found.last_mut().filter(|_| at - from < SAME_MOMENT_MS) {
                one.network = network.clone();
            }
            continue;
        }
        // The app before 15.2 ends the old connection itself and then hears that it ended.
        if name == "drop.detected"
            && attrs.get("cause").is_some_and(|cause| cause == "sshEnded")
            && at < replacing_until
        {
            attrs.insert("cause".to_string(), Value::from("replaced"));
        }
        let replaced = attrs.get("cause").is_some_and(|cause| cause == "replaced");
        let ms = end.map(|end| end["ms"].as_f64().unwrap_or_else(|| mono(end) - at));
        let until = at + ms.unwrap_or(UNENDED_MS);
        let joins = match name {
            // The phone is connecting already, and the person waits since that began.
            "drop.detected" if at < busy_until + if replaced { SAME_MOMENT_MS } else { 0.0 } => {
                true
            }
            // Opened while the phone is still connecting: that is what it waits for.
            "chat.open" => at < dialling_until,
            _ => found.last().is_some_and(|one| {
                at - from < SAME_MOMENT_MS
                    && one
                        .steps
                        .iter()
                        .all(|step| TRIGGERS.contains(&step.name.as_str()))
            }),
        };
        if found.is_empty() || (TRIGGERS.contains(&name) && !joins) {
            from = at;
            dialling_until = f64::MIN;
            found.push(Connection {
                phone: run.phone.clone(),
                run: id.to_string(),
                app: app_name(&run.context),
                at: (record["at"].as_f64().unwrap_or_default() + offset) as i64,
                trigger: name.to_string(),
                network: network.clone(),
                route: route.clone(),
                ready_ms: None,
                ready: None,
                steps: vec![],
            });
        }
        let Some(one) = found.last_mut() else {
            continue;
        };
        if name == "link.check" || name.starts_with("dial.") {
            busy_until = busy_until.max(until);
        }
        if name == "dial.attempt"
            && attrs
                .get("replaces")
                .is_some_and(|replaces| replaces == true)
        {
            replacing_until = replacing_until.max(until);
        }
        if name.starts_with("dial.") {
            dialling_until = dialling_until.max(until);
            if end.is_some_and(|end| end["outcome"] == "ok") {
                let named = attrs.get("route").and_then(Value::as_str);
                if let Some(taken) = named.or(match name {
                    "dial.tailscale" => Some("tailscale"),
                    "dial.easyConnect" => Some("easyConnect"),
                    "dial.ssh" => Some("ssh"),
                    _ => None,
                }) {
                    route = taken.to_string();
                    one.route = route.clone();
                }
            }
        }
        if name == "link.id" {
            let link = attrs
                .get("link")
                .and_then(Value::as_str)
                .unwrap_or_default();
            // This computer's clock to the phone's monotonic one.
            let shift = at - (record["at"].as_f64().unwrap_or_default() + offset);
            let of = |device: &str| ours.get(&(device.to_string(), link.to_string()));
            for entry in [of(&run.phone), of("")].into_iter().flatten().flatten() {
                let server = &entry["server"];
                let ms = server["ms"].as_f64().unwrap_or_default();
                let mut attrs = server["attrs"].as_object().cloned().unwrap_or_default();
                attrs.insert("stream".to_string(), server["stream"].clone());
                one.steps.push(Step {
                    name: server["name"].as_str().unwrap_or_default().to_string(),
                    start_ms: entry["at"].as_f64().unwrap_or_default() + shift - ms - from,
                    ms: Some(ms),
                    outcome: Some("ok".to_string()),
                    computer: true,
                    moment: false,
                    attrs,
                });
            }
            continue;
        }
        one.steps.push(Step {
            name: name.to_string(),
            start_ms: at - from,
            ms,
            outcome: end
                .and_then(|end| end["outcome"].as_str())
                .map(str::to_string),
            computer: false,
            // A replaced connection is told later, as a step without a length.
            moment: record["kind"] == "event" || TRIGGERS.contains(&name),
            attrs,
        });
    }
    // A trigger nothing followed says nothing about a connection.
    found.retain(|one| one.trigger == "drop.detected" || one.steps.iter().any(|step| !step.moment));
    for one in &mut found {
        one.steps.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
        if let Some((ms, goal)) = held(one).or_else(|| reached(&one.steps, 0.0)) {
            one.ready_ms = Some(ms);
            one.ready = Some(goal);
        }
    }
    found
}

/// The network changed and the connection lived through it: nobody waits for the list, and its next
/// refresh, seconds later, is no answer to the change.
fn held(one: &Connection) -> Option<(f64, String)> {
    let dialled = one.steps.iter().any(|step| step.name.starts_with("dial."));
    let check = one
        .steps
        .iter()
        .find(|step| step.name == "link.check" && step.outcome.as_deref() == Some("ok"))?;
    (one.trigger == "net.changed" && !dialled)
        .then(|| (check.start_ms + check.ms.unwrap_or(0.0), check.name.clone()))
}

/// The first of what the person waited for that was there after `from`, and when.
fn reached(steps: &[Step], from: f64) -> Option<(f64, String)> {
    GOALS.iter().find_map(|goal| {
        steps
            .iter()
            .filter(|step| step.name == *goal)
            .filter(|step| step.moment || step.outcome.as_deref() == Some("ok"))
            .map(|step| step.start_ms + step.ms.unwrap_or(0.0))
            .find(|at| *at >= from)
            .map(|at| (at, goal.to_string()))
    })
}

/// "10.3.0 a3b23a189". The first test apps gave no build label.
fn app_name(run: &Value) -> String {
    let named = [&run["app"], &run["label"]].into_iter();
    let words: Vec<&str> = named.filter_map(Value::as_str).collect();
    if words.is_empty() {
        "unknown".to_string()
    } else {
        words.join(" ")
    }
}

fn network_name(attrs: &Map<String, Value>) -> String {
    let kind = attrs
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    if attrs.get("vpn").and_then(Value::as_bool) == Some(true) {
        format!("{kind}+vpn")
    } else {
        kind.to_string()
    }
}

/// The value `share` of the way through the sorted `values` (0.5 is the median).
fn at_share(values: &[f64], share: f64) -> f64 {
    let index = (values.len() as f64 * share).ceil() as usize;
    values[index.clamp(1, values.len()) - 1]
}

fn usual(connections: &[Connection]) -> Vec<Usual> {
    // Two builds of the app are never one number.
    let mut times: BTreeMap<[String; 4], (Vec<f64>, usize)> = BTreeMap::new();
    for one in connections {
        let mut add = |step: String, ms: f64, failed: bool| {
            let held = times
                .entry([
                    step,
                    one.route.clone(),
                    one.network.clone(),
                    one.app.clone(),
                ])
                .or_default();
            if failed {
                held.1 += 1;
            } else {
                held.0.push(ms);
            }
        };
        if let (Some(ms), Some(ready)) = (one.ready_ms, &one.ready) {
            add(format!("{} -> {ready}", one.trigger), ms, false);
        }
        for step in one.steps.iter().filter(|step| !step.moment) {
            if let Some(ms) = step.ms {
                let failed = step.outcome.as_deref() != Some("ok");
                // A dial called off because another won did not fail.
                if step.outcome.as_deref() != Some("cancelled") {
                    add(step.name.clone(), ms, failed);
                }
            }
        }
    }
    let mut usual: Vec<Usual> = times
        .into_iter()
        .map(|([step, route, network, app], (mut ms, failed))| {
            ms.sort_by(f64::total_cmp);
            let share = |share| {
                if ms.is_empty() {
                    0.0
                } else {
                    at_share(&ms, share)
                }
            };
            Usual {
                step,
                route,
                network,
                app,
                count: ms.len(),
                failed,
                median_ms: share(0.5),
                slow_ms: share(0.95),
            }
        })
        .collect();
    usual.sort_by(|a, b| b.median_ms.total_cmp(&a.median_ms));
    usual
}

fn drops(connections: &[Connection]) -> Vec<Value> {
    connections
        .iter()
        .flat_map(|one| {
            one.steps
                .iter()
                .filter(|step| step.name == "drop.detected")
                .map(move |step| {
                    let back = reached(&one.steps, step.start_ms);
                    json!({
                        "at": one.at + step.start_ms as i64, "phone": one.phone, "app": one.app,
                        "network": one.network, "route": one.route,
                        "attrs": step.attrs, "backMs": back.as_ref().map(|(at, _)| at - step.start_ms),
                        "back": back.map(|(_, goal)| goal),
                    })
                })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(seq: u64, span: u64, name: &str, from: f64, ms: f64, attrs: Value) -> [Value; 2] {
        [
            json!({ "seq": seq, "kind": "start", "name": name, "span": span, "at": 1_000.0 + from, "mono": from }),
            json!({
                "seq": seq + 1, "kind": "end", "name": name, "span": span, "at": 1_000.0 + from + ms,
                "mono": from + ms, "ms": ms, "outcome": "ok", "attrs": attrs,
            }),
        ]
    }

    fn event(seq: u64, name: &str, at: f64, attrs: Value) -> Value {
        json!({ "seq": seq, "kind": "event", "name": name, "at": 1_000.0 + at, "mono": at, "attrs": attrs })
    }

    #[test]
    fn a_connection_holds_the_phone_s_and_the_computer_s_steps_on_one_clock() {
        let mut records = vec![
            event(1, "app.start", 0.0, json!({})),
            event(2, "net.kind", 5.0, json!({ "kind": "cellular" })),
            event(19, "link.id", 800.0, json!({ "link": "ssh" })),
            event(20, "link.id", 900.0, json!({ "link": "abc" })),
            event(30, "chat.live", 1_500.0, json!({})),
        ];
        records.extend(step(3, 1, "dial.easyConnect", 10.0, 800.0, json!({})));
        let entries = [
            json!({ "at": 1, "device": "p", "run": { "id": "r" }, "clock": { "offsetMs": 5_000 }, "records": records }),
            // Sent on the computer at the phone's 1,000: 50 ms after the socket was asked for.
            json!({ "at": 7_000, "device": "p", "server": { "link": "abc", "name": "server.signIn", "ms": 50 } }),
            // Answered over SSH, which names no phone: still this phone's, also when only it is asked for.
            json!({ "at": 6_900, "device": "", "server": { "link": "ssh", "name": "server.endpoint", "ms": 30 } }),
        ];
        let report = report(&entries, Some("p"), None);
        assert_eq!(report.connections.len(), 1);
        let one = &report.connections[0];
        assert_eq!((one.trigger.as_str(), one.at), ("app.start", 6_000));
        assert_eq!(
            (one.network.as_str(), one.route.as_str()),
            ("cellular", "easyConnect")
        );
        assert_eq!(
            (one.ready_ms, one.ready.as_deref()),
            (Some(1_500.0), Some("chat.live"))
        );
        let start = |name: &str| {
            let step = one.steps.iter().find(|step| step.name == name);
            step.map(|step| (step.computer, step.start_ms))
        };
        assert_eq!(start("server.signIn"), Some((true, 950.0)));
        assert_eq!(start("server.endpoint"), Some((true, 870.0)));
    }

    #[test]
    fn a_chat_opened_while_connecting_belongs_to_that_connection() {
        let mut records = vec![
            event(1, "app.start", 0.0, json!({})),
            event(5, "chat.open", 400.0, json!({})),
            event(9, "chat.open", 9_000.0, json!({})),
        ];
        records.extend(step(2, 1, "dial.tailscale", 10.0, 800.0, json!({})));
        records.extend(step(11, 2, "chat.live", 9_000.0, 90.0, json!({})));
        let entries = [json!({ "at": 1, "device": "p", "run": { "id": "r" }, "records": records })];
        let report = report(&entries, None, None);
        let triggers: Vec<_> = report
            .connections
            .iter()
            .map(|one| one.trigger.as_str())
            .collect();
        assert_eq!(triggers, ["app.start", "chat.open"]);
        assert_eq!(report.connections[1].route, "tailscale");
        assert_eq!(report.connections[1].ready_ms, Some(90.0));
    }

    #[test]
    fn a_connection_that_lives_through_a_new_network_waits_for_no_list() {
        let read = |dials: bool| {
            let mut records = vec![event(1, "net.changed", 0.0, json!({}))];
            records.extend(step(2, 1, "link.check", 20.0, 13.0, json!({})));
            if dials {
                records.extend(step(4, 2, "dial.ssh", 40.0, 300.0, json!({})));
            }
            records.push(event(9, "list.fresh", 11_000.0, json!({})));
            let run = json!({ "at": 1, "device": "p", "run": { "id": "r" }, "records": records });
            let one = report(&[run], None, None).connections.remove(0);
            (one.ready.unwrap(), one.ready_ms.unwrap())
        };
        assert_eq!(read(false), ("link.check".to_string(), 33.0));
        assert_eq!(read(true), ("list.fresh".to_string(), 11_000.0));
    }

    /// A newer test app goes over the older one with the same version number.
    #[test]
    fn two_builds_of_one_version_are_told_apart() {
        let run = |id: &str, about: Value, ms: f64| {
            let mut records = vec![event(1, "app.start", 0.0, json!({}))];
            records.extend(step(2, 1, "ssh.auth", 10.0, ms, json!({})));
            let mut run = about;
            run["id"] = Value::from(id);
            json!({ "at": 1, "device": "p", "run": run, "records": records })
        };
        let entries = [
            run("a", json!({ "app": "10.3.0", "label": "a3b23a189" }), 900.0),
            run("b", json!({ "app": "10.3.0", "label": "3fc7eaf" }), 200.0),
            run("c", json!({ "app": "10.3.0" }), 500.0),
        ];
        let report = report(&entries, None, None);
        let usual: Vec<_> = report
            .usual
            .iter()
            .map(|one| (one.app.as_str(), one.count, one.median_ms))
            .collect();
        assert_eq!(
            usual,
            [
                ("10.3.0 a3b23a189", 1, 900.0),
                ("10.3.0", 1, 500.0),
                ("10.3.0 3fc7eaf", 1, 200.0)
            ]
        );
    }

    /// The person waits since they came back, also when the phone gives up the old connection on the
    /// way. The app before 15.2 tells that as an ended connection while it dials.
    #[test]
    fn a_connection_the_phone_replaces_is_no_loss_and_splits_no_wait() {
        let read = |mut records: Vec<Value>, dial_from: f64, dial: Value| {
            records.extend([
                event(1, "app.resume", 0.0, json!({})),
                event(9, "list.fresh", 9_500.0, json!({})),
                event(
                    20,
                    "drop.detected",
                    90_000.0,
                    json!({ "cause": "sshEnded" }),
                ),
                event(21, "list.fresh", 92_000.0, json!({})),
            ]);
            records.extend(step(2, 1, "link.check", 10.0, 8_000.0, json!({})));
            records.extend(step(4, 2, "dial.attempt", dial_from, 1_000.0, dial));
            let run = json!({ "at": 1, "device": "p", "run": { "id": "r" }, "records": records });
            report(&[run], None, None)
        };
        let before = vec![event(
            6,
            "drop.detected",
            8_050.0,
            json!({ "cause": "sshEnded" }),
        )];
        let told_later = step(
            6,
            3,
            "drop.detected",
            509.0,
            0.0,
            json!({ "cause": "replaced" }),
        );
        for (report, back) in [
            (read(before, 8_011.0, json!({ "replaces": true })), 1_450.0),
            (read(told_later.to_vec(), 510.0, json!({})), 8_991.0),
        ] {
            let waits: Vec<_> = report
                .connections
                .iter()
                .map(|one| (one.trigger.as_str(), one.ready_ms))
                .collect();
            assert_eq!(
                waits,
                [
                    ("app.resume", Some(9_500.0)),
                    ("drop.detected", Some(2_000.0))
                ]
            );
            assert_eq!((report.moves.len(), report.drops.len()), (1, 1));
            assert_eq!(report.moves[0]["backMs"], back);
            assert_eq!(report.drops[0]["backMs"], 2_000.0);
            assert!(report.usual.iter().all(|one| one.step != "drop.detected"));
        }
    }
}
