//! One row of the board from gxserver's row.

use super::*;

pub(super) fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

pub(super) fn tag(kind: &str, label: impl Into<String>, tone: &str) -> BoardTag {
    BoardTag {
        kind: kind.to_string(),
        label: label.into(),
        tone: tone.to_string(),
        command: Value::Null,
        title: String::new(),
        color: String::new(),
        icon: String::new(),
    }
}

/// When an ISO time was, in epoch milliseconds.
pub(super) fn at_ms(at: &str) -> Option<i64> {
    crate::jstime::parse_iso_millis_utc(at).map(|at| at as i64)
}

/// The change `op` of a row gxserver sent: the item it names (`B7`), or its thread.
fn change_command(row: &Value, op: &str) -> Value {
    let mut command = json!({"type": "coordinatorBoardChange", "op": op});
    match text(row, "kind") {
        "item" => command["item"] = json!(text(row, "ref")),
        "thread" => {
            command["threadServerId"] = json!(text(row, "serverId"));
            command["threadProjectId"] = json!(text(row, "projectId"));
            command["threadSessionId"] = json!(text(row, "sessionId"));
        }
        _ => return Value::Null,
    }
    command
}

/// The release chip's short words: "Held \u{b7} <release>" while the release's name is short, its
/// first part when it names several ("next release + TestFlight"), else just "Held"; the chip's
/// tooltip has the whole name.
///
/// CDXC:Coordinators 2026-11-05 WHY:
/// User, of "Held \u{b7} next full release + Tes" cut off at a card's edge: "stuff cut off man". A
/// chip line must fit its card, so a long release name gives way and its words move to the tooltip.
pub(super) fn release_chip_label(release: &str) -> String {
    const SHORT: usize = 16;
    let first = release
        .split(['+', ',', '(', ';'])
        .next()
        .unwrap_or_default()
        .trim()
        .replace("full ", "");
    if first.is_empty() {
        "Held".to_string()
    } else if first.chars().count() <= SHORT {
        format!("Held \u{b7} {first}")
    } else {
        "Held".to_string()
    }
}

/// A GitHub PR or issue link's colour, the same on a board chip and a work item card's part:
/// merged, closed, failing or running checks, open, or neutral while its state is unknown.
pub fn link_tone(link: &Value) -> &'static str {
    let kind = text(link, "kind");
    let state = text(link, "state");
    match (kind, state, text(link, "checks")) {
        ("pr", "merged", _) => "merged",
        ("pr", "closed", _) | ("issue", "closed", _) => "closed",
        // A draft, or a PR not read yet: neutral until its state is known (Q2167 follow-up,
        // the user's "#536 grey, #526 green"; server/src/coordinators/board.rs
        // `note_item_github_link`).
        ("pr", "draft" | "", _) => "",
        ("pr", _, "failing") => "bad",
        ("pr", _, "pending") => "running",
        ("pr", _, _) | ("issue", "open", _) => "good",
        _ => "",
    }
}

/// The key a row's answer is locked under: its own, or a work item's Done's (`answerKey`, shared
/// with its dock row).
pub(super) fn answer_key(row: &Value) -> &str {
    match text(row, "answerKey") {
        "" => text(row, "key"),
        key => key,
    }
}

