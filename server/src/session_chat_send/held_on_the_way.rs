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

fn way(note: &Value) -> Option<Way> {
    ways().get(note[MARK].as_str()?).copied()
}

/// The stored messages that wait for the session's next one, without their old marks.
pub(super) fn waiting(stored: Vec<Value>) -> Vec<Value> {
    stored
        .into_iter()
        .filter(|note| way(note).is_none())
        .map(|mut note| {
            if let Some(fields) = note.as_object_mut() {
                fields.remove(MARK);
            }
            note
        })
        .collect()
}

/// The stored messages a send is taking along now, as stored: every write keeps them.
pub(super) fn going(stored: Vec<Value>) -> Vec<Value> {
    stored
        .into_iter()
        .filter(|note| way(note) == Some(Way::Going))
        .collect()
}

pub(super) fn any_went_in(stored: &[Value]) -> bool {
    stored.iter().any(|note| way(note) == Some(Way::WentIn))
}

/// Once the messages that went in are deleted for good, their marks need no remembering.
pub(super) fn forget_went_in(stored: &[Value]) {
    let mut ways = ways();
    for mark in stored.iter().filter_map(|note| note[MARK].as_str()) {
        if ways.get(mark) == Some(&Way::WentIn) {
            ways.remove(mark);
        }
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
