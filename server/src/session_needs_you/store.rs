//! The to-dos themselves, kept in the session's own record (`runtimeSettings.sessionNeedsYou`), so
//! they outlive a cleared chat, a restart and a sleeping session, and every presentation of the
//! session can count them without reading anything else.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::domain::DomainStateError;

/// The key in `runtimeSettings`.
pub(crate) const RUNTIME_KEY: &str = "sessionNeedsYou";
const MAX_TITLE_CHARS: usize = 200;
const MAX_DETAIL_CHARS: usize = 2_000;
const MAX_COMMAND_CHARS: usize = 2_000;
const MAX_ANSWER_CHARS: usize = 2_000;
const MAX_ANSWERS: usize = 6;
/// Open to-dos one session may hold.
///
/// CDXC:Notifications 2026-11-25 DECISION:
/// GitHub #755 (a lead's 13th to-do was refused). User: "please allow more. no need for 12 limit."
/// A ceiling stays only as a guard against an agent stuck in a loop: the open to-dos live in the
/// session's `runtimeSettings` (up to about 16 KB each with detail, command and answers), which
/// every session save and every chat frame carries, so it is set where no one doing real work
/// reaches it. Supersedes the 12 of 2026-11-16.
const MAX_OPEN: usize = 100;
/// Settled to-dos kept for `needs-you list --all`, newest last, whatever their age.
const SETTLED_KEEP: usize = 20;
/// What was settled or seen stays this long: a Catch up brings back any of its cards, and Recent
/// shows a day (gx-chat-core extras/recent_answers.rs `RECENT_KEPT_MS`).
///
/// CDXC:Inbox 2026-12-26 DECISION:
/// The user said Do it to "Undo in Catch up can't bring back a card older than your last 20 seen ones": every card of the open Catch up can be brought back until it closes. Only the newest 20 were kept here, so Undo found nothing to bring back past them, on every client, and Recent missed them too.
const KEPT_FOR_MS: i64 = ghostex_gx_chat_core::extras::recent_answers::RECENT_KEPT_MS;
/// As many of each as can wait in the Inbox at once, so a chat's updates never carry more read
/// than they carried unread.
const KEPT_MOST: usize = MAX_UNSEEN_CARDS;

/// Why a card's command is refused, or `None` when it fits.
///
/// CDXC:Notifications 2026-12-29 DECISION:
/// Issue #3212: a 14 KB sudo script was cut to its first 2,000 characters without a word, and Copy gave the user a script that stopped in the middle. The user picked "Repair it" (Q3570): refuse it instead of cutting it, say to use a script file, and keep the limit of 2,000. Never store part of a command.
pub(crate) fn command_refusal(command: &str) -> Option<String> {
    let count = command.trim().chars().count();
    (count > MAX_COMMAND_CHARS).then(|| {
        format!(
            "--command has {count} characters and the most is {MAX_COMMAND_CHARS}. Nothing was added. Save the command as a script file and give the one line that runs it, for example --command \"sudo bash /path/to/script.sh\"."
        )
    })
}

/// `detail` within what a to-do holds, its cut marked with "…": only for a question Ghostex files
/// out of an agent's own question tool, where a refusal would keep it from the user.
pub(crate) fn shortened_detail(detail: &str) -> String {
    shortened_detail_beside(detail, 0)
}

/// [`shortened_detail`] with room for `beside` more characters.
pub(super) fn shortened_detail_beside(detail: &str, beside: usize) -> String {
    let most = MAX_DETAIL_CHARS.saturating_sub(beside).max(1);
    let detail = detail.trim();
    if detail.chars().count() <= most {
        return detail.to_string();
    }
    let kept: String = detail.chars().take(most - 1).collect();
    format!("{}\u{2026}", kept.trim_end())
}

/// One thing only the user can do.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct NeedsYouItem {
    /// Its question tag (`Q61`), from the session's own Q numbering.
    pub(crate) tag: String,
    /// What to do, as a short title.
    pub(crate) title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) detail: String,
    /// A command the user runs, which the row shows as a chip that copies it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) command: String,
    /// One-click answers in place of a single Done ("Works", "Something's off").
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) answers: Vec<String>,
    /// The answer the agent recommends (`--recommended`), one of `answers`; its button is starred
    /// as an `item ask`'s is. Additive: older clients ignore it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) recommended: String,
    /// Which of `answers` go on in the chat (Ghostex's own questions only): the all-projects Inbox
    /// opens the chat on them. Additive: older clients ignore it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) opens_chat: Vec<String>,
    /// A short description per answer (`--answer-detail`), keyed by its label; every Inbox shows
    /// it behind an "i" on that answer's button (answer_details.rs). Additive: older clients
    /// ignore it.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) answer_details: BTreeMap<String, String>,
    pub(crate) asked_at: String,
    /// A turn end already alerted about it (`api::turn_ended`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) notified: bool,
    /// RFC3339 timestamp until which this to-do is snoozed (Q4686 A). Additive: older clients ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) snoozed_until: Option<String>,
    /// [`REMINDER_KIND`] for a to-do the user already had for a day while work waits on it, or one an
    /// earlier Ghostex filed to bring back an old ask; "" for everything else.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) kind: String,
    /// The agent stops until it is answered (`--holds`). Additive: older clients ignore it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) holds: bool,
    /// Autopilot handed this question over (server/src/server/autopilot_ask.rs): no agent settles or
    /// snoozes it, and it stays marked when it moves to another chat. Additive: older clients ignore
    /// it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) from_autopilot: bool,
    /// Optional verified desktop window (`ghostex needs-you add --window <id or app>`). Additive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) screen_target: Option<crate::notification_feed::screen_target::ScreenTarget>,
    /// Ghostex's own question whether to merge (merge_asks.rs). Additive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) merge: Option<super::merge_asks::Ask>,
}

/// The stored `kind` of a to-do that only reminds the user of something they were already asked. On the wire, a to-do or work ask that is only a reminder (this kind,
/// a snooze the user set that has ended, work waiting a day on it, coordinators/question_waits.rs) carries
/// `reminder: true`, and every Inbox draws it with a clock in place of its page or question mark
/// (gx-chat-core `work_cards::reminder_of`). Optional and additive: an older client ignores it and
/// keeps its usual mark.
///
/// CDXC:Coordinators 2026-12-07 DECISION:
/// User: "please in the inbox if a ping comes in that's just a reminder give it a clock icon not a
/// page/question icon please". gxserver marks a reminder where it makes the ping; no client
/// guesses from the words. A real page or question keeps its mark.
/// SEE-ALSO: server/src/coordinators/work.rs (`ask_value`), packages/gx-chat-core/src/extras/work_cards/actions.rs
/// (`reminder_of`), apps/desktop/src/app/native_chat/work_cards/look.rs (`row_mark`),
/// apps/mobile/app/src/chat/native/cards/WorkCards.tsx (the row's mark).
pub(crate) const REMINDER_KIND: &str = "reminder";

