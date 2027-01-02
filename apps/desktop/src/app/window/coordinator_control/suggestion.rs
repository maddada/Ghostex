//! What the coordinator's suggestion changes, each change in words. An older Ghostex only has the
//! whole draft of it: then it is worked out here with what was there and what comes, so nothing is
//! used that wasn't seen.
//! SEE-ALSO: apps/mobile/app/src/coordinators/suggestion.ts (the same).
use super::super::work_kinds::{
    CARRY_ON, CLOSE_FINISHED, CONTINUE_WORKERS, KINDS, LOW_USAGE, RULES, SWITCH_TO, agent_name,
    computer_options, kind_notes, pick_in_full,
};
use super::pages::{SWITCHES, TIMES, label_of, on_off};
use super::{PanelPage, is_rules, pick, place_of, rows, text, with_own_rows, words_of};
use ghostex_i18n::{tr, tr_sent};
use serde_json::{Value, json};

#[derive(Debug, PartialEq)]
pub(super) struct Suggested {
    pub(super) page: PanelPage,
    pub(super) text: String,
    /// The new words of a text, or what was there and what comes.
    pub(super) words: String,
}

pub(super) fn suggested(data: &Value) -> Vec<Suggested> {
    let pending = &data["pending"];
    if let Some(changes) = pending["changes"].as_array() {
        let said = |change: &Value| {
            // gxserver's sentence says which row it is, not what was there and what comes.
            let rows = if change["from"].is_object() && change["to"].is_object() {
                changes_to(data, &change["from"], &change["to"])
            } else {
                Vec::new()
            };
            if !rows.is_empty() {
                return rows;
            }
            vec![Suggested {
                page: PanelPage::named(change["page"].as_str().unwrap_or_default()),
                text: tr_sent(change["text"].as_str().unwrap_or_default()),
                words: text(&change["words"]),
            }]
        };
        return changes.iter().flat_map(said).collect();
    }
    if pending["draft"].is_object() {
        changes_to(data, &data["draft"], &pending["draft"])
    } else {
        Vec::new()
    }
}

