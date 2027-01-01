//! The Inbox of every project as this app holds it: each computer's own list (gxserver
//! server/src/inbox_list), joined by gx-core `inbox_list.rs` for the sidebar's Inbox row
//! (native_sidebar/inbox_row.rs) and the page it opens (app/native_inbox/).
//!
//! A computer's list is read when its stream goes live and whenever its daemon announces
//! `inboxChanged`. A click on a row leaves the list at once; gxserver waits out the Undo and sends
//! the answer, so closing the app never loses it.
//! Several at once is the exception (`take_many.rs`).

mod approvals;
mod asked;
mod choices;
mod clear_all;
mod machines;
mod on_record;
mod rating;
mod run;
mod secret;
mod sign_in;
mod snooze_all;
mod take_many;
mod undo_after;

use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use ghostex_gx_core::{
    INBOX_READ_ENDPOINT, INBOX_UPDATE_ENDPOINT, InboxList, InboxMark, MachineId, MachineInbox,
    ProjectKey, SessionKey, joined_inbox, same_project_keys, sidebar_project_order,
};
use serde_json::{Value, json};
use web_time::{Duration, Instant};

pub(crate) use asked::PageAsk;
pub(crate) use clear_all::{
    InboxSweep, can_read_pings, can_sweep, merge_picks, offered, queued_in, sweep_count,
};
pub(crate) use on_record::{
    can_be_undone as inbox_answer_can_be_undone, chat_opened as inbox_chat_opened,
};
pub(crate) use run::InboxWrite;
pub(crate) use snooze_all::SnoozeSection;
pub(crate) use undo_after::watch_inbox_page;

use super::gx_rpc;
use crate::GhostexGpuiApp;
use crate::app::model::GpuiRemoteGxserverRequestTarget;
use crate::app::window::toast::UndoClock;

/// How long an answer can be taken back: as long as Unsend is set to (Settings > Chat), five seconds
/// while it is off, as in a chat's own Inbox (gx-chat-core `inbox_catch_up/held.rs`). What tells no agent
/// (Seen, Snooze, Dismiss) has at least the five seconds it always had.
fn undo_for(answers: &[InboxAnswer]) -> Duration {
    const QUIET: Duration = Duration::from_millis(5_000);
    let setting = Duration::from_millis(crate::app::gx_chat::undo_wait_ms());
    let quiet =
        |answer: &InboxAnswer| ghostex_gx_chat_core::extras::inbox_undo::is_quiet(&answer.command);
    if answers.iter().all(quiet) {
        setting.max(QUIET)
    } else {
        setting
    }
}

/// How long a press that takes many rows can be taken back from the list, as in the chat
/// (gx-chat-core `UNDO_TOAST_MS`) and on the phone; in Catch up, as long as it is open.
fn undo_many() -> Duration {
    const MANY: Duration = Duration::from_millis(8_000);
    Duration::from_millis(crate::app::gx_chat::undo_wait_ms()).max(MANY)
}
/// How soon a list that could not be read is asked for again, and the longest it comes to wait.
const RETRY_FIRST: Duration = Duration::from_secs(2);
const RETRY_LONGEST: Duration = Duration::from_secs(60);

/// Takes answers to deleted chats out of a computer's list, for good or until it is undone.
const INBOX_REMOVE_ANSWERS: &str = "removeAnswers";

/// Why nothing can go to a computer now.
const OUT_OF_REACH: [&str; 2] = [
    "This computer is offline.",
    "This computer could not be reached.",
];

fn is_lost(words: &str) -> bool {
    OUT_OF_REACH.contains(&words)
}

/// The title when a computer never answered to an Undo.
const UNDO_UNSURE: &str = "Couldn't confirm the Undo";

/// The title and line for an Undo its computer refused or never answered.
fn undo_failed(words: String) -> (&'static str, String) {
    match is_lost(&words) {
        true => (
            UNDO_UNSURE,
            format!("{words} Your answer may still arrive."),
        ),
        false => ("Too late to undo", words),
    }
}

/// One item of the list, wherever it is.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct InboxItemRef {
    pub(crate) session: SessionKey,
    pub(crate) item: String,
}

/// What a click asks for on one item.
#[derive(Clone, Debug)]
pub(crate) struct InboxAnswer {
    pub(crate) item: InboxItemRef,
    /// The print of the row as the reader saw it.
    pub(crate) offer: String,
    pub(crate) command: Value,
}