/// A snooze's end as an ask or a to-do keeps it (`snoozedUntil`).
pub(crate) fn snooze_end_iso(until_ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(until_ms)
        .unwrap_or_default()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// Whether a snooze the user set has run out: the ask is back in the dock by the clock, as a
/// reminder ([`REMINDER_KIND`]). An Unsnooze clears the snooze, so a row the user brought back
/// themselves is not one.
pub(crate) fn snooze_ended(until: Option<&str>) -> bool {
    until.is_some_and(|until| !until.is_empty()) && !is_snooze_active(until)
}

/// Whether an open to-do is only a reminder ([`REMINDER_KIND`]): one Ghostex re-filed, or one
/// whose snooze has ended. Its wire value carries `reminder: true`.
pub(crate) fn is_reminder(item: &NeedsYouItem) -> bool {
    item.kind == REMINDER_KIND || snooze_ended(item.snoozed_until.as_deref())
}

/// A to-do that left the dock, and how.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct SettledItem {
    pub(crate) tag: String,
    pub(crate) title: String,
    /// `answered` (the user's Done, an answer or a Reply), `dismissed` (the user's Dismiss),
    /// `done` (the agent saw it happen) or `dropped` (the agent no longer needs it).
    pub(crate) outcome: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) answer: String,
    /// What the user wrote beside the answer they picked. Additive: an older gxserver drops it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) answer_note: String,
    pub(crate) at: String,
    /// Preserved from the open item so Mark all read Undo can restore a dismissed to-do intact.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) detail: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) command: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) answers: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) recommended: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) opens_chat: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) answer_details: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) asked_at: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) holds: bool,
    /// Preserved from the open item ([`NeedsYouItem::from_autopilot`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) from_autopilot: bool,
    /// Preserved from the open item so Undo / Restore keeps a waiting-window to-do's window tie.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) screen_target: Option<crate::notification_feed::screen_target::ScreenTarget>,
    /// As on the open item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) merge: Option<super::merge_asks::Ask>,
}

/// A to-do style status (`ghostex needs-you status`): a short report that asks nothing, shown under
/// the Inbox's Statuses with a Seen button instead of Done. It never pings, plays no sound and
/// never counts as Needs you, so it lives in its own list: an older client, which reads only
/// `items`, never shows it as an ask.
///
/// CDXC:Coordinators 2026-12-06 DECISION:
/// User: "not all status needs to be a full live page i think sending it as a smaller one can
/// work?", then on the Inbox options page (Q707 "Status card"): "Must look like the ghostex forms/
/// todo when expanded … I would prefer we just reuse the todo mostly with some changes since that
/// one has all my requirements already. So if it's a simple one without images can just be a todo
/// style status not a page you know?". A status without pictures is a to-do's row and floating
/// card under Statuses, with Seen in place of Done; a Live page stays for long reports, mockups,
/// pictures and anything that asks.
/// SEE-ALSO: packages/gx-chat-core/src/extras/inbox_statuses.rs (its rows),
/// server/src/ghostex_cli/needs_you.rs (`needs-you status`).
/// A single primary action link on a status card footer (for example `Open PR #1532`).
/// Additive: older clients ignore it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct StatusAction {
    pub(crate) label: String,
    pub(crate) url: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct StatusNote {
    /// `S3`: its own numbering, never a question tag, since it asks nothing.
    pub(crate) id: String,
    pub(crate) title: String,
    /// Markdown (text, bullets, links, code blocks); pictures are refused.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) detail: String,
    pub(crate) sent_at: String,
    /// The coordinator's thread that sent it, by name, when it came from one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) thread: String,
    /// `<project>:<session>` of that thread, whose name can change. Additive: an older gxserver
    /// drops it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) thread_ref: String,
    /// When the user marked it seen; it stays a day in Recent after that.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) seen_at: String,
    /// Optional status category (`"done"`, `"suggestion"`, or empty). Additive for older clients.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) kind: String,
    /// A suggestion's answer from its card ("Queued", then "Sent", or "Replied: <words>"), set with
    /// `seen_at`.
    /// Additive: an older gxserver drops it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) answer: String,
    /// That answer's message while it is still on its way to the agent (suggestion_answers.rs).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) answer_delivery: Option<AnswerDelivery>,
    /// The coordinator's work item a `Done:` status reports (`W6`), so its card's Copy reference
    /// and Reference in chat point at it. Additive: an older gxserver drops it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) item: String,
    /// Plain-English availability badge (for example `"Ready after next rebuild"`, `"Live in your
    /// app now"`), replacing raw `"Landed: main"` (Q1088). Additive: older clients ignore it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) availability: String,
    /// Collapsed technical details Markdown (PR/commit links, work item ref, internal `--note`),
    /// shown behind a Details toggle (Q1089). Additive: older clients ignore it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) details: String,
    /// Optional single footer action link (for example `"Open PR #1532"`, Q1089). Additive: older
    /// clients ignore it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) action: Option<StatusAction>,
    /// What the agent asked the user to check (`--review`), and why the status is under Review now
    /// (review.rs `settle_why`). Additive: an older gxserver drops them.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) review: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) review_why: String,
    /// It links a pull request that is ready and that the user may merge, so they are asked to
    /// (review.rs `settle_why`, merge_asks.rs).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) awaits_merge: bool,
    /// They were asked before, so asking again makes no sound.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) merge_asked: bool,
    /// The agent said it is only to look at (`--look-only`): never asked to merge. Additive.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) look_only: bool,
    /// Whether it asks nothing and goes under Recent by itself (news.rs).
    #[serde(skip_serializing_if = "super::news::News::is_no")]
    pub(crate) news: super::news::News,
    /// The user said there is nothing to check, so it stays under Finished.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) review_cleared: bool,
    /// The pull requests it links, which keep it under Review while one is open.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) pull_requests: Vec<String>,
    /// What a suggestion is about (gx-protocol `suggestion_types`), empty for one without a type.
    /// Additive: an older gxserver drops it, and the title keeps the word.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) suggestion_type: String,
    /// How much it counts (gx-protocol `suggestion_ratings`), empty for one nobody rated. Additive,
    /// as the one after it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) priority: String,
    /// The user chose that rating, so no agent changes it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) rated_by_user: bool,
    /// The agents that came across this suggestion and what belongs with it, first one first
    /// (suggestion_cards.rs). Additive, as the three after it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) reported_by: Vec<super::suggestion_cards::Report>,
    /// When the user queued it for the agent; empty again once it was sent (suggestion_queue.rs).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) queued_at: String,
    /// The entry of the chat's queue it waits in then, by its row's id.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) queued_in: String,
    /// Until when its new row waits for the Undo of Queue all; the row keeps it (suggestion_queue.rs).
    #[serde(skip)]
    pub(crate) hold_until: String,
    /// Its new row starts paused; the row keeps that (suggestion_queue.rs).
    #[serde(skip)]
    pub(crate) queue_paused: bool,
    /// What the user wrote about it as they queued it, which goes to the agent with it. It stays
    /// when they take it back, so its box opens with the words. Additive.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) comment: String,
    /// Its agent is still asked whether the project has it already (suggestions.rs).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) held: Option<super::suggestions::Held>,
    /// When something joined it that moved it to the top again.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) raised_at: String,
    /// The card the user took it out of.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) apart_from: Option<super::suggestion_cards::Apart>,
}