/// What `next` changes of `draft`, each change with what was there and what comes.
fn changes_to(data: &Value, draft: &Value, next: &Value) -> Vec<Suggested> {
    let (was, now) = (&draft["config"], &next["config"]);
    let mut out = Vec::new();
    let mut add = |page: PanelPage, text: String, words: String| {
        out.push(Suggested { page, text, words });
    };

    let mut texts = vec![
        (
            PanelPage::Overview,
            "Goal {how}".to_string(),
            &draft["goal"],
            &next["goal"],
        ),
        (
            PanelPage::Overview,
            "Instructions {how}".into(),
            &draft["instructions"],
            &next["instructions"],
        ),
    ];
    for id in keys(&was["sections"], &now["sections"]) {
        let label = text(&pick(&data["defaults"]["sections"], "id", &json!(id))["label"]);
        let name = if label.is_empty() { &id } else { &label };
        texts.push((
            PanelPage::Playbook,
            format!("Playbook: {name} {{how}}"),
            &was["sections"][&id],
            &now["sections"][&id],
        ));
    }
    for (key, name) in [
        ("extraRules", "Extra rules {how}"),
        ("workerRules", "What every thread is told {how}"),
        ("customPrompt", "Your own playbook {how}"),
    ] {
        texts.push((PanelPage::Playbook, name.into(), &was[key], &now[key]));
    }
    for (page, name, from, to) in texts {
        if from == to {
            continue;
        }
        let words = text(to);
        let how = match to {
            Value::Null => "as in Settings again",
            _ if words.trim().is_empty() => "removed",
            _ => "changed",
        };
        add(page, tr_sent(&name.replace("{how}", how)), words);
    }

    for list in [
        "standingRules",
        "sharedStandingRules",
        "memory",
        "sharedMemory",
    ] {
        let (before, after) = (rows(&draft[list]), rows(&next[list]));
        let sentence = |how: &str, row: &Value| {
            let said = words_of(row);
            tr_sent(&if is_rules(list) {
                format!("Rule {how}: {said}")
            } else {
                format!("Note {how}: {said}")
            })
        };
        let everyone = if list.starts_with("shared") {
            tr("All coordinators in this project")
        } else {
            ""
        };
        let about = |words: String| {
            let lines = [words.as_str(), everyone].into_iter();
            let lines: Vec<&str> = lines.filter(|line| !line.is_empty()).collect();
            lines.join("\n")
        };
        for row in after {
            let Some(old) = place_of(before, row).map(|at| &before[at]) else {
                add(PanelPage::Memory, sentence("added", row), about(time(row)));
                continue;
            };
            let in_full = |row: &Value| format!("{}: {}", time(row), words_of(row));
            let kept = |row: &Value| json!(row["confirmed"] != false);
            let words = if in_full(old) != in_full(row) {
                format!("{} → {}", in_full(old), in_full(row))
            } else if kept(old) != kept(row) {
                raw(&kept(old), &kept(row), "confirmed").join("\n")
            } else {
                continue;
            };
            add(PanelPage::Memory, sentence("changed", row), about(words));
        }
        let places: Vec<usize> = after
            .iter()
            .filter_map(|row| place_of(before, row))
            .collect();
        let mut sorted = places.clone();
        sorted.sort_unstable();
        if places != sorted {
            let in_order = |all: &[usize]| {
                let all: Vec<String> = all.iter().map(|at| words_of(&before[*at])).collect();
                all.join(" · ")
            };
            add(
                PanelPage::Memory,
                tr_sent("Control panel changed"),
                about(format!("{} → {}", in_order(&sorted), in_order(&places))),
            );
        }
        for row in before {
            if place_of(after, row).is_none() {
                add(
                    PanelPage::Memory,
                    sentence("removed", row),
                    about(time(row)),
                );
            }
        }
    }

    let mut known = vec![
        "profile",
        "mode",
        "sections",
        "extraRules",
        "workerRules",
        "customPrompt",
    ];
    if data["shared"]["allKinds"].is_array() {
        known.extend(["work", "lowUsage", "computerRules"]);
        for (text, words) in row_changes(data, was, now) {
            add(PanelPage::Models, tr_sent(&text), words);
        }
    }
    let switches = SWITCHES.iter().map(|(key, label, _)| (*key, *label));
    for (key, label) in switches.chain([
        ("continueWorkers", CONTINUE_WORKERS.0),
        ("closeFinished", CLOSE_FINISHED.0),
        // Only the chat turns this one on.
        ("cloudSubworkers", "Claude cloud subworkers"),
    ]) {
        known.push(key);
        if was[key] == now[key] {
            continue;
        }
        let how = match now[key].as_bool() {
            None => "as in Settings again",
            Some(true) => "turned on",
            Some(false) => "turned off",
        };
        add(
            PanelPage::Playbook,
            tr_sent(&format!("{label} {how}")),
            String::new(),
        );
    }
    if text(&was["mode"]) != text(&now["mode"]) {
        let said = match text(&now["mode"]).as_str() {
            "custom" => "Your own playbook is used",
            "ghostex" => "Ghostex's playbook is used",
            _ => "Playbook as in Settings again",
        };
        add(PanelPage::Playbook, tr_sent(said), String::new());
    }
    let profile = |config: &Value| {
        let name = text(&config["profile"]);
        if name.is_empty() {
            Value::Null
        } else {
            json!(name)
        }
    };
    let words = raw(&profile(was), &profile(now), "profile");
    if !words.is_empty() {
        add(
            PanelPage::Playbook,
            tr_sent("Control panel changed"),
            words.join("\n"),
        );
    }
    for key in keys(was, now) {
        if known.contains(&key.as_str()) {
            continue;
        }
        let words = raw(&was[&key], &now[&key], &key);
        if !words.is_empty() {
            add(
                PanelPage::Playbook,
                tr_sent("Control panel changed"),
                words.join("\n"),
            );
        }
    }
    if out.is_empty() {
        // What none of them says.
        let words = raw(draft, next, "");
        if !words.is_empty() {
            out.push(Suggested {
                page: PanelPage::Overview,
                text: tr_sent("Control panel changed"),
                words: words.join("\n"),
            });
        }
    }
    out
}

/// When a rule counts; nothing for a note.
fn time(row: &Value) -> String {
    match row["when"].as_str() {
        _ if row.is_string() => String::new(),
        Some(when) if TIMES.iter().any(|(time, _)| *time == when) => label_of(&TIMES, when),
        _ => tr(TIMES[0].1).to_string(),
    }
}

