use super::*;

/// The dock above a coordinator's chat box: `{cards, line}`. `cards` is every open ask, newest
/// first, as its full card with its buttons; `line` is the one status line under them
/// (`{parts: [{text, tone, group}]}`, "1 needs you · 5 in progress · 1 waiting"), counted from the
/// Work panel's own groups (`work_panel::work_board`), so the line and the panel never disagree.
/// `null` when the chat is not a coordinator's or it has no work.
///
/// CDXC:Coordinators 2026-11-10 DECISION:
/// User (placement page, "C. Asks docked, the rest one line", with "Asks, blocked, done card,
/// should be shown there. also please let's show those inline htmls from the agent replies there
/// docked above while not answered. also for any ask i should be able to click 'Snooze' and snooze
/// it for 1h 6h 24h or cancel it"): what needs him docks above the chat box as its full card, and
/// everything else is one status line under it that opens the Work panel. An open ask is drawn
/// only there, never also under its reply; it leaves the dock once settled.
pub fn dock(state: &ChatState, context: &ChatContext) -> Value {
    dock_with(state, context, &turns_for_work(state))
}

/// The dock's overflow line for the rows past its limit, described by what they are: "3 more
/// done", "1 more needs you", "2 more need you \u{b7} 1 more done".
///
/// CDXC:Coordinators 2026-11-21 DECISION:
/// User, of a dock showing four Done rows then "3 more need you" that opened to three more Done
/// rows: "says 3 more needs me but they're all done not needs you wtf?". The line counts each kind
/// among the hidden rows and never says "need you" of a row that does not (`needs` is false for
/// finished work). The phone's copy is `dockMoreLabel` in WorkCards.tsx.
pub fn dock_more_label<'a>(hidden_rows: impl IntoIterator<Item = &'a Value>) -> String {
    let (mut needs, mut blocked, mut done) = (0, 0, 0);
    for row in hidden_rows {
        if row["needs"] == true {
            needs += 1;
        } else if text(row, "kind") == "blocked" {
            blocked += 1;
        } else {
            done += 1;
        }
    }
    let mut parts: Vec<String> = Vec::new();
    if needs > 0 {
        parts.push(crate::extras::work_panel::asks_more_label(needs));
    }
    if blocked > 0 {
        parts.push(format!("{blocked} more blocked"));
    }
    if done > 0 {
        parts.push(format!("{done} more done"));
    }
    parts.join(" \u{b7} ")
}