impl StatusNote {
    /// The user queued it and it has not gone to the agent yet (suggestion_queue.rs).
    pub(crate) fn is_queued(&self) -> bool {
        !self.queued_at.is_empty()
    }

    /// Whether it is an agent's suggestion, which its card answers with Queue it, Reply or Dismiss.
    pub(crate) fn is_suggestion(&self) -> bool {
        self.kind.eq_ignore_ascii_case("suggestion")
            || (self.kind.is_empty()
                && self
                    .title
                    .trim_start()
                    .to_ascii_lowercase()
                    .starts_with("suggestion:"))
    }
}

/// A suggestion answer's message on its way to the agent: retried on its own after a failure,
/// across gxserver restarts, until it lands or the retries run out (`failure`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct AnswerDelivery {
    pub(crate) message: String,
    /// The same id on every attempt, so a slow send that did land is never typed twice.
    pub(crate) request_id: String,
    /// The other suggestions this one message is about, from a gxserver of 2026-12-26 that queued
    /// them outside the chat's queue (suggestion_queue.rs).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) others: Vec<String>,
    pub(crate) attempts: usize,
    /// Epoch ms of the next attempt.
    pub(crate) next_at: i64,
    /// Why the last attempt failed once no retry is left; the user got a ping saying so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) failure: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct NeedsYouRecord {
    /// The highest tag this session's to-dos ever took, so a tag is never given twice.
    pub(crate) last: u64,
    pub(crate) open: Vec<NeedsYouItem>,
    pub(crate) settled: Vec<SettledItem>,
    /// To-do style statuses, unseen and recently seen. Additive: an older gxserver ignores it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) statuses: Vec<StatusNote>,
    /// The highest status number given (`S3` is 3).
    #[serde(skip_serializing_if = "is_zero")]
    pub(crate) status_last: u64,
    /// The Inbox's Review section (review.rs): what was opened there, the pages moved to Finished
    /// with "Nothing to check", and the approvals on their way to the agent.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) review_opened: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) review_cleared_pages: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) approvals: Vec<super::review::Approval>,
    /// The suggestions the user dismissed or answered, newest last, so the same one is not sent
    /// again (suggestions.rs). Additive.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) handled_suggestions: Vec<super::suggestion_cards::Handled>,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

/// Unseen statuses an agent may post in one session (a guard against a looping agent).
const MAX_UNSEEN_STATUSES: usize = 50;
/// Unseen statuses one session holds once Ghostex's own cards are counted too.
const MAX_UNSEEN_CARDS: usize = 100;
/// Seen statuses kept for Recent, newest last, whatever their age.
const SEEN_STATUSES_KEEP: usize = 20;
const MAX_STATUS_DETAIL_CHARS: usize = 4_000;

/// When `at` was, and never for what is no time.
pub(super) fn at_ms(at: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(at).map_or(i64::MIN, |at| at.timestamp_millis())
}

/// How many of these stay, newest first: at least `least`, and what is younger than
/// [`KEPT_FOR_MS`] up to [`KEPT_MOST`].
fn kept(newest_first: impl Iterator<Item = i64>, least: usize) -> usize {
    let oldest = chrono::Utc::now().timestamp_millis() - KEPT_FOR_MS;
    (newest_first.take(KEPT_MOST).enumerate())
        .take_while(|(place, at)| *place < least || *at >= oldest)
        .count()
}

/// Whether `reference` names a to-do style status (`S3`).
pub(crate) fn is_status_reference(reference: &str) -> bool {
    reference
        .strip_prefix(['S', 's'])
        .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
}

