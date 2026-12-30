//! What a section of the Inbox does with all of its rows at once: Merge everything and Dismiss all for
//! the pings (`inbox_dismiss_all` in gx-chat-core says which ones merge), Mark all seen for Review,
//! Clear all for what is finished, Queue all and Dismiss all for the suggestions
//! (the user's words: `queue_all_action` in gx-chat-core extras/suggestion_queue.rs), and Remove
//! for answers to chats that were deleted. Every one takes its rows away behind one Undo
//! (`take_many.rs`). Which ones a place offers is `offered`, so the whole Inbox and a project read
//! the same everywhere.
//!
//! CDXC:Inbox 2026-12-26 DECISION:
//! User (W1063), of what a section can do at once and of answers to chats that are gone: "the same everywhere", and an answer that was never sent may be "remove"d (which button stands on a heading: `clear_button` in native_inbox/parts.rs). The ⋯
//! rows have icons, and Mute project has no line under it ("It's clear what it does"). Supersedes the 2026-12-25 rule that
//! such an answer could only be shown and copied.
//! SEE-ALSO: the phone's src/inbox/clearAll.ts and src/inbox/dismissAll.ts.

use ghostex_gx_chat_core::extras::inbox_dismiss_all::{
    MERGE_ALL, PressCount, merge_of, merging_label, stays,
};
use ghostex_gx_core::{InboxProject, MachineId, SessionKey};
use ghostex_gx_protocol::suggestion_types::{DISMISS_ALL, QUEUE_ALL, QUEUED};
use serde_json::{Value, json};

use super::take_many::Picked;
use super::{INBOX_REMOVE_ANSWERS, InboxItemRef};
use crate::GhostexGpuiApp;
use ghostex_gx_chat_core::extras::{inbox_hints, inbox_review};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InboxSweep {
    MergePings,
    DismissPings,
    SeeReview,
    ClearFinished,
    QueueSuggestions,
    DismissSuggestions,
    RemoveAnswers,
}

