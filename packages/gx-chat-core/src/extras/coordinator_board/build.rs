//! Builds the board from the chat's state.

use super::*;

/// The board, or `None` on a chat that is not a coordinator or whose gxserver sends no board.
pub fn coordinator_board(state: &ChatState, context: &ChatContext) -> Option<CoordinatorBoard> {
    coordinator_board_with(
        state,
        context,
        &crate::extras::work_cards::turns_for_work(state),
    )
}

/// [`coordinator_board`], over the chat's turns the caller already read
/// (`work_cards::turns_for_work`): every work row's Show in chat reads them.
pub fn coordinator_board_with(
    state: &ChatState,
    context: &ChatContext,
    turns: &[crate::extras::work_cards::Turn],
) -> Option<CoordinatorBoard> {
    coordinator_board_with_dock(state, context, turns, None)
}

/// [`coordinator_board_with`], reusing an already-built `workDock` (`document::assemble`) so
/// building the board never builds the whole dock a second time or runs `question_rows` per
/// open question.
pub fn coordinator_board_with_dock(
    state: &ChatState,
    context: &ChatContext,
    turns: &[crate::extras::work_cards::Turn],
    dock: Option<&Value>,
) -> Option<CoordinatorBoard> {
    let threads = crate::extras::work_source::work_holder(state)?;
    // The work items, when gxserver sends them, laid out as the board was (work_panel.rs).
    let work_mode = threads.get("work").is_some_and(Value::is_object);
    let built;
    let board = if work_mode {
        built = crate::extras::work_panel::work_board_for_chat(
            &threads["work"],
            state,
            context.now_millis(),
        );
        &built
    } else {
        threads.get("board")?
    };
    let groups = board.get("groups")?.as_array()?;
    let group_list: &[(&str, &str)] = if work_mode {
        &crate::extras::work_panel::WORK_GROUPS
    } else {
        &GROUPS
    };
    let now_ms = context.now_millis();
    let panels = &state.extras.panels;
    let mut out = Vec::new();
    // How many of the Needs you rows are the chat's own open questions (`question_rows`).
    let mut asked = 0;
    // The cards whose thread's wait or blocked line of work is snoozed in the Inbox: they stay
    // listed, but no count says they need the user (`row_snooze`).
    let mut quiet = std::collections::HashSet::<String>::new();
    let snoozed_lines: Vec<Value> = match dock {
        Some(dock) => dock["snoozed"].as_array().cloned().unwrap_or_default(),
        None => Vec::new(),
    };
    for &(id, title) in group_list {
        let sent = groups.iter().find(|group| text(group, "id") == id);
        let mut rows: Vec<BoardRow> = sent
            .and_then(|group| group.get("rows"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|row| {
                let mut out = board_row(
                    row,
                    now_ms,
                    panels
                        .board_answers
                        .get(answer_key(row))
                        .map(String::as_str),
                );
                if text(row, "kind") == "item" {
                    let chips = question_chips(state, row);
                    out.tags.splice(0..0, chips);
                }
                // The opened card's actions, the dock's (Reply, Show in chat, Dismiss, Snooze).
                if work_mode {
                    out.actions =
                        crate::extras::work_cards::panel_actions_with(state, context, row, turns);
                }
                // A work item's ask is answered or done, never dropped, moved or tagged by itself:
                // those act on its item (work_panel.rs).
                // A work item ask opens its own panel, as its dock row does.
                if row["askRow"] == true {
                    out.go = json!({"type": "openWorkAsk", "key": out.key});
                }
                // Nothing else to open: the turn that last changed it.
                if out.go.is_null() {
                    out.go = out.actions["showInChat"].clone();
                }
                if row["askRow"] == true {
                    out.lead = text(row, "detail").to_string();
                    // The lead says it; an opened card does not repeat it as its line.
                    out.detail = String::new();
                    out.note = String::new();
                    out.remove = Value::Null;
                    out.restore = Value::Null;
                    out.done = Value::Null;
                    out.move_to = Value::Null;
                    out.set_tag = Value::Null;
                }
                out
            })
            .collect();
        for row in sent
            .and_then(|group| group["rows"].as_array())
            .into_iter()
            .flatten()
        {
            if crate::extras::row_snooze::board_row_is_quiet(state, row, &snoozed_lines, now_ms) {
                quiet.insert(text(row, "key").to_string());
            }
        }
        let mut total = sent
            .and_then(|group| group.get("total"))
            .and_then(Value::as_u64)
            .map_or(rows.len(), |total| total as usize);
        // The dock row each Needs you card is drawn as (`BoardRow::dock`), matched by the raw row's
        // item before the question rows join. Reuse the document's already-built dock when given.
        let owned_dock;
        let dock_rows: Option<&[Value]> = if id == "needs" {
            let source = match dock {
                Some(existing) => existing,
                None => {
                    owned_dock = crate::extras::work_cards::dock_with(state, context, turns);
                    &owned_dock
                }
            };
            Some(source["rows"].as_array().map_or(&[][..], Vec::as_slice))
        } else {
            None
        };
        if let Some(dock_rows) = dock_rows {
            let raw: Vec<&Value> = sent
                .and_then(|group| group.get("rows"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .collect();
            for (row, raw) in rows.iter_mut().zip(raw) {
                row.dock = dock_row_of(row, raw, dock_rows);
            }
        }
        // What the Inbox folded into another row as one of its sources (a page posted twice, an
        // ask a page also asks: `work_cards::group_duplicate_rows`) is neither a row nor a count
        // here, so the header, the pills and the Inbox say the same number.
        let mut merged = dock_rows.map(merged_dock_keys).unwrap_or_default();
        // Nor is what Dismiss all just took out of the Inbox (`inbox_dismiss_all`).
        if let Some(dock_rows) = dock_rows {
            merged.extend(
                crate::extras::inbox_dismiss_all::held_keys(state)
                    .filter(|key| !dock_rows.iter().any(|row| text(row, "key") == *key))
                    .map(str::to_string),
            );
        }
        let before = rows.len();
        rows.retain(|row| !merged.contains(&row.key));
        total = total.saturating_sub(before - rows.len());
        if id == "needs" {
            let mut questions = question_rows(state, now_ms);
            questions.retain(|question| {
                !question
                    .key
                    .strip_prefix("question:")
                    .is_some_and(|id| merged.contains(&format!("dock-questions:{id}")))
            });
            // A page that asks nothing is a status: it waits under the Inbox's Statuses
            // (`inbox_statuses`, the user's Q645 to Q648), never among the pings.
            //
            // CDXC:Coordinators 2026-12-06 DECISION:
            // User, of a thread's report pages listed pink under Pings in the Work panel: "the
            // pages are just giving basic status but they're so long and not appearing in
            // statuses appearing in pings". A page with no question is left out of the Work
            // panel's Pings group (it kept a card there that only went uncounted); the Inbox's
            // Statuses section is where it waits. Supersedes the "keeps its card" rule of Q648.
            let statuses: std::collections::BTreeSet<String> =
                crate::questions::open_questions::all_unanswered_at(state, now_ms)
                    .into_iter()
                    .filter(|asker| asker.seen_only)
                    .map(|asker| asker.id.to_ascii_lowercase())
                    .collect();
            questions.retain(|question| {
                !question
                    .key
                    .strip_prefix("question:")
                    .is_some_and(|id| statuses.contains(&id.to_ascii_lowercase()))
            });
            if let Some(dock_rows) = dock_rows {
                for question in &mut questions {
                    question.dock = dock_row_of(question, &Value::Null, dock_rows);
                }
            }
            // Each with the dock's actions for its form or page (Reply, Open, Dismiss, Snooze).
            // Read straight from `question.dock` (already matched from `dock_rows`) instead of
            // calling `work_cards::question_actions` per question (which rebuilt all question rows
            // O(N^2) times on sessions with dozens of pings).
            for question in &mut questions {
                if question.dock.is_object() {
                    let row = &question.dock;
                    question.actions = json!({
                        "reply": row["reply"],
                        "open": row["open"],
                        "dismiss": row["dismiss"],
                        "dismissLabel": row["dismissLabel"],
                        "markAnswered": row["markAnswered"],
                        "snooze": row["snooze"],
                        "showInChat": row["showInChat"],
                    });
                } else if let Some(id) = question.key.strip_prefix("question:") {
                    question.actions =
                        crate::extras::work_cards::question_actions(state, context, id);
                }
            }
            asked = questions.len();
            total += questions.len();
            rows.splice(0..0, questions);
        }
        for row in &mut rows {
            row.expanded = row.toggle.is_object()
                && panels
                    .board_toggled
                    .contains(&format!("{CARD_KEY_PREFIX}{}", row.key));
            row.menu = card_menu(row, work_mode);
        }
        // A group shows only while it holds something.
        //
        // CDXC:Coordinators 2026-11-05 DECISION:
        // User: "lets not show the empty statuses in the list (to make it less crowded and not have
        // bunch of Blocked 0 Moving 0 etc." A group with nothing in it is left out of every view and
        // comes back when something lands in it.
        if total == 0 && rows.is_empty() {
            continue;
        }
        let not_shown = total.saturating_sub(rows.len());
        let folded = if work_mode {
            crate::extras::work_panel::folded_by_default(id)
        } else {
            folded_by_default(id)
        };
        let open = folded == panels.board_toggled.contains(id);
        let expanded = panels.board_expanded.contains(id);
        let more_label = if rows.len() <= GROUP_ROWS {
            String::new()
        } else if expanded {
            "Show fewer".to_string()
        } else {
            format!("{} more", rows.len() - GROUP_ROWS)
        };
        let column_rows = rows.clone();
        if !expanded {
            rows.truncate(GROUP_ROWS);
        }
        out.push(BoardGroup {
            id: id.to_string(),
            title: title.to_string(),
            count: total,
            open,
            rows: if open { rows } else { Vec::new() },
            more_label: if open { more_label } else { String::new() },
            not_shown: if open && expanded { not_shown } else { 0 },
            column_rows,
            in_inbox: work_mode && crate::extras::work_panel::in_inbox(id, &threads["work"]),
        });
    }
    let agent_fold = if work_mode {
        agent_fold(&out, panels)
    } else {
        Value::Null
    };
    let count = |id: &str| {
        out.iter()
            .find(|group| group.id == id)
            .map_or(0, |group| group.count)
    };
    let (needs, blocked, moving) = (count("needs"), count("blocked"), count("moving"));
    let mut meta = Vec::new();
    // The Work panel's header: "3 for you · 1 blocked · 2 in progress".
    if work_mode {
        if needs > 0 {
            // The pill's words ("1 needs you", "4 need you"), so the header and the pill read the
            // same.
            meta.push(needs_you(needs));
        }
        if blocked > 0 {
            meta.push(format!("{blocked} blocked"));
        }
        if moving > 0 {
            meta.push(format!("{moving} in progress"));
        }
        let idle = count("idle");
        if meta.is_empty() && idle > 0 {
            meta.push(format!("{idle} not being worked on"));
        }
        let later = count("later");
        if meta.is_empty() && later > 0 {
            meta.push(format!("{later} later"));
        }
    }
    if needs > 0 && !work_mode {
        meta.push(needs_you(needs));
    }
    if !work_mode {
        if blocked > 0 {
            meta.push(format!("{blocked} blocked"));
        }
        if moving > 0 {
            meta.push(format!("{moving} in progress"));
        }
        let later = count("later");
        if meta.is_empty() && later > 0 {
            meta.push(format!("{later} to do"));
        }
    }
    // CDXC:Coordinators 2026-11-06 DECISION:
    // User, of the strip with the ? pill's pink dot and the Board pill's pink count: "if we show the
    // ? with pink dot no need to show it again on the board yea?" The pill's Needs you count leaves
    // out the chat's own open questions, which the ? pill already counts; the board still lists
    // them as rows, and its groups and header keep counting them.
    //
    // CDXC:Coordinators 2026-11-06 DECISION:
    // User, of "Board •1 •1 •5" in pink, red and amber: "also red for blocked need to be it's own
    // pill :))". The Blocked count leaves the Board pill for a Blocked pill beside it
    // (`blocked_pill`), which opens the board at Blocked.
    // Superseded 2026-11-10: the ? pill no longer counts what the dock above the chat box shows
    // (`questions::open_questions` `pill_count`), so the pill's Needs you is the group's whole
    // count, the same number the panel's header and groups show (the user's "the counts
    // disagree").
    let _ = asked;
    // A Needs you card whose Inbox ping was marked read leaves the pill's count, as it leaves the
    // Inbox's pink number (the user's Q779 "Clear the count", `inbox_pings`); it stays listed.
    let read = crate::extras::inbox_pings::read_keys(state);
    let uncounted = |id: &str| {
        out.iter()
            .filter(|group| group.id == id)
            .flat_map(|group| group.column_rows.iter())
            .filter(|row| {
                quiet.contains(&row.key)
                    || id == "needs"
                        && (row.dock.get("key").and_then(Value::as_str))
                            .is_some_and(|key| read.contains(key))
            })
            .count()
    };
    let needs = needs.saturating_sub(uncounted("needs"));
    let blocked = blocked.saturating_sub(uncounted("blocked"));
    // What only the user may allow is no line of work: it is counted here and stands in the Inbox.
    let blocked = blocked + crate::extras::owner_asks::dock_rows(state).len();
    let pill_counts = [("needs", needs), ("blocked", blocked), ("moving", moving)]
        .into_iter()
        .filter(|(_, count)| *count > 0)
        .map(|(id, count)| (id.to_string(), count))
        .collect();
    let empty = out
        .iter()
        .filter(|group| !matches!(group.id.as_str(), "ideas" | "removed"))
        .all(|group| group.count == 0 && group.column_rows.is_empty());
    Some(CoordinatorBoard {
        topic: if work_mode {
            crate::extras::work_source::topic(state)
        } else {
            Value::Null
        },
        topic_editable: work_mode
            && crate::extras::work_source::work_of(state)
                .is_some_and(|work| work.get("topic").is_some()),
        own: !crate::extras::coordinator_threads::is_coordinator(
            state.session.coordinator_threads.as_deref(),
        ) && crate::extras::work_source::own_work(state).is_some(),
        title: if work_mode { "Work" } else { "Board" }.to_string(),
        groups: out,
        agent_fold,
        meta: meta.join(" \u{b7} "),
        pill_counts,
        empty,
        focus: panels
            .board_focus
            .as_ref()
            .map_or(Value::Null, |(key, seq)| {
                let mut value = json!({"key": key, "seq": seq});
                if let Some(group) = &panels.board_focus_group {
                    value["group"] = json!(group);
                }
                value
            }),
        tag_options: board
            .get("tagOptions")
            .cloned()
            .and_then(|options| serde_json::from_value(options).ok())
            .unwrap_or_default(),
        item_titles: board.get("items").and_then(Value::as_object).map(|items| {
            items
                .iter()
                .map(|(reference, title)| {
                    let title = crate::transcript::session_mentions::pill_label(
                        title.as_str().unwrap_or_default(),
                    );
                    (reference.clone(), title)
                })
                .collect()
        }),
    })
}

/// The Work panel's bottom fold over `groups` (`work_panel::AGENT_FOLD`), `null` with none in it.
fn agent_fold(groups: &[BoardGroup], panels: &crate::state::PanelsState) -> Value {
    use crate::extras::work_panel::{in_agent_fold, AGENT_FOLD, AGENT_FOLD_LABEL};
    let inside: Vec<&BoardGroup> = (groups.iter())
        .filter(|group| in_agent_fold(&group.id))
        .collect();
    if inside.is_empty() {
        return Value::Null;
    }
    json!({
        "id": AGENT_FOLD,
        "label": AGENT_FOLD_LABEL,
        "count": inside.iter().map(|group| group.count).sum::<usize>(),
        "open": panels.board_toggled.contains(AGENT_FOLD),
        "groups": inside.iter().map(|group| group.id.as_str()).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_with(board: Value) -> ChatState {
        let mut state = ChatState::default();
        *state.session.coordinator_threads =
            Some(json!({"threads": [], "total": 0, "board": board}).into());
        state
    }

    fn context() -> ChatContext {
        ChatContext {
            now_ms: 1_800_000_000_000.0,
            ..ChatContext::default()
        }
    }

    fn row(id: &str, group: &str) -> Value {
        json!({"key": format!("thread::P:{id}"), "kind": "thread", "ref": id, "group": group, "title": id, "detail": "d", "projectId": "P", "sessionId": id})
    }

    /// The groups come in the board's order, Done and Backlog folded; a group past `GROUP_ROWS`
    /// says how many more; the pill counts Needs you, Blocked and Moving.
    #[test]
    fn groups_fold_cap_and_count() {
        let moving: Vec<Value> = (0..7)
            .map(|index| row(&format!("G{index}"), "moving"))
            .collect();
        let mut red = row("Gred", "blocked");
        red["links"] = json!([{"kind": "pr", "label": "#12", "state": "open", "checks": "failing", "url": "https://github.com/o/r/pull/12"}]);
        let state = state_with(json!({"groups": [
            {"id": "later", "total": 1, "rows": [{"key": "item:1", "kind": "item", "ref": "B1", "group": "later", "reason": "held", "release": "full release", "title": "Help text"}]},
            {"id": "blocked", "total": 1, "rows": [red]},
            {"id": "moving", "total": 7, "rows": moving},
            {"id": "done", "total": 1, "rows": [row("Gdone", "done")]},
        ]}));
        let board = coordinator_board(&state, &context()).unwrap();
        let ids: Vec<&str> = board.groups.iter().map(|group| group.id.as_str()).collect();
        assert_eq!(
            ids,
            ["later", "blocked", "moving", "done"],
            "in the board's order, empty groups left out"
        );
        let group = |id: &str| board.groups.iter().find(|group| group.id == id).unwrap();
        assert_eq!(group("later").rows[0].tags[0].label, "Held \u{b7} release");
        assert_eq!(
            group("later").rows[0].tags[0].title,
            "Held for full release"
        );
        assert_eq!(
            release_chip_label("next full release + TestFlight"),
            "Held \u{b7} next release"
        );
        assert_eq!(
            release_chip_label("the one after the big refactor lands"),
            "Held"
        );
        // The second line is the work's links, each opening its page.
        let pr = &group("blocked").rows[0].tags[0];
        assert_eq!(
            (pr.kind.as_str(), pr.label.as_str(), pr.tone.as_str()),
            ("pr", "#12", "bad")
        );
        assert_eq!(pr.command["href"], "https://github.com/o/r/pull/12");
        assert_eq!(group("moving").rows.len(), GROUP_ROWS);
        assert_eq!(group("moving").more_label, "2 more");
        assert!(!group("done").open && group("done").rows.is_empty());
        // The columns view has every row, folded or capped in the list.
        assert_eq!(group("done").column_rows.len(), 1);
        assert_eq!(group("moving").column_rows.len(), 7);
        assert_eq!(group("done").count, 1);
        assert_eq!(
            board.pill_counts,
            vec![("blocked".to_string(), 1), ("moving".to_string(), 7)]
        );
        assert_eq!(board.meta, "1 blocked \u{b7} 7 in progress");
        assert_eq!(
            group("moving").rows[0].open_thread["type"],
            "openCoordinatorThread"
        );
        // The card itself opens nothing; the agent button opens the thread.
        assert!(group("moving").rows[0].command.is_null());
        assert_eq!(group("moving").rows[0].agent_icon, "claude");
        // Every thread and item row can go to Removed; the change names the thread or the item.
        let remove = &group("moving").rows[0].remove;
        assert_eq!(remove["op"], "drop");
        assert_eq!(remove["threadSessionId"], "G0");
        assert_eq!(group("later").rows[0].remove["item"], "B1");
        assert_eq!(group("later").title, "To do");
    }

    /// Opening a folded group and showing a group's every row are the reader's choices.
    #[test]
    fn the_reader_unfolds_and_expands() {
        let moving: Vec<Value> = (0..7)
            .map(|index| row(&format!("G{index}"), "moving"))
            .collect();
        let mut state = state_with(json!({"groups": [
            {"id": "moving", "total": 9, "rows": moving},
            {"id": "done", "total": 1, "rows": [row("Gdone", "done")]},
        ]}));
        assert_eq!(GROUPS[0], ("ideas", "Backlog"), "Backlog comes first");
        toggle(&mut state.extras.panels.board_toggled, "done");
        toggle(&mut state.extras.panels.board_expanded, "moving");
        let board = coordinator_board(&state, &context()).unwrap();
        let group = |id: &str| board.groups.iter().find(|group| group.id == id).unwrap();
        assert!(group("done").open);
        assert_eq!(group("moving").rows.len(), 7);
        assert_eq!(group("moving").more_label, "Show fewer");
        assert_eq!(group("moving").not_shown, 2);
    }

    /// What a Needs you card offers: a waiting thread's "Answer in thread", an item's answers and
    /// note; and what a click on a card puts in the chat box.
    #[test]
    fn needs_you_cards_say_what_to_do() {
        let mut waiting = row("Gask", "needs");
        waiting["waiting"] = json!("question");
        waiting["globalRef"] = json!("S90:P:Gask");
        let item = json!({"key": "item:4", "kind": "item", "ref": "B4", "group": "needs",
            "title": "Delete branch [wip]", "note": "Its commits are on main",
            "answers": [{"label": "Yes", "recommended": true}, {"label": "No", "recommended": false}]});
        let mut state =
            state_with(json!({"groups": [{"id": "needs", "total": 2, "rows": [waiting, item]}]}));
        state
            .extras
            .panels
            .board_answers
            .insert("item:4".to_string(), "Yes".to_string());
        let board = coordinator_board(&state, &context()).unwrap();
        let rows = &board.groups[0].rows;
        assert_eq!(rows[0].tags[0].label, "Answer in thread");
        assert_eq!(rows[0].tags[0].command["type"], "openCoordinatorThread");
        assert_eq!(rows[0].reference, "[Gask](S90:P:Gask)");
        assert_eq!(rows[1].reference, "[Delete branch wip](board:B4)");
        assert_eq!(rows[1].note, "Its commits are on main");
        assert_eq!(
            rows[0].note, "",
            "a thread at work has no report line in its card"
        );
        // Answered here: Yes is marked, and no answer can be clicked again.
        assert!(rows[1].answers[0].recommended && rows[1].answers[0].picked);
        assert!(rows[1]
            .answers
            .iter()
            .all(|answer| answer.locked && answer.command.is_null()));

        let params =
            json!({"reference": "[Gask](S90:P:Gask)", "text": "look at ", "start": 8, "end": 8});
        let effects = insert_reference(params.as_object().unwrap());
        let [crate::effect::Effect::SetComposerText { content, .. }] = effects.as_slice() else {
            panic!("the reference goes in the chat box");
        };
        assert_eq!(content, "look at [Gask](S90:P:Gask) ");
    }

    /// The chat's own questions join Needs you only while the ? pill counts them (answered by an
    /// inline link or a form, or withdrawn, they leave both), and an item that names a question
    /// carries a chip for it, tinted by where it stands, that jumps to it.
    #[test]
    fn answered_questions_leave_needs_you_with_the_pill() {
        use crate::transcript::open_questions::{Asker, AskerKind};
        let asker = |id: &str, tag: &str, at: i64| Asker {
            id: id.to_string(),
            kind: AskerKind::Form,
            message_id: format!("m-{id}"),
            tags: vec![tag.to_string()],
            answered: false,
            obsolete: false,
            withdrawn: Vec::new(),
            keys: Vec::new(),
            skipped: Vec::new(),
            superseded: Vec::new(),
            inherited: false,
            seen_only: false,
            source: None,
            replaced: false,
            prints: Vec::new(),
            rounds: Vec::new(),
            outside_answerers: Vec::new(),
            outside_answered_at: None,
            said: Vec::new(),
            title: format!("About {tag}?"),
            at: Some(at),
        };
        let item = json!({"key": "item:1", "kind": "item", "ref": "B1", "group": "needs",
            "title": "Reformat My Passport (Q1)", "note": "Answer Q2 in chat"});
        let mut state =
            state_with(json!({"groups": [{"id": "needs", "total": 1, "rows": [item]}]}));
        let mut link = asker("link", "Q1", 1);
        let form = asker("form", "Q2", 2);
        let mut withdrawn = asker("gone", "Q3", 3);
        link.answered = true;
        withdrawn.obsolete = true;
        *state.transcript_view.askers = vec![link, form, withdrawn];
        let pill = crate::questions::open_questions::project(&state, &context());
        let board = coordinator_board(&state, &context()).unwrap();
        let rows = &board.groups[0].rows;
        let questions: Vec<&str> = rows
            .iter()
            .filter(|row| row.key.starts_with("question:"))
            .map(|row| row.key.as_str())
            .collect();
        assert_eq!(questions, vec!["question:form"]);
        assert_eq!(pill.count as usize, questions.len());
        let chips: Vec<(&str, &str)> = rows[1]
            .tags
            .iter()
            .map(|chip| (chip.label.as_str(), chip.tone.as_str()))
            .collect();
        assert_eq!(chips, vec![("Q1", "good"), ("Q2", "question")]);
        assert_eq!(rows[1].tags[1].command["href"], "#gx-question=Q2");
    }

    /// One answer sends once: the first click records it with gxserver and, once recorded, sends
    /// the message with a send id fixed by the item and answer; any later click, the same answer or
    /// another, sends nothing.
    #[test]
    fn a_card_answer_sends_once() {
        let mut state = ChatState::default();
        state.identity.session_id = "Gcoord".to_string();
        let click = |label: &str| json!({"key": "item:7", "item": "B7", "label": label, "text": format!("B7: {label}")});
        let first = answer(&mut state, click("Yes").as_object().unwrap(), 1).expect("records");
        let crate::effect::Effect::SendRpc { params, .. } = &first else {
            panic!()
        };
        assert_eq!(
            (params["op"].as_str(), params["answer"].as_str()),
            (Some("answer"), Some("Yes"))
        );
        assert!(
            answer(&mut state, click("Yes").as_object().unwrap(), 2).is_none(),
            "a second click"
        );
        assert!(
            answer(&mut state, click("No").as_object().unwrap(), 3).is_none(),
            "another answer"
        );
        let sent = settle_answer(&mut state, 1, Ok(&json!({})), 4).unwrap();
        let [crate::effect::Effect::SendRpc { params, .. }] = sent.as_slice() else {
            panic!()
        };
        assert_eq!(params["text"], "B7: Yes");
        assert_eq!(params["sendRequestId"], "board-answer-Gcoord-item:7-Yes");
        // A record gxserver refuses because another client answered first sends nothing.
        let mut other = ChatState::default();
        answer(&mut other, click("No").as_object().unwrap(), 9).unwrap();
        let refused = settle_answer(
            &mut other,
            9,
            Err("B7 was already answered: Yes.".into()),
            10,
        );
        assert_eq!(refused, Some(Vec::new()));
    }

    /// An answer whose call gxserver never answered stays given and goes again by itself, record
    /// and message alike, as the same call (CDXC:SessionChat 2026-11-11 on `wait_out_answer`).
    #[test]
    fn a_card_answer_ghostex_did_not_answer_goes_again_by_itself() {
        let unanswered = crate::wire::RpcOutcome::Err {
            code: None,
            message: "Could not read gxserver response.".into(),
            endpoint: None,
        };
        let click = json!({"key": "item:7", "item": "B7", "label": "Yes", "text": "B7: Yes"});
        let mut state = ChatState::default();
        state.identity.session_id = "Gcoord".into();
        let Some(crate::effect::Effect::SendRpc { params: record, .. }) =
            answer(&mut state, click.as_object().unwrap(), 1)
        else {
            panic!("the record goes")
        };
        // gxserver is restarting: no toast, the card stays locked, the record waits.
        let waited = wait_out_answer(&mut state, 1, &unanswered, &context());
        assert_eq!(waited, Some(Vec::new()), "nothing is shown");
        assert_eq!(
            state
                .extras
                .panels
                .board_answers
                .get("item:7")
                .map(String::as_str),
            Some("Yes"),
            "the answer stays given"
        );
        assert!(state.core.timers.is_armed(BOARD_ANSWER_RETRY_TIMER));
        let mut next = 10;
        let again = resend_waiting_answers(&mut state, || {
            next += 1;
            next
        });
        let [crate::effect::Effect::SendRpc {
            request_id,
            method,
            params,
        }] = again.as_slice()
        else {
            panic!("the record goes again")
        };
        assert_eq!(*method, crate::wire::ChatRpcMethod::CoordinatorBoard);
        assert_eq!(params, &record, "as the call it was");
        // Recorded now: its message goes, and that too is waited out under the card's own id.
        let sent = settle_answer(&mut state, *request_id, Ok(&json!({})), 20).unwrap();
        let [crate::effect::Effect::SendRpc {
            params: message, ..
        }] = sent.as_slice()
        else {
            panic!("the message goes")
        };
        assert_eq!(
            wait_out_answer(&mut state, 20, &unanswered, &context()),
            Some(Vec::new())
        );
        let again = resend_waiting_answers(&mut state, || 30);
        let [crate::effect::Effect::SendRpc { method, params, .. }] = again.as_slice() else {
            panic!("the message goes again")
        };
        assert_eq!(*method, crate::wire::ChatRpcMethod::SendSessionChatMessage);
        assert_eq!(params, message);
        assert_eq!(params["sendRequestId"], "board-answer-Gcoord-item:7-Yes");
        // It lands: nothing waits, nothing is in flight.
        assert_eq!(
            settle_answer(&mut state, 30, Ok(&json!({})), 40),
            Some(Vec::new())
        );
        let panels = &state.extras.panels;
        assert!(panels.board_answer_waiting.is_empty() && panels.board_answer_calls.is_empty());
        // A refusal of gxserver's own is not waited out.
        answer(
            &mut state,
            json!({"key": "item:8", "item": "B8", "label": "No", "text": "B8: No"})
                .as_object()
                .unwrap(),
            50,
        );
        let refused = crate::wire::RpcOutcome::Err {
            code: Some("invalidState".into()),
            message: "B8 is closed.".into(),
            endpoint: None,
        };
        assert_eq!(wait_out_answer(&mut state, 50, &refused, &context()), None);
    }

    /// Blocked has its own pill, only while anything is blocked; the Board pill keeps Needs you and
    /// Moving; a click on Blocked opens the board at its first card.
    #[test]
    fn blocked_is_its_own_pill() {
        let mut state = state_with(json!({"groups": [
            {"id": "needs", "total": 1, "rows": [row("Gn", "needs")]},
            {"id": "blocked", "total": 1, "rows": [row("Gb", "blocked")]},
            {"id": "moving", "total": 1, "rows": [row("Gm", "moving")]},
        ]}));
        let board = project(&state, &context());
        let tones: Vec<String> = pill(&board)
            .unwrap()
            .dots
            .into_iter()
            .map(|dot| dot.tone)
            .collect();
        assert_eq!(tones, vec!["question", "working"]);
        let blocked = blocked_pill(&board).unwrap();
        // Drawn like the ? pill: no word, which stays in its tooltip and accessibility label.
        assert_eq!(
            (
                blocked.label.as_str(),
                blocked.meta.as_str(),
                blocked.aria_label.as_str()
            ),
            ("", "Blocked", "Blocked, 1")
        );
        assert_eq!(
            (blocked.id.as_str(), blocked.dots[0].count.as_str()),
            (BLOCKED_PILL, "1")
        );
        show_group(&mut state, "blocked");
        assert_eq!(
            state
                .extras
                .panels
                .board_focus
                .as_ref()
                .map(|(key, _)| key.as_str()),
            Some("thread::P:Gb")
        );
        let calm = state_with(
            json!({"groups": [{"id": "moving", "total": 1, "rows": [row("Gm", "moving")]}]}),
        );
        assert!(blocked_pill(&project(&calm, &context())).is_none());
    }

    /// One card is open at a time: a click opens it, another card's click moves the open card,
    /// and a click on the open card closes it. Group folds are untouched.
    #[test]
    fn one_card_opens_at_a_time() {
        let mut state = state_with(json!({"groups": [
            {"id": "moving", "total": 2, "rows": [row("Ga", "moving"), row("Gb", "moving")]},
        ]}));
        let board = coordinator_board(&state, &context()).unwrap();
        let first = board.groups[0].rows[0].toggle["group"]
            .as_str()
            .unwrap()
            .to_string();
        let second = board.groups[0].rows[1].toggle["group"]
            .as_str()
            .unwrap()
            .to_string();
        let open = |state: &ChatState| -> Vec<bool> {
            coordinator_board(state, &context()).unwrap().groups[0]
                .rows
                .iter()
                .map(|row| row.expanded)
                .collect()
        };
        toggle(&mut state.extras.panels.board_toggled, "done");
        toggle(&mut state.extras.panels.board_toggled, &first);
        assert_eq!(open(&state), vec![true, false]);
        toggle(&mut state.extras.panels.board_toggled, &second);
        assert_eq!(open(&state), vec![false, true]);
        toggle(&mut state.extras.panels.board_toggled, &second);
        assert_eq!(open(&state), vec![false, false]);
        assert!(
            state.extras.panels.board_toggled.contains("done"),
            "the fold stays"
        );
    }

    /// The menu: Open, Copy reference, Reference in chat, Tags, Mark done, Remove, with no Move to; the user's tag is
    /// the first chip; a question's card only goes to its question.
    #[test]
    fn a_cards_menu_and_tag() {
        let mut item = json!({"key": "item:3", "kind": "item", "ref": "B3", "group": "later", "title": "Help text", "detail": "", "links": [{"kind": "pr", "label": "#214", "url": "https://github.com/o/r/pull/214"}], "tag": "bug", "tagLook": {"value": "bug", "label": "Bug", "icon": "bug", "color": "#a54646"}});
        item["at"] = json!("2026-11-06T00:00:00Z");
        let state = state_with(json!({"groups": [
            {"id": "later", "total": 1, "rows": [item]},
            {"id": "moving", "total": 1, "rows": [row("Ga", "moving")]},
        ], "tagOptions": [{"value": "bug", "label": "Bug", "icon": "bug", "color": "#a54646"}]}));
        let board = coordinator_board(&state, &context()).unwrap();
        let card = &board.groups[0].rows[0];
        let labels: Vec<&str> = card.menu.iter().map(|item| item.label.as_str()).collect();
        assert_eq!(
            labels,
            vec![
                "Open PR #214",
                "Copy reference",
                "Reference in chat",
                "Tag As",
                "Mark Done",
                "Remove from board"
            ]
        );
        assert_eq!(card.tags[0].kind, "userTag");
        assert_eq!(card.tags[0].color, "#a54646");
        assert_eq!(card.tag, "bug");
        assert_eq!(board.tag_options.len(), 1);
        let thread = &board.groups[1].rows[0];
        assert_eq!(thread.menu[0].label, "Open thread");
        assert_eq!(thread.done["op"], "done");
    }

    /// A drag onto a group moves the card; onto Done it is Mark done, onto Removed it is Remove; a
    /// thread's Done resolves it; a tag goes to gxserver.
    #[test]
    fn drags_done_and_tags_ask_gxserver() {
        let mut state = ChatState::default();
        state.identity.session_id = "Gcoord".to_string();
        let send = |state: &mut ChatState, params: Value| {
            let Some(crate::effect::Effect::SendRpc { method, params, .. }) =
                change(state, params.as_object().unwrap(), 1)
            else {
                return None;
            };
            Some((method.as_str().to_string(), *params))
        };
        let (_, moved) = send(
            &mut state,
            json!({"op": "move", "item": "B3", "group": "blocked"}),
        )
        .unwrap();
        assert_eq!(
            (moved["op"].as_str(), moved["group"].as_str()),
            (Some("move"), Some("blocked"))
        );
        let (_, done) = send(
            &mut state,
            json!({"op": "move", "item": "B3", "group": "done"}),
        )
        .unwrap();
        assert_eq!(done["op"], "done");
        let (_, dropped) = send(
            &mut state,
            json!({"op": "move", "item": "B3", "group": "removed"}),
        )
        .unwrap();
        assert_eq!(dropped["op"], "drop");
        let (method, resolved) = send(&mut state, json!({"op": "done", "threadServerId": "", "threadProjectId": "P", "threadSessionId": "Ga"})).unwrap();
        assert_eq!(method, "coordinatorBoard");
        assert_eq!(
            (
                resolved["resolve"].as_bool(),
                resolved["threadSessionId"].as_str()
            ),
            (Some(true), Some("Ga"))
        );
        let (_, tagged) = send(&mut state, json!({"op": "tag", "item": "B3", "tag": ""})).unwrap();
        assert_eq!(
            (tagged["op"].as_str(), tagged["tag"].as_str()),
            (Some("tag"), Some(""))
        );
        assert!(send(&mut state, json!({"op": "move", "item": "B3"})).is_none());
    }

    /// A chat that is no coordinator, or a gxserver that sends no board, has no board and no pill.
    #[test]
    fn no_board_no_pill() {
        let mut state = ChatState::default();
        assert!(coordinator_board(&state, &context()).is_none());
        *state.session.coordinator_threads = Some(json!({"threads": [], "total": 0}).into());
        assert!(coordinator_board(&state, &context()).is_none());
        assert!(pill(&Value::Null).is_none());
    }
    /// A card's `[title](board:B8)` is a `board` pill in the chat box and in a message, and a click
    /// on one opens the item's folded group (Done) in full with the board's focus on it, once per
    /// click; an item the board does not have is toasted.
    #[test]
    fn a_board_link_is_a_pill_that_shows_its_item() {
        assert_eq!(board_item("board:B8"), Some(8));
        assert_eq!(board_item(" board:b12 "), Some(12));
        assert_eq!(board_item("board:B"), None);
        assert_eq!(board_item("board:B0"), None);
        assert_eq!(board_item("board:8"), None);
        assert_eq!(board_item("board:B8x"), None);

        let reference =
            crate::transcript::markdown_links::markdown_link("board:B8", "Release 10.47.0")
                .unwrap();
        assert_eq!(reference["kind"], BOARD_REFERENCE_KIND);
        assert_eq!(reference["label"], "Release 10.47.0");
        assert_eq!(reference["title"], SHOW_ON_BOARD);

        let draft = "see [Release 10.47.0](board:B8) now";
        let pills = crate::composer::reference_pills::composer_references(draft);
        assert_eq!(pills.len(), 1);
        assert_eq!(
            pills[0].kind,
            crate::composer::reference_pills::ReferenceKind::Board
        );
        assert_eq!(pills[0].path, "board:B8");
        assert_eq!(pills[0].label, "Release 10.47.0");

        let mut done = row("Gdone", "done");
        done["key"] = json!("item:8");
        done["kind"] = json!("item");
        done["ref"] = json!("B8");
        let mut state = state_with(json!({"groups": [
            {"id": "done", "total": 1, "rows": [done]},
        ]}));
        assert!(!coordinator_board(&state, &context()).unwrap().groups[0].open);
        assert!(show_item(&mut state, 8).is_empty());
        let board = coordinator_board(&state, &context()).unwrap();
        assert!(board.groups[0].open);
        assert_eq!(board.focus, json!({"key": "item:8", "seq": 1}));
        // A second click scrolls again, and leaves the group open.
        show_item(&mut state, 8);
        let board = coordinator_board(&state, &context()).unwrap();
        assert!(board.groups[0].open);
        assert_eq!(board.focus["seq"], 2);

        let missing = show_item(&mut state, 99);
        assert!(
            matches!(&missing[..], [crate::effect::Effect::Toast { message, .. }] if message.contains("isn't on this board"))
        );
        assert_eq!(
            coordinator_board(&state, &context()).unwrap().focus["seq"],
            2
        );
    }

    /// 11 Nov 2026 01:00:00 UTC.
    const NOW: i64 = 1_794_358_800_000;

    /// `at_ms` as gxserver writes a time, for a day of November 2026.
    fn iso(at_ms: i64) -> String {
        // 1 Nov 2026 00:00:00 UTC.
        let since = at_ms - 1_793_491_200_000;
        assert!(
            (0..30 * 86_400_000).contains(&since),
            "a time in November 2026"
        );
        let seconds = since / 1000;
        format!(
            "2026-11-{:02}T{:02}:{:02}:{:02}.{:03}Z",
            seconds / 86_400 + 1,
            seconds % 86_400 / 3600,
            seconds % 3600 / 60,
            seconds % 60,
            since % 1000
        )
    }

    fn work_item(number: usize, aged_ms: i64, asks: Value) -> Value {
        let at = iso(NOW - aged_ms);
        json!({
            "key": format!("work:{number}"), "ref": format!("W{number}"), "kind": "item",
            "title": format!("Work item {number}"),
            "status": if asks.as_array().is_some_and(|asks| !asks.is_empty()) { "needs" } else { "moving" },
            "at": at, "now": "A thread is on it", "today": true, "asks": asks, "threads": [],
            "waits": [], "steps": [],
            "owner": { "kind": "coordinator", "label": "Coordinator" },
            "history": [{ "kind": "add", "at": at, "text": "added" }],
        })
    }

    fn work_state(items: Vec<Value>) -> ChatState {
        let mut state = ChatState::default();
        *state.session.coordinator_threads =
            Some(json!({"threads": [], "total": 0, "work": { "items": items }}).into());
        let message = |id: &str, role: &str, at: i64| -> crate::state::ChatRow {
            std::sync::Arc::new(
                serde_json::from_value(json!({
                    "id": id, "role": role, "timestamp": at, "source": "transcript",
                    "blocks": [{ "type": "text", "text": "words" }],
                }))
                .unwrap(),
            )
        };
        state.messages.composed = vec![
            message("u1", "user", NOW - 30 * 86_400_000),
            message("a1", "assistant", NOW - 30 * 86_400_000 + 1_000),
        ];
        state
    }

    fn at(now_ms: i64) -> ChatContext {
        ChatContext {
            now_ms: now_ms as f64,
            ..ChatContext::default()
        }
    }

    /// The kept Work panel is the same value until a label on it changes: hours and days old, its
    /// rows change by the hour, not with every minute of every row (CDXC:SessionChat 2026-11-11
    /// on `ages_change_at`).
    #[test]
    fn a_kept_work_panel_stands_until_a_label_on_it_changes() {
        let hour = 3_600_000;
        let state = work_state(vec![
            work_item(1, 3 * hour + 20 * 60_000, json!([])),
            work_item(2, 50 * hour, json!([])),
        ]);
        let turns = crate::extras::work_cards::turns_for_work(&state);
        let mut kept = None;
        let built = project_kept(&state, &at(NOW), &mut kept, &turns);
        assert!(built.is_object(), "a coordinator with work has a panel");
        // Thirty nine minutes on: the first row still reads 3h, the second 2d.
        for minutes in [1, 7, 39] {
            let later = project_kept(&state, &at(NOW + minutes * 60_000), &mut kept, &turns);
            assert!(
                std::sync::Arc::ptr_eq(&built.0, &later.0),
                "kept {minutes} minutes on"
            );
        }
        // At 4h the first row's age changes, and the panel is built again.
        let changed = project_kept(&state, &at(NOW + 40 * 60_000), &mut kept, &turns);
        assert!(!std::sync::Arc::ptr_eq(&built.0, &changed.0));
        assert_ne!(*built.0, *changed.0, "the age on it moved");

        // A row younger than an hour changes with its minute, and only then.
        let state = work_state(vec![work_item(1, 5 * 60_000 + 10_000, json!([]))]);
        let mut kept = None;
        let built = project_kept(&state, &at(NOW), &mut kept, &turns);
        let same = project_kept(&state, &at(NOW + 49_000), &mut kept, &turns);
        assert!(std::sync::Arc::ptr_eq(&built.0, &same.0));
        let next = project_kept(&state, &at(NOW + 50_000), &mut kept, &turns);
        assert!(!std::sync::Arc::ptr_eq(&built.0, &next.0));
    }

    /// A snooze ending brings its ask back under Needs you when it ends, however old its rows.
    #[test]
    fn a_kept_work_panel_ends_with_a_snooze() {
        let until = iso(NOW + 90_000);
        let asked = iso(NOW - 50 * 3_600_000);
        let state = work_state(vec![work_item(
            1,
            50 * 3_600_000,
            json!([{ "tag": "Q1", "open": true, "askedAt": asked, "title": "Which one?",
                     "text": "Which one?", "snoozedUntil": until }]),
        )]);
        let turns = crate::extras::work_cards::turns_for_work(&state);
        assert_eq!(ages_change_at(&state, NOW), Some(NOW + 90_000));
        let mut kept = None;
        let snoozed = project_kept(&state, &at(NOW), &mut kept, &turns);
        let still = project_kept(&state, &at(NOW + 89_999), &mut kept, &turns);
        assert!(std::sync::Arc::ptr_eq(&snoozed.0, &still.0));
        let back = project_kept(&state, &at(NOW + 90_000), &mut kept, &turns);
        assert_ne!(*snoozed.0, *back.0, "the ask is back under Needs you");
    }

    /// Every work row's actions are the ones it had when each row walked the chat itself.
    #[test]
    fn one_walk_of_the_chat_serves_every_work_row() {
        let asked = iso(NOW - 60_000);
        let state = work_state(vec![
            work_item(1, 60_000, json!([])),
            work_item(
                2,
                60_000,
                json!([{ "tag": "Q2", "open": true, "askedAt": asked, "title": "Which one?",
                         "text": "Which one?" }]),
            ),
            work_item(3, 120_000, json!([])),
        ]);
        let board = coordinator_board(&state, &at(NOW)).unwrap();
        let built = crate::extras::work_panel::work_board_at(
            &state.session.coordinator_threads.as_ref().unwrap()["work"],
            NOW,
        );
        let mut rows = 0;
        for group in built["groups"].as_array().unwrap() {
            for row in group["rows"].as_array().into_iter().flatten() {
                let own = crate::extras::work_cards::panel_actions(&state, &at(NOW), row);
                let drawn = board
                    .groups
                    .iter()
                    .flat_map(|group| group.rows.iter())
                    .find(|drawn| drawn.key == row["key"].as_str().unwrap_or_default())
                    .expect("the row is on the panel");
                assert_eq!(drawn.actions, own, "{}", row["key"]);
                assert_eq!(
                    drawn.actions["showInChat"]["messageId"], "a1",
                    "it points at the reply of its turn"
                );
                rows += 1;
            }
        }
        assert_eq!(rows, 3, "two items, and the third as its ask");
    }
}