/// What changes in the rows of the Models page: which one, and what was there and what comes.
fn row_changes(data: &Value, was: &Value, now: &Value) -> Vec<(String, String)> {
    let (mut was, mut now) = (was.clone(), now.clone());
    with_own_rows(&mut was);
    with_own_rows(&mut now);
    let settings = || tr("As in Settings").to_string();
    let mut out = Vec::new();

    let computers = computer_options(&data["computerRules"]);
    let (before, after) = (rows(&was["work"]), rows(&now["work"]));
    let mut ids: Vec<&Value> = Vec::new();
    for kind in before.iter().chain(after) {
        if !ids.contains(&&kind["id"]) {
            ids.push(&kind["id"]);
        }
    }
    for id in ids {
        let (from, to) = (pick(&was["work"], "id", id), pick(&now["work"], "id", id));
        let known = if to.is_null() { &from } else { &to };
        let only = known["only"] == true;
        let words = |kind: &Value| {
            if kind.is_null() {
                return if only {
                    tr("None").to_string()
                } else {
                    settings()
                };
            }
            let notes = kind_notes(kind, &computers).into_iter();
            let notes: Vec<String> = notes.map(|note| note.to_string()).collect();
            if kind["unused"] == true {
                return notes.join(" · ");
            }
            let name = only.then(|| text(&kind["name"]));
            let models = rows(&kind["models"]).iter().map(pick_in_full);
            let all: Vec<String> = name.into_iter().chain(models).chain(notes).collect();
            all.join(", ")
        };
        let how = match (from.is_null(), to.is_null()) {
            (true, false) if only => "added",
            (false, true) if only => "removed",
            _ => "changed",
        };
        let title = KINDS
            .iter()
            .find(|(key, ..)| *id == *key)
            .map(|(_, _, title)| title.to_string())
            .unwrap_or_else(|| text(&known["name"]));
        if let Some(words) = from_to(&from, &to, words) {
            out.push((format!("Kind of work {how}: {title}"), words));
        }
    }

    let choice = |list: &[(&str, &str)], value: &Value| match value.as_str() {
        None => settings(),
        Some(value) => Some(label_of(list, value))
            .filter(|label| !label.is_empty())
            .unwrap_or_else(|| value.to_string()),
    };
    let agent = |id: &Value| {
        if id.is_null() {
            return settings();
        }
        let name = text(&pick(&data["agents"], "agentId", id)["name"]);
        let name = if name.is_empty() { text(id) } else { name };
        agent_name(&name).to_string()
    };
    let (low, next) = (&was["lowUsage"], &now["lowUsage"]);
    for (title, words) in [
        (
            CARRY_ON.0,
            from_to(&low["carryOn"], &next["carryOn"], |on| {
                on.as_bool().map_or_else(settings, on_off)
            }),
        ),
        (
            "When an agent runs low",
            from_to(&low["choice"], &next["choice"], |value| {
                choice(&LOW_USAGE, value)
            }),
        ),
        (
            SWITCH_TO.0,
            from_to(&low["otherAgent"], &next["otherAgent"], agent),
        ),
    ] {
        if let Some(words) = words {
            out.push((
                "When usage runs low changed".into(),
                format!("{}: {words}", tr(title)),
            ));
        }
    }

    for id in keys(&was["computerRules"], &now["computerRules"]) {
        let (from, to) = (&was["computerRules"][&id], &now["computerRules"][&id]);
        let known = if to.is_null() { from } else { to };
        let name = text(&known["name"]);
        let words = from_to(&from["rule"], &to["rule"], |rule| choice(&RULES, rule));
        if let Some(words) = words {
            out.push((format!("Threads on {name} changed"), words));
        }
    }
    out
}

/// What was there and what comes as the row says it, or in its own names where that says the same.
fn from_to(from: &Value, to: &Value, words: impl Fn(&Value) -> String) -> Option<String> {
    if from == to {
        return None;
    }
    let (before, after) = (words(from), words(to));
    Some(
        if before == after || before.is_empty() || after.is_empty() {
            raw(from, to, "").join("\n")
        } else {
            format!("{before} → {after}")
        },
    )
}

