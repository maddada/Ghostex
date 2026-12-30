use super::*;

/// The turn whose line joins the "Worked for" line above the chat box: the newest, once it has
/// finished and that line shows its time.
///
/// CDXC:Coordinators 2026-11-10 DECISION:
/// User (the target page): under a reply "one quiet line ... Worked for 40s · Started <item>",
/// not the turn's line and "Worked for" stacked as two.
fn merged_turn(state: &ChatState, turns: &[Turn]) -> Option<usize> {
    let shows = state.transcript_view.worked_line.is_some();
    shows.then(|| turns.len().checked_sub(1)).flatten()
}

/// The card of an item its turn finished; a quiet line counts it apart (`quiet_view.rs`).
const FINISHED_LEAD: &str = "Work item finished";

/// What one turn changed, for its quiet line (`project`).
#[derive(Default)]
struct TurnLine {
    parts: Vec<String>,
    asks: usize,
    finished: bool,
    at: i64,
    item_key: String,
    /// What the turn did to each item it touched, in the order it touched them (`turn_change`).
    changes: Vec<TurnChange>,
}

/// One item a turn changed, said plainly for its card: "Work item updated", the item's title set
/// apart, the one line that changed, and the item's state after it as the card's pill.
#[derive(Default)]
struct TurnChange {
    /// "Work item updated", "added", "finished", "dropped", "needs you", "asked you", "now waiting".
    lead: String,
    title: String,
    /// The line that changed: its new status line, the question asked, what it waits on.
    detail: String,
    /// The state the pill names (`status_label`), empty for none.
    status: String,
    key: String,
    at: i64,
}

/// What a turn's events did to one item, for its card (`TurnChange`). The strongest change names
/// it (finished, dropped, a question still open, added, waiting, then any other change), and its
/// own event's words are the line that changed. The pill is the item's state now when this turn
/// changed it last, else the state that change left it in.
fn turn_change(item: &Value, all_items: &[&Value], events: &[&Value], latest: bool) -> TurnChange {
    let last_text = |kinds: &[&str]| {
        events
            .iter()
            .rev()
            .find(|event| kinds.contains(&text(event, "kind")))
            .map(|event| text(event, "text").to_string())
            .unwrap_or_default()
    };
    let has = |kind: &str| events.iter().any(|event| text(event, "kind") == kind);
    // A question asked in this turn that is still open.
    let open_ask = events
        .iter()
        .rev()
        .filter(|event| text(event, "kind") == "ask")
        .find(|event| {
            let tag = text(event, "text").split(':').next().unwrap_or_default();
            item["asks"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|ask| text(ask, "tag") == tag && ask["open"] == true)
        })
        .map(|event| text(event, "text").to_string());
    let wait_detail = || {
        let raw = last_text(&["wait"]);
        let targets = item_wait_targets(
            item,
            all_items,
            false,
            (!raw.is_empty()).then_some(raw.as_str()),
        );
        let phrase = format_wait_phrase(&targets, true, true);
        if phrase.is_empty() {
            raw
        } else {
            phrase
        }
    };
    let (lead, mut detail, status) = if has("done") {
        ("finished", last_text(&["done"]), "finished")
    } else if has("drop") {
        ("dropped", String::new(), "dropped")
    } else if let Some(question) = open_ask {
        ("needs you", question, "needs")
    } else if has("wait") && (text(item, "status") == "waiting" || !has("add")) {
        ("now waiting", wait_detail(), "waiting")
    } else if has("add") {
        ("added", last_text(&["now", "step", "status"]), "")
    } else if has("ask") {
        ("asked you", last_text(&["ask"]), "")
    } else {
        (
            "updated",
            last_text(&[
                "now", "step", "status", "edit", "thread", "settle", "restore",
            ]),
            "",
        )
    };
    let current = text(item, "status");
    let status = if latest && !current.is_empty() {
        current.to_string()
    } else {
        status.to_string()
    };
    if status == "waiting" && detail.is_empty() {
        detail = waits_line_in(item, all_items);
    }
    TurnChange {
        lead: format!("Work item {lead}"),
        title: text(item, "title").to_string(),
        detail,
        status,
        key: text(item, "key").to_string(),
        at: events
            .iter()
            .filter_map(|event| at_ms(text(event, "at")))
            .max()
            .unwrap_or_default(),
    }
}