/// One press: one answer, or several (Read all). The newest stays named on the page as long as it
/// is open, also once it went out (CDXC:Coordinators 2026-12-26 in gx-chat-core
/// `inbox_catch_up/steps.rs`).
#[derive(Clone, Debug)]
pub(crate) struct HeldInboxAnswer {
    id: String,
    /// Each answer's own id, and its item.
    answers: Vec<(String, InboxItemRef)>,
    /// What was done, and on the next line what it was done to (`done_words`).
    pub(crate) words: String,
    until: Instant,
    /// How long that was when it was pressed.
    wait: Duration,
    /// What the reader wrote and ticked, when this was a reply or a comment, and in which box.
    reply: Option<UnsentReply>,
    /// The word of a computer's list that says it can bring these back after their wait too:
    /// `restores` for what was only seen, `restoresClosed` for snoozed and dismissed.
    way_back: Option<&'static str>,
}

/// What was written and ticked on an item and reached nobody.
#[derive(Clone, Debug)]
pub(crate) struct UnsentReply {
    /// The box it was written in.
    pub(crate) write: InboxWrite,
    pub(crate) words: String,
    pub(crate) picks: Vec<String>,
}

impl HeldInboxAnswer {
    pub(crate) fn id(&self) -> &str {
        &self.id
    }
}

impl UnsentReply {
    /// What `command` carries of the reader's own: a picked answer has words of its own in `text`,
    /// for the agent, and theirs in `note`.
    fn of(command: &Value) -> Option<Self> {
        let replies = command["type"] == ghostex_gx_chat_core::extras::inbox_catch_up::items::REPLY;
        let picks = command["picks"].as_array().into_iter().flatten();
        let picks: Vec<String> = picks
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let words = &command[if replies { "text" } else { "note" }];
        let words = words.as_str().unwrap_or_default().to_string();
        let write = if replies && command["comment"] == true {
            InboxWrite::Comment
        } else if !words.is_empty() {
            InboxWrite::Reply
        } else if !picks.is_empty() {
            InboxWrite::Ticks
        } else {
            return None;
        };
        Some(Self {
            write,
            words,
            picks,
        })
    }
}

/// Marks a reply for an older Ghostex, which takes ticks or words but not both. Only this app reads
/// it: until it goes out, the command keeps the two apart for an Undo.
pub(crate) const AS_WORDS: &str = "asWords";

/// `command` as its computer gets it.
fn as_sent(mut command: Value) -> Value {
    let Some(reply) = command.as_object_mut() else {
        return command;
    };
    if reply.remove(AS_WORDS).is_some() {
        let picks = reply.remove("picks").unwrap_or_default();
        let picks: Vec<&str> = (picks.as_array().into_iter().flatten())
            .filter_map(Value::as_str)
            .collect();
        let note = reply["text"].as_str().unwrap_or_default();
        let words = ghostex_gx_protocol::answer_in_words(&picks.join(", "), note);
        reply.insert("text".into(), json!(words));
    }
    command
}

/// The two lines of an Undo notice, "Sent: The street" and the item's title.
pub(crate) fn done_words(what: &str, title: &str) -> String {
    format!("{what}\n{title}")
}

/// How many presses the page can go back through.
const HELD_MOST: usize = 50;

/// Whether `answer` is a finished item's Seen: a page's id is bare, a status's says what it is.
fn is_seen(answer: &InboxAnswer) -> bool {
    let id = answer.item.item.as_str();
    answer.command["type"] == "markAllInboxRead"
        && answer.command["approve"] != true
        && (id.starts_with("status-note:") || !id.contains(':'))
}