impl NeedsYouRecord {
    /// Adds a status, checked: a short title, a Markdown detail with no pictures.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn add_status(
        &mut self,
        title: &str,
        detail: &str,
        thread: &str,
        at: &str,
    ) -> Result<StatusNote, DomainStateError> {
        self.add_status_with_kind(title, detail, thread, at, "")
    }

    pub(crate) fn add_status_with_kind(
        &mut self,
        title: &str,
        detail: &str,
        thread: &str,
        at: &str,
        kind: &str,
    ) -> Result<StatusNote, DomainStateError> {
        // A finished item's card (`item`) is Ghostex's own and takes no room from the agent's.
        let unseen = self
            .statuses
            .iter()
            .filter(|note| note.seen_at.is_empty() && note.item.is_empty())
            .count();
        if unseen >= MAX_UNSEEN_STATUSES {
            return Err(DomainStateError::bad_request(format!(
                "This session already has {MAX_UNSEEN_STATUSES} unseen statuses. Wait for the user to read them."
            )));
        }
        self.add_status_inner(title, detail, thread, at, kind, false)
    }

    /// Adds a card Ghostex posts itself (finished work, a reply's suggestion). It is never refused
    /// for want of room: past `MAX_UNSEEN_CARDS` the oldest unseen one goes to Recent.
    ///
    /// CDXC:Coordinators 2026-12-24 WHY:
    /// GitHub #2130: these cards shared the agent's limit of 50 and nobody was told about the refusal, so once 50 lay unread every newer result was lost without a word.
    pub(crate) fn add_card(
        &mut self,
        title: &str,
        detail: &str,
        thread: &str,
        at: &str,
        kind: &str,
    ) -> Result<StatusNote, DomainStateError> {
        let note = self.add_status_inner(title, detail, thread, at, kind, false)?;
        let unseen = self
            .statuses
            .iter()
            .filter(|note| note.seen_at.is_empty())
            .count();
        if unseen > MAX_UNSEEN_CARDS {
            if let Some(oldest) = self
                .statuses
                .iter_mut()
                .find(|note| note.seen_at.is_empty() && !note.is_suggestion())
            {
                oldest.seen_at = at.to_string();
            }
            self.prune_seen_statuses();
        }
        Ok(note)
    }

    /// Adds a status already marked seen at `at` (logged straight into Inbox > Recent without
    /// creating an unread Finished card, Q1091-Q1092). Never counts against `MAX_UNSEEN_STATUSES`.
    pub(crate) fn add_seen_status_with_kind(
        &mut self,
        title: &str,
        detail: &str,
        thread: &str,
        at: &str,
        kind: &str,
    ) -> Result<StatusNote, DomainStateError> {
        self.add_status_inner(title, detail, thread, at, kind, true)
    }

    fn add_status_inner(
        &mut self,
        title: &str,
        detail: &str,
        thread: &str,
        at: &str,
        kind: &str,
        pre_seen: bool,
    ) -> Result<StatusNote, DomainStateError> {
        let title = title.trim();
        if title.is_empty() {
            return Err(DomainStateError::bad_request(
                "Say what the status is about, as a short title.",
            ));
        }
        if title.chars().count() > MAX_TITLE_CHARS {
            return Err(DomainStateError::bad_request(format!(
                "Keep the title under {MAX_TITLE_CHARS} characters and put the rest in --detail."
            )));
        }
        let detail = detail.trim();
        if detail.contains("![") || detail.contains("<img") {
            return Err(DomainStateError::bad_request(
                "A status holds no pictures. Publish a Live page (`ghostex visual guide`) for a report with pictures or mockups.",
            ));
        }
        if detail.chars().count() > MAX_STATUS_DETAIL_CHARS {
            return Err(DomainStateError::bad_request(format!(
                "Keep --detail under {MAX_STATUS_DETAIL_CHARS} characters. A longer report belongs on a Live page (`ghostex visual guide`)."
            )));
        }
        self.status_last += 1;
        let note = StatusNote {
            id: format!("S{}", self.status_last),
            title: title.to_string(),
            detail: detail.to_string(),
            sent_at: at.to_string(),
            thread: thread.trim().to_string(),
            seen_at: if pre_seen {
                at.to_string()
            } else {
                String::new()
            },
            kind: kind.trim().to_string(),
            suggestion_type: Some(title)
                .filter(|_| kind.trim().eq_ignore_ascii_case("suggestion"))
                .and_then(ghostex_gx_protocol::suggestion_types::of_title)
                .map(|kind| kind.id.to_string())
                .unwrap_or_default(),
            ..StatusNote::default()
        };
        self.statuses.push(note.clone());
        if pre_seen {
            self.prune_seen_statuses();
        }
        Ok(note)
    }

    pub(super) fn prune_seen_statuses(&mut self) {
        // The ones seen longest ago go, wherever they stand in the list: a card seen just now may
        // well be the oldest one. Never one whose answer still has to reach the agent.
        let over = |note: &StatusNote| {
            !note.seen_at.is_empty() && !note.is_queued() && note.answer_delivery.is_none()
        };
        let mut seen: Vec<(i64, String)> = (self.statuses.iter())
            .filter(|note| over(note))
            .map(|note| (at_ms(&note.seen_at), note.id.clone()))
            .collect();
        seen.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        let gone = seen.split_off(kept(seen.iter().map(|(at, _)| *at), SEEN_STATUSES_KEEP));
        (self.statuses).retain(|note| !gone.iter().any(|(_, id)| *id == note.id));
    }

    /// Marks status `id` seen at `at` (`Some`) or unseen again (`None`, the Inbox's Undo). `why` is
    /// what the user said when they dismissed a suggestion. Returns whether it changed.
    pub(crate) fn set_status_seen(&mut self, id: &str, at: Option<&str>, why: &str) -> bool {
        let Some(note) = self
            .statuses
            .iter_mut()
            .find(|note| note.id.eq_ignore_ascii_case(id))
        else {
            return false;
        };
        let now = at.unwrap_or_default().to_string();
        if note.seen_at.is_empty() == now.is_empty() {
            return false;
        }
        note.seen_at = now;
        if at.is_none() {
            note.queued_at.clear();
            note.queued_in.clear();
            note.answer.clear();
            // The user wants it there: it doesn't go back to Recent by itself (news.rs).
            note.news = super::news::News::No;
        }
        if note.is_suggestion() {
            match at {
                Some(at) => {
                    let handled = super::suggestion_cards::Handled::dismissed(note, why, at);
                    self.keep_handled(handled);
                }
                None => self.forget_handled(id),
            }
        }
        self.prune_seen_statuses();
        true
    }

    /// Takes status `id` away. Returns whether one was there.
    pub(crate) fn drop_status(&mut self, id: &str) -> bool {
        let before = self.statuses.len();
        self.statuses
            .retain(|note| !note.id.eq_ignore_ascii_case(id));
        self.statuses.len() != before
    }
}

impl NeedsYouRecord {
    pub(crate) fn of(session: &Value) -> Self {
        session
            .pointer(&format!("/runtimeSettings/{RUNTIME_KEY}"))
            .and_then(|record| serde_json::from_value(record.clone()).ok())
            .unwrap_or_default()
    }

    /// Takes the open to-do `tag` out, settled as `outcome`. `None` when none is open.
    pub(crate) fn settle(
        &mut self,
        tag: &str,
        outcome: &str,
        answer: &str,
        at: &str,
    ) -> Option<NeedsYouItem> {
        let index = self
            .open
            .iter()
            .position(|item| item.tag.eq_ignore_ascii_case(tag))?;
        let item = self.open.remove(index);
        self.settled.push(SettledItem {
            tag: item.tag.clone(),
            title: item.title.clone(),
            outcome: outcome.to_string(),
            answer: answer.chars().take(MAX_ANSWER_CHARS).collect(),
            answer_note: String::new(),
            at: at.to_string(),
            detail: item.detail.clone(),
            command: item.command.clone(),
            answers: item.answers.clone(),
            recommended: item.recommended.clone(),
            opens_chat: item.opens_chat.clone(),
            answer_details: item.answer_details.clone(),
            asked_at: item.asked_at.clone(),
            holds: item.holds,
            from_autopilot: item.from_autopilot,
            screen_target: item.screen_target.clone(),
            merge: item.merge.clone(),
        });
        let keep = kept(
            self.settled.iter().rev().map(|item| at_ms(&item.at)),
            SETTLED_KEEP,
        );
        self.settled.drain(..self.settled.len() - keep);
        Some(item)
    }

