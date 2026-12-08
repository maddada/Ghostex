//! Which folds sit inside which, so closing one can forget everything inside it.
//!
//! A client draws its folds (a card's body, a tool group, an opened Quiet View line) from the
//! document and keeps which are open itself, so the nesting is only known while drawing. The client
//! tells this each fold it reaches in drawing order (`reached`), and each open fold once its body is
//! drawn (`body_drawn`); every fold reached in between sits inside it.
//!
//! CDXC:SessionChat 2026-12-08 DECISION: User, of the transcript's folds (a "Message to …" card, a
//! tool group, a Quiet View line): "when i collapse then expand one of the higher lines on the left or
//! by clicking on the header itself in the chat transcript then we shouldn't remember what was
//! expanded/collapsed before we should just collapse everything under there". Closing a fold, by its
//! header or by the line down its left, closes every fold inside it and forgets how the reader had
//! left them, so opening it again shows its insides closed. The phone mirrors this rule in
//! `apps/mobile/app/src/chat/native/transcript/state.ts` (`DisclosureStore.closeInside`), since its
//! fold state is drawing state the hidden core never sees.

use std::collections::{BTreeSet, HashMap};

/// The fold log of one drawing pass, and what each fold held the last time its body was drawn.
#[derive(Debug, Default)]
pub struct FoldNesting {
    /// Folds reached in this pass, in drawing order, trimmed back to a fold once its body is drawn.
    reached: Vec<String>,
    /// Every fold seen inside each fold (all depths).
    inside: HashMap<String, BTreeSet<String>>,
    /// A pass is being drawn. Folds drawn outside one (the live question card, the panels above the
    /// chat box) are not transcript folds, so they never count as inside one.
    drawing: bool,
}

/// A pass that runs away (a client that never starts one) stops growing the log here.
const LOG_LIMIT: usize = 4096;

impl FoldNesting {
    /// A new, independent part of the drawing begins (a transcript row): folds reached before it
    /// do not hold what follows.
    pub fn start_pass(&mut self) {
        self.reached.clear();
        self.drawing = true;
    }

    /// The pass ends: folds reached until the next pass are left out.
    pub fn end_pass(&mut self) {
        self.reached.clear();
        self.drawing = false;
    }

    /// The drawing reached fold `key` (whether it is open or not).
    pub fn reached(&mut self, key: &str) {
        if !self.drawing {
            return;
        }
        if self.reached.len() >= LOG_LIMIT {
            self.reached.clear();
        }
        self.reached.push(key.to_string());
    }

    /// Fold `key`'s body (or, for a body spread over several rows, this row's part of it) is drawn:
    /// every fold reached since `key` sits inside it. Adds to what earlier parts recorded.
    pub fn body_drawn(&mut self, key: &str) {
        if !self.drawing {
            return;
        }
        let Some(at) = self.reached.iter().rposition(|reached| reached == key) else {
            return;
        };
        let held = self.reached.split_off(at + 1);
        if held.is_empty() {
            return;
        }
        let inside = self.inside.entry(key.to_string()).or_default();
        inside.extend(held.into_iter().filter(|held| held != key));
    }

    /// Fold `key` closes: every fold seen inside it, at any depth. What it held is forgotten too,
    /// so a fold that left it stops being closed with it; drawing it open again records it afresh.
    pub fn close(&mut self, key: &str) -> Vec<String> {
        let mut found = BTreeSet::new();
        let mut pending = vec![key.to_string()];
        while let Some(next) = pending.pop() {
            let Some(held) = self.inside.remove(&next) else {
                continue;
            };
            for inner in held {
                if inner != key && found.insert(inner.clone()) {
                    pending.push(inner);
                }
            }
        }
        found.into_iter().collect()
    }
}
