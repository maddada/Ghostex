//! Which held messages (with_next.rs) are on their way to the agent right now.
//!
//! CDXC:SessionChat 2026-12-31 WHY:
//! A send took the held messages out of the database and wrote them back when it failed. With the
//! database locked by then, that write failed too and nobody heard of it: 2 of 10 messages whose
//! sender had read "held" were gone. So a taken message stays stored, with a mark, and goes only
//! once it went in. Which marks belong to a send that still runs is known in memory alone, so a
//! send that fails or ends in the middle has nothing to write: its marks mean nothing any more and
//! the messages are held again, after a restart too. The price: when gxserver stops after the
//! agent got a message and before it is deleted, the next message carries it a second time.

use std::collections::HashMap;

use super::*;

/// The field of a stored message that names the send which took it. An older gxserver ignores it and
/// sees a held message.
const MARK: &str = "taken";

#[derive(Clone, Copy, PartialEq)]
enum Way {
    Going,
    WentIn,
}

fn ways() -> std::sync::MutexGuard<'static, HashMap<String, Way>> {
    static WAYS: OnceLock<Mutex<HashMap<String, Way>>> = OnceLock::new();
    WAYS.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A stored row, split by one look at the marks. A send can end at any moment, so what a change
/// takes for waiting and what it leaves alone have to come from the same look: asked a second
/// time, a message could be in neither part and be written over.
#[derive(Default)]
pub(super) struct Row {
    /// What waits for the session's next message, without old marks.
    pub(super) waiting: Vec<Value>,
    /// What a send is taking along, as stored: every write keeps it. Should that send have failed
    /// by then, its mark means nothing any more and the message waits again.
    going: Vec<Value>,
    /// The marks of the messages the agent has. A write leaves these messages out.
    went_in: Vec<String>,
}

impl Row {
    pub(super) fn new(stored: Vec<Value>) -> Self {
        let ways = ways();
        let mut row = Self::default();
        for mut note in stored {
            let mark = note[MARK].as_str().map(str::to_string);
            match mark.as_ref().and_then(|mark| ways.get(mark)).copied() {
                Some(Way::Going) => row.going.push(note),
                Some(Way::WentIn) => row.went_in.extend(mark),
                None => {
                    if let Some(fields) = note.as_object_mut() {
                        fields.remove(MARK);
                    }
                    row.waiting.push(note);
                }
            }
        }
        row
    }

    /// What to store so that `waiting` is what waits, after what a send is taking along.
    pub(super) fn with(&self, waiting: &[Value]) -> Vec<Value> {
        [self.going.as_slice(), waiting].concat()
    }

    pub(super) fn went_in(&self) -> &[String] {
        &self.went_in
    }
}

/// Forgets the marks of messages that are deleted for good. Only of these: another one may have
/// gone in since the row was read, and is still stored.
pub(super) fn forget(deleted: &[String]) {
    let mut ways = ways();
    for mark in deleted {
        ways.remove(mark);
    }
}

/// The held messages one send takes along. Dropped before `went_in`, they are held again.
#[derive(Default)]
pub(crate) struct TakenNotes {
    notes: Vec<Value>,
    marks: Vec<String>,
}

impl TakenNotes {
    /// Marks `notes` as taken by a send that starts now. The caller stores what `marked` gives.
    pub(super) fn take(notes: Vec<Value>) -> Self {
        let marks: Vec<String> = notes
            .iter()
            .map(|_| uuid::Uuid::new_v4().to_string())
            .collect();
        ways().extend(marks.iter().map(|mark| (mark.clone(), Way::Going)));
        Self { notes, marks }
    }

    pub(super) fn marked(&self) -> Vec<Value> {
        self.notes
            .iter()
            .zip(&self.marks)
            .map(|(note, mark)| {
                let mut note = note.clone();
                note[MARK] = json!(mark);
                note
            })
            .collect()
    }

    pub(crate) fn notes(&self) -> &[Value] {
        &self.notes
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.notes.is_empty()
    }

    /// The agent has the messages at `range`: they are never typed again, whether or not the
    /// database takes the deletion now (`delete_went_in`).
    pub(super) fn note_went_in(&self, range: std::ops::Range<usize>) {
        let mut ways = ways();
        for mark in &self.marks[range] {
            ways.insert(mark.clone(), Way::WentIn);
        }
    }
}

impl Drop for TakenNotes {
    fn drop(&mut self) {
        let mut ways = ways();
        for mark in &self.marks {
            if ways.get(mark) == Some(&Way::Going) {
                ways.remove(mark);
            }
        }
    }
}