/// [`dock`], over turns the caller already read (`turns_for_work`).
pub fn dock_with(state: &ChatState, context: &ChatContext, turns: &[Turn]) -> Value {
    let now_ms = context.now_millis();
    // (sinks, at, row): a row that needs him is newest first, but one older than a day sinks below
    // the newer ones, so long-lived tasks do not squat in the first rows (they stay reachable under
    // the "N more" line and in the Work panel).
    let q_rows = question_rows(state, context, now_ms);
    // Q4683 A + CDXC:Coordinators 2026-12-15 DECISION (G6vgz.Q1609): collect tags of open
    // multi-question Live pages, and page ids of ALL open question Live pages (1+ questions,
    // `seenOnly != true`), so standalone asks or to-dos pointing at an open question Live page do
    // not spawn duplicate Ping rows outside it.
    let mut multi_page_tags: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut open_question_page_ids: std::collections::BTreeSet<String> =
        std::collections::BTreeSet::new();
    for (_, row) in &q_rows {
        if row["page"] == true && row["seenOnly"] != true {
            let tags: Vec<&str> = row["tags"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if tags.len() >= 2 {
                for tag in tags {
                    multi_page_tags.insert(tag.to_ascii_uppercase());
                }
            }
            let pid = text(row, "pageId").to_ascii_lowercase();
            if !pid.is_empty() {
                open_question_page_ids.insert(pid);
            }
        }
    }
    let mut needs: Vec<(bool, i64, Value)> = q_rows
        .into_iter()
        .map(|(at, row)| (now_ms - at > DAY_MS, at, row))
        .collect();
    // (when it comes back, row): the snoozed asks, to-dos, forms and pages, folded under the
    // dock's Snoozed row (`snoozed`).
    let mut snoozed_rows: Vec<(i64, Value)> = snoozed_question_rows(state, now_ms);
    let mut answered_rows: Vec<(i64, Value)> = Vec::new();
    let kept_ms = crate::extras::inbox_search::kept_ms(state);
    // The session's to-dos (`ghostex needs-you add`), in any agent chat. A chat with no work items
    // has read no turns for its Show in chat, so it reads them here, only while a to-do exists.
    let own_turns;
    let todo_turns = if turns.is_empty() && super::needs_you::has_items(state) {
        own_turns = self::turns(state);
        &own_turns
    } else {
        turns
    };
    if super::needs_you::has_items(state) {
        let (live_todos, snoozed_todos) = super::needs_you::rows_split(
            state,
            context,
            todo_turns,
            now_ms,
            show_in_chat,
            reply_name,
        );
        needs.extend(
            live_todos
                .into_iter()
                .filter(|(_, row)| {
                    open_question_page_ids.is_empty()
                        || !text_references_any_page(
                            &format!("{}\n{}", text(row, "title"), text(row, "body")),
                            &open_question_page_ids,
                        )
                })
                .map(|(at, row)| (now_ms - at > DAY_MS, at, row)),
        );
        snoozed_rows.extend(snoozed_todos);
        answered_rows.extend(super::needs_you::answered_rows(
            state,
            todo_turns,
            now_ms,
            kept_ms,
            show_in_chat,
        ));
    }
    let work = crate::extras::work_source::work_of(state);
    let items: Vec<&Value> = work
        .and_then(|work| work["items"].as_array())
        .into_iter()
        .flatten()
        // Lines of work and threads on no item, as the Work panel lists them.
        .filter(|item| text(item, "status") != "dropped")
        .collect();
    // What is older than Recent's day is only for the open search (`inbox_search`).
    let (mut answered_rows, mut older_rows) =
        crate::extras::inbox_search::split_older(answered_rows, now_ms);
    let mut later: Vec<(i64, Value)> = Vec::new();
    for item in &items {
        for ask in item["asks"].as_array().into_iter().flatten() {
            if ask["open"] != true {
                // Q4684 A: recently answered asks populate the "Handled" drawer.
                if ask["withdrawn"] != true {
                    if let Some(at) = at_ms(text(ask, "settledAt")) {
                        if now_ms - at <= kept_ms {
                            let mut row = answered_ask_row(item, ask, at, now_ms);
                            row["showInChat"] = show_in_chat(turns, at, text(&row, "key"));
                            if now_ms - at > super::recent_answers::RECENT_KEPT_MS {
                                older_rows.push((at, row));
                            } else {
                                answered_rows.push((at, row));
                            }
                        }
                    }
                }
                continue;
            }
            // Q4683 A + G6vgz.Q1609: suppress item asks owned by or linking an open question Live
            // page (whether it asks one question or several).
            let ask_tag = text(ask, "tag");
            if !ask_tag.is_empty() && multi_page_tags.contains(&ask_tag.to_ascii_uppercase()) {
                continue;
            }
            if !open_question_page_ids.is_empty()
                && ask_references_any_page(ask, &open_question_page_ids)
            {
                continue;
            }
            let key = format!("work-ask:{}:{ask_tag}", text(item, "ref"));
            let ask_version = text(ask, "askedAt");
            // Answered here: it leaves at once, as a to-do does (CDXC:SessionChat 2026-12-07 in
            // `needs_you::rows_split`). Bound to `askedAt` so a new ask version shows at once.
            if state
                .extras
                .panels
                .board_answer_for(&key, ask_version)
                .is_some()
            {
                continue;
            }
            // A snoozed ask waits out of the live rows until its end, under Snoozed.
            let is_snoozed = snoozed(ask, &key, state, now_ms);
            let at = at_ms(ask_version).unwrap_or(now_ms);
            let card = ask_card(
                item,
                ask,
                state.extras.panels.board_answer_for(&key, ask_version),
                at,
                now_ms,
                context,
            );
            let asked_in = item["history"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|event| {
                    text(event, "kind") == "ask"
                        && text(event, "text").split(':').next() == Some(ask_tag)
                })
                .filter_map(|event| at_ms(text(event, "at")))
                .next_back()
                .unwrap_or(at);
            let (has_details, preview) = details_fields(text(ask, "detail"));
            let can_run = super::needs_you_command::can_run_command(text(ask, "command"));
            let (mention, reference) = if ask_tag.is_empty() {
                let m = mention_of(item);
                (m.clone(), m)
            } else {
                question_links(state, text(ask, "text"), &[ask_tag.to_string()])
            };
            let mut row = json!({
                "key": key,
                "kind": "ask",
                "tag": ask_tag,
                "status": card["status"],
                "title": card["title"],
                // Its title's links (`#562`, a Markdown link) as runs the renderers draw, or null.
                "titleRuns": crate::questions::form_links::word_runs(text(ask, "text")),
                "body": card["body"],
                // An ask with a longer explanation (`item ask --detail`) shows Details on its row
                // and its answers only in the panel that opens under the detail; one without keeps
                // its answers on the row (`details_fields`).
                "details": has_details,
                "preview": preview,
                "hasDetail": has_detail(text(ask, "detail")),
                "age": card["age"],
                // The line under it names only its own item (`chips`); whether it holds that item
                // up is the row's mark. Other items that wait on its answer follow (`waitedBy`).
                //
                // CDXC:Coordinators 2026-11-10 DECISION:
                // User, picking on the dock item line page (footer-page.html) after a line read
                // "<item> · <item> waits on this": "C. Only the name", other items that wait "B.
                // Name it when it is one, count when it is more", and "A. One line: the name is
                // cut" when it does not fit.
                "detail": [],
                "waitedBy": waited_by(&items, item, ask_tag),
                "itemPills": item_pills(&items, item, ask_tag),
                "buttons": card["buttons"],
                // Its answers are ticked in one Choices menu and sent together (`ask_buttons`).
                "multiple": ask["multiple"] == true,
                "busy": card["busy"],
                // A command to run, from `ghostex needs-you add --command` or
                // `ghostex coordinator item ask --command`: rendered as the command strip with
                // Copy and "Run it" when allowlisted (`extras::needs_you_command`).
                "command": text(ask, "command"),
                "runCommand": if can_run {
                    super::needs_you_command::run_action(&key, text(item, "ref"), ask_tag)
                } else {
                    Value::Null
                },
                "runLabel": super::needs_you_command::run_label(text(ask, "command")),
                "stopCommand": if can_run {
                    super::needs_you_command::stop_action(&key, text(item, "ref"), ask_tag)
                } else {
                    Value::Null
                },
                "commandRun": super::needs_you_command::current_run(state, &key),
                // The words sent from here as its Reply, which its Reply button shows until gxserver
                // settles it (an answer picked from its buttons is marked on that button instead).
                "replied": replied_words(ask, state.extras.panels.board_answer_for(&key, ask_version)),
                "reply": { "item": text(item, "ref"), "key": key, "tag": ask_tag, "name": reply_name(text(ask, "text")), "title": reply_title(text(ask, "text")) },
                // Its question, by its words (`item_references.rs`); its item when it has no tag.
                "mention": mention,
                "reference": reference,
                "dismiss": card["cancel"],
                "markAnswered": card["markAnswered"],
                "snooze": card["snooze"],
                "chips": card["chips"],
                "needs": true,
                // Its work stops until it is answered (`item ask --holds`): Urgent in the Inbox of
                // every project (`inbox_catch_up/items.rs`).
                "holds": ask["holds"] == true,
            });
            super::connect_card::place(
                state,
                &super::connect_card::ConnectRow {
                    key: &key,
                    item: text(item, "ref"),
                    ask: ask_tag,
                    title: text(ask, "text"),
                    detail: text(ask, "detail"),
                    command: text(ask, "command"),
                },
                &mut row,
            );
            row["showInChat"] = show_in_chat(&turns, asked_in, &key);
            row["asker"] = ask["fromThread"].clone();
            row["askedAt"] = json!(at);
            // If an ask (e.g. from an older server) links a Live page that is not already open in
            // Pings, expose the floating card's native "Open Live page" button in its footer
            // (CDXC:Coordinators 2026-12-15 DECISION on G6vgz.Q1609).
            if let Some(url) = first_live_page_url(text(ask, "detail"))
                .or_else(|| first_live_page_url(text(ask, "text")))
            {
                row["statusAction"] = super::inbox_statuses::status_action("Open Live page", &url);
            }
            // Only a reminder (re-filed by Ghostex, or back from a snooze): a clock (`reminder_of`).
            if reminder_of(ask, &key, state, now_ms) {
                row["reminder"] = json!(true);
            }
            if is_snoozed {
                let back = snooze_end(ask, &key, state);
                row["snooze"] = Value::Null;
                // When it is back, in the age's place.
                row["age"] = json!(back_in(back, now_ms));
                row["unsnooze"] = json!({
                    "type": "unsnoozeWorkAsk",
                    "key": key,
                    "item": text(item, "ref"),
                    "ask": ask_tag,
                });
                snoozed_rows.push((back, row));
                continue;
            }
            needs.push((now_ms - at > DAY_MS, at, row));
        }
    }
    // Q4684 A: recently answered transcript forms, pages and one-click questions for the "Handled" drawer.
    // Status (`seen_only`) pages are emitted once by `inbox_statuses::read_rows` (W172) so they
    // never duplicate under both `answered:questions:<id>` and `answered:status:<id>`.
    for asker in state.transcript_view.askers.iter() {
        if !asker.answered || asker.obsolete || asker.seen_only {
            continue;
        }
        let Some(at) =
            crate::questions::later::page_settled_at(state, &asker.id, now_ms).or(asker.at)
        else {
            continue;
        };
        if now_ms - at > super::recent_answers::RECENT_KEPT_MS {
            continue;
        }
        let title = if asker.title.is_empty() {
            "Questions"
        } else {
            asker.title.as_str()
        };
        let key = format!("answered:questions:{}", asker.id);
        let show = if asker.message_id.is_empty() {
            Value::Null
        } else {
            json!({ "type": "showInChat", "messageId": asker.message_id, "target": asker.id })
        };
        // The icon its open row had: a page, a form, or a one-click question (`row_mark`).
        let page = matches!(
            asker.kind,
            crate::transcript::open_questions::AskerKind::Page
        );
        let ask_kind = if page {
            "page"
        } else if !asker.message_id.is_empty()
            && one_click(state, &asker.message_id, &asker.id).is_some()
        {
            "question"
        } else {
            "form"
        };
        answered_rows.push((
            at,
            json!({
                "key": key,
                "kind": "answered",
                "askKind": ask_kind,
                "title": title,
                "outcome": "",
                "age": crate::transcript::message_time::age_label(now_ms, at),
                "at": at,
                // Its read-only view is itself: a page opens locked with the reader's picks and
                // notes (server/src/visual_pages/serve.rs), a form in the Resources modal, read
                // only once answered (questions/resource_modal.rs).
                "open": open_resource(state, asker),
                "showInChat": show,
            }),
        ));
    }
    // CDXC:Coordinators 2026-12-09 DECISION: User (Q1034 "Make Dismiss undoable"): a form or
    // question page the reader dismissed waits in Recent like a dismissed to-do, with Mark as
    // unread (`markInboxUnread {pageId}`, questions/later.rs `mark_unread`), which brings it back
    // to the Inbox and tells the agent it is open again when it was already told of the Dismiss.
    let removed = crate::questions::later::removed_ids(state);
    for asker in state.transcript_view.askers.iter() {
        if asker.answered || asker.obsolete || asker.seen_only || !removed.contains(&asker.id) {
            continue;
        }
        let Some(at) =
            crate::questions::later::page_settled_at(state, &asker.id, now_ms).or(asker.at)
        else {
            continue;
        };
        if now_ms - at > super::recent_answers::RECENT_KEPT_MS {
            continue;
        }
        let page = matches!(
            asker.kind,
            crate::transcript::open_questions::AskerKind::Page
        );
        let key = format!("dismissed:questions:{}", asker.id);
        let show = if asker.message_id.is_empty() {
            Value::Null
        } else {
            json!({ "type": "showInChat", "messageId": asker.message_id, "target": asker.id })
        };
        answered_rows.push((
            at,
            json!({
                "key": key,
                "kind": "answered",
                "askKind": if page { "page" } else { "form" },
                "title": if asker.title.is_empty() { "Questions" } else { asker.title.as_str() },
                // One gxserver moved here because its question is over says why.
                "outcome": crate::questions::open_questions::over_because(state, &asker.id)
                    .unwrap_or_else(|| "Discarded".to_string()),
                "age": crate::transcript::message_time::age_label(now_ms, at),
                "at": at,
                "open": open_resource(state, asker),
                "showInChat": show,
                "markUnread": { "type": "markInboxUnread", "pageId": asker.id },
            }),
        ));
    }
    // Every Needs you line of work with no open question, with its Done and Reply.
    for item in &items {
        let Some(key) = done_answer_key(item) else {
            continue;
        };
        if item_covered_by_open_live_page(state, item) {
            continue;
        }
        // Done pressed here: it leaves at once, as an answered ask does (CDXC:SessionChat
        // 2026-12-07 in `needs_you::rows_split`); a refused Done takes the pick back and it returns.
        if state.extras.panels.board_answer_for(&key, "").is_some() {
            continue;
        }
        let at = at_ms(text(item, "at")).unwrap_or(now_ms);
        let card = dock_item_card(item, now_ms, None);
        let changed_at = item["history"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|event| at_ms(text(event, "at")))
            .max()
            .unwrap_or(at);
        let mut row = json!({
            "key": key,
            "kind": "item",
            "status": "needs",
            "title": card["title"],
            "age": card["age"],
            "detail": [card["line"].as_str().unwrap_or_default()],
            "buttons": [done_button(item, &key)],
            "busy": false,
            "reply": { "item": text(item, "ref"), "key": key, "tag": "", "name": reply_name(text(item, "title")), "title": reply_title(text(item, "title")) },
            "mention": mention_of(item),
            "reference": mention_of(item),
            "chips": card["chips"],
            "needs": true,
        });
        row["showInChat"] = show_in_chat(&turns, changed_at, &key);
        needs.push((now_ms - at > DAY_MS, at, row));
    }
    // Every thread that genuinely needs the user (permission approval, folder trust, sign-in, a
    // usage limit whose card asks what to do): derived from the thread's actual wait reason with a
    // direct Open action, never item.now or Done (Q4477).
    for wait in thread_waits(state, &items) {
        let at = wait.asked_at(now_ms);
        needs.push((
            now_ms - at > DAY_MS,
            at,
            thread_wait_dock_row(&wait, turns, now_ms),
        ));
    }
    // Then every blocked line of work no holding ask already stands for (none from a server since
    // 2026-11-20, which derives Blocked only from a holding ask; an older server's stuck thread),
    // and what the newest turn finished: a finished row leaves after the next turn, or with its x.
    for item in items
        .iter()
        .filter(|item| text(item, "status") == "blocked")
    {
        if item["asks"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|ask| ask["open"] == true && ask["holds"] == true)
        {
            continue;
        }
        let at = at_ms(text(item, "at")).unwrap_or(0);
        later.push((at, work_row(item, &turns, now_ms, None)));
    }
    // What was dismissed here waits in Recent with Mark as unread, as every dismissed ping does.
    let dismissed_cards = super::relayed_approvals::relayed_cards(state)
        .into_iter()
        .filter(|card| text(card, "status") == "dismissed")
        .map(|card| {
            (
                at_ms(text(&card, "dismissedAt")).unwrap_or(now_ms),
                text(&card, "key").to_string(),
                crate::extras::notice_rows::title_of(&card),
                super::relayed_approvals::thread_of(&card),
            )
        })
        .chain(
            crate::extras::secret_requests::dismissed_rows(state, now_ms)
                .into_iter()
                .map(|(at, key, title)| (at, key, title, Value::Null)),
        );
    for (at, card_key, title, asker) in dismissed_cards {
        let key = format!("dismissed:card:{card_key}");
        let mut row = json!({
            "key": key,
            "kind": "answered",
            // No green shield: that one says it was allowed.
            "askKind": "",
            "title": title,
            "outcome": "Discarded",
            "age": crate::transcript::message_time::age_label(now_ms, at),
            "at": at,
            "readOnly": super::recent_answers::read_only(&[], "", ""),
            "markUnread": super::relayed_approvals::dismiss_command(&card_key, false),
            "asker": asker,
        });
        row["showInChat"] = show_in_chat(turns, at, &key);
        answered_rows.push((at, row));
    }
    // Recently settled relayed approvals keep shield-check / shield-x in the Recent drawer.
    for card in &super::relayed_approvals::relayed_cards(state) {
        let card_key = text(card, "key");
        if card_key.is_empty() {
            continue;
        }
        let status = text(card, "status");
        if !matches!(status, "answeredHere" | "answeredInThread") {
            continue;
        }
        let Some(at) = at_ms(text(card, "settledAt")) else {
            continue;
        };
        if now_ms - at > super::recent_answers::RECENT_KEPT_MS {
            continue;
        }
        let key = format!("answered:approval:{card_key}");
        let answer = text(card, "answer").trim();
        let denied = crate::extras::relayed_approvals::tone_of(answer, false) == "deny";
        let (header, title, source, code, _, _) = crate::extras::relayed_approvals::body(card);
        // Its read-only view: what was asked (who asked, where) and the command, as plain
        // text, never Markdown (a command's own backticks would close a code block).
        let asked = [header.trim(), source.trim()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        let first_code = code
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or_default();
        let title = match (title.trim(), first_code) {
            // The words its open row had.
            _ if text(card, "kind") == "account" => crate::extras::notice_rows::title_of(card),
            ("", "") => "Approval".to_string(),
            ("", code) => code.to_string(),
            (title, "") => title.to_string(),
            (title, code) => format!("{title} \u{b7} {code}"),
        };
        let outcome = super::recent_answers::outcome(answer);
        let mut row = json!({
            "key": key,
            "kind": "answered",
            "askKind": "approval",
            "status": if denied { "denied" } else { "approved" },
            "title": title,
            "outcome": outcome,
            "age": crate::transcript::message_time::age_label(now_ms, at),
            "at": at,
            "readOnly": {
                "choices": [],
                "said": "",
                "answer": answer,
                "asked": asked,
                "command": code.trim(),
            },
            "asker": super::relayed_approvals::thread_of(card),
            "askedAt": at_ms(text(card, "askedAt")),
        });
        row["showInChat"] = show_in_chat(turns, at, &key);
        answered_rows.push((at, row));
    }
    // Finished items from the newest turn join recently handled asks/approvals/to-dos inside the
    // collapsed Recent drawer at the bottom of the Inbox (below Snoozed), newest first, with
    // "Archive all" inside.
    //
    // CDXC:Coordinators 2026-11-24 DECISION:
    // User: combine the Handled and Done drawers into one collapsed "Recent" drawer (green
    // circle-check header icon, dropped 2026-12-13: CDXC:Coordinators on native_chat dock_group_label;
    // ordered after Snoozed), sorted newest first, keeping each row's
    // distinct icon and right-side content, with "Archive all" archiving everything in Recent.
    let newest_turn = turns.len().checked_sub(1);
    let mut done_entries: Vec<(i64, Value)> = Vec::new();
    for item in items
        .iter()
        .filter(|item| text(item, "status") == "finished")
    {
        let Some(done_at) = item["history"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|event| text(event, "kind") == "done")
            .filter_map(|event| at_ms(text(event, "at")))
            .max()
        else {
            continue;
        };
        let turn = turn_of(&turns, done_at);
        let newest = turn == newest_turn;
        if turn.is_none() || (!newest && !state.extras.panels.inbox_search) {
            continue;
        }
        let key = format!(
            "work-dock:{}:{}:done",
            text(item, "ref"),
            turns[turn.unwrap_or(0)].id
        );
        let mut row = work_row(item, &turns, now_ms, Some(key));
        row["item"] = item["ref"].clone();
        row["at"] = json!(done_at);
        row["asker"] = item["threads"][0].clone();
        if newest {
            done_entries.push((done_at, row));
        } else {
            older_rows.push((done_at, row));
        }
    }
    // What Dismiss all just took away, while it can be undone (`inbox_dismiss_all`).
    needs.retain(|(_, at, row)| !crate::extras::inbox_dismiss_all::holds(state, row, *at));
    // Q4682 C: group duplicate rows sharing a Q-tag or pageId under one expandable row.
    let needs = group_duplicate_rows(needs);
    // The pages that ask nothing leave the asks for their own Statuses section, and an opened one
    // goes to Recent (`inbox_statuses`, which holds the user's decision).
    let (mut needs, statuses, opened_statuses) =
        super::inbox_statuses::split(state, context, needs);
    let read_statuses = super::inbox_statuses::read_rows(state, context, &opened_statuses);
    let (opened_statuses, older_statuses) =
        crate::extras::inbox_search::split_older(opened_statuses, now_ms);
    older_rows.extend(older_statuses);
    answered_rows.extend(opened_statuses);
    answered_rows.extend(read_statuses);
    // One older than a day sinks under the others, unless it is back as a reminder.
    for (old, _, row) in &mut needs {
        *old &= row["reminder"] != true;
    }
    // A thread's approval leads the pings, whatever its age (`notice_rows`).
    needs.sort_by(|left, right| {
        let after = |row: &Value| !crate::extras::notice_rows::is_thread_card(row);
        after(&left.2)
            .cmp(&after(&right.2))
            .then(left.0.cmp(&right.0))
            .then(right.1.cmp(&left.1))
    });
    later.sort_by(|left, right| right.0.cmp(&left.0));
    done_entries.sort_by(|left, right| right.0.cmp(&left.0));
    // What only the user may allow leads (`owner_asks::dock_rows`), then secret requests
    // (`secret_requests::dock_rows`), then the approval the agent waits on and the one just
    // answered (`dock_approvals`).
    let rows: Vec<Value> = crate::extras::owner_asks::dock_rows(state)
        .into_iter()
        .chain(crate::extras::secret_requests::dock_rows(state))
        .map(|(at, mut row)| {
            row["age"] = json!(crate::transcript::message_time::age_label(now_ms, at));
            since(row, at, now_ms)
        })
        .chain(crate::extras::dock_approvals::rows(state))
        .chain(needs.into_iter().map(|(_, at, row)| since(row, at, now_ms)))
        .chain(later.into_iter().map(|(at, row)| since(row, at, now_ms)))
        .collect();
    // Rows with no Snooze of their own that Catch up put off (`row_snooze`).
    let mut rows = crate::extras::row_snooze::split(state, rows, &mut snoozed_rows, now_ms);
    let mut statuses: Vec<Value> = crate::extras::row_snooze::split(
        state,
        statuses.into_iter().map(|(_, row)| row).collect(),
        &mut snoozed_rows,
        now_ms,
    );
    for row in &mut statuses {
        row["snooze"] = crate::extras::row_snooze::choices(row);
        if row["suggestion"].is_object() {
            row["suggestion"]["later"] = crate::extras::row_snooze::later(row);
        }
    }
    // Autopilot's line on the approval it is looking at (`autopilot_card::line`).
    if let Some(line) = crate::extras::autopilot_card::line(state, context) {
        for row in rows.iter_mut().filter(|row| row["kind"] == "approval") {
            row["autopilot"] = line.clone();
        }
    }
    // Q4684 A: mark unread vs opened rows consistently for every renderer.
    for row in &mut rows {
        let unread = row["needs"] == true && row["opened"] != true && row["settled"] != true;
        row["unread"] = json!(unread);
    }
    crate::extras::notice_rows::mark(state, &mut rows);
    // What was answered, snoozed or dismissed and still waits behind its Undo is gone already, and
    // every answer says which row it was given on (`inbox_undo`).
    if context.undo_ms.is_some() {
        use crate::extras::{inbox_catch_up as run, inbox_undo};
        rows.retain(|row| !run::held::hides(state, text(row, "key")));
        statuses.retain(|row| !run::held::hides(state, run::status_id(row)));
        for row in &mut rows {
            let key = text(row, "key").to_string();
            inbox_undo::mark(row, &key);
            let given = run::held::picks_given_back(state, &key);
            if !given.is_empty() {
                row["ticked"] = json!(given);
            }
        }
        for row in &mut statuses {
            let key = run::status_id(row).to_string();
            inbox_undo::mark(row, &key);
        }
    }
    crate::questions::box_answers::mark_rows(state, &mut rows);
    // Pings marked read keep their row and lose only their unread look (`inbox_pings`).
    super::inbox_pings::mark_read(state, &mut rows);
    // Soonest back first.
    snoozed_rows.sort_by_key(|(back, _)| *back);
    let mut snoozed_rows: Vec<Value> = snoozed_rows.into_iter().map(|(_, row)| row).collect();
    // User-withdrawn Live pages ("Withdraw page"): show in Recent as "Withdrawn · <title>" with
    // an inline Undo button during the 10-second Undo window.
    let mut withdrawn_recent_seen = std::collections::BTreeSet::new();
    let mut newest_withdraw_toast: Option<(u64, i64, String)> = None;
    let mut note_withdraw_toast = |toast_id: u64, until_ms: i64, page_id: &str| {
        if until_ms > now_ms {
            let replace = newest_withdraw_toast
                .as_ref()
                .is_none_or(|(_, prev_until, _)| until_ms > *prev_until);
            if replace {
                newest_withdraw_toast = Some((toast_id, until_ms, page_id.to_string()));
            }
        }
    };
    for (lower, pending) in &state.extras.panels.pending_page_withdrawals {
        if now_ms - pending.at_ms > super::recent_answers::RECENT_KEPT_MS {
            continue;
        }
        withdrawn_recent_seen.insert(lower.clone());
        note_withdraw_toast(pending.toast_id, pending.undo_until_ms, &pending.id);
        let mut row = json!({
            "key": format!("withdrawn-page:{}", pending.id),
            "kind": "withdrawnPage",
            "pageId": pending.id,
            "title": format!("Withdrawn \u{b7} {}", pending.title),
            "age": crate::transcript::message_time::age_label(now_ms, pending.at_ms),
            "at": pending.at_ms,
        });
        if pending.undo_until_ms > now_ms {
            row["undo"] = json!({ "type": "undoWithdrawPage", "id": pending.id });
            row["undoLabel"] = json!("Undo");
            row["undoUntilMs"] = json!(pending.undo_until_ms);
        }
        answered_rows.push((pending.at_ms, row));
    }
    let idx_view = state.session.resource_index.view();
    let idx_records = idx_view.records();
    for &idx in idx_view.withdrawn_by_user_indices() {
        let rec = &idx_records[idx];
        let lower = rec.id.to_ascii_lowercase();
        if !withdrawn_recent_seen.insert(lower) {
            continue;
        }
        let at = rec.settled_at_ms.or(rec.at_ms).unwrap_or(now_ms);
        if now_ms - at > super::recent_answers::RECENT_KEPT_MS {
            continue;
        }
        let undo_until = rec.withdraw_undo_until_ms.filter(|&u| u > now_ms);
        if let Some(until) = undo_until {
            // Deterministic toast id derived from page id + expiry so withdrawing from the Live
            // page window also raises the 10-second Undo toast once in the chat window.
            let tid = rec.id.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
            }) ^ (until as u64);
            note_withdraw_toast(tid, until, &rec.id);
        }
        let mut row = json!({
            "key": format!("withdrawn-page:{}", rec.id),
            "kind": "withdrawnPage",
            "pageId": rec.id,
            "title": format!("Withdrawn \u{b7} {}", rec.title),
            "age": crate::transcript::message_time::age_label(now_ms, at),
            "at": at,
        });
        if let Some(until) = undo_until {
            row["undo"] = json!({ "type": "undoWithdrawPage", "id": rec.id });
            row["undoLabel"] = json!("Undo");
            row["undoUntilMs"] = json!(until);
        }
        answered_rows.push((at, row));
    }
    // Newest answered first, deduplicated: the last 24 hours (`recent_answers`).
    answered_rows.sort_by(|left, right| right.0.cmp(&left.0));
    let mut seen_answered = std::collections::BTreeSet::new();
    // Past the most Recent holds, for the open search only.
    let searching = state.extras.panels.inbox_search;
    let answered_most = if searching {
        usize::MAX
    } else {
        super::recent_answers::RECENT_MAX
    };
    let answered_entries: Vec<(i64, Value)> = answered_rows
        .into_iter()
        .filter(|(_, row)| seen_answered.insert(text(row, "key").to_string()))
        .take(answered_most)
        .collect();
    // Combined Recent drawer: finished work items + recently handled asks/approvals/to-dos, newest first.
    let mut recent_entries: Vec<(i64, Value)> = done_entries
        .iter()
        .cloned()
        .chain(answered_entries)
        .collect();
    recent_entries.sort_by(|left, right| right.0.cmp(&left.0));
    if searching && recent_entries.len() > super::recent_answers::RECENT_MAX {
        older_rows.extend(recent_entries.split_off(super::recent_answers::RECENT_MAX));
    }
    let mut recent_rows: Vec<Value> =
        super::recent_answers::trim(recent_entries.into_iter().map(|(_, row)| row).collect());
    let starred = crate::questions::later::starred_page_ids(state);
    crate::extras::recent_menu::add(state, &mut recent_rows);
    let mut older_rows: Vec<Value> = older_rows.into_iter().map(|(_, row)| row).collect();
    if !older_rows.is_empty() {
        crate::extras::recent_menu::add(state, &mut older_rows);
    }
    for rows in [&mut rows, &mut statuses, &mut snoozed_rows] {
        crate::extras::inbox_sender::add(state, rows);
    }
    // An ask with a choice that merges says so to every client (`row_asks`).
    for row in &mut rows {
        if crate::extras::row_asks::asks(row) == Some(crate::extras::row_asks::Asks::Merge) {
            row["asksMerge"] = json!(true);
        }
    }
    for rows in [
        &mut rows,
        &mut statuses,
        &mut snoozed_rows,
        &mut recent_rows,
        &mut older_rows,
    ] {
        crate::extras::page_menu::mark(state, rows, &starred);
        crate::extras::inbox_menu::add(rows);
    }
    // The Restore, or Take back answer, a Recent row shows under the pointer, `null` for what can't
    // be open again.
    for row in &mut recent_rows {
        row["restore"] = json!(super::inbox_catch_up::reopens(row)
            .or_else(|| crate::extras::page_menu::take_back_command(row)));
    }
    let done_rows: Vec<Value> = done_entries.into_iter().map(|(_, row)| row).collect();
    // The last Clear Inbox or Withdraw page action while it can be undone: each renderer shows
    // one small toast per `id` at the bottom of the window, for the time left, with Undo. With
    // `endsOnTime` it is too late after that, so the toast never waits for the pointer.
    let mark_all_toast = state
        .extras
        .panels
        .last_mark_all_read
        .as_ref()
        .filter(|undo| undo.expires_at_ms > now_ms);
    let withdrawn = newest_withdraw_toast.map(|(tid, until_ms, page_id)| {
        json!({
            "id": tid,
            "label": "Page withdrawn",
            "undoLabel": "Undo",
            "remainingMs": until_ms - now_ms,
            "endsOnTime": true,
            "command": { "type": "undoWithdrawPage", "id": page_id },
        })
    });
    let marked = mark_all_toast.map(|undo| {
        let detail = match undo.status_ids.as_slice() {
            [one] => crate::extras::inbox_statuses::title_of(state, one),
            _ => None,
        };
        json!({
            "id": undo.id,
            "label": undo.label,
            "detail": detail.unwrap_or_default(),
            "undoLabel": "Undo",
            "remainingMs": undo.expires_at_ms - now_ms,
            // An approval goes out then; what was only marked can still be marked back.
            "endsOnTime": !undo.approval.is_empty(),
            "command": { "type": "undoMarkAllInboxRead", "id": undo.id },
        })
    });
    // The newest press of them all: every press takes its number from the same counter.
    let undo_toast = [
        withdrawn,
        marked,
        crate::extras::inbox_dismiss_all::undo_toast(state, now_ms).map(|(_, toast)| toast),
        crate::extras::inbox_snooze_all::undo_toast(state, now_ms).map(|(_, toast)| toast),
        crate::extras::page_menu::undo_toast(state, now_ms).map(|(_, toast)| toast),
        crate::extras::inbox_catch_up::held::undo_toast(state, now_ms),
        crate::extras::inbox_catch_up::pages::undo_toast(state, now_ms),
    ]
    .into_iter()
    .flatten()
    .max_by_key(|toast| toast["id"].as_u64())
    .unwrap_or(Value::Null);
    // The Live pages the user asked for that are not shown yet (`being_built`).
    let being_built = super::being_built::dock_value(state, context);
    // The suggestions in the queue at the chat box, which Catch up can take back.
    let queued = crate::extras::suggestion_queue::rows(state);
    // What Catch up goes through after the pings: everything under Review, then Finished, pages and
    // to-do style statuses alike (`inbox_catch_up::caught_up_statuses`).
    let catch_up_statuses = super::inbox_catch_up::caught_up_statuses(&statuses);
    let suggestion_asks = super::inbox_catch_up::suggestion_asks(&statuses);
    let catch_up_rows = || [&rows[..], &suggestion_asks[..]].concat();
    if rows.is_empty()
        && statuses.is_empty()
        && recent_rows.is_empty()
        && snoozed_rows.is_empty()
        && undo_toast.is_null()
        && being_built.is_null()
        // A Catch up run keeps the dock to show its end card (inbox_catch_up.rs).
        && !state.extras.panels.inbox_catch_up.open
        && !state.extras.panels.inbox_search
    {
        return Value::Null;
    }
    // Hidden by the reader: stays hidden until shown again or a row not present when hidden arrives.
    let hidden = state
        .extras
        .panels
        .work_dock_hidden
        .as_ref()
        .is_some_and(|keys| rows.iter().all(|row| keys.contains(text(row, "key"))))
        && !rows.iter().any(stops_agent);
    // Clear Inbox, in the Inbox header's ⋯ menu: every row that asks nothing in the main list
    // (pages that only wait to be seen and plain to-dos with only Done)
    // marked Seen and dismissed at once, with the same Undo toast. Rows with questions stay. The
    // Recent drawer clears itself (answered rows after `recent_answers::RECENT_KEPT_MS`, finished work after the
    // next turn) and has no archive of its own.
    //
    // CDXC:Coordinators 2026-11-25 DECISION:
    // User (Q4915, Q4932): Archive stays on Inbox rows only, the Recent drawer loses its Archive
    // all, and Archive all moves to a new ⋯ menu in the Inbox header, "named correct so people
    // understand wtf is archive and that it wont get rid of ones that are seen", with an Undo for
    // all of them. Supersedes Q4685 A's Mark all read under the list and its "Archived N · Undo" row.
    let mut clear_page_ids: Vec<String> = Vec::new();
    let mut clear_todo_tags: Vec<String> = Vec::new();
    for row in &rows {
        if row["seenOnly"] == true {
            let id = text(row, "pageId");
            if !id.is_empty() {
                clear_page_ids.push(id.to_string());
            }
        } else if row["needsYou"] == true {
            let buttons = row["buttons"].as_array().map_or(&[][..], Vec::as_slice);
            let only_done = (buttons.is_empty() && !asks_a_question(text(row, "title")))
                || (buttons.len() == 1 && text(&buttons[0], "label") == "Done");
            let tag = text(row, "tag");
            if only_done && !tag.is_empty() {
                clear_todo_tags.push(tag.to_string());
            }
        }
    }
    // Clear Inbox clears the statuses too: the pages and the to-do style ones, but nothing that is
    // for review, which only its own button clears (CDXC:Coordinators 2026-12-24, inbox_review.rs).
    clear_page_ids.extend(
        statuses
            .iter()
            .filter(|row| !super::inbox_review::is_review(row))
            .map(|row| text(row, "pageId").to_string())
            .filter(|id| !id.is_empty()),
    );
    let clear_status_ids: Vec<String> = statuses
        .iter()
        .filter(|row| !super::inbox_review::is_review(row))
        .map(|row| text(row, "statusId").to_string())
        .filter(|id| !id.is_empty())
        .collect();
    // And every unread ping is marked read, as Pings' own Mark all as read does.
    //
    // CDXC:Coordinators 2026-12-12 DECISION:
    // User (Q1367, "Rename Clear Inbox and include pings"): Clear Inbox becomes Mark everything as
    // read, stays in the Inbox header's ⋯, and dims the pings too, with one toast and one Undo.
    let clear_ping_keys = super::inbox_pings::unread_keys(&rows);
    let clear_inbox = if clear_page_ids.is_empty()
        && clear_todo_tags.is_empty()
        && clear_status_ids.is_empty()
        && clear_ping_keys.is_empty()
    {
        Value::Null
    } else {
        json!({
            "label": "Mark everything as read",
            "hint": clear_inbox_hint(
                clear_page_ids.len() + clear_status_ids.len(),
                clear_todo_tags.len(),
                clear_ping_keys.len(),
            ),
            "count": clear_page_ids.len() + clear_status_ids.len() + clear_todo_tags.len() + clear_ping_keys.len(),
            "command": {
                "type": "markAllInboxRead",
                "pageIds": clear_page_ids,
                "todoTags": clear_todo_tags,
                "statusIds": clear_status_ids,
                "pingKeys": clear_ping_keys,
                // A bulk press keeps its Undo toast (extras/actions.rs, Q4931).
                "undo": true,
            },
        })
    };
    let blocked_rows: Vec<Value> = rows
        .iter()
        .filter(|row| {
            row["settled"] != true
                && (text(row, "status") == "blocked" || text(row, "kind") == "blocked")
        })
        .cloned()
        .collect();
    // The Pings header over the rows: its fold, Snooze all and Mark all read (`inbox_pings`); a
    // renderer from before it draws the rows with no header.
    let pings = super::inbox_pings::section(state, &rows);
    let ping_count = super::inbox_pings::unread_count(state, &rows);
    let mut dock = json!({
        "rows": rows,
        "pings": pings,
        "blocked": {
            "count": blocked_rows.len(),
            "rows": blocked_rows,
        },
        "hidden": hidden,
        "limit": 4,
        "phoneLimit": 3,
        "more": { "type": "showCoordinatorBoardGroup", "group": "needs" },
        "clearInbox": clear_inbox,
        "undoToast": undo_toast,
        "recent": recent_rows,
        // How many of `recent` the drawer shows; "See all answers" opens the rest in the history
        // window (`recent_answers`).
        "recentShown": super::recent_answers::RECENT_SHOWN,
        "done": done_rows,
        "snoozed": snoozed_rows,
        // The Statuses section under the asks, `null` with none (`inbox_statuses::section`); a
        // renderer from before it draws nothing for it.
        "statuses": super::inbox_statuses::section(state, &statuses),
        // The header's Catch up button, and the run while it is open (`inbox_catch_up`).
        "catchUpButton": super::inbox_catch_up::button(&rows, &catch_up_statuses),
        // The same as two Catch ups, for a client that keeps what finished apart.
        "catchUpParts": super::inbox_catch_up::parts(&rows, &catch_up_statuses, suggestion_asks.len()),
        "catchUp": super::inbox_catch_up::value(state, context, &catch_up_rows(), &catch_up_statuses, &super::inbox_catch_up::Past { recent: &recent_rows, snoozed: &snoozed_rows, queued: &queued }),
        // How many statuses are unread: the header's gray number beside the pings.
        "statusCount": statuses.len(),
        // How many are for review, which the bar says while the Inbox is closed (`inbox_review`).
        "reviewBar": super::inbox_review::bar(&statuses),
        // The open Inbox's line where the pings were once nothing is left to answer or read
        // (`inbox_fold::caught_up`); `null` while something is. A renderer from before it draws
        // nothing for it.
        "caughtUp": super::inbox_fold::caught_up(&rows, &statuses),
        // How many pings count: the header's pink number on a chat with no board, less the
        // pings marked read (`inbox_pings::unread_count`). A renderer from before it counts the
        // rows itself.
        "pingCount": ping_count,
        // The Being built row and the list it opens, `null` when nothing is coming
        // (`being_built::dock_value`); a renderer from before it draws nothing for it.
        "beingBuilt": being_built,
        // Every renderer reads `recent` (the answered rows were its copy, read only when `recent`
        // was missing); left empty so a day of answers is not carried twice.
        "answered": [],
    });
    // What is older than Recent's day (`inbox_search`).
    if searching {
        dock["older"] = Value::Array(older_rows);
    }
    dock
}