#[derive(Default)]
pub(crate) struct InboxHost {
    lists: BTreeMap<MachineId, Value>,
    /// The number of the last call each list came from: an older answer that arrives later is
    /// dropped.
    applied: BTreeMap<MachineId, u64>,
    calls: u64,
    /// The number of the last call made to each computer (`change_inbox`).
    started: BTreeMap<MachineId, u64>,
    /// The number of the last read of each list: a read that failed is tried again only while no
    /// later one was made.
    reads: BTreeMap<MachineId, u64>,
    /// The items a click just answered, gone from the list before gxserver says so.
    leaving: Vec<InboxItemRef>,
    asked: Vec<asked::AskedPage>,
    held: Vec<HeldInboxAnswer>,
    /// The replies that were taken back or did not go through, for their items.
    unsent: Vec<(InboxItemRef, UnsentReply)>,
    /// The items whose account this device can't sign in, and the words that say where to.
    sign_in_there: Vec<(InboxItemRef, String)>,
    /// The presses of Snooze all that were undone, for the ones still going out.
    undone: Vec<String>,
    taking: Vec<take_many::Waiting>,
    /// The ratings chosen here that their computer has not confirmed yet.
    rated: Vec<rating::Rated>,
    rating_calls: u64,
    /// The projects ticked, muted or unmuted here that their computer has not confirmed yet.
    choices: Vec<choices::Choice>,
    /// While the Projects menu is open: the projects it opened with (`InboxProject::key`).
    when_opened: Option<HashSet<String>>,
    /// The project whose unmute the notice with Undo speaks of.
    unmuted: Option<ProjectKey>,
    run: Option<run::OpenRun>,
    /// The computers and whether each was online, as the last join saw them.
    machines: Vec<(MachineId, bool)>,
    /// Each computer's name and its projects' order, as the last join had them.
    ordered: Vec<(String, Vec<String>)>,
    joined: Rc<InboxList>,
    /// The sections folded away on the full page.
    pub(crate) folds: crate::app::native_inbox::InboxFolds,
}

impl InboxHost {
    pub(crate) fn list(&self) -> Rc<InboxList> {
        self.joined.clone()
    }

    /// Whether an Inbox step (`item_key` = `"<machine>:<project>:<session>:<id>"`) is already
    /// leaving the list, held in an Undo window, or its Live page is already sent/in-flight.
    #[cfg(not(ghostex_web))]
    pub(crate) fn item_is_settling(&self, item_key: &str, page_id: Option<&str>) -> bool {
        let matches_ref = |r: &InboxItemRef| {
            let machine = r.session.machine.remote_id().unwrap_or("local");
            format!(
                "{machine}:{}:{}:{}",
                r.session.project_id, r.session.session_id, r.item
            ) == item_key
        };
        if self.leaving.iter().any(matches_ref) {
            return true;
        }
        if self
            .held
            .iter()
            .any(|held| held.answers.iter().any(|(_, r)| matches_ref(r)))
        {
            return true;
        }
        if let Some(page_id) = page_id
            && self
                .asked
                .iter()
                .any(|asked| asked.page_id_eq_ignore_ascii_case(page_id))
        {
            return true;
        }
        false
    }

    /// Whether Catch up shows what was done last, with its Undo.
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) fn run_is_open(&self) -> bool {
        self.run.is_some()
    }

    /// The newest press, and whether it can still be taken back.
    pub(crate) fn held(&self) -> Option<(&HeldInboxAnswer, bool)> {
        let held = self.held.last()?;
        Some((held, self.can_take_back(held)))
    }

    fn can_take_back(&self, held: &HeldInboxAnswer) -> bool {
        held.until > Instant::now() || self.restores(held)
    }

    /// The time the Undo of what was sent as `id` has, when it is too late after that.
    pub(crate) fn undo_clock(&self, id: &str) -> Option<UndoClock> {
        let held = self.held.iter().rev().find(|held| held.id == id)?;
        let left = held.until.checked_duration_since(Instant::now())?;
        (!self.restores(held)).then(|| UndoClock::running(held.wait, left))
    }

    /// Whether the computers of `held` can bring it back once it went out.
    fn restores(&self, held: &HeldInboxAnswer) -> bool {
        held.way_back.is_some_and(|field| {
            held.answers.iter().all(|(_, item)| {
                (self.lists.get(&item.session.machine)).is_some_and(|list| list[field] == true)
            })
        })
    }

    fn is_undone(&self, id: &str) -> bool {
        self.undone.iter().any(|undone| undone == id)
    }

    fn note_held(&mut self, held: HeldInboxAnswer) {
        self.held.push(held);
        let over = self.held.len().saturating_sub(HELD_MOST);
        self.held.drain(..over);
    }

    /// Keeps a reply to `item` that nobody got.
    fn keep_unsent(&mut self, item: &InboxItemRef, reply: UnsentReply) {
        self.unsent.retain(|(own, _)| own != item);
        self.unsent.push((item.clone(), reply));
    }

    /// What was done before the page was left is not named again.
    fn forget_old_held(&mut self) {
        self.held.retain(|held| held.until > Instant::now());
    }

    fn next_call(&mut self, machine: &MachineId) -> u64 {
        self.calls += 1;
        self.started.insert(machine.clone(), self.calls);
        self.calls
    }

    fn hold(&mut self, machine: &MachineId, call: u64, list: Option<Value>) {
        let applied = self.applied.entry(machine.clone()).or_default();
        if *applied > call {
            return;
        }
        *applied = call;
        // A secret request or an approval is never open again once it was answered.
        self.leaving.retain(|leaving| {
            leaving.session.machine != *machine
                || !(leaving.item.starts_with("secret:") || approvals::is_item(&leaving.item))
                || list.as_ref().is_some_and(|list| holds(list, leaving))
        });
        self.sign_in_there.retain(|(item, _)| {
            item.session.machine != *machine || list.as_ref().is_some_and(|list| holds(list, item))
        });
        match list {
            Some(mut list) => {
                approvals::offer(&mut list);
                self.lists.insert(machine.clone(), list);
            }
            None => {
                self.lists.remove(machine);
            }
        }
    }

    /// `list` without the rows a click just answered and the pages just asked to be changed.
    fn without_leaving(&self, machine: &MachineId, list: &Value) -> Value {
        let mut list = list.clone();
        for project in list["projects"].as_array_mut().into_iter().flatten() {
            let project_id = project["projectId"].clone();
            let mut unread = 0;
            for field in ["pings", "finished", "snoozed", "suggestions"] {
                let Some(rows) = project[field].as_array_mut() else {
                    continue;
                };
                rows.retain(|row| {
                    !self.leaving.iter().any(|leaving| {
                        leaving.session.machine == *machine
                            && project_id == leaving.session.project_id.as_str()
                            && row["sessionId"] == leaving.session.session_id.as_str()
                            && row["id"] == leaving.item.as_str()
                    }) && !self.is_asked(machine, row)
                });
                for (item, words) in &self.sign_in_there {
                    let own = rows.iter_mut().find(|row| {
                        item.session.machine == *machine
                            && project_id == item.session.project_id.as_str()
                            && row["sessionId"] == item.session.session_id.as_str()
                            && row["id"] == item.item.as_str()
                    });
                    if let Some(row) = own {
                        row["refused"] = json!(words);
                    }
                }
                if field == "suggestions" {
                    self.show_rated(machine, &project_id, rows);
                }
                if field == "pings" {
                    unread = rows.iter().filter(|row| row["unread"] == true).count();
                }
            }
            project["unread"] = json!(unread);
        }
        list
    }
}