/// The keys of both, each once.
fn keys(one: &Value, two: &Value) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for side in [one, two] {
        let found: Vec<String> = match side {
            Value::Object(map) => map.keys().cloned().collect(),
            Value::Array(list) => (0..list.len()).map(|at| at.to_string()).collect(),
            _ => Vec::new(),
        };
        for key in found {
            if !all.contains(&key) {
                all.push(key);
            }
        }
    }
    all
}

/// Each difference between two values as "where: before → after", for what has no words of its own.
fn raw(from: &Value, to: &Value, at: &str) -> Vec<String> {
    if from == to {
        return Vec::new();
    }
    let all = keys(from, to);
    let plain = |side: &Value| !(side.is_object() || side.is_array() || side.is_null());
    if all.is_empty() || plain(from) || plain(to) {
        let plain = |value: &Value| match value {
            Value::Null => "–".to_string(),
            Value::String(words) => words.clone(),
            other => other.to_string(),
        };
        let name = if at.is_empty() {
            String::new()
        } else {
            format!("{at}: ")
        };
        return vec![format!("{name}{} → {}", plain(from), plain(to))];
    }
    let inside = |value: &Value, key: &str| match value {
        Value::Array(list) => key
            .parse::<usize>()
            .ok()
            .and_then(|at| list.get(at).cloned()),
        other => other.get(key).cloned(),
    };
    all.iter()
        .flat_map(|key| {
            let (from, to) = (inside(from, key), inside(to, key));
            raw(
                &from.unwrap_or_default(),
                &to.unwrap_or_default(),
                format!("{at} {key}").trim(),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(id: &str, when: &str, text: &str, confirmed: bool) -> Value {
        json!({ "id": id, "when": when, "text": text, "confirmed": confirmed })
    }
    fn model(name: &str) -> Value {
        json!({ "agent": "claude", "model": name, "modelLabel": name, "effort": "high" })
    }
    /// A panel of an older Ghostex whose coordinator suggests `next`.
    fn older(draft: Value, next: Value) -> Value {
        json!({
            "draft": draft,
            "pending": { "id": "p", "draft": next },
            "defaults": { "sections": [{ "id": "start", "label": "Start & context" }] },
            "shared": { "allKinds": [
                { "id": "large", "name": "Large", "models": [model("opus")] },
            ] },
        })
    }
    fn said(data: &Value) -> Vec<(String, String)> {
        suggested(data)
            .into_iter()
            .map(|change| (change.text, change.words))
            .collect()
    }

    #[test]
    fn an_older_suggestion_says_what_was_there_and_what_comes() {
        let draft = json!({
            "goal": "", "instructions": "",
            "memory": ["a"], "sharedMemory": ["b"],
            "standingRules": [
                rule("1", "always", "Mine", true), rule("2", "always", "Heard", false),
            ],
            "config": {},
        });
        let mut next = draft.clone();
        next["goal"] = json!("Ship it");
        next["memory"] = json!([]);
        next["sharedMemory"] = json!(["b", "c"]);
        next["standingRules"][0] = rule("1", "before-done", "Ours", true);
        next["config"] = json!({
            "work": [{ "id": "large", "name": "Large", "models": [model("sol"), model("opus")] }],
            "lowUsage": { "carryOn": null, "choice": "ask", "otherAgent": null },
            "computerRules": { "S2": { "name": "Studio", "rule": "never" } },
            "extraRules": "Be kind",
            "mode": "custom",
            "sections": { "start": "Read first." },
            "workItems": false,
            "newerThing": { "depth": 2 },
        });
        let found = said(&older(draft, next));
        for (text, words) in [
            ("Goal changed", "Ship it"),
            ("Playbook: Start & context changed", "Read first."),
            ("Extra rules changed", "Be kind"),
            (
                "Rule changed: Ours",
                "Always: Mine → Before marking done: Ours",
            ),
            ("Note removed: a", ""),
            ("Note added: c", "All coordinators in this project"),
            (
                "Kind of work changed: Large and complex work",
                "As in Settings → claude · sol · high, claude · opus · high",
            ),
            (
                "When usage runs low changed",
                "When an agent runs low: As in Settings → Ask me",
            ),
            ("Threads on Studio changed", "As in Settings → Never"),
            ("Work items turned off", ""),
            ("Your own playbook is used", ""),
            ("Control panel changed", "newerThing depth: – → 2"),
        ] {
            let wanted = (text.to_string(), words.to_string());
            assert!(found.contains(&wanted), "{wanted:?} in {found:?}");
        }
        assert_eq!(found.len(), 12, "{found:?}");
    }

    #[test]
    fn nothing_it_changes_goes_unsaid() {
        let list = [
            rule("1", "always", "One", true),
            rule("2", "always", "Two", false),
        ];
        let draft = json!({ "standingRules": list, "config": {} });
        let mut turned = draft.clone();
        turned["standingRules"] = json!([list[1], list[0]]);
        let found = said(&older(draft.clone(), turned));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "Control panel changed");
        assert_eq!(found[0].1, "One · Two → Two · One");

        // What an agent wrote down has ids and no names.
        let mut unnamed = draft.clone();
        unnamed["config"]["profile"] = json!("Shop");
        unnamed["config"]["work"] = json!([{ "id": "hard", "name": "", "models": [{
            "agent": "codex", "agentLabel": "", "model": "gpt-5.6-sol", "modelLabel": "",
            "effort": "xhigh", "effortLabel": "",
        }] }]);
        let found = said(&older(draft.clone(), unnamed));
        for (text, words) in [
            (
                "Kind of work changed: Hard, focused work",
                "As in Settings → codex · gpt-5.6-sol · xhigh",
            ),
            ("Control panel changed", "profile: – → Shop"),
        ] {
            let wanted = (text.to_string(), words.to_string());
            assert!(found.contains(&wanted), "{wanted:?} in {found:?}");
        }
        assert_eq!(found.len(), 2, "{found:?}");

        let mut kept = draft.clone();
        kept["standingRules"][1]["confirmed"] = json!(true);
        assert_eq!(
            said(&older(draft.clone(), kept)),
            [(
                "Rule changed: Two".to_string(),
                "confirmed: false → true".to_string()
            )]
        );

        // From before Settings' rows were in the panel.
        let mut next = draft.clone();
        next["config"]["rules"] = json!([{ "agent": "codex" }]);
        next["config"]["fallback"] = json!({ "agent": "claude" });
        let mut data = older(draft, next);
        data["shared"] = Value::Null;
        let found = said(&data);
        for words in ["rules 0 agent: – → codex", "fallback agent: – → claude"] {
            let wanted = ("Control panel changed".to_string(), words.to_string());
            assert!(found.contains(&wanted), "{wanted:?} in {found:?}");
        }
        assert_eq!(found.len(), 2, "{found:?}");

        // gxserver says which rows a suggestion changes, with the row before and after.
        let kind = |when: &str| {
            let kind = json!({ "id": "k", "name": "Photos", "only": true, "when": when, "models": [model("opus")] });
            json!({ "config": { "work": [kind] } })
        };
        let long = "Ask before you publish anything. ".repeat(6);
        let mut data = older(json!({}), json!({}));
        data["pending"]["changes"] = json!([
            { "text": "Goal changed", "page": "overview", "words": "Ship it" },
            {
                "text": "Kind of work changed: Photos", "page": "models",
                "from": kind("Pictures"), "to": kind("Pictures and videos"),
            },
            {
                "text": "Rule added: Ask before…", "page": "memory",
                "from": { "standingRules": [] },
                "to": { "standingRules": [rule("1", "always", &long, true)] },
            },
        ]);
        let found = said(&data);
        assert_eq!(
            found[0],
            ("Goal changed".to_string(), "Ship it".to_string())
        );
        assert_eq!(found[1].0, "Kind of work changed: Photos");
        let words = "Photos, claude · opus · high, Pictures → Photos, claude · opus · high, Pictures and videos";
        assert_eq!(found[1].1, words);
        assert_eq!(found[2].0, format!("Rule added: {long}"));
        assert_eq!(found.len(), 3);

        // A group that becomes a text says both.
        assert_eq!(
            raw(&json!({ "agent": "codex" }), &json!("codex"), "fallback"),
            [r#"fallback: {"agent":"codex"} → codex"#]
        );
    }
}