    pub(super) fn status_mut(&mut self, id: &str) -> Option<&mut StatusNote> {
        (self.statuses.iter_mut()).find(|note| note.id.eq_ignore_ascii_case(id))
    }

    /// What the open to-do `tag` asks to merge, `None` for any other to-do.
    pub(super) fn merge_of(&self, tag: &str) -> Option<&super::merge_asks::Ask> {
        (self
            .open
            .iter()
            .find(|item| item.tag.eq_ignore_ascii_case(tag)))?
        .merge
        .as_ref()
    }

    /// Whether a merge question stands in for the status, open or, once the user is done with both,
    /// answered (merge_asks.rs).
    pub(super) fn is_asked(&self, note: &StatusNote) -> bool {
        let open = self.open.iter().filter_map(|item| item.merge.as_ref());
        let settled = (self.settled.iter())
            .filter(|_| !note.seen_at.is_empty())
            .filter_map(|item| item.merge.as_ref());
        open.chain(settled).any(|ask| ask.status == note.id)
    }

    /// Snoozes an open to-do until `until` (RFC3339), or clears its snooze when `None`.
    pub(crate) fn set_snoozed(&mut self, tag: &str, until: Option<String>) -> bool {
        let Some(item) = self
            .open
            .iter_mut()
            .find(|item| item.tag.eq_ignore_ascii_case(tag))
        else {
            return false;
        };
        item.snoozed_until = until;
        true
    }

    /// Whether Autopilot handed over the question `tag`, open or settled.
    pub(crate) fn is_from_autopilot(&self, tag: &str) -> bool {
        (self.open.iter())
            .map(|item| (&item.tag, item.from_autopilot))
            .chain((self.settled.iter()).map(|item| (&item.tag, item.from_autopilot)))
            .any(|(known, from_autopilot)| from_autopilot && known.eq_ignore_ascii_case(tag))
    }

    /// Restores a settled to-do back into `open`: a dismissed one (Clear Inbox's Undo, Q4685 A) and,
    /// from the Inbox's Recent Mark as unread, an answered or done one too (gx-chat-core
    /// extras/recent_answers.rs, CDXC:Coordinators 2026-12-08).
    pub(crate) fn restore(&mut self, tag: &str) -> bool {
        if self
            .open
            .iter()
            .any(|item| item.tag.eq_ignore_ascii_case(tag))
        {
            return false;
        }
        let Some(index) = self.settled.iter().rposition(|item| {
            item.tag.eq_ignore_ascii_case(tag)
                && matches!(item.outcome.as_str(), "dismissed" | "answered" | "done")
        }) else {
            return false;
        };
        let settled = self.settled.remove(index);
        self.open.push(NeedsYouItem {
            tag: settled.tag,
            title: settled.title,
            detail: settled.detail,
            command: settled.command,
            answers: settled.answers,
            recommended: settled.recommended,
            opens_chat: settled.opens_chat,
            answer_details: settled.answer_details,
            asked_at: if settled.asked_at.is_empty() {
                settled.at
            } else {
                settled.asked_at
            },
            notified: true,
            snoozed_until: None,
            kind: String::new(),
            holds: settled.holds,
            from_autopilot: settled.from_autopilot,
            screen_target: settled.screen_target,
            merge: settled.merge,
        });
        true
    }

    /// Every open, non-snoozed to-do's verified waiting-window target as `(asked_at, tag, target)`.
    pub(crate) fn open_window_targets(
        &self,
    ) -> Vec<(
        String,
        String,
        crate::notification_feed::screen_target::ScreenTarget,
    )> {
        self.open
            .iter()
            .filter(|item| !is_snooze_active(item.snoozed_until.as_deref()))
            .filter_map(|item| {
                item.screen_target
                    .as_ref()
                    .filter(|t| t.verified && t.window_id.is_some())
                    .map(|t| (item.asked_at.clone(), item.tag.clone(), t.clone()))
            })
            .collect()
    }

    /// Returns the newest open, non-snoozed to-do's `(tag, target)` waiting-window pair, if any.
    pub(crate) fn latest_window_target_with_tag(
        &self,
    ) -> Option<(
        String,
        crate::notification_feed::screen_target::ScreenTarget,
    )> {
        self.open
            .iter()
            .rev()
            .filter(|item| !is_snooze_active(item.snoozed_until.as_deref()))
            .find_map(|item| {
                item.screen_target
                    .as_ref()
                    .filter(|t| t.verified && t.window_id.is_some())
                    .map(|t| (item.tag.clone(), t.clone()))
            })
    }

    /// Clears `screen_target` from any open to-do pointing at `window_id`. Returns whether any
    /// item changed.
    pub(crate) fn clear_window_target(&mut self, window_id: u32) -> bool {
        let mut changed = false;
        for item in &mut self.open {
            if item
                .screen_target
                .as_ref()
                .is_some_and(|t| t.window_id == Some(window_id))
            {
                item.screen_target = None;
                changed = true;
            }
        }
        changed
    }

    /// Keeps what the user wrote beside the answer that just settled a to-do.
    pub(crate) fn note_last_answer(&mut self, note: &str) {
        if let Some(settled) = self.settled.last_mut() {
            settled.answer_note = note.chars().take(MAX_ANSWER_CHARS).collect();
        }
    }

    pub(crate) fn settled_of(&self, tag: &str) -> Option<&SettledItem> {
        self.settled
            .iter()
            .rev()
            .find(|item| item.tag.eq_ignore_ascii_case(tag))
    }
}

/// First words of a to-do title that ask the user to paste, post, send or run something.
const ACT_VERBS: &[&str] = &[
    "paste", "post", "copy", "send", "reply", "run", "type", "enter", "sign in", "open",
];