impl GhostexGpuiApp {
    /// Reads one computer's list and joins it in. A computer that cannot be reached keeps its last
    /// one, shown again when it is back; one whose Ghostex has no Inbox has none.
    pub(crate) fn gx_store_refresh_inbox(
        &mut self,
        machine: MachineId,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store_read_inbox(machine, RETRY_FIRST, false, cx);
    }

    /// CDXC:Inbox 2026-12-24 WHY: any failed read used to empty the list in Ghostex web, as if
    /// nothing waited, and nothing asked again until something else changed. Only a Ghostex that
    /// says it has no Inbox for this app empties it; every other failure keeps the last list and
    /// asks again after `retry`, waiting twice as long each time. `fresh` has gxserver look at its
    /// chats again first, for something that just happened there.
    fn gx_store_read_inbox(
        &mut self,
        machine: MachineId,
        retry: Duration,
        fresh: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(route) = self.gx_store_inbox_route(&machine) else {
            return;
        };
        let call = self.gx_store.inbox.next_call(&machine);
        self.gx_store.inbox.reads.insert(machine.clone(), call);
        cx.spawn(async move |this, cx| {
            let answer = gx_rpc(route, INBOX_READ_ENDPOINT, json!({ "fresh": fresh })).await;
            let list = match answer {
                Ok(list) => Some(list),
                Err(error) if matches!(error.code.as_deref(), Some("notFound" | "forbidden")) => {
                    None
                }
                Err(_) => {
                    cx.background_executor().timer(retry).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.gx_store.inbox.reads.get(&machine) == Some(&call) {
                            let retry = (retry * 2).min(RETRY_LONGEST);
                            this.gx_store_read_inbox(machine, retry, fresh, cx);
                        }
                    });
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.gx_store.inbox.hold(&machine, call, list);
                this.gx_store_join_inbox(cx);
            });
        })
        .detach();
    }

    /// Joins every computer's list again and redraws what shows it.
    pub(crate) fn gx_store_join_inbox(&mut self, cx: &mut gpui::Context<Self>) {
        on_record::start(cx.weak_entity(), cx);
        let machines = self.gx_store_inbox_machines();
        let store = &mut self.gx_store;
        let listed = |machine: &MachineId| machines.iter().any(|(listed, ..)| listed == machine);
        store.inbox.lists.retain(|machine, _| listed(machine));
        store.inbox.applied.retain(|machine, _| listed(machine));
        store.inbox.reads.retain(|machine, _| listed(machine));
        store.inbox.started.retain(|machine, _| listed(machine));
        store.inbox.machines = machines
            .iter()
            .map(|(machine, _, online)| (machine.clone(), *online))
            .collect();
        store.inbox.settle_asked();
        let ordered = self.gx_store_inbox_order(&machines);
        let every: Vec<Vec<String>> = (machines.iter())
            .map(|(machine, ..)| {
                let loaded = self.gx_store.core.presentation().loaded(machine);
                (loaded.into_iter().flat_map(|loaded| loaded.projects()))
                    .map(|project| project.project_id.clone())
                    .collect()
            })
            .collect();
        let choosing = self.inbox_projects_menu_is_open();
        let same = same_project_keys(self.gx_store.core.presentation());
        let store = &mut self.gx_store;
        store.inbox.note_projects_menu(choosing);
        store.inbox.ordered = ordered;
        let lists: Vec<Option<Value>> = machines
            .iter()
            .map(|(machine, ..)| {
                let list = store.inbox.lists.get(machine)?;
                let list = store.inbox.without_leaving(machine, list);
                Some(store.inbox.with_choices(machine, list))
            })
            .collect();
        let computers: Vec<MachineInbox<'_>> = machines
            .iter()
            .zip(lists.iter().zip(&store.inbox.ordered))
            .zip(&every)
            .map(
                |(((machine, name, online), (list, (_, order))), every)| MachineInbox {
                    machine,
                    machine_name: name,
                    online: *online,
                    list: list.as_ref(),
                    order,
                    every,
                    same: &same,
                },
            )
            .collect();
        let joined = joined_inbox(&computers);
        if *store.inbox.joined != joined {
            store.inbox.joined = Rc::new(joined);
        }
        let list = store.inbox.joined.clone();
        if let Some(open) = &mut store.inbox.run {
            open.change().sync(&list);
        }
        self.let_go_of_answered_notice();
        #[cfg(not(ghostex_web))]
        self.try_restore_open_inbox_reading(cx);
        self.refresh_open_inbox_projects_menu();
        cx.notify();
    }

    /// Each computer's name and, where it has a list, its projects in the sidebar's order.
    fn gx_store_inbox_order(
        &self,
        machines: &[(MachineId, String, bool)],
    ) -> Vec<(String, Vec<String>)> {
        let store = &self.gx_store;
        let inputs = &store.sidebar_list.last_inputs;
        (machines.iter())
            .map(|(machine, name, _)| {
                let order = match store.inbox.lists.contains_key(machine) {
                    true => sidebar_project_order(&store.core, inputs, machine),
                    false => Vec::new(),
                };
                (name.clone(), order)
            })
            .collect()
    }

    /// The sidebar's list is being brought up to date: join again when a computer went offline,
    /// came back, or joined or left the sidebar, and, while the page is up, when the projects'
    /// order changed. The sidebar changes many times a minute while agents work, and a join copies
    /// every row of every computer.
    pub(in crate::app::gx_store) fn gx_store_inbox_store_changed(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        let machines = self.gx_store_inbox_machines();
        let same = (machines
            .iter()
            .map(|(machine, _, online)| (machine, *online)))
        .eq((self.gx_store.inbox.machines.iter()).map(|(machine, online)| (machine, *online)));
        let follows = || self.gx_store_inbox_order(&machines) == self.gx_store.inbox.ordered;
        if !same || (self.inbox_showing() && !follows()) {
            self.gx_store_join_inbox(cx);
        }
    }

    /// Runs a row's own command. With `undo` words it can be taken back for a moment.
    pub(crate) fn gx_store_answer_inbox_item(
        &mut self,
        item: InboxItemRef,
        offer: &str,
        command: Value,
        undo: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.gx_store_inbox_signs_in(&item, &command, cx) {
            return;
        }
        let answer = InboxAnswer {
            item,
            offer: offer.to_string(),
            command,
        };
        let id = uuid::Uuid::new_v4().to_string();
        self.gx_store_send_inbox_answers(id, vec![answer], undo, cx);
    }

    /// The answers of one press, called `id` for its Undo. Each goes on its own, one after the
    /// other on a computer, so an older gxserver takes several as well.
    pub(crate) fn gx_store_send_inbox_answers(
        &mut self,
        id: String,
        answers: Vec<InboxAnswer>,
        undo: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        let (approvals, answers): (Vec<InboxAnswer>, Vec<InboxAnswer>) = answers
            .into_iter()
            .partition(|answer| approvals::is_approval(&answer.command));
        for answer in approvals {
            self.gx_store_answer_approval(answer, cx);
        }
        let host = &mut self.gx_store.inbox;
        let wait = undo_for(&answers);
        let undo = undo.filter(|_| !wait.is_zero());
        let wait_ms = if undo.is_some() { wait.as_millis() } else { 0 };
        let way_back = answers.iter().all(is_seen).then_some("restores");
        let reply = match answers.as_slice() {
            [answer] => UnsentReply::of(&answer.command),
            _ => None,
        };
        let mut held = Vec::new();
        let mut given = Vec::new();
        let mut calls: BTreeMap<MachineId, Vec<(InboxItemRef, Value)>> = BTreeMap::new();
        for answer in answers {
            if host.leaving.contains(&answer.item) {
                continue;
            }
            let answer_id = uuid::Uuid::new_v4().to_string();
            if !ghostex_gx_chat_core::extras::inbox_undo::is_quiet(&answer.command) {
                host.leaving.push(answer.item.clone());
                held.push((answer_id.clone(), answer.item.clone()));
                given.push((answer_id, answer));
                continue;
            }
            let session = &answer.item.session;
            let params = json!({
                "op": "answer",
                "projectId": session.project_id,
                "sessionId": session.session_id,
                "item": answer.item.item,
                "offer": answer.offer,
                "command": as_sent(answer.command),
                "answerId": answer_id,
                "waitMs": wait_ms as u64,
            });
            let machine = session.machine.clone();
            host.leaving.push(answer.item.clone());
            held.push((answer_id, answer.item.clone()));
            calls
                .entry(machine)
                .or_default()
                .push((answer.item, params));
        }
        if held.is_empty() {
            return;
        }
        let wait_left = Duration::from_millis(wait_ms as u64);
        if let Some(words) = undo {
            host.note_held(HeldInboxAnswer {
                id,
                answers: held,
                words,
                until: Instant::now() + wait,
                wait,
                reply,
                way_back,
            });
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        self.gx_store_join_inbox(cx);
        let app = cx.weak_entity();
        for (answer_id, answer) in given {
            on_record::give(answer_id, &answer, wait_left, app.clone(), cx);
        }
        for (machine, calls) in calls {
            self.gx_store_send_inbox_calls(machine, calls, cx);
        }
    }

    fn gx_store_send_inbox_calls(
        &mut self,
        machine: MachineId,
        calls: Vec<(InboxItemRef, Value)>,
        cx: &mut gpui::Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let mut calls = calls.into_iter();
            while let Some((item, params)) = calls.next() {
                // Taken back before it went.
                let wanted = this.update(cx, |this, _| this.gx_store.inbox.leaving.contains(&item));
                if !wanted.unwrap_or(false) {
                    continue;
                }
                let Some((call, answer)) = change_inbox(&this, &machine, params, cx).await else {
                    return;
                };
                let failed = answer.is_err();
                let left: Vec<InboxItemRef> = if failed {
                    // Nothing more goes to a computer that did not take one.
                    calls.by_ref().map(|(item, _)| item).collect()
                } else {
                    Vec::new()
                };
                let _ = this.update(cx, |this, cx| {
                    let host = &mut this.gx_store.inbox;
                    host.leaving
                        .retain(|leaving| *leaving != item && !left.contains(leaving));
                    if failed {
                        this.gx_store_let_go_of_held(&item, &left);
                    }
                    this.gx_store_take_inbox_update(
                        machine.clone(),
                        call,
                        answer,
                        "Your answer was not sent",
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    /// Answers that did not go through have no Undo.
    fn gx_store_let_go_of_held(&mut self, item: &InboxItemRef, left: &[InboxItemRef]) {
        let host = &mut self.gx_store.inbox;
        let mut over = Vec::new();
        let mut reply = None;
        // Several at once that still wait have sent none.
        for held in (host.held.iter_mut()).filter(|held| !held.answers.is_empty()) {
            held.answers
                .retain(|(_, own)| own != item && !left.contains(own));
            if held.answers.is_empty() {
                over.push(held.id.clone());
                reply = held.reply.take().or(reply);
            }
        }
        host.held.retain(|held| !over.contains(&held.id));
        if let Some(reply) = reply {
            host.keep_unsent(item, reply);
        }
        if let Some(open) = &mut host.run {
            for sent in &over {
                open.change().undo_failed(sent);
            }
        }
    }

    /// Takes the newest press back.
    pub(crate) fn gx_store_undo_inbox_answer(&mut self, cx: &mut gpui::Context<Self>) {
        let Some((held, true)) = self.gx_store.inbox.held() else {
            return;
        };
        let id = held.id.clone();
        self.gx_store_undo_inbox_answers(&id, cx);
        // The one before it is offered next, unless that went out for good.
        let host = &mut self.gx_store.inbox;
        if host.held().is_some_and(|(_, can)| !can) {
            host.held.clear();
        }
    }

    /// Takes the press `id` back, with every answer it sent.
    pub(crate) fn gx_store_undo_inbox_answers(&mut self, id: &str, cx: &mut gpui::Context<Self>) {
        let host = &mut self.gx_store.inbox;
        let Some(held) = host.held.iter().position(|held| held.id == id) else {
            return;
        };
        let held = host.held.remove(held);
        host.undone.push(held.id.clone());
        let waits = held.until > Instant::now();
        if host.forget_many(id) {
            self.gx_store_join_inbox(cx);
            return;
        }
        host.leaving
            .retain(|leaving| !held.answers.iter().any(|(_, item)| item == leaving));
        if let (Some(reply), [(_, item)]) = (held.reply, held.answers.as_slice()) {
            host.keep_unsent(item, reply);
        }
        let mut undos: BTreeMap<MachineId, Vec<Value>> = BTreeMap::new();
        let kept: Vec<String> = (held.answers.iter())
            .map(|(answer_id, _)| answer_id.clone())
            .filter(|answer_id| on_record::has(answer_id, cx))
            .collect();
        for answer_id in &kept {
            on_record::take_back(answer_id, cx);
        }
        // Its row is back at once.
        self.gx_store_join_inbox(cx);
        for (answer_id, item) in held.answers {
            let restore = restore_params(&item);
            undos
                .entry(item.session.machine)
                .or_default()
                .push(if waits {
                    json!({
                        "op": "undo",
                        "projectId": item.session.project_id,
                        "sessionId": item.session.session_id,
                        "answerId": answer_id,
                    })
                } else {
                    restore
                });
        }
        for (machine, undos) in undos {
            let kept = kept.clone();
            cx.spawn(async move |this, cx| {
                let count = undos.len();
                let mut refused = None;
                for (at, params) in undos.into_iter().enumerate() {
                    let answer_id = params["answerId"].as_str().map(str::to_string);
                    let told = on_record::keep_telling(&this, &machine, params, cx).await;
                    let known = answer_id
                        .filter(|id| kept.contains(id))
                        .map(|id| cx.update(|cx| on_record::taken_back(&id, cx)));
                    let Some((call, answer)) = told else {
                        return;
                    };
                    // It never left this device.
                    let answer = match answer {
                        Err(words) if known == Some(false) && is_lost(&words) => continue,
                        answer => answer,
                    };
                    if let Err(words) = answer {
                        refused = Some((call, words));
                    } else if at + 1 == count && refused.is_none() {
                        let _ = this.update(cx, |this, cx| {
                            this.inbox_run_undo_landed();
                            this.gx_store_take_inbox_update(
                                machine.clone(),
                                call,
                                answer,
                                "Too late to undo",
                                cx,
                            );
                        });
                    }
                }
                if let Some((call, words)) = refused {
                    let (title, words) = undo_failed(words);
                    let _ = this.update(cx, |this, cx| {
                        this.inbox_run_undo_landed();
                        this.gx_store_take_inbox_update(
                            machine.clone(),
                            call,
                            Err(words),
                            title,
                            cx,
                        );
                    });
                }
            })
            .detach();
        }
    }

    /// Makes one item open again that was seen, snoozed or dismissed here: its answer is taken back
    /// while it still waits, or its chat brings it back.
    fn gx_store_restore_inbox_item(
        &mut self,
        item: InboxItemRef,
        key: String,
        mark: InboxMark,
        cx: &mut gpui::Context<Self>,
    ) {
        let host = &mut self.gx_store.inbox;
        host.leaving.retain(|leaving| *leaving != item);
        let mut waits = None;
        host.held.retain_mut(|held| {
            let Some(at) = held.answers.iter().position(|(_, own)| *own == item) else {
                return true;
            };
            let (answer_id, _) = held.answers.remove(at);
            if held.until > Instant::now() {
                waits = Some(answer_id);
            }
            !held.answers.is_empty()
        });
        let InboxItemRef { session, item } = item;
        let machine = session.machine;
        let mut calls = vec![json!({
            "op": "restore",
            "projectId": session.project_id,
            "sessionId": session.session_id,
            "item": item,
        })];
        if let Some(answer_id) = waits {
            // Went out in that very moment: then it is brought back.
            calls.push(json!({
                "op": "undo",
                "projectId": session.project_id,
                "sessionId": session.session_id,
                "answerId": answer_id,
            }));
        }
        cx.spawn(async move |this, cx| {
            let mut last = None;
            while let Some(params) = calls.pop() {
                last = change_inbox(&this, &machine, params, cx).await;
                if !matches!(last, Some((_, Err(_)))) {
                    break;
                }
            }
            let Some((call, answer)) = last else { return };
            let _ = this.update(cx, |this, cx| {
                if answer.is_err() {
                    this.inbox_run_restore_failed(&key, mark);
                } else {
                    this.inbox_run_undo_landed();
                }
                this.gx_store_take_inbox_update(machine, call, answer, "Not restored", cx);
            });
        })
        .detach();
    }

    fn gx_store_update_inbox(
        &mut self,
        machine: MachineId,
        params: Value,
        failed: &'static str,
        cx: &mut gpui::Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let Some((call, answer)) = change_inbox(&this, &machine, params, cx).await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.gx_store_take_inbox_update(machine, call, answer, failed, cx);
            });
        })
        .detach();
    }

    /// The list a change came back with, or why it was not made.
    fn gx_store_take_inbox_update(
        &mut self,
        machine: MachineId,
        call: u64,
        answer: Result<Value, String>,
        failed: &'static str,
        cx: &mut gpui::Context<Self>,
    ) {
        match answer {
            Ok(list) => {
                self.gx_store.inbox.hold(&machine, call, Some(list));
                self.gx_store_join_inbox(cx);
            }
            Err(words) => {
                self.gx_store_join_inbox(cx);
                // The row may have changed under the click: what it is now.
                self.gx_store_refresh_inbox(machine, cx);
                self.dispatch_gpui_app_modal_toast("error", failed, &words, cx);
            }
        }
    }
}

/// Asks an item's computer to open it again.
fn restore_params(item: &InboxItemRef) -> Value {
    json!({
        "op": "restore",
        "projectId": item.session.project_id,
        "sessionId": item.session.session_id,
        "item": item.item,
    })
}

/// Whether `item` is among the pings of `list`.
fn holds(list: &Value, item: &InboxItemRef) -> bool {
    list["projects"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|project| project["projectId"] == item.session.project_id.as_str())
        .flat_map(|project| project["pings"].as_array().into_iter().flatten())
        .any(|row| row["id"] == item.item.as_str())
}

/// Sends one change, and gives the list from after it with its number. A list asked for while the
/// change was on its way counts as the newer one and can still be from before it: then it is read
/// once more, or an item just answered would be back for a moment.
async fn change_inbox(
    app: &gpui::WeakEntity<GhostexGpuiApp>,
    machine: &MachineId,
    params: Value,
    cx: &mut gpui::AsyncApp,
) -> Option<(u64, Result<Value, String>)> {
    let next = |app: &mut GhostexGpuiApp| {
        let call = app.gx_store.inbox.next_call(machine);
        (call, app.gx_store_inbox_route(machine))
    };
    let (call, route) = app.update(cx, |app, _| next(app)).ok()?;
    let answer = update_inbox(route, params).await;
    let overtaken = |app: &GhostexGpuiApp| {
        (app.gx_store.inbox.started.get(machine)).is_some_and(|started| *started > call)
    };
    let again = app
        .update(cx, |app, _| {
            (answer.is_ok() && overtaken(app)).then(|| next(app))
        })
        .ok()?;
    if let Some((again, Some(route))) = again
        && let Ok(list) = gx_rpc(route, INBOX_READ_ENDPOINT, json!({ "fresh": false })).await
    {
        return Some((again, Ok(list)));
    }
    Some((call, answer))
}

async fn update_inbox(
    route: Option<Option<GpuiRemoteGxserverRequestTarget>>,
    params: Value,
) -> Result<Value, String> {
    let Some(route) = route else {
        return Err(OUT_OF_REACH[0].to_string());
    };
    gx_rpc(route, INBOX_UPDATE_ENDPOINT, params)
        .await
        .map_err(|error| {
            if error.unanswered {
                OUT_OF_REACH[1].to_string()
            } else {
                error.message
            }
        })
}