/// Whether an agent is stopped on this row, so the dock is never hidden over it.
pub(super) fn stops_agent(row: &Value) -> bool {
    matches!(
        text(row, "kind"),
        "approval" | "secret" | crate::extras::owner_asks::KIND
    )
}

/// The line under Mark everything as read: what it does to which rows, and that questions stay.
///
/// CDXC:Inbox 2026-12-30 DECISION:
/// User, of "Nothing is deleted: seen pages stay in Resources." underlined in this line: "please remove this text here".
fn clear_inbox_hint(pages: usize, todos: usize, pings: usize) -> String {
    let count = |n: usize, one: &str, many: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {many}")
        }
    };
    let parts: Vec<String> = [
        (pings > 0).then(|| format!("{} read", count(pings, "ping", "pings"))),
        (pages > 0).then(|| format!("{} seen", count(pages, "status", "statuses"))),
        (todos > 0).then(|| format!("{} discarded", count(todos, "to-do", "to-dos"))),
    ]
    .into_iter()
    .flatten()
    .collect();
    let what = match parts.as_slice() {
        [] => String::new(),
        [one] => format!("Marks {one}."),
        [first, second] => format!("Marks {first} and {second}."),
        [first, rest @ .., last] => format!("Marks {first}, {} and {last}.", rest.join(", ")),
    };
    format!("{what} Questions stay.")
}