/// Why a to-do (`needs-you add`, `item ask`) that asks the user to paste, post or run something
/// is refused, or `None` when it may stand: it holds nothing to act on.
///
/// CDXC:Coordinators 2026-11-25 DECISION:
/// A coordinator added "Paste the approved reply to Ajax in #general" with a one-line detail and
/// put the reply and its link only in its chat answer; the user reads Needs you on its own, often
/// on the phone, so the to-do was useless there. User: "there's a description field for these
/// needs you/pings WHY NOT USE IT". On the needs-you-detail page (Q4860 "Refuse") the user chose a
/// refusal over a warning, since the playbook rule alone had not held. So a to-do (no answers, or
/// only Done) whose title starts with paste, post, copy, send, reply, run, type, enter, sign in or
/// open is refused unless its detail holds a ``` block, a link or inline `code`, or it has a
/// command. A decision question with real answers ("Send the release?" Send / Hold) passes.
/// SEE-ALSO: server/src/coordinators/work.rs (`handle_work_request` "ask" arm),
/// server/src/coordinators/user_handoff.rs (the guard this one is modelled on),
/// server/src/coordinators/playbook.md ("Asking the user", Description bullet).
pub(crate) fn paste_refusal(
    title: &str,
    detail: &str,
    command: &str,
    answers: &[String],
) -> Option<String> {
    let is_todo = answers
        .iter()
        .map(|answer| answer.trim().trim_start_matches('*').trim())
        .filter(|answer| !answer.is_empty())
        .all(|answer| answer.eq_ignore_ascii_case("done"));
    if !is_todo || !command.trim().is_empty() {
        return None;
    }
    let words: Vec<String> = title
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .take(2)
        .map(str::to_lowercase)
        .collect();
    let first = words.first()?;
    let two = words.join(" ");
    ACT_VERBS
        .iter()
        .find(|verb| **verb == first.as_str() || **verb == two.as_str())?;
    let has_link = detail.contains("http://") || detail.contains("https://");
    let has_code = detail.contains("```") || detail.matches('`').count() >= 2;
    if has_link
        || has_code
        || ghostex_gx_chat_core::transcript::native_markdown::ask_detail_has_file_link(detail)
    {
        return None;
    }
    let lead = title.split_whitespace().next().unwrap_or(title);
    Some(format!(
        "\"{lead} …\" asks the user to act, but --detail holds no text, link or command for it. Put the text to paste in a ``` block in --detail (and the link where it goes), or the link or `command` itself, or pass --command, so the user can do it from Details."
    ))
}

/// What `needs-you add` asks for.
#[derive(Default)]
pub(crate) struct NewItem {
    pub(crate) title: String,
    pub(crate) detail: String,
    pub(crate) command: String,
    pub(crate) answers: Vec<String>,
    /// `--recommended`: one of `answers`, starred on its button.
    pub(crate) recommended: String,
    /// `--answer-detail "<label>=<text>"` values; `checked` turns them into one per answer
    /// (answer_details.rs) and `add` stores them.
    pub(crate) answer_details: Vec<String>,
    /// `--free-text`: the user answers in their own words, so a question with no answers stands.
    pub(crate) free_text: bool,
    /// `--holds`: for a coordinator's thread, marks the work item as Blocked until answered.
    pub(crate) holds: bool,
    /// `--window <id or app>`: server-verified waiting window for this to-do's notification.
    pub(crate) screen_target: Option<crate::notification_feed::screen_target::ScreenTarget>,
}

impl NewItem {
    pub(crate) fn checked(self) -> Result<Self, DomainStateError> {
        let title = self.title.trim().to_string();
        if title.is_empty() {
            return Err(DomainStateError::bad_request(
                "Say what the user should do, as a short title.",
            ));
        }
        if title.chars().count() > MAX_TITLE_CHARS {
            return Err(DomainStateError::bad_request(format!(
                "Keep the title under {MAX_TITLE_CHARS} characters and put the rest in --detail."
            )));
        }
        let answers: Vec<String> = self
            .answers
            .iter()
            .map(|answer| answer.trim().to_string())
            .filter(|answer| !answer.is_empty())
            .collect();
        if answers.len() > MAX_ANSWERS {
            return Err(DomainStateError::bad_request(format!(
                "Offer at most {MAX_ANSWERS} answers."
            )));
        }
        if self.screen_target.is_none() {
            if let Some(refusal) = paste_refusal(&title, &self.detail, &self.command, &answers) {
                return Err(DomainStateError::bad_request(refusal));
            }
        }
        // Never allow `needs-you add` (including worker threads) to create a separate Inbox ping
        // pointing at a Live page or linking `/visual/<id>`: put the question inside the Live page
        // itself (CDXC:Coordinators 2026-12-15 DECISION on G6vgz.Q1609 in ask_guard.rs). A card
        // that asks nothing may show a page the user already had.
        let asks = self.free_text || !answers.is_empty();
        if !crate::coordinators::shows_live_page(&self.detail, asks) {
            if let Some(refusal) = crate::coordinators::live_page_pointer_refusal(
                [&title, &self.detail, &self.command]
                    .into_iter()
                    .chain(&answers)
                    .chain(&self.answer_details)
                    .map(String::as_str),
            ) {
                return Err(DomainStateError::bad_request(refusal));
            }
        }
        // A decision gets its choices as answer buttons, never typed into --detail (the why is at
        // `decision_title_refusal`).
        if let Some(refusal) =
            crate::coordinators::decision_title_refusal(&title, &answers, self.free_text)
        {
            return Err(DomainStateError::bad_request(refusal));
        }
        if let Some(refusal) =
            crate::coordinators::choices_refusal(&self.detail, &answers, self.free_text)
        {
            return Err(DomainStateError::bad_request(refusal));
        }
        let answered = self.free_text || crate::coordinators::has_choices(&answers);
        if let Some(refusal) =
            crate::coordinators::card_words_refusal(&title, &self.detail, answered)
        {
            return Err(DomainStateError::bad_request(refusal));
        }
        // Dense walls of text or long explanations belong on a Live page instead of a ping card
        // (CDXC:Coordinators 2026-12-15 DECISION on G6vgz.Q1583 in ask_guard.rs).
        if let Some(refusal) =
            crate::coordinators::detail_readability_refusal(&self.detail, "--detail")
        {
            return Err(DomainStateError::bad_request(refusal));
        }
        if let Some(refusal) = command_refusal(&self.command) {
            return Err(DomainStateError::bad_request(refusal));
        }
        let detail_chars = self.detail.trim().chars().count();
        if detail_chars > MAX_DETAIL_CHARS {
            return Err(DomainStateError::bad_request(format!(
                "--detail has {detail_chars} characters and the most is {MAX_DETAIL_CHARS}. Nothing was added. Save a long script or text as a file and link it in --detail, or put it on a Live page (`ghostex visual guide`)."
            )));
        }
        let recommended = self.recommended.trim();
        let recommended = if recommended.is_empty() {
            String::new()
        } else if let Some(answer) = answers
            .iter()
            .find(|answer| answer.eq_ignore_ascii_case(recommended))
        {
            answer.clone()
        } else if answers.is_empty() {
            return Err(DomainStateError::bad_request(
                "--recommended names one of the answers: pass each choice as --answer \"<label>\" too.",
            ));
        } else {
            return Err(DomainStateError::bad_request(format!(
                "--recommended \"{recommended}\" is not one of the answers ({}). Name one of them exactly.",
                answers.join(", ")
            )));
        };
        let answer_details =
            super::answer_details::checked_answer_details(&self.answer_details, &answers)
                .map_err(DomainStateError::bad_request)?;
        Ok(Self {
            title,
            answer_details: super::answer_details::answer_detail_params(&answer_details),
            detail: self.detail.trim().to_string(),
            command: self.command.trim().to_string(),
            answers,
            recommended,
            free_text: self.free_text,
            holds: self.holds,
            screen_target: self.screen_target,
        })
    }
}