/// The cards, in transcript order: `[{ key, kind ("item" | "ask"), anchorId, turnId, folded,
/// ref, title, status, statusLabel, line, chips: [{kind, label}], age, at, foldText, time, tag,
/// holds, buttons: [{label, recommended, picked, command}], answered, busy }]`, and the open asks
/// the ? pill steps through: `[{ key, anchorId, at }]`.
pub fn project(state: &ChatState, context: &ChatContext) -> (Value, Vec<OpenAsk>) {
    project_with(state, context, &turns_for_work(state))
}

/// [`project`], over turns the caller already read (`turns_for_work`).
pub fn project_with(
    state: &ChatState,
    context: &ChatContext,
    turns: &[Turn],
) -> (Value, Vec<OpenAsk>) {
    let Some(items) = crate::extras::work_source::work_of(state)
        .and_then(|work| work.get("items"))
        .and_then(Value::as_array)
    else {
        return (json!([]), Vec::new());
    };
    if turns.is_empty() {
        return (json!([]), Vec::new());
    }
    let now_ms = context.now_millis();
    // Each card with the moment it orders by.
    // Each card with where it goes: its turn, then needs-you first (`priority`), then its moment.
    let mut cards: Vec<(i64, u8, i64, Value)> = Vec::new();
    let mut open_asks = Vec::new();
    let mut lines: BTreeMap<usize, TurnLine> = BTreeMap::new();
    let all_items: Vec<&Value> = items.iter().collect();
    for item in items.iter().filter(|item| item["kind"] == "item") {
        let reference = text(item, "ref");
        // The coordinator's changes by turn, oldest first.
        let mut by_turn: BTreeMap<usize, Vec<&Value>> = BTreeMap::new();
        for event in item["history"].as_array().into_iter().flatten() {
            if !TURN_KINDS.contains(&text(event, "kind")) {
                continue;
            }
            let Some(at) = at_ms(text(event, "at")) else {
                continue;
            };
            if let Some(turn) = turn_of(&turns, at) {
                by_turn.entry(turn).or_default().push(event);
            }
        }
        for (turn_index, events) in &by_turn {
            let turn = &turns[*turn_index];
            if turn.anchor.is_none() {
                continue;
            }
            let first_at = at_ms(text(events[0], "at")).unwrap_or(turn.start_ms);
            let summary = lines.entry(*turn_index).or_default();
            // Asks made in this turn: counted on its line; an open one waits in the dock, and the
            // ? pill counts it.
            for event in events.iter().filter(|event| text(event, "kind") == "ask") {
                summary.asks += 1;
                let tag = text(event, "text").split(':').next().unwrap_or_default();
                let Some(ask) = item["asks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|ask| text(ask, "tag") == tag)
                else {
                    continue;
                };
                let key = format!("work-ask:{reference}:{tag}");
                let at = at_ms(text(event, "at")).unwrap_or(first_at);
                if ask["open"] == true && !snoozed(ask, &key, state, now_ms) {
                    open_asks.push(OpenAsk {
                        key,
                        anchor: turn.anchor.clone().unwrap_or_default(),
                        at,
                    });
                }
            }
            let last_at = events
                .iter()
                .filter_map(|event| at_ms(text(event, "at")))
                .max()
                .unwrap_or(first_at);
            summary.at = summary.at.max(last_at);
            // What the turn did to the item, for its own card (`turn_change`).
            let latest = by_turn.keys().next_back() == Some(turn_index);
            summary
                .changes
                .push(turn_change(item, &all_items, events, latest));
            // What the turn did to the item, in a word, unless it only asked.
            let kinds: Vec<&str> = events.iter().map(|event| text(event, "kind")).collect();
            if kinds.iter().all(|kind| *kind == "ask") {
                continue;
            }
            let verb = if kinds.contains(&"done") {
                summary.finished = true;
                "finished"
            } else if kinds.contains(&"drop") {
                "dropped"
            } else if kinds.contains(&"add") {
                "started"
            } else if kinds.contains(&"wait") {
                "waiting"
            } else {
                "updated"
            };
            summary
                .parts
                .push(format!("{} {verb}", text(item, "title")));
            if summary.item_key.is_empty() {
                summary.item_key = text(item, "key").to_string();
            }
        }
    }
    // One quiet line per turn under its reply: what the turn changed, its asks and when. It opens
    // the Work panel at the first line of work it names; the cards themselves live in the dock
    // (`dock`) and the Work panel.
    //
    // CDXC:Coordinators 2026-11-10 DECISION:
    // User (placement page, C): "The transcript keeps one quiet line per turn". The cards under a
    // reply and the In progress row there are gone: what needs the user docks above the chat box,
    // the In progress list opens from the status line, and the Work panel keeps the rest.
    let merged = merged_turn(state, &turns);
    for (turn_index, summary) in lines {
        let turn = &turns[turn_index];
        let Some(anchor) = turn.anchor.as_deref() else {
            continue;
        };
        // The newest finished turn's line rides on its "Worked for" line instead (`turn_summary`).
        if Some(turn_index) == merged {
            continue;
        }
        // One card per item the turn changed, said plainly: "Work item updated", the item's
        // title, the line that changed and its state now as the pill. A turn that changed more
        // than `TURN_CARDS_MAX` items is one card naming how many, its titles as the line.
        //
        // CDXC:Coordinators 2026-11-11 DECISION:
        // User, of the thin line "Usage meters: a click must not make the main window flicker
        // updated" above a "Message from" card: "make this one look like the other card please"
        // and "please make it clearer, i dont get what this card means". The title with "updated"
        // on its end read as part of the title. Each card now leads with what happened to a work
        // item, sets the item's title apart, and opens it in the Work panel (`jumpToWorkCard`).
        // Supersedes the one line per turn joining "<title> updated" parts.
        let base = |key: String, status: &str, at: i64| {
            json!({
                "key": key,
                "kind": "turnLine",
                "anchorId": anchor,
                "turnId": turn.id,
                "folded": true,
                "foldStatus": if status.is_empty() { "moving" } else { status },
                "time": clock(at, context),
            })
        };
        if summary.changes.len() > TURN_CARDS_MAX {
            let titles: Vec<&str> = summary
                .changes
                .iter()
                .map(|change| change.title.as_str())
                .collect();
            let lead = format!("{} work items changed", titles.len());
            let mut line = base(format!("work-turn:{}", turn.id), "moving", summary.at);
            line["lead"] = json!(lead);
            line["title"] = json!("");
            line["items"] = json!(titles.len());
            line["finishedItems"] = json!(summary
                .changes
                .iter()
                .filter(|change| change.lead == FINISHED_LEAD)
                .count());
            line["detail"] = json!(titles.join(" \u{b7} "));
            line["foldText"] = json!(format!("{lead}: {}", titles.join(" \u{b7} ")));
            line["foldOutcome"] = json!("");
            if let Some(first) = summary
                .changes
                .first()
                .filter(|change| !change.key.is_empty())
            {
                line["command"] = json!({ "type": "jumpToWorkCard", "key": first.key });
            }
            cards.push((turn.start_ms, 5, summary.at, line));
            continue;
        }
        for (index, change) in summary.changes.iter().enumerate() {
            let mut line = base(
                format!("work-turn:{}:{index}", turn.id),
                &change.status,
                change.at.max(turn.start_ms),
            );
            line["lead"] = json!(change.lead);
            line["items"] = json!(1);
            line["finishedItems"] = json!(usize::from(change.lead == FINISHED_LEAD));
            line["title"] = json!(change.title);
            line["detail"] = json!(change.detail);
            line["status"] = json!(change.status);
            // Q4784 A: drop the status pill when the card lead already states the same status;
            // keep it when the item's live status moved on from the lead.
            let lead_repeats_status = matches!(
                (change.lead.as_str(), change.status.as_str()),
                (FINISHED_LEAD, "finished")
                    | ("Work item dropped", "dropped")
                    | ("Work item needs you", "needs")
                    | ("Work item now waiting", "waiting")
            );
            line["statusLabel"] = json!(if change.status.is_empty() || lead_repeats_status {
                ""
            } else {
                status_label(&change.status)
            });
            // The words the phone's line shows until it draws the card's parts.
            line["foldText"] = json!(format!("{}: {}", change.lead, change.title));
            line["foldOutcome"] = json!("");
            if !change.key.is_empty() {
                line["command"] = json!({ "type": "jumpToWorkCard", "key": change.key });
            }
            cards.push((turn.start_ms, 5, change.at, line));
        }
    }
    cards.sort_by_key(|(turn, priority, at, _)| (*turn, *priority, *at));
    open_asks.sort_by_key(|ask| ask.at);
    (
        Value::Array(cards.into_iter().map(|(_, _, _, card)| card).collect()),
        open_asks,
    )
}

/// An open ask the ? pill counts and steps to: its card's key and the reply it sits under.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenAsk {
    pub key: String,
    pub anchor: String,
    pub at: i64,
}