/// Whether `haystack` references any page id in `page_ids` (via `/visual/<id>` or `/p/<id>`).
pub(super) fn text_references_any_page(
    haystack: &str,
    page_ids: &std::collections::BTreeSet<String>,
) -> bool {
    let lower = haystack.to_ascii_lowercase();
    page_ids
        .iter()
        .any(|id| lower.contains(&format!("/visual/{id}")) || lower.contains(&format!("/p/{id}")))
}

/// Whether `ask` references any page id in `page_ids` (via `/visual/<id>` or `/p/<id>` in steps,
/// detail or text).
pub(in crate::extras) fn ask_references_any_page(
    ask: &Value,
    page_ids: &std::collections::BTreeSet<String>,
) -> bool {
    let haystack = format!(
        "{}\n{}\n{}",
        text(ask, "steps"),
        text(ask, "detail"),
        text(ask, "text")
    );
    text_references_any_page(&haystack, page_ids)
}

/// Extracts dedupe keys (Q-tags and pageIds) for a dock row (Q4682 C).
fn row_dedupe_keys(row: &Value) -> Vec<String> {
    let mut keys = Vec::new();
    let mut push_page = |raw: &str| {
        let page_id = raw.trim().to_ascii_lowercase();
        if !page_id.is_empty() {
            let k = format!("page:{page_id}");
            if !keys.contains(&k) {
                keys.push(k);
            }
        }
    };
    push_page(text(row, "pageId"));
    let key = text(row, "key");
    if text(row, "kind") == "item" || key.starts_with("work-done:") || key.starts_with("work-ask:")
    {
        for chip in row["chips"].as_array().into_iter().flatten() {
            if let Some(id) = visual_page_id_of(text(&chip["command"], "href")) {
                push_page(&id);
            }
        }
    }
    let mut push_tag = |raw: &str| {
        let t = raw.trim().to_ascii_uppercase();
        if t.strip_prefix('Q')
            .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
        {
            let k = format!("tag:{t}");
            if !keys.contains(&k) {
                keys.push(k);
            }
        }
    };
    push_tag(text(row, "tag"));
    for tag in row["tags"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        push_tag(tag);
    }
    for part in text(&row["reply"], "tag").split_whitespace() {
        push_tag(part);
    }
    if let Some(tag) = key.strip_prefix("needs-you:") {
        push_tag(tag);
    } else if let Some(rest) = key.strip_prefix("work-ask:") {
        if let Some((_, tag)) = rest.rsplit_once(':') {
            push_tag(tag);
        }
    }
    keys
}