/// Adds `new` to `record` with the tag after `floor` (the session's highest Q tag anywhere else).
pub(crate) fn add(
    record: &mut NeedsYouRecord,
    new: NewItem,
    floor: u64,
    at: &str,
) -> Result<NeedsYouItem, DomainStateError> {
    if record.open.len() >= MAX_OPEN {
        return Err(DomainStateError::bad_request(format!(
            "This session already has {MAX_OPEN} open to-dos for the user. Clear the ones done with `ghostex needs-you done Q<n>` or `drop Q<n>` first."
        )));
    }
    let number = record.last.max(floor) + 1;
    record.last = number;
    let answer_details =
        super::answer_details::checked_answer_details(&new.answer_details, &new.answers)
            .unwrap_or_default();
    let item = NeedsYouItem {
        tag: format!("Q{number}"),
        title: new.title,
        detail: new.detail,
        command: new.command,
        answers: new.answers,
        answer_details,
        opens_chat: Vec::new(),
        recommended: new.recommended,
        asked_at: at.to_string(),
        notified: false,
        snoozed_until: None,
        kind: String::new(),
        holds: new.holds,
        from_autopilot: false,
        screen_target: new.screen_target,
        merge: None,
    };
    record.open.push(item.clone());
    Ok(item)
}

/// One writer at a time, so two `needs-you add` calls never take the same tag or lose a row.
pub(crate) fn write_lock() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Saves `record` into the session's `runtimeSettings`, with the queued suggestions' entries in the
/// chat's queue (suggestion_queue.rs). Returns whether a row changed.
pub(crate) fn write(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    record: &NeedsYouRecord,
) -> Result<bool, DomainStateError> {
    let save = |db: &rusqlite::Connection, record: &NeedsYouRecord| {
        let value = serde_json::to_string(record).unwrap_or_else(|_| "{}".to_string());
        let changed = db.execute(
            &format!(
                "UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.{RUNTIME_KEY}', json(?3)) WHERE projectId = ?1 AND sessionId = ?2"
            ),
            rusqlite::params![project_id, session_id, value],
        )
        .map(|changed| changed > 0)
        .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
        crate::inbox_deliveries::note_statuses(db, (project_id, session_id), &record.statuses)
            .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
        Ok::<bool, DomainStateError>(changed)
    };
    crate::session_chat_queue::with_write_tx(db, |db| {
        let kept = super::suggestion_queue::with_entries(db, (project_id, session_id), record)?;
        save(db, kept.as_ref().unwrap_or(record))
    })
}

/// Whether `until` is a future RFC3339 timestamp right now.
pub(crate) fn is_snooze_active(until: Option<&str>) -> bool {
    let Some(until) = until.filter(|s| !s.is_empty()) else {
        return false;
    };
    chrono::DateTime::parse_from_rfc3339(until)
        .map(|dt| dt.with_timezone(&chrono::Utc) > chrono::Utc::now())
        .unwrap_or(false)
}

/// Whether the session has a to-do or a to-do style status the Inbox may list.
pub(crate) fn has_any(session: &Value) -> bool {
    if crate::autopilot::never_asks(session) {
        return false;
    }
    let record = NeedsYouRecord::of(session);
    !record.open.is_empty()
        || (record.statuses.iter()).any(|note| note.seen_at.is_empty() && !note.is_held())
}

/// How many to-dos wait on the user in this session (the pink dot counts them; snoozed ones stay out).
pub(crate) fn open_count(session: &Value) -> usize {
    waiting_items(session).len()
}

/// The tags of a stored session's open to-dos, snoozed ones too.
pub(crate) fn open_tags(session: &Value) -> Vec<String> {
    (NeedsYouRecord::of(session).open.into_iter())
        .map(|item| item.tag)
        .collect()
}