impl InboxSweep {
    /// The ones a ⋯ offers, in the order the list shows what they are for. The suggestions, which
    /// are every project's, have theirs in their own ⋯.
    const IN_MENU: [Self; 5] = [
        Self::MergePings,
        Self::DismissPings,
        Self::SeeReview,
        Self::ClearFinished,
        Self::RemoveAnswers,
    ];
    pub(crate) const FOR_SUGGESTIONS: [Self; 2] =
        [Self::QueueSuggestions, Self::DismissSuggestions];
    const ALL: [Self; 7] = [
        Self::MergePings,
        Self::DismissPings,
        Self::SeeReview,
        Self::ClearFinished,
        Self::QueueSuggestions,
        Self::DismissSuggestions,
        Self::RemoveAnswers,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::DismissPings => "dismissPings",
            Self::MergePings => "mergePings",
            Self::SeeReview => "seeReview",
            Self::ClearFinished => "clearFinished",
            Self::QueueSuggestions => "queueSuggestions",
            Self::DismissSuggestions => "dismissSuggestions",
            Self::RemoveAnswers => "removeAnswers",
        }
    }

    pub(crate) fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|sweep| sweep.name() == name)
    }

    /// Its row in a ⋯: the words and the icon.
    pub(crate) fn menu_row(self) -> (&'static str, &'static str) {
        match self {
            Self::DismissPings => ("Dismiss all pings", "x"),
            Self::MergePings => (MERGE_ALL, "git-merge"),
            Self::SeeReview => ("Mark all in Review as seen", "checks"),
            Self::ClearFinished => ("Clear all finished", "circle-check"),
            Self::QueueSuggestions => (QUEUE_ALL, "playlist-add"),
            Self::DismissSuggestions => (DISMISS_ALL, "x"),
            Self::RemoveAnswers => ("Remove all answers not sent", "trash"),
        }
    }

    /// What it does, said on hover, over the `count` rows it would take.
    pub(crate) fn hint(self, count: usize) -> String {
        let hint = match self {
            Self::MergePings => return inbox_hints::pings_merge(count),
            Self::DismissPings => inbox_hints::PINGS_DISMISS,
            Self::SeeReview => inbox_hints::REVIEW_SEEN,
            Self::ClearFinished => inbox_hints::FINISHED_CLEAR,
            Self::QueueSuggestions => inbox_hints::SUGGESTIONS_QUEUE,
            Self::DismissSuggestions => inbox_hints::SUGGESTIONS_DISMISS,
            Self::RemoveAnswers => inbox_hints::ANSWERS_REMOVE,
        };
        hint.to_string()
    }

    fn rows(self, project: &InboxProject) -> &[Value] {
        match self {
            Self::MergePings | Self::DismissPings | Self::RemoveAnswers => &project.pings,
            Self::SeeReview => &project.review,
            Self::ClearFinished => &project.finished,
            Self::QueueSuggestions | Self::DismissSuggestions => &project.suggestions,
        }
    }

    /// What the row's computer is told for it; `None` for one that stays.
    pub(super) fn command(self, row: &Value) -> Option<Value> {
        let command = match self {
            // A saved answer is kept to copy; no chat waits for it.
            Self::DismissPings if row["kind"] == "savedAnswer" || stays(row).is_some() => {
                return None;
            }
            Self::RemoveAnswers => return (row["removable"] == true).then_some(Value::Null),
            Self::DismissPings => &row["dismiss"]["command"],
            Self::MergePings => merge_of(row)?,
            // What waits for a merge has its own yes or no.
            Self::SeeReview if inbox_review::merges(row) => return None,
            // A computer whose Ghostex is from before the queue has none.
            Self::QueueSuggestions => {
                let mut answers = row["answers"].as_array().into_iter().flatten();
                &answers.find(|answer| answer["queues"] == true)?["command"]
            }
            Self::SeeReview | Self::ClearFinished | Self::DismissSuggestions => &row["read"],
        };
        (command.is_object() && row["busy"] != true).then(|| command.clone())
    }

    /// The Undo line's words.
    fn words(self, count: usize) -> String {
        let one = count == 1;
        match self {
            Self::DismissPings if one => "1 ping dismissed".to_string(),
            Self::DismissPings => format!("{count} pings dismissed"),
            Self::MergePings => merging_label(count),
            Self::SeeReview => format!("{count} marked seen"),
            Self::ClearFinished => format!("{count} finished cleared"),
            Self::QueueSuggestions if one => "1 suggestion queued".to_string(),
            Self::QueueSuggestions => format!("{count} suggestions queued"),
            Self::DismissSuggestions if one => "1 suggestion dismissed".to_string(),
            Self::DismissSuggestions => format!("{count} suggestions dismissed"),
            Self::RemoveAnswers if one => "1 answer removed".to_string(),
            Self::RemoveAnswers => format!("{count} answers removed"),
        }
    }

    /// Over why some of them are back.
    pub(super) fn failed(self, count: usize) -> String {
        let were = if count == 1 { "was" } else { "were" };
        let of = |one: &str, many: &str| if count == 1 { one } else { many }.to_string();
        match self {
            Self::DismissPings => format!("{count} {} {were} not dismissed", of("ping", "pings")),
            Self::MergePings => format!("{count} {were} not merged"),
            Self::SeeReview => format!("{count} {were} not marked seen"),
            Self::ClearFinished => format!("{count} finished could not be cleared"),
            Self::QueueSuggestions => format!(
                "{count} {} {were} not queued",
                of("suggestion", "suggestions")
            ),
            Self::DismissSuggestions => format!(
                "{count} {} {were} not dismissed",
                of("suggestion", "suggestions")
            ),
            Self::RemoveAnswers => {
                format!("{count} {} {were} not removed", of("answer", "answers"))
            }
        }
    }
}

/// What the Undo line says once `row`, a suggestion, was queued: it waits at its chat's own chat box
/// (CDXC:Coordinators 2026-12-27 in server/src/session_needs_you/suggestion_queue.rs), which is not
/// on the screen here, so the line names the chat.
pub(crate) fn queued_in(row: &Value) -> String {
    match row["chat"].as_str().map(str::trim) {
        // ": " starts the item's title in the line (native_inbox/render.rs `render_done`).
        Some(chat) if !chat.is_empty() => {
            format!("{QUEUED} in {}", chat.replace(": ", ":\u{a0}"))
        }
        _ => QUEUED.to_string(),
    }
}

/// What a ⋯ over `projects` offers: what there is something for.
pub(crate) fn offered<'a>(
    projects: impl Iterator<Item = &'a InboxProject> + Clone,
) -> Vec<InboxSweep> {
    InboxSweep::IN_MENU
        .into_iter()
        .filter(|sweep| projects.clone().any(|project| can_sweep(project, *sweep)))
        .collect()
}

