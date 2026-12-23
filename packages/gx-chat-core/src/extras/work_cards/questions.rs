use super::*;

/// A day, in ms: a needs-you row older than this sinks below the newer ones (`dock`).
pub(super) const DAY_MS: i64 = 86_400_000;

/// The mention a work item's Mention button puts in the chat box: `[title](board:B12)`, the
/// reference a + pick inserts.
pub(super) fn mention_of(item: &Value) -> String {
    if text(item, "kind") != "item" {
        return String::new();
    }
    crate::transcript::item_references::work_item_link(text(item, "title"), text(item, "ref"))
        .unwrap_or_default()
}

/// A question's two links for a row's menu (`transcript/item_references.rs`): Reference in chat's
/// (`mention`, the tags alone) and Copy reference's (`reference`, the chat's session first, so a
/// paste in another chat still names this chat's question). Empty without a tag.
pub(crate) fn question_links(state: &ChatState, title: &str, tags: &[String]) -> (String, String) {
    use crate::transcript::item_references::question_link;
    let session = state.identity.session_id.as_str();
    (
        question_link(title, None, tags).unwrap_or_default(),
        question_link(title, Some(session), tags).unwrap_or_default(),
    )
}

/// "Show in chat": the reply of the turn holding `at`, or `null` when no loaded turn does. It
/// scrolls only when pressed (`showInChat`), the one deliberate exception to "nothing scrolls".
///
/// CDXC:Coordinators 2026-11-10 DECISION:
/// User: "i think we should have jump to reference to jump to the place it was asked if i want to
/// see more from the agent chat there", then "do this one for all of them so i can go to the turn
/// that gave me this q cuz maybe agent mentioned something in that turn end about it". Every row's
/// expanded card has it: an ask's goes to the reply of the turn that asked it, a form's or page's
/// to the reply that sent it, any other line of work's to the latest turn that changed it.
pub(super) fn show_in_chat(turns: &[Turn], at: i64, target: &str) -> Value {
    match turn_of(turns, at).and_then(|turn| turns[turn].anchor.clone()) {
        Some(anchor) => json!({ "type": "showInChat", "messageId": anchor, "target": target }),
        None => Value::Null,
    }
}

/// A Needs you row's Jump to context: what opens the chat that asked it, when that is not the chat
/// on screen. Today only a thread's to-do (`ghostex needs-you add` in a coordinator's thread,
/// gxserver's `fromThread`) is: it opens that thread's chat, at its newest messages where it
/// asked. `null` for every other row, which keeps Show in chat in its menu (`showInChat`).
///
/// CDXC:Coordinators 2026-11-20 DECISION:
/// User, picking the clear-questions page's bundle A (Q4255) with a note: "At least when we have
/// such questions on regular threads we should have a button to jump to context." Every Needs you
/// row that came from a chat (answer links, forms, pages, item asks, a thread's questions) has a
/// Jump to context icon button beside Details and Reply, in the dock, the Work panel and the phone.
///
/// CDXC:Coordinators 2026-11-20 DECISION:
/// User, of Live page rows with Details, Reply and the jump button: "I don't want jump to context
/// shown here, should be only shown when needed", then picked A on the jump-context page (Q4263):
/// the button shows only when the asking message is in another chat than the one on screen. A
/// page or form opens its own content, and an ask's, a one-click question's or the chat's own
/// to-do's message is in the chat the dock belongs to, so those keep Show in chat in their menus.
/// Supersedes the part above that put it on every row.
pub(crate) fn context_of(ask: &Value) -> Value {
    let thread = &ask["fromThread"];
    if !text(thread, "sessionId").is_empty() {
        return json!({
            "type": "openCoordinatorThread",
            "serverId": text(thread, "serverId"),
            "projectId": text(thread, "projectId"),
            "sessionId": text(thread, "sessionId"),
        });
    }
    Value::Null
}

