//! Whether the shared Codex still answers, told by a small question every now and then.
//!
//! CDXC:AgentProviders 2026-12-29 DECISION:
//! User, on the page "Share one Codex between native chats: on by default?" (Q3546), picked "First repair the gap, then on". The gap: with codex-cli 0.180.0 held still while three chats were open, nobody noticed. A message in one chat ran into its time limit, and a chat that was stopped could not go on while another still counted as working, so every chat waited until the user had stopped all of them. A Codex that does not answer is now ended like one that crashed: the chats come back by themselves, and those that were working say that their reply is not complete. One that was stopped during the freeze may come back with its next message only.
//!
//! CDXC:AgentProviders 2026-12-29 WHY:
//! Ending it costs every working chat its reply, so the limits are long: one minute for a Codex that says nothing at all, two for one that still talks about running turns but answers no request (another app that shares Codex met that one: github.com/pingdotgg/t3code/issues/24300). Only time in which this program ran itself counts, so a computer that slept, or a paused group of processes, does not make Codex look frozen.

use std::time::Duration;

/// How long no answer is needed to ask for one.
const ASK_AFTER: Duration = Duration::from_secs(10);
const SILENT_LIMIT: Duration = Duration::from_secs(60);
const TALKING_LIMIT: Duration = Duration::from_secs(120);
/// The most that counts between two looks, which are half a second apart.
const LONGEST_STEP: Duration = Duration::from_secs(1);

/// A request that Codex answers from memory.
pub(super) const QUESTION: &str = "thread/loaded/list";

#[derive(Debug, PartialEq, Eq)]
pub(in crate::acp) enum Look {
    Fine,
    Ask,
    Frozen,
}

#[derive(Default)]
pub(in crate::acp) struct Alive {
    since_line: Duration,
    since_answer: Duration,
    /// How long the question waits, while one is open.
    waiting: Option<Duration>,
}

impl Alive {
    pub(in crate::acp) fn said_something(&mut self) {
        self.since_line = Duration::ZERO;
    }

    /// Any answer shows that Codex takes requests; `ours` is the one to the question.
    pub(in crate::acp) fn answered(&mut self, ours: bool) {
        self.since_answer = Duration::ZERO;
        self.waiting = self.waiting.filter(|_| !ours).map(|_| Duration::ZERO);
    }

    /// `passed`: since the last look.
    pub(in crate::acp) fn look(&mut self, passed: Duration) -> Look {
        let step = passed.min(LONGEST_STEP);
        self.since_line += step;
        self.since_answer += step;
        let Some(waiting) = self.waiting.as_mut() else {
            if self.since_answer < ASK_AFTER {
                return Look::Fine;
            }
            self.waiting = Some(Duration::ZERO);
            return Look::Ask;
        };
        *waiting += step;
        let silent = *waiting >= SILENT_LIMIT && self.since_line >= SILENT_LIMIT;
        if silent || *waiting >= TALKING_LIMIT {
            return Look::Frozen;
        }
        Look::Fine
    }
}