/// Richness rank for choosing the primary row of a duplicate group (Q4682 C):
/// Live page > form > one-click question > work ask > session to-do.
fn row_richness(row: &Value) -> u8 {
    if row["page"] == true {
        4
    } else if text(row, "kind") == "form" {
        3
    } else if text(row, "kind") == "question" {
        2
    } else if text(row, "key").starts_with("work-ask:") {
        1
    } else {
        0
    }
}

/// Concise source label shown when expanding a grouped duplicate row (Q4682 C).
fn duplicate_source_label(row: &Value) -> String {
    let key = text(row, "key");
    let tag = text(row, "tag");
    let title = text(row, "title");
    if key.starts_with("work-ask:") {
        let item_name = row["chips"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|c| text(c, "kind") == "item")
            .map(|c| text(c, "label"))
            .unwrap_or_default();
        match (item_name.is_empty(), tag.is_empty()) {
            (false, false) => format!("Work ask: {item_name} ({tag})"),
            (false, true) => format!("Work ask: {item_name}"),
            (true, false) => format!("Work ask: {title} ({tag})"),
            (true, true) => format!("Work ask: {title}"),
        }
    } else if key.starts_with("work-done:") {
        format!("Work item: {title}")
    } else if key.starts_with("needs-you:") {
        if tag.is_empty() {
            format!("To-do: {title}")
        } else {
            format!("To-do: {title} ({tag})")
        }
    } else if row["page"] == true {
        format!("Live page: {title}")
    } else if text(row, "kind") == "form" {
        format!("Form: {title}")
    } else {
        title.to_string()
    }
}