/// The to-dos [`open_count`] counts, in the order they were asked.
pub(crate) fn waiting_items(session: &Value) -> Vec<&Value> {
    if crate::autopilot::never_asks(session) {
        return Vec::new();
    }
    // A to-do whose Inbox ping was marked read (`needs-you:<tag>`) leaves the pink dot's count too
    // (gx-chat-core extras/inbox_pings.rs, where the decision lives).
    let read: Vec<String> = crate::session_chat_open_questions::read_ping_keys(session)
        .into_iter()
        .filter_map(|key| key.strip_prefix("needs-you:").map(str::to_ascii_uppercase))
        .collect();
    session
        .pointer(&format!("/runtimeSettings/{RUNTIME_KEY}/open"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|item| !is_snooze_active(item.get("snoozedUntil").and_then(Value::as_str)))
        .filter(|item| {
            let tag = item.get("tag").and_then(Value::as_str).unwrap_or_default();
            tag.is_empty() || !read.iter().any(|known| known.eq_ignore_ascii_case(tag))
        })
        .collect()
}

/// Whether a to-do of this session was waiting on the user at `since_ms` (epoch ms): one still
/// open (snoozed ones included) or one settled since. Each is a ping the user can answer
/// (coordinators/drift.rs, the unpinged Needs you reminder).
pub(crate) fn had_open_since(session: &Value, since_ms: i64) -> bool {
    let record = NeedsYouRecord::of(session);
    !record.open.is_empty()
        || record.settled.iter().any(|item| {
            chrono::DateTime::parse_from_rfc3339(&item.at)
                .map_or(true, |at| at.timestamp_millis() >= since_ms)
        })
}

/// Tags (`Q12`, uppercased) of to-dos on `session` that are open now or were settled at/after
/// `since_ms`, for validating Q-tag claims in coordinator replies (Q675).
pub(crate) fn open_or_recent_todo_tags(session: &Value, since_ms: Option<i64>) -> Vec<String> {
    let record = NeedsYouRecord::of(session);
    let mut tags: Vec<String> = record
        .open
        .iter()
        .map(|item| item.tag.to_ascii_uppercase())
        .filter(|tag| !tag.is_empty())
        .collect();
    if let Some(since_ms) = since_ms {
        for item in &record.settled {
            let recent = chrono::DateTime::parse_from_rfc3339(&item.at)
                .map_or(true, |at| at.timestamp_millis() >= since_ms);
            if recent && !item.tag.is_empty() {
                tags.push(item.tag.to_ascii_uppercase());
            }
        }
    }
    tags
}

/// The open to-dos (and recently settled ones for the Answered drawer) as a chat frame carries them (`needsYou`).
pub(crate) fn frame_value(record: &NeedsYouRecord) -> Value {
    json!({
        "items": record.open.iter().map(|item| {
            let mut value = json!({
                "tag": item.tag,
                "title": item.title,
                "detail": item.detail,
                "command": item.command,
                "answers": item.answers,
                "askedAt": item.asked_at,
            });
            if !item.recommended.is_empty() {
                value["recommended"] = json!(item.recommended);
            }
            if !item.answer_details.is_empty() {
                value["answerDetails"] = json!(item.answer_details);
            }
            if !item.opens_chat.is_empty() {
                value["opensChat"] = json!(item.opens_chat);
            }
            if let Some(ask) = &item.merge {
                value["merges"] = json!(ask.pull_requests);
                value["thread"] = json!(ask.thread);
                value["threadRef"] = json!(ask.thread_ref);
            }
            if is_snooze_active(item.snoozed_until.as_deref()) {
                if let Some(until) = &item.snoozed_until {
                    value["snoozedUntil"] = json!(until);
                }
            }
            if is_reminder(item) {
                value["reminder"] = json!(true);
            }
            value
        }).collect::<Vec<_>>(),
        // A settled to-do's details, command and choices feed its read-only view in the dock's
        // Recent drawer (gx-chat-core extras/recent_answers.rs). Additive: older clients ignore
        // them.
        "settled": record.settled.iter().map(|item| {
            let mut value = json!({
                "tag": item.tag,
                "title": item.title,
                "outcome": item.outcome,
                "answer": item.answer,
                "at": item.at,
            });
            for (key, words) in [
                ("detail", &item.detail),
                ("command", &item.command),
                ("answerNote", &item.answer_note),
            ] {
                if !words.is_empty() {
                    value[key] = json!(words);
                }
            }
            if !item.answers.is_empty() {
                value["answers"] = json!(item.answers);
            }
            if !item.answer_details.is_empty() {
                value["answerDetails"] = json!(item.answer_details);
            }
            // Recent offers no Mark as unread for it.
            if super::merge_asks::stays_done(item) {
                value["staysDone"] = json!(true);
            }
            value
        }).collect::<Vec<_>>(),
        // To-do style statuses (`StatusNote`), unseen and recently seen: the Inbox's Statuses
        // section and Recent (gx-chat-core extras/inbox_statuses.rs). A key of its own, so an
        // older client, which reads `items` only, never shows one as an ask.
        "statuses": record.statuses.iter().filter(|note| !note.is_held() && !record.is_asked(note)).map(|note| {
            let mut value = json!({
                "id": note.id,
                "title": note.title,
                "sentAt": note.sent_at,
            });
            for (key, words) in [
                ("detail", &note.whole_detail()),
                ("thread", &note.thread),
                ("threadRef", &note.thread_ref),
                ("seenAt", &note.seen_at),
                ("kind", &note.kind),
                ("answer", &note.answer),
                ("item", &note.item),
                ("availability", &note.availability),
                ("details", &note.details),
                ("review", &note.review),
                ("reviewWhy", &note.review_why),
                ("suggestionType", &note.suggestion_type),
                ("priority", &note.priority),
            ] {
                if !words.is_empty() {
                    value[key] = json!(words);
                }
            }
            if note.awaits_merge {
                value["awaitsMerge"] = json!(true);
            }
            if let Some(action) = note
                .action
                .as_ref()
                .filter(|action| !action.label.trim().is_empty() && !action.url.trim().is_empty())
            {
                value["action"] = json!({
                    "label": action.label,
                    "url": action.url,
                });
            }
            // How many agents came across the same thing, when more than one did, and what the
            // card holds beside its own words (suggestion_cards.rs).
            if note.times() > 1 {
                value["times"] = json!(note.times());
            }
            if let Some(reports) = note.reports_json(&record.statuses) {
                value["reports"] = reports;
                value["words"] = json!(note.detail);
            }
            if note.is_queued() {
                value["queuedAt"] = json!(note.queued_at);
                value["queuedIn"] = json!(note.queued_in);
            }
            if !note.comment.is_empty() && (note.is_queued() || note.seen_at.is_empty()) {
                value["comment"] = json!(note.comment);
            }
            if !note.raised_at.is_empty() {
                value["raisedAt"] = json!(note.raised_at);
            }
            // This gxserver takes a suggestion's Queue it and Reply (`op: "do" | "reply"`), so its
            // card offers them; an older one never says so and its card keeps Seen.
            if note.is_suggestion() && note.seen_at.is_empty() {
                value["answerable"] = json!(true);
            }
            // This gxserver takes a Reply on any unseen status (`op: "reply"`,
            // suggestion_answers.rs), so every status card offers Reply; an older one never says so.
            if note.seen_at.is_empty() {
                value["replyable"] = json!(true);
            }
            value
        }).collect::<Vec<_>>(),
        // This gxserver queues suggestions (suggestion_queue.rs), and answers Queue it and Take back
        // with the queue they changed.
        "queuesSuggestions": true,
        "answersWithQueue": true,
        // Queue it takes the user's comment (`op: "do"` with `text`); an older one would drop it.
        "queueComments": true,
        // Queue it takes `paused`; an older one would send what the user wanted kept.
        "queuesPaused": true,
        // This gxserver sends a Reply from Recent to whoever asked (recent_reply.rs).
        "repliesFromRecent": true,
        // This gxserver keeps why the user dismissed a suggestion (`op: "seen"` with `text`).
        "dismissReasons": true,
        // This gxserver takes the user's own rating of a suggestion (`op: "rate"`).
        "ratesSuggestions": true,
        // This gxserver keeps the Inbox's Review section (review.rs); an older one never says so
        // and its clients offer no Approve.
        "review": {
            "opened": record.review_opened,
            "clearedPages": record.review_cleared_pages,
        },
    })
}