/// A blocked or just-finished line of work's dock row (`done_key`: the finished row's, with the x
/// that dismisses it).
pub(super) fn work_row(
    item: &Value,
    turns: &[Turn],
    now_ms: i64,
    done_key: Option<String>,
) -> Value {
    let card = dock_item_card(item, now_ms, done_key.clone());
    let changed_at = item["history"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|event| at_ms(text(event, "at")))
        .max()
        .unwrap_or(0);
    let key = text(&card, "key").to_string();
    json!({
        "key": key,
        "kind": if done_key.is_some() { "finished" } else { "blocked" },
        "status": card["status"],
        "title": card["title"],
        "age": card["age"],
        "detail": [card["line"]],
        "buttons": [],
        "mention": mention_of(item),
        "reference": mention_of(item),
        // A finished row is never archived: the Recent drawer clears itself after the next turn.
        "dismiss": Value::Null,
        "dismissLabel": Value::Null,
        "chips": card["chips"],
        "showInChat": show_in_chat(turns, changed_at, &key),
        "needs": false,
    })
}

/// Whether a Needs you row's question has details to read before answering (`detail`, an ask's
/// `--detail` or a to-do's), and the first line of them as plain words for the Work panel card's
/// preview ("" for none). A row with details shows Details on its row instead of its answers,
/// which wait in the panel the row opens, under the details; a row without keeps its answers.
///
/// CDXC:Coordinators 2026-11-19 DECISION:
/// User: "sometimes the questions you ask in 'needs you' don't have any details under them so i
/// don't need to click on them, and in other cases i click and it just has 1 button saying 'open'
/// … somehow inform the user that there's 'Details' instead of showing them choices when they
/// can't actually make a choice without viewing details anyways", then picked "A. Details pill"
/// (Q4232): a row whose ask has a detail shows Details and Reply, its answers only in the panel;
/// a quick question keeps its answers on the row; a form's or page's row says Answer with how
/// many questions and opens them directly; a thread approval shows its command on its card. The
/// phone does the same, over the air.
/// SEE-ALSO: apps/desktop/src/app/native_chat/work_cards.rs (`dock_row_look`),
/// apps/mobile/app/src/chat/native/cards/WorkCards.tsx (`DockRow`).
///
/// CDXC:Coordinators 2026-11-20 DECISION:
/// Every question now carries a description (the clear-questions page, Q4255 "A"), so a quick
/// question would lose its one click to Details. A description of one short line
/// ([`SHORT_DESCRIPTION`] characters at most) is not Details: it shows under the title as the
/// row's second line, and the answers stay on the row. A longer one shows Details, as Q4232 chose.
///
/// CDXC:Coordinators 2026-11-25 DECISION:
/// User, of Inbox rows above the composer drawing a second, dimmer preview line under the title:
/// "sir showing 2 lines here is NOT A THING. please only show the title line for all these work
/// items in inbox!!!!" `preview` stays on the shared dock row model because Work panel Needs you
/// cards (`coordinator_board.rs` `BoardRow::dock`) read it, while Inbox renderers on desktop, web
/// and phone (`dock_row_look` with `in_dock`, phone `DockRow`) no longer draw `preview`.
///
/// CDXC:Coordinators 2026-11-25 DECISION:
/// Follows the user's "please only show the title line for all these work items in inbox" above:
/// with the second line gone, an Inbox row whose short detail (this constant or fewer characters)
/// is not Details would show that detail nowhere. So every row with any detail carries
/// `hasDetail`, and Inbox renderers (desktop and web `dock_row_look` with `in_dock`, phone
/// `DockRow`) give it the Details button beside its answers, as a long detail's row has. `details`
/// keeps its meaning, so Work panel Needs you cards, which still draw the preview line under the
/// title, do not gain a button.
pub(crate) const SHORT_DESCRIPTION: usize = 90;

/// Whether the item has any detail to read (`hasDetail` on its dock row), of any length.
pub(crate) fn has_detail(detail: &str) -> bool {
    !detail.trim().is_empty()
}