/// A row gxserver sent, worded.
pub(super) fn board_row(row: &Value, now_ms: i64, picked: Option<&str>) -> BoardRow {
    let open = |url: &str| json!({"type": "openMarkdownLink", "href": url});
    let mut tags = Vec::new();
    let open_thread_command = json!({
        "type": "openCoordinatorThread",
        "serverId": row.get("serverId").cloned().unwrap_or(json!("")),
        "projectId": row["projectId"],
        "sessionId": row["sessionId"],
    });
    // A thread waiting on the user says what to do about it, first on its second line.
    //
    // CDXC:Coordinators 2026-11-05 DECISION:
    // User, of a Needs you card that said only "No links yet": "Wtf can i do with this card???????".
    // A Needs you card always says what the user can do: a thread waiting on them opens from
    // "Answer in thread" or "Approve in thread", an item that asks something shows its answers, and
    // an item's own note stands in for links it does not have.
    // A thread not moving even after Ghostex nudged it: the red chip, which opens the thread
    // (CDXC:Coordinators 2026-11-05 in server/src/coordinators/stall.rs).
    if row["stuck"] == true {
        let mut chip = tag("action", "Not moving", "bad");
        chip.command = open_thread_command.clone();
        chip.title = "No progress for a while, even after Ghostex nudged it".to_string();
        tags.push(chip);
    }
    // What a thread that ended its turn still owes (server/src/coordinators/board.rs): a chip that
    // opens it, so a thread put to sleep mid-task never looks parked.
    let flag = text(row, "flag");
    if !flag.is_empty() && row["stuck"] != true {
        let mut chip = tag("action", flag, text(row, "flagTone"));
        chip.command = open_thread_command.clone();
        chip.title = match text(row, "unfinished") {
            "jobRunning" => {
                "It ended its turn waiting on a background job that still runs".to_string()
            }
            "waitsOnJob" | "queued" => {
                "Its background job ended and it has not read the result".to_string()
            }
            "carriesOn" => "Its last message says what it does next, but it stopped".to_string(),
            "cutOff" => {
                "Its turn was cut off before it finished (put to sleep, or its agent stopped)"
                    .to_string()
            }
            _ => String::new(),
        };
        tags.push(chip);
    }
    // A finished thread nothing is expected of, under Done for the day.
    if text(row, "reason") == "idle" {
        let mut chip = tag("state", "Idle", "");
        chip.title = "Finished its turn with nothing pending; not marked done".to_string();
        tags.push(chip);
    }
    match text(row, "waiting") {
        "approval" => {
            let mut chip = tag("action", "Approve in thread", "bad");
            chip.command = open_thread_command.clone();
            tags.push(chip);
        }
        "signIn" => {
            let mut chip = tag("action", "Sign in in thread", "warn");
            chip.command = open_thread_command.clone();
            tags.push(chip);
        }
        "usageLimit" => {
            let mut chip = tag("action", "Open thread", "warn");
            chip.command = open_thread_command.clone();
            tags.push(chip);
        }
        "question" => {
            let mut chip = tag("action", "Answer in thread", "question");
            chip.command = open_thread_command.clone();
            tags.push(chip);
        }
        _ => {}
    }
    let mut has_pr = false;
    for link in row["links"].as_array().into_iter().flatten() {
        let raw_kind = text(link, "kind");
        let url_str = text(link, "url");
        let is_live_page = raw_kind == "page"
            || url_str.contains("/visual/")
            || url_str.contains("/visual-pages/")
            || url_str.contains("/api/visualPage");
        let kind = if is_live_page { "livePage" } else { raw_kind };
        let tone = if is_live_page { "" } else { link_tone(link) };
        let label = if is_live_page {
            "Live page"
        } else {
            text(link, "label")
        };
        has_pr |= kind == "pr";
        let mut chip = tag(kind, label, tone);
        if let Some(url) = link.get("url").and_then(Value::as_str) {
            chip.command = open(url);
            chip.title = url.to_string();
        }
        let title = text(link, "title");
        if !title.is_empty() {
            chip.title = title.to_string();
        }
        tags.push(chip);
    }
    // A PR stands for its branch; with none, the branch says where the work is.
    let branch = text(row, "branch");
    if !has_pr && !branch.is_empty() {
        tags.push(tag("branch", branch, ""));
    }
    if text(row, "reason") == "held" || !text(row, "release").is_empty() {
        let release = text(row, "release");
        let mut chip = tag("release", release_chip_label(release), "held");
        chip.title = match release {
            "" => "Held for release".to_string(),
            release => format!("Held for {release}"),
        };
        tags.push(chip);
    }
    // The user's own tag (one of the sidebar's), first: it is the chip they chose.
    if let Some(look) = row.get("tagLook").filter(|look| look.is_object()) {
        let mut chip = tag("userTag", text(look, "label"), "");
        chip.color = text(look, "color").to_string();
        chip.icon = text(look, "icon").to_string();
        chip.title = format!("Tagged {}", text(look, "label"));
        tags.insert(0, chip);
    }
    // A work item's own chips: usage-limit reset pill, who has the ball, its steps, what it asks
    // (work_panel.rs). Preserve any click command and tooltip carried on the chip.
    for chip in row["workChips"].as_array().into_iter().flatten() {
        let mut built = tag(text(chip, "kind"), text(chip, "label"), text(chip, "tone"));
        if let Some(command) = chip.get("command").filter(|c| c.is_object()) {
            built.command = command.clone();
        }
        let tip = text(chip, "title");
        if !tip.is_empty() {
            built.title = tip.to_string();
        }
        tags.push(built);
    }
    let open_thread = match text(row, "kind") {
        "thread" => open_thread_command.clone(),
        _ => Value::Null,
    };
    // What Open opens: the thread, a waiting attached thread, else the item's link, worded by what
    // the link is.
    let (open_command, open_label) = if open_thread.is_object() {
        let label = match text(row, "openLabel") {
            "" => "Open thread".to_string(),
            custom => custom.to_string(),
        };
        (open_thread.clone(), label)
    } else if row["threadWait"] == true && !text(row, "sessionId").is_empty() {
        let label = match text(row, "openLabel") {
            "" if row["needsApproval"] == true => "Open approval".to_string(),
            "" => "Open thread".to_string(),
            custom => custom.to_string(),
        };
        (open_thread_command, label)
    } else if let Some(link) = row["links"].as_array().and_then(|links| links.first()) {
        let label = text(link, "label");
        let words = match text(link, "kind") {
            "pr" => format!("Open PR {label}"),
            "issue" => format!("Open issue {label}"),
            "linear" => format!("Open {label}"),
            _ => "Open link".to_string(),
        };
        match link.get("url").and_then(Value::as_str) {
            Some(url) => (open(url), words),
            None => (Value::Null, String::new()),
        }
    } else {
        (Value::Null, String::new())
    };
    let group = text(row, "group");
    // A thread on another computer is done and tagged from its own sidebar.
    let here = text(row, "kind") == "item" || text(row, "serverId").is_empty();
    let agent = text(row, "agent");
    let title = text(row, "title");
    // An ask points at its question, an item at itself (`board:B12`: the rows carry `W12`, which
    // this wrote as `board:W12` before 2026-11-25 and the chat box did not read as a pill), a
    // thread at its session (`transcript/item_references.rs`).
    let reference = match text(row, "kind") {
        "item" if !text(row, "ask").is_empty() => {
            crate::transcript::item_references::question_link(
                title,
                None,
                &[text(row, "ask").to_string()],
            )
            .unwrap_or_default()
        }
        "item" => crate::transcript::item_references::work_item_link(title, text(row, "ref"))
            .unwrap_or_default(),
        "thread" if !text(row, "globalRef").is_empty() => {
            crate::transcript::item_references::session_link(title, text(row, "globalRef"))
        }
        _ => String::new(),
    };
    // The answer recorded by gxserver wins over this client's own pick; either locks the card.
    let given = Some(text(row, "answered"))
        .filter(|answered| !answered.is_empty())
        .or(picked);
    let answers = row["answers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|answer| {
            let label = text(answer, "label");
            BoardAnswer {
                label: label.to_string(),
                description: text(answer, "detail").trim().to_string(),
                recommended: answer["recommended"] == true,
                picked: given == Some(label),
                locked: given.is_some(),
                command: if given.is_some() {
                    Value::Null
                } else {
                    match text(row, "ask") {
                        // A work item's ask names its tag (work_panel.rs, as its chat card does).
                        "" => json!({
                            "type": "coordinatorBoardAnswer",
                            "key": answer_key(row),
                            "item": text(row, "ref"),
                            "label": label,
                            "text": format!("{}: {label}", text(row, "ref")),
                        }),
                        ask => json!({
                            "type": "coordinatorBoardAnswer",
                            "key": text(row, "key"),
                            "item": text(row, "ref"),
                            "ask": ask,
                            "label": label,
                            "text": format!("{} {ask}: {label}", text(row, "ref")),
                        }),
                    }
                },
            }
        })
        .collect();
    BoardRow {
        reference,
        copied_reference: String::new(),
        // A finished thread with no links of its own says how its last report began, so a Done or
        // To do card's second line is still worth reading.
        //
        // CDXC:Coordinators 2026-11-05 WHY:
        // User, of Done cards that all read "No links yet": the line should be useful.
        //
        // CDXC:Coordinators 2026-11-06 WHY:
        // A card with no links read "No links yet" although the thread was fine (the user's
        // "Confusing notices audit" card). An In progress card falls back to its detail too, which is
        // the line it is on now, not its last report (server/src/coordinators/live.rs); a Needs
        // you card keeps its "Answer in thread" chip alone.
        note: match text(row, "note") {
            "" if text(row, "kind") == "thread"
                && matches!(
                    text(row, "group"),
                    "done" | "later" | "moving" | "blocked" | "hold"
                ) =>
            {
                text(row, "detail").to_string()
            }
            note => note.to_string(),
        },
        answers,
        lead: String::new(),
        item_pills: row.get("itemPills").cloned().unwrap_or(Value::Null),
        open_line: text(row, "openLine").to_string(),
        body: text(row, "body").to_string(),
        title_runs: row.get("titleRuns").cloned().unwrap_or(Value::Null),
        count: String::new(),
        replied: given
            .filter(|given| {
                !row["answers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|answer| text(answer, "label") == *given)
            })
            .unwrap_or_default()
            .to_string(),
        key: text(row, "key").to_string(),
        title: title.to_string(),
        detail: text(row, "detail").to_string(),
        age: at_ms(text(row, "at"))
            .map(|at| crate::transcript::message_time::age_label(now_ms, at))
            .unwrap_or_default(),
        tags,
        // A card opens nothing by itself: its links open their pages, and its agent button its
        // thread.
        command: Value::Null,
        agent_icon: if open_thread.is_null() {
            String::new()
        } else {
            crate::extras::welcome::welcome_agent_icon((!agent.is_empty()).then_some(agent), None)
                .unwrap_or_else(|| "claude".to_string())
        },
        open_thread,
        needs_approval: row["needsApproval"] == true,
        remove: if text(row, "group") == "removed" {
            Value::Null
        } else {
            change_command(row, "drop")
        },
        restore: if text(row, "group") == "removed" {
            change_command(row, "restore")
        } else {
            Value::Null
        },
        expanded: false,
        toggle: json!({
            "type": "toggleCoordinatorBoardGroup",
            "group": format!("{CARD_KEY_PREFIX}{}", text(row, "key")),
        }),
        go: open_command.clone(),
        dock: Value::Null,
        open: open_command,
        open_label,
        done: if here && !matches!(group, "done" | "removed") {
            change_command(row, "done")
        } else {
            Value::Null
        },
        move_to: change_command(row, "move"),
        tag: row
            .get("tagLook")
            .filter(|look| look.is_object())
            .map(|look| text(look, "value").to_string())
            .unwrap_or_default(),
        set_tag: if here {
            change_command(row, "tag")
        } else {
            Value::Null
        },
        menu: Vec::new(),
        actions: Value::Null,
        landed_label: text(row, "landedLabel").to_string(),
        awaiting_rebuild: row["awaitingRebuild"] == true,
        asked_before: text(row, "askedBefore").to_string(),
        requests: row
            .get("requests")
            .filter(|v| v.is_object())
            .cloned()
            .unwrap_or(Value::Null),
        children: row
            .get("children")
            .filter(|v| v.is_object())
            .cloned()
            .unwrap_or(Value::Null),
        escalated_ask: text(row, "escalatedAsk").to_string(),
        unpasted_page: false,
    }
}