/// The open asks alone, for the ? pill (`questions/open_questions/`).
pub fn open_asks(state: &ChatState, context: &ChatContext) -> Vec<OpenAsk> {
    project(state, context).1
}

/// When the cards next read differently with nothing but the clock moving: the first age on a
/// live card to change (`age_label_changes_at`), or the first snooze to end, which brings its ask
/// back.
pub fn ages_change_at(state: &ChatState, cards: &Value, now_ms: i64) -> Option<i64> {
    let ages = cards
        .as_array()
        .into_iter()
        .flatten()
        .filter(|card| card["folded"] != true)
        .filter_map(|card| card["at"].as_i64())
        .map(|at| crate::transcript::message_time::age_label_changes_at(now_ms, at));
    ages.chain(snoozes_end_at(state, now_ms))
        .chain(reset_countdown_changes_at(state, now_ms))
        .min()
}

/// When the first snooze still running at `now_ms` ends: gxserver's `snoozedUntil` on an open ask,
/// a snoozed form/page's `later_question_until`, or a local ask snooze. Its row is back under Needs
/// you from then, in the dock and the panel.
pub fn snoozes_end_at(state: &ChatState, now_ms: i64) -> Option<i64> {
    let sent = crate::extras::work_source::work_of(state)
        .and_then(|work| work.get("items"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|item| item["asks"].as_array().into_iter().flatten())
        .filter_map(|ask| at_ms(text(ask, "snoozedUntil")));
    let todos = state
        .session
        .needs_you
        .as_ref()
        .and_then(|value| value["items"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|item| at_ms(text(item, "snoozedUntil")));
    let local = state
        .extras
        .panels
        .work_snoozed
        .values()
        .filter_map(|entry| entry.until_ms);
    let questions = state
        .session
        .later_question_until
        .values()
        .copied()
        .chain(state.questions.later.pending_until.values().copied());
    let undo = state
        .extras
        .panels
        .last_mark_all_read
        .as_ref()
        .map(|undo| undo.expires_at_ms);
    let taken_back = (state.extras.panels.taken_back_notice.as_ref()).map(|notice| notice.until_ms);
    sent.chain(todos)
        .chain(local)
        .chain(questions)
        .chain(undo)
        .chain(taken_back)
        .filter(|until| *until > now_ms && !ghostex_gx_protocol::snooze::is_indefinite(*until))
        .min()
}