pub(crate) fn details_fields(detail: &str) -> (bool, String) {
    let detail = detail.trim();
    if detail.is_empty() {
        return (false, String::new());
    }
    let listed = ["- ", "* ", "+ ", "#", ">", "|", "```"]
        .iter()
        .any(|marker| detail.starts_with(marker));
    if !detail.contains('\n') && !listed {
        let plain = crate::questions::form_links::plain_words(detail).replace(['*', '`'], "");
        let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
        if plain.chars().count() <= SHORT_DESCRIPTION {
            return (false, plain);
        }
    }
    let line = detail
        .lines()
        .map(|line| {
            line.trim()
                .trim_start_matches(['#', '>', '-', '*', '+'])
                .trim()
        })
        .find(|line| !line.is_empty() && !line.starts_with("```"))
        .unwrap_or_default();
    let plain = crate::questions::form_links::plain_words(line).replace(['*', '`'], "");
    (true, plain.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// The forms, pages and one-click questions in the chat's replies that still wait on the reader
/// (both loaded transcript rows and older entries from the session's resource index), as dock rows
/// with when they were asked. They match the Resources unanswered list (`open_questions::all_unanswered`),
/// so For later ones stay out and nothing is counted twice; one leaves the dock once every question
/// on it is answered, skipped or withdrawn.
///
/// CDXC:Coordinators 2026-11-10 DECISION:
/// User: "also please let's show those inline htmls from the agent replies there docked above while
/// not answered", then, of questions asked inside a reply: "i need to scroll back to see that
/// question ... should always be shown as card ... this can be smaller just for 1 off quick
/// question". A one-click question is one compact row with its answers on it (the recommended one
/// starred) and Reply; a form of several questions, a text question or a page keeps "N questions
/// open" and Open (the answer popup, or the page). Any agent chat, not only a coordinator's.
pub(super) fn question_rows(
    state: &ChatState,
    context: &ChatContext,
    now_ms: i64,
) -> Vec<(i64, Value)> {
    let _ = context;
    question_rows_of(
        state,
        crate::questions::open_questions::all_unanswered_at(state, now_ms),
        now_ms,
    )
}

/// The forms and pages snoozed until a set time (not those put off For later with no end), as
/// the dock's Snoozed rows: each with when it comes back and its Unsnooze ("Back to unanswered").
pub(super) fn snoozed_question_rows(state: &ChatState, now_ms: i64) -> Vec<(i64, Value)> {
    if !crate::questions::later::has_any_later_until(state) {
        return Vec::new();
    }
    let later = crate::questions::later::later_ids_at(state, now_ms);
    let askers: Vec<crate::transcript::open_questions::Asker> =
        crate::questions::open_questions::all_waiting(state)
            .into_iter()
            .filter(|asker| later.contains(&asker.id))
            .filter(|asker| {
                crate::questions::later::later_until(state, &asker.id).is_some_and(|at| at > now_ms)
            })
            .collect();
    question_rows_of(state, askers, now_ms)
        .into_iter()
        .map(|(_, mut row)| {
            let id = text(&row, "key")
                .strip_prefix("dock-questions:")
                .unwrap_or_default()
                .to_string();
            let back = crate::questions::later::later_until(state, &id).unwrap_or(now_ms);
            row["snooze"] = Value::Null;
            // When it is back, in the age's place.
            row["age"] = json!(back_in(back, now_ms));
            row["unsnooze"] = json!({ "type": "questionForLater", "id": id, "later": false });
            (back, row)
        })
        .collect()
}

/// [`question_rows`] for these askers.
fn question_rows_of(
    state: &ChatState,
    askers: Vec<crate::transcript::open_questions::Asker>,
    now_ms: i64,
) -> Vec<(i64, Value)> {
    askers
        .into_iter()
        .map(|asker| {
            let at = asker.outside_answered_at.or(asker.at).unwrap_or(now_ms);
            let form = matches!(asker.kind, crate::transcript::open_questions::AskerKind::Form);
            let open = asker.waiting(None);
            let noun = if open == 1 { "question" } else { "questions" };
            let snooze = snooze_choices(json!({ "type": "snoozeQuestion", "id": asker.id }));
            let show_in_chat = if asker.message_id.is_empty() {
                Value::Null
            } else {
                json!({ "type": "showInChat", "messageId": asker.message_id, "target": asker.id })
            };
            let base = json!({
                "key": format!("dock-questions:{}", asker.id),
                "status": "needs",
                "title": if asker.title.is_empty() { "Questions" } else { asker.title.as_str() },
                "age": crate::transcript::message_time::age_label(now_ms, at),
                "messageId": asker.message_id,
                "tags": asker.tags,
                // A page that only waits to be seen asks no question: Seen, not Dismiss, through
                // Clear Inbox's action (`MarkAllInboxRead`) with no toast since 2026-12-08 (Recent's
                // Mark as unread brings it back); both are silent now and tell the agent with its
                // next message (server/src/session_chat_dismissed.rs).
                //
                // CDXC:Coordinators 2026-11-25 DECISION:
                // User (Q4918): the Inbox's Archive says "Seen" on a page and "Not needed" on a
                // to-do, lives only in the row's menu and the phone's swipe (Q4917). Its small
                // Undo toast went on 2026-12-08 (extras/actions.rs). Statuses (pages that
                // ask nothing) are the exception since 2026-12-06: their Seen is the row's own
                // check and they have no menu or swipe (inbox_statuses.rs, Q706).
                "dismiss": if asker.seen_only {
                    json!({ "type": "markAllInboxRead", "pageIds": [asker.id], "todoTags": [] })
                } else {
                    json!({ "type": "cancelQuestion", "id": asker.id })
                },
                "dismissLabel": if asker.seen_only { "Seen" } else { "Dismiss" },
                // A page that only waits to be seen asks nothing to answer.
                "markAnswered": if asker.seen_only { Value::Null } else { json!({ "type": "markQuestionAnswered", "id": asker.id }) },
                "snooze": snooze,
                "showInChat": show_in_chat,
                "mention": "",
                "reference": "",
                "needs": true,
            });
            let mut row = base;
            // Back from a snooze that ended: a reminder, drawn with a clock (`question_reminded`).
            // A status keeps its own gray mark.
            if !asker.seen_only && question_reminded(state, &asker.id, now_ms) {
                row["reminder"] = json!(true);
            }
            // A one-click question: its answers on the row and Reply, no Open step.
            if let Some(question) = (form && !asker.message_id.is_empty())
                .then(|| one_click(state, &asker.message_id, &asker.id))
                .flatten()
            {
                row["kind"] = json!("question");
                row["title"] = json!(question.question);
                row["buttons"] = json!(question
                    .choices
                    .iter()
                    .enumerate()
                    .map(|(index, choice)| json!({
                        "label": choice.label,
                        "recommended": choice.recommended,
                        "command": { "type": "inlineAnswer", "form": asker.id, "choice": index },
                    }))
                    .collect::<Vec<_>>());
                row["reply"] = json!({
                    "form": asker.id,
                    "tag": question.tag,
                    "name": reply_name(&question.question),
                });
                let (mention, reference) =
                    question_links(state, &question.question, &[question.tag.clone()]);
                row["mention"] = json!(mention);
                row["reference"] = json!(reference);
                row["detail"] = json!([]);
                // What it is about: the lines between it and its links, else the lines above it
                // (transcript/inline_answers.rs `context_above`), as an ask's `--detail` reads.
                let description = question.description();
                if !description.trim().is_empty() {
                    row["body"] = json!(crate::transcript::native_markdown::ask_markdown(description));
                    let (details, preview) = details_fields(description);
                    row["details"] = json!(details);
                    row["preview"] = json!(preview);
                    row["hasDetail"] = json!(true);
                }
            } else {
                row["kind"] = json!("form");
                // A Ghostex page (not a form): its mark is a page (desktop `row_mark`), a click
                // opens it, and its name carries how much it still asks (`page_count`).
                row["page"] = json!(!form);
                if !form {
                    row["pageId"] = json!(asker.id);
                    row["count"] = json!(page_count(state, &asker));
                    // The dock's Mark all read clears these (`dock_with`).
                    row["seenOnly"] = json!(asker.seen_only);
                    // Opened, it keeps its row but no longer counts as unseen: the dock's header
                    // and the Work panel leave it out of Needs you (`questions::later::seen_on_open`).
                    if asker.seen_only && crate::questions::later::page_opened(state, &asker.id) {
                        row["opened"] = json!(true);
                    }
                    // CDXC:Sharing 2026-11-24 DECISION: an outside visitor answered this shared
                    // Live page -> show it in the user's Inbox as a ping reading "Answered by <name>".
                    if !asker.outside_answerers.is_empty() {
                        let label = format!("Answered by {}", asker.outside_answerers.join(", "));
                        row["answeredBy"] = json!(label);
                        row["outsideAnswerers"] = json!(asker.outside_answerers);
                    }
                }
                // A form says how much it still asks after its name, as a page does, and both
                // open straight to their questions from the row (no panel step).
                if form && !asker.seen_only {
                    row["count"] = json!(answered_of(form_answered(state, &asker.id), open as u64));
                }
                // What the row's button says: Answer while it asks something, Open for a page
                // that only waits to be seen (`details_fields`' decision).
                row["openLabel"] = json!(if asker.seen_only { "Open" } else { "Answer" });
                row["buttons"] = json!([]);
                let unpasted = !form
                    && crate::questions::resource_index::is_unpasted_published(
                        &state.session.resource_index,
                        &asker.id,
                    );
                // A page that asks nothing waits to be marked seen (`Asker::seen_only`), unlabelled.
                let detail = if unpasted {
                    if asker.seen_only {
                        "Live page \u{b7} added automatically because the card was not pasted in chat".to_string()
                    } else {
                        format!(
                            "Live page \u{b7} {open} {noun} \u{b7} added automatically because the card was not pasted in chat"
                        )
                    }
                } else if asker.seen_only {
                    "Page".to_string()
                } else {
                    format!("{open} {noun} open \u{b7} {}", if form { "Form" } else { "Page" })
                };
                row["detail"] = json!([detail]);
                if unpasted {
                    row["preview"] = json!(detail);
                    row["unpastedPage"] = json!(true);
                }
                row["open"] = open_resource(state, &asker);
                // Reply beside Open: the reader's own words on the whole form or page, sent to the
                // agent after its name and the questions it still asks as one range ("Triage (Q12
                // to Q14): words", `questionsReply`), as a work item ask's Reply goes as "W7 Q12:
                // words". Mention puts its name (a page's as a link to it) and that range in the
                // chat box. The Reply box itself names it by its title (`name`), never its tags.
                //
                // CDXC:Coordinators 2026-11-12 DECISION:
                // User, of an opened form row with only Open and a menu of Show in chat, Dismiss
                // and Snooze: "i can't reply to this or mention it :> pls fix".
                //
                // CDXC:Coordinators 2026-11-15 DECISION:
                // User, of a page's Reply sheet titled "Answer Q3310 Q3311 … Q3323…": "Please stop
                // showing Q1, Q2, Q3, Q4 like this. Just say the main title of what you want me to
                // answer about." The box names it by its title; the agent still gets the tags, as
                // one range after that title.
                let title = text(&row, "title").to_owned();
                let mention = questions_mention(state, &asker, &title, form);
                let tags = asker.waiting_tags();
                let to = if tags.is_empty() {
                    // A page by its short `page:<id>` link, not its full address: gxserver quotes
                    // the page under the message (CDXC:Coordinators 2026-12-10 in `answer_pills`).
                    (!form)
                        .then(|| crate::transcript::item_references::page_link(&title, &asker.id))
                        .flatten()
                        .unwrap_or_else(|| mention.clone())
                } else {
                    format!(
                        "{} ({})",
                        title.replace(['[', ']'], ""),
                        crate::transcript::open_questions::tag_range(&tags)
                    )
                };
                row["reply"] = json!({
                    "key": row["key"],
                    "questions": asker.id,
                    "tag": tags.join(" "),
                    "to": to,
                    "name": reply_name(&title),
                });
                // A page's Reply in chat box pill names the page (`regarding:page:<id>`), not its
                // open tags (CDXC:Coordinators 2026-12-10 in `questions::answer_pills`).
                if !form && !tags.is_empty() {
                    row["reply"]["page"] = json!(asker.id);
                }
                if !form {
                    row["askForChanges"] = json!({
                        "key": format!("page-changes:{}", asker.id),
                        "tag": "",
                        "pageId": asker.id,
                        "name": reply_name(&title),
                        "title": title,
                        "send": {
                            "type": "requestPageChanges",
                            "id": asker.id,
                            "title": title,
                        },
                    });
                    row["withdraw"] = json!({
                        "type": "withdrawPage",
                        "id": asker.id,
                        "title": title,
                    });
                }
                // Reference in chat and Copy reference name the page itself, or a form's questions
                // (`item_references.rs`); `mention` above stays the Reply box's name for it.
                let (pointed, copied) = if form {
                    let tags = if tags.is_empty() { asker.tags.clone() } else { tags.clone() };
                    question_links(state, &title, &tags)
                } else {
                    let link = crate::transcript::item_references::page_link(&title, &asker.id)
                        .unwrap_or_default();
                    (link.clone(), link)
                };
                row["mention"] = json!(pointed);
                row["reference"] = json!(copied);
                // Its title linked to its page, with its open tags: Copy as Markdown's heading.
                row["titleLink"] = json!(mention);
            }
            (at, row)
        })
        .collect()
}

/// What opens a form or page: `openResource`, a page's with its address and name (`page`) so a
/// renderer opens it at once, as the chat's page card's Open does, instead of waiting for the
/// core's Open effect behind a busy action queue (native_chat/page_card.rs `open_page_card`). A
/// form, or a page whose address is not known here, goes to the core as before.
///
/// CDXC:Coordinators 2026-11-18 WHY:
/// User, of a page card in the Work panel's Needs you: "make this one open when i click on it".
/// The card's click and its Open go straight to the page, as a page's Q-tag pill does since
/// 0b7724240 (whose commit message has the measured queue delay).
pub(crate) fn open_resource(
    state: &ChatState,
    asker: &crate::transcript::open_questions::Asker,
) -> Value {
    let page = matches!(
        asker.kind,
        crate::transcript::open_questions::AskerKind::Page
    )
    .then(|| crate::questions::open_questions::page_url(state, &asker.id))
    .flatten();
    match page {
        Some(url) => json!({
            "type": "openResource",
            "id": asker.id,
            "page": { "url": url, "title": asker.title, "pageId": asker.id },
        }),
        None => json!({ "type": "openResource", "id": asker.id }),
    }
}

/// What a form's or page's Mention puts in the chat box: its name, a page's as a link to the
/// page, then the questions it still asks: `[Name](https://…/p/…) Q12 Q13`. A form has no address
/// of its own, so its name goes in quotes; its tags are what the agent finds it by.
fn questions_mention(
    state: &ChatState,
    asker: &crate::transcript::open_questions::Asker,
    title: &str,
    form: bool,
) -> String {
    let name = title.replace(['[', ']'], "");
    let name = if form {
        format!("\u{201c}{name}\u{201d}")
    } else {
        match crate::questions::open_questions::page_url(state, &asker.id) {
            Some(url) => format!("[{name}]({url})"),
            None => format!("\u{201c}{name}\u{201d}"),
        }
    };
    let tags = asker.waiting_tags();
    if tags.is_empty() {
        name
    } else {
        format!(
            "{name} ({})",
            crate::transcript::open_questions::tag_range(&tags)
        )
    }
}

/// What a Reply box calls the thing it answers (`reply.name`): a page's or form's title, or a
/// question's own words, as plain text (no leading tag, a Markdown link as its text), cut with …
/// past 60 characters. The user reads it; the agent gets the tags instead.
pub(crate) fn reply_name(words: &str) -> String {
    let words = crate::transcript::open_questions::strip_leading_tag(words.trim());
    let plain = crate::questions::form_links::plain_words(words).replace(['*', '`'], "");
    let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    if plain.chars().count() <= 60 {
        return plain;
    }
    let cut: String = plain.chars().take(59).collect();
    format!("{}\u{2026}", cut.trim_end())
}

/// `{type: "loadPageQuestionCounts", pageId}`: asks the page's gxserver how many of its questions
/// the reader's draft answers (`readVisualPageSource`), unless a read is already out.
///
/// CDXC:Coordinators 2026-11-20 WHY:
/// The dock showed "0/5" on a page that asks one question (Q4262) and on the five-question page
/// published beside it. Its id came from `state.core.allocate_request_id()` while the actions
/// family (`extras::actions::handle`) holds the counter out and writes it back after, so that
/// write-back undid it and the next page's load took the same id: the second request replaced the
/// first in `page_count_requests`, and the first page's answer was kept under the second. The id
/// now comes from the family's own `next_request_id`, like every other action's.
pub fn load_page_counts(
    state: &mut ChatState,
    page_id: &str,
    next_request_id: impl FnOnce() -> u64,
) -> Vec<crate::effect::Effect> {
    let page_id = page_id.to_ascii_lowercase();
    let panels = &state.extras.panels;
    if page_id.is_empty()
        || panels
            .page_count_requests
            .values()
            .any(|asked| *asked == page_id)
    {
        return Vec::new();
    }
    let request_id = next_request_id();
    state
        .extras
        .panels
        .page_count_requests
        .insert(request_id, page_id.clone());
    vec![crate::effect::Effect::SendRpc {
        request_id,
        method: crate::wire::ChatRpcMethod::ReadVisualPageSource,
        params: Box::new(json!({ "pageId": page_id })),
    }]
}

/// Takes the answer to [`load_page_counts`]: the counts, kept by page; nothing for a refused read
/// (an older gxserver), whose rows keep their count from the page's own markup.
pub fn settle_page_counts(
    state: &mut ChatState,
    request_id: u64,
    answer: Result<&Value, String>,
) -> Option<Vec<crate::effect::Effect>> {
    let page_id = state
        .extras
        .panels
        .page_count_requests
        .remove(&request_id)?;
    state.core.claim_refusal();
    if let Ok(result) = answer {
        let mut changed = false;
        if let (Some(answered), Some(total)) = (
            result["questionsAnswered"].as_u64(),
            result["questionsTotal"].as_u64(),
        ) {
            if state
                .extras
                .panels
                .page_question_counts
                .insert(page_id.clone(), (answered, total))
                != Some((answered, total))
            {
                changed = true;
            }
        }
        if result["answered"].as_bool() == Some(true)
            && state.extras.panels.answered_page_ids.insert(page_id)
        {
            changed = true;
        }
        if changed {
            state.core.request_render();
        }
    }
    Some(Vec::new())
}

/// How much a page still asks, after its name in the quieter colour: answered of total ("0/14",
/// "10/16 picked, not sent"; a pick or words in the page's saved draft counts), nothing for a page
/// that asks nothing and waits to be marked seen. Before its gxserver has said, the questions its
/// block lists, none answered.
///
/// CDXC:Coordinators 2026-11-11 DECISION:
/// User, of a page row in the dock: "also show (10/16 answered) or (14 questions) next to the
/// page name to know how many i need to answer".
///
/// CDXC:Coordinators 2026-11-20 DECISION:
/// User, of the dock's page rows reading "Title (1 question)": "please add 0/1 here indicating
/// how many questions answered". Page and form rows say answered/total ("0/1", "2/7") in place of
/// "(N questions)" and "(N/M answered)", following the draft as answers arrive. Supersedes the
/// 2026-11-11 wording above.
pub(crate) fn page_count(
    state: &ChatState,
    asker: &crate::transcript::open_questions::Asker,
) -> String {
    // A page that asks nothing says nothing after its name: a page it was just kept in the dock
    // for read as unread when it was not (CDXC:Coordinators 2026-11-19 DECISION in
    // questions/later.rs `seen_on_open`).
    if asker.seen_only {
        return String::new();
    }
    let (answered, total) = state
        .extras
        .panels
        .page_question_counts
        .get(&asker.id.to_ascii_lowercase())
        .copied()
        .unwrap_or((0, asker.tags.len() as u64));
    unsent_picks(answered, total).unwrap_or_else(|| answered_of(answered, total))
}

/// What a page that still waits says once some of its questions are answered in its saved draft
/// ("3/8 picked, not sent"), `None` before the first pick.
///
/// CDXC:Coordinators 2026-12-23 WHY:
/// The user answered all 8 questions of a page, never pressed Send, and could not tell: "did i submit the answers i made here or no? I don't remember". A bare "8/8" reads as finished, so the count (their 2026-11-20 answered/total) says it was not sent, on the row and on the page's card.
fn unsent_picks(answered: u64, total: u64) -> Option<String> {
    let count = answered_of(answered, total);
    (answered > 0 && !count.is_empty()).then(|| format!("{count} picked, not sent"))
}

/// The Live pages whose picks wait in their draft, by page id, with what their cards say
/// ([`unsent_picks`]). A page that was sent, dismissed or retired is not among them.
pub fn unsent_page_picks(state: &ChatState) -> std::collections::BTreeMap<String, String> {
    let counts = &state.extras.panels.page_question_counts;
    if counts.is_empty() {
        return Default::default();
    }
    crate::questions::open_questions::page_open_question_counts(state)
        .into_keys()
        .filter_map(|id| {
            let (answered, total) = counts.get(&id.to_ascii_lowercase()).copied()?;
            Some((id, unsent_picks(answered, total)?))
        })
        .collect()
}

/// A page or form row's count after its name: "answered/total", nothing when it asks nothing.
fn answered_of(answered: u64, total: u64) -> String {
    if total == 0 {
        return String::new();
    }
    format!("{}/{total}", answered.min(total))
}

/// How many of a form's questions the reader's picks or words answer so far (its draft, before
/// it is sent).
fn form_answered(state: &ChatState, form_id: &str) -> u64 {
    state.questions.forms.get(form_id).map_or(0, |entry| {
        entry
            .drafts
            .iter()
            .filter(|draft| crate::questions::forms::draft_answered(draft))
            .count() as u64
    })
}

/// The one-click question (a reply's answer links) a form id names, when the form is one.
pub(super) fn one_click(
    state: &ChatState,
    message_id: &str,
    form_id: &str,
) -> Option<crate::transcript::inline_answers::InlineQuestion> {
    let message = state
        .messages
        .composed
        .iter()
        .find(|message| message.id == message_id)?;
    let prose = crate::transcript::prose::prose_markdown(&message.blocks);
    crate::transcript::inline_answers::inline_questions(&prose)
        .into_iter()
        .find(|question| question.form().id == form_id)
}

/// The Work panel row key of the open ask a question tag names (`work-ask:W3:Q12`), if a work item
/// asks it.
pub fn ask_key_of_tag(state: &ChatState, tag: &str) -> Option<String> {
    let items = crate::extras::work_source::work_of(state)?
        .get("items")?
        .as_array()?;
    items.iter().find_map(|item| {
        item["asks"]
            .as_array()?
            .iter()
            .find(|ask| text(ask, "tag").eq_ignore_ascii_case(tag))
            .map(|ask| format!("work-ask:{}:{}", text(item, "ref"), text(ask, "tag")))
    })
}

/// A line of work's card in the dock: blocked, or finished in the latest turn (`done_key`, its
/// row's key).
pub(super) fn dock_item_card(item: &Value, now_ms: i64, done_key: Option<String>) -> Value {
    let status = text(item, "status");
    let at = at_ms(text(item, "at")).unwrap_or(now_ms);
    let mut line = text(item, "now").to_string();
    if status == "waiting" {
        let waits = waits_line(item);
        if !waits.is_empty() {
            line = waits;
        }
    }
    if line.is_empty() {
        if let Some(why) = item["owner"]["why"].as_str() {
            line = why.to_string();
        }
    }
    let key = done_key
        .clone()
        .unwrap_or_else(|| format!("work-dock:{}:{status}", text(item, "ref")));
    let card = json!({
        "key": key,
        "kind": "item",
        "ref": text(item, "ref"),
        "title": text(item, "title"),
        "status": status,
        "statusLabel": status_label(status),
        "line": line,
        "chips": item_chips(item, now_ms),
        "age": crate::transcript::message_time::age_label(now_ms, at),
        "at": at,
    });
    card
}
