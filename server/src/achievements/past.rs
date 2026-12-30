//! What the user had done before this gxserver first counted, read once.

use std::path::Path;

use rusqlite::Connection;
use serde_json::Value;

use super::catalog::Past;

/// How many of each there were.
#[derive(Default)]
pub(super) struct PastCounts {
    shown: u32,
    opened: u32,
    answered: u32,
    sent_back: u32,
    reviews: u32,
}

impl PastCounts {
    pub(super) fn read(db: &Connection, gxserver_state_dir: &Path) -> Self {
        let mut counts = Self::default();
        crate::visual_pages::each_page_record(gxserver_state_dir, |_, record| counts.add(record));
        // A status whose `reviewWhy` is set went to the Inbox's Review section.
        counts.reviews = db
            .query_row(
                "SELECT COUNT(*) FROM sessions WHERE runtimeSettingsJson LIKE '%\"reviewWhy\":\"_%'",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);
        counts
    }

    fn add(&mut self, record: &Value) {
        // A page Ghostex made itself, or a file the user opened, came from no agent.
        if record["sessionRef"].as_str().is_none_or(str::is_empty) {
            return;
        }
        let answered = record["answeredAt"].is_string();
        let sent_back = record["changeRequest"].is_object();
        self.shown += 1;
        self.answered += u32::from(answered && crate::visual_pages::has_real_answers(record));
        self.sent_back += u32::from(sent_back);
        self.opened += u32::from(answered || sent_back || record["draft"].is_object());
    }

    pub(super) fn of(&self, past: Past) -> u32 {
        match past {
            Past::Counted => 0,
            Past::PagesShown => self.shown,
            Past::PagesOpened => self.opened,
            Past::PagesAnswered => self.answered,
            Past::PagesSentBack => self.sent_back,
            Past::Reviews => self.reviews,
        }
    }
}