/// Q4682 C: groups duplicate rows sharing a Q-tag or pageId under one expandable row.
fn group_duplicate_rows(rows: Vec<(bool, i64, Value)>) -> Vec<(bool, i64, Value)> {
    let n = rows.len();
    if n <= 1 {
        return rows;
    }
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let mut first_for_key: BTreeMap<String, usize> = BTreeMap::new();
    for (idx, (_, _, row)) in rows.iter().enumerate() {
        for dk in row_dedupe_keys(row) {
            if let Some(&other) = first_for_key.get(&dk) {
                let ra = find(&mut parent, idx);
                let rb = find(&mut parent, other);
                if ra != rb {
                    parent[ra] = rb;
                }
            } else {
                first_for_key.insert(dk, idx);
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for idx in 0..n {
        let root = find(&mut parent, idx);
        groups.entry(root).or_default().push(idx);
    }
    let mut slots: Vec<Option<(bool, i64, Value)>> = rows.into_iter().map(Some).collect();
    let mut out = Vec::with_capacity(groups.len());
    for (_, indices) in groups {
        if indices.len() == 1 {
            if let Some(entry) = slots[indices[0]].take() {
                out.push(entry);
            }
            continue;
        }
        // Pick the richest row (tie-break by newest `at`).
        let best_idx = *indices
            .iter()
            .max_by_key(|&&i| {
                let entry = slots[i].as_ref().unwrap();
                (row_richness(&entry.2), entry.1)
            })
            .unwrap();
        let (mut sinks, mut newest_at, mut primary) = slots[best_idx].take().unwrap();
        let mut duplicates = Vec::new();
        for i in indices {
            if i == best_idx {
                continue;
            }
            if let Some((other_sinks, other_at, mut secondary)) = slots[i].take() {
                sinks = sinks && other_sinks;
                newest_at = newest_at.max(other_at);
                secondary["sourceLabel"] = json!(duplicate_source_label(&secondary));
                duplicates.push(secondary);
            }
        }
        if !duplicates.is_empty() {
            primary["sourcesCount"] = json!(1 + duplicates.len());
            primary["duplicates"] = Value::Array(duplicates);
        }
        out.push((sinks, newest_at, primary));
    }
    out
}

/// How long after an ask is settled its outcome stays in [`settled_asks`].
const SETTLED_KEPT_MS: i64 = 3_600_000;

/// The asks settled in the last hour, by dock row key (`work-ask:<item>:<tag>`): `"answered"`
/// (an answer, a Reply or Mark done) or `"withdrawn"` (the coordinator's `--withdraw`, or the item
/// dropped or done with the ask still open). An ask's floating panel reads it when its row leaves
/// the dock while it is open, to say how it went (native_chat/dock_ask_modal.rs). An object,
/// empty when none.
///
/// CDXC:Coordinators 2026-11-14 DECISION:
/// User, after the coordinator settled an ask open in the floating panel and the panel's empty
/// glass stayed over the chat: "when question is marked as answered give a toast at least that it
/// has been answered, and always close the bg when u close the question". The panel closes whole
/// and a toast says "Answered" or "Withdrawn".
pub fn settled_asks(state: &ChatState, context: &ChatContext) -> Value {
    let now_ms = context.now_millis();
    let mut out = serde_json::Map::new();
    let items =
        crate::extras::work_source::work_of(state).and_then(|work| work["items"].as_array());
    for item in items.into_iter().flatten() {
        for ask in item["asks"].as_array().into_iter().flatten() {
            if ask["open"] == true {
                continue;
            }
            let Some(at) = at_ms(text(ask, "settledAt")) else {
                continue;
            };
            if now_ms - at > SETTLED_KEPT_MS {
                continue;
            }
            let key = format!("work-ask:{}:{}", text(item, "ref"), text(ask, "tag"));
            let how = if ask["withdrawn"] == true {
                "withdrawn"
            } else {
                "answered"
            };
            out.insert(key, json!(how));
        }
    }
    Value::Object(out)
}

/// A Work panel row's actions for its opened card, the same as the dock's opened row: an ask's
/// Reply, Show in chat, Dismiss and Snooze; any other line of work's Show in chat. `null` for none.
///
/// CDXC:Coordinators 2026-11-10 DECISION:
/// User: "WE MUST HAVE REPLY BUTTON FOR NEEDS YOU STUFF", for every needs-you item wherever it is
/// drawn: the dock, the Work panel and Columns open to the same actions.
pub fn panel_actions(state: &ChatState, context: &ChatContext, row: &Value) -> Value {
    panel_actions_with(state, context, row, &turns_for_work(state))
}

/// [`panel_actions`], over turns the caller already read: the Work panel asks this of every row
/// it builds (`coordinator_board/`), and a walk of the chat per row was most of its cost.
pub fn panel_actions_with(
    state: &ChatState,
    context: &ChatContext,
    row: &Value,
    turns: &[Turn],
) -> Value {
    let Some(items) = crate::extras::work_source::work_of(state)
        .and_then(|work| work.get("items"))
        .and_then(Value::as_array)
    else {
        return Value::Null;
    };
    let reference = text(row, "ref");
    let Some(item) = items.iter().find(|item| text(item, "ref") == reference) else {
        return Value::Null;
    };
    let now_ms = context.now_millis();
    if row["askRow"] == true {
        let tag = text(row, "ask");
        let Some(ask) = item["asks"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|ask| text(ask, "tag") == tag && ask["open"] == true)
        else {
            return Value::Null;
        };
        let key = format!("work-ask:{reference}:{tag}");
        let ask_version = text(ask, "askedAt");
        let at = at_ms(ask_version).unwrap_or(now_ms);
        let picked = state.extras.panels.board_answer_for(&key, ask_version);
        let card = ask_card(item, ask, picked, at, now_ms, context);
        let asked_in = item["history"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|event| {
                text(event, "kind") == "ask" && text(event, "text").split(':').next() == Some(tag)
            })
            .filter_map(|event| at_ms(text(event, "at")))
            .next_back()
            .unwrap_or(at);
        let show = show_in_chat(&turns, asked_in, &key);
        let mut asked = json!({
            "key": key,
            "title": text(ask, "text"),
            "asker": ask["fromThread"],
            "askedAt": at,
        });
        crate::extras::inbox_sender::add(state, std::slice::from_mut(&mut asked));
        return json!({
            "reply": { "item": reference, "key": key, "tag": tag, "name": reply_name(text(ask, "text")), "title": reply_title(text(ask, "text")) },
            "dismiss": card["cancel"],
            "markAnswered": card["markAnswered"],
            "snooze": card["snooze"],
            // Who asked, which its Work panel card names.
            "sender": asked["sender"],
            "openThread": asked["openThread"],
            "showInChat": show,
        });
    }
    let changed_at = item["history"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|event| at_ms(text(event, "at")))
        .max()
        .unwrap_or(0);
    let show = show_in_chat(&turns, changed_at, text(row, "key"));
    // A Needs you item with no open question: Reply too, for anything besides its Done.
    if let Some(key) = done_answer_key(item) {
        return json!({
            "reply": { "item": reference, "key": key, "tag": "", "name": reply_name(text(item, "title")), "title": reply_title(text(item, "title")) },
            "showInChat": show,
        });
    }
    if show.is_null() {
        Value::Null
    } else {
        json!({ "showInChat": show })
    }
}

/// A form's or page's actions for its opened Work panel card, the dock's row's.
pub fn question_actions(state: &ChatState, context: &ChatContext, id: &str) -> Value {
    let key = format!("dock-questions:{id}");
    question_rows(state, context, context.now_millis())
        .into_iter()
        .map(|(_, row)| row)
        .find(|row| row["key"] == key.as_str())
        .map_or(Value::Null, |row| {
            json!({
                "reply": row["reply"],
                "open": row["open"],
                "dismiss": row["dismiss"],
                "dismissLabel": row["dismissLabel"],
                "markAnswered": row["markAnswered"],
                "snooze": row["snooze"],
                "showInChat": row["showInChat"],
            })
        })
}

/// `row` with when it began to wait (`since`, epoch ms) for the Inbox of every project, which words
/// ages itself; one whose time is not known has none.
fn since(mut row: Value, at: i64, now_ms: i64) -> Value {
    if at > 0 && at < now_ms {
        row["since"] = json!(at);
    }
    row
}

/// A settled ask of a work item as a Recent row with its read-only view.
pub(in crate::extras) fn answered_ask_row(
    item: &Value,
    ask: &Value,
    at: i64,
    now_ms: i64,
) -> Value {
    json!({
        "key": format!("answered:work-ask:{}:{}", text(item, "ref"), text(ask, "tag")),
        "kind": "answered",
        // An item ask is drawn as a question while it waits (`row_mark`).
        "askKind": "question",
        "title": text(ask, "text"),
        "titleRuns": crate::questions::form_links::word_runs(text(ask, "text")),
        "outcome": super::recent_answers::outcome(text(ask, "answered")),
        "age": crate::transcript::message_time::age_label(now_ms, at),
        "at": at,
        "body": crate::transcript::native_markdown::ask_markdown(text(ask, "detail")),
        "readOnly": super::recent_answers::read_only(
            &super::recent_answers::labels_of(&ask["answers"]),
            text(ask, "answered"),
            text(ask, "answerNote"),
        ),
        "tag": text(ask, "tag"),
        "item": text(item, "ref"),
        "asker": ask["fromThread"],
        "askedAt": at_ms(text(ask, "askedAt")),
        // What Change my answer offers; several ticked ones are answered in words.
        "changes": if ask["multiple"] == true {
            Vec::new()
        } else {
            super::recent_answers::labels_of(&ask["answers"])
        },
    })
}