pub(crate) fn can_sweep(project: &InboxProject, sweep: InboxSweep) -> bool {
    sweep_count(project, sweep) > 0
}

/// How many rows of `project` it would take.
pub(crate) fn sweep_count(project: &InboxProject, sweep: InboxSweep) -> usize {
    (sweep.rows(project).iter())
        .filter(|row| sweep.command(row).is_some())
        .count()
}

/// The pings of `project` that Merge everything counted: its press takes these and no others, so one
/// that comes while the ⋯ is open, or asks for something else by then, waits for its own yes.
pub(crate) fn merge_picks(project: &InboxProject) -> Vec<Value> {
    (project.pings.iter())
        .filter(|row| InboxSweep::MergePings.command(row).is_some())
        .map(|row| pick_of(project, row))
        .collect()
}

fn pick_of(project: &InboxProject, row: &Value) -> Value {
    json!([
        project.machine.remote_id(),
        project.project_id,
        row["sessionId"],
        row["id"],
        row["offer"],
    ])
}

/// Whether Mark all pings as read would do anything. An older gxserver cannot be asked.
pub(crate) fn can_read_pings(project: &InboxProject) -> bool {
    project.marks_pings_read && project.unread > 0
}

fn is(project: &InboxProject, of: &Option<(MachineId, String)>) -> bool {
    of.as_ref()
        .is_none_or(|(machine, id)| project.machine == *machine && project.project_id == *id)
}

impl GhostexGpuiApp {
    /// Takes what `sweep` is for out of the list, of `project` (its computer and id) or of all the
    /// projects shown, behind one Undo. Merge everything takes the `picks` it counted
    /// ([`merge_picks`]).
    pub(crate) fn gx_store_sweep_inbox(
        &mut self,
        sweep: InboxSweep,
        project: Option<(MachineId, String)>,
        picks: &[Value],
        cx: &mut gpui::Context<Self>,
    ) {
        let list = self.gx_store.inbox.list();
        let mut pings = PressCount::default();
        let mut picked = Vec::new();
        for shown in list.shown().filter(|shown| is(shown, &project)) {
            for row in sweep.rows(shown) {
                if sweep == InboxSweep::MergePings && !picks.contains(&pick_of(shown, row)) {
                    continue;
                }
                if sweep == InboxSweep::DismissPings && row["kind"] != "savedAnswer" {
                    pings.add(row);
                }
                if let Some(command) = sweep.command(row) {
                    let session = SessionKey {
                        machine: shown.machine.clone(),
                        project_id: shown.project_id.clone(),
                        session_id: row["sessionId"].as_str().unwrap_or_default().to_string(),
                    };
                    picked.push(Picked::new(session, row, command));
                }
            }
        }
        let words = match sweep {
            InboxSweep::DismissPings => match pings.stayed() {
                stayed if stayed.is_empty() => pings.label(),
                stayed => format!("{}. {stayed}", pings.label()),
            },
            _ => sweep.words(picked.len()),
        };
        if picked.is_empty() && sweep == InboxSweep::MergePings {
            return;
        }
        self.gx_store_take_many(sweep, picked, words, cx);
    }

    /// Takes one answer to a deleted chat out of the list. Its computer keeps the words.
    pub(crate) fn gx_store_remove_inbox_answer(
        &mut self,
        session: SessionKey,
        row: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let sweep = InboxSweep::RemoveAnswers;
        let picked = vec![Picked::new(session, row, Value::Null)];
        self.gx_store_take_many(sweep, picked, sweep.words(1), cx);
    }

    /// Marks the pings of `project`, or of all the projects shown, as read. They stay in the list.
    pub(crate) fn gx_store_read_inbox_pings(
        &mut self,
        project: Option<(MachineId, String)>,
        cx: &mut gpui::Context<Self>,
    ) {
        let list = self.gx_store.inbox.list();
        for shown in (list.shown()).filter(|shown| is(shown, &project) && can_read_pings(shown)) {
            let params = json!({ "op": "markPingsRead", "projectId": shown.project_id });
            let machine = shown.machine.clone();
            self.gx_store_update_inbox(machine, params, "Pings not marked as read", cx);
        }
    }
}

/// The call that takes the answers of one computer out of its list.
pub(super) fn remove_answers(items: &[InboxItemRef]) -> Value {
    let ids: Vec<&str> = items.iter().map(|item| item.item.as_str()).collect();
    json!({ "op": INBOX_REMOVE_ANSWERS, "items": ids, "removed": true })
}
