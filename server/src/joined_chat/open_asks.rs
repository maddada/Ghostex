//! What waits for the user in a chat goes along when the chat moves to another computer: its open
//! Live pages, its to-dos, and the reminders its agent set. Questions written in the chat itself
//! are in its history, which goes anyway.
//!
//! CDXC:SessionChat 2026-12-25 WHY:
//! 14.2.0 left them behind, so an open question was in neither computer's Inbox. A gxserver from
//! before this ignores what it doesn't know in a pack, which would lose them again, so a pack that
//! holds any is [`PACK_VERSION_WITH_ASKS`]: such a computer refuses it ("Update Ghostex on …
//! first.") and the chat stays where it is. A pack without any stays readable to it.
//! A secret the agent asked for can't go along: the command waiting for it, and the file it lands
//! in, are on this computer. So that is answered or dismissed first.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::moved_away::Elsewhere;
use super::switch::refuse;
use crate::domain::DomainStateError;
use crate::server::AppState;
use crate::session_needs_you::{NeedsYouRecord, RUNTIME_KEY};
use crate::visual_pages::moved::{self, CarriedPage};

pub(crate) const PACK_VERSION_WITH_ASKS: u64 = 2;
/// What the app adds to "Update Ghostex on … first." when that computer refuses such a pack.
pub(super) const WHY_UPDATE: &str =
    "Something in this chat still waits for you, and the older version there would lose it.";

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct OpenAsks {
    pub(crate) pages: Vec<CarriedPage>,
    /// The chat's to-dos as its row keeps them, its question numbering included.
    needs_you: Option<NeedsYouRecord>,
    reminders: Vec<CarriedReminder>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct CarriedReminder {
    message: String,
    due_at: String,
}

type Key = (String, String);

/// Every Live page the chat may still wait on.
fn page_ids(db: &rusqlite::Connection, key: &Key) -> Vec<String> {
    let mut ids = crate::session_chat_open_questions::read_published_page_ids(db, &key.0, &key.1);
    ids.extend(
        crate::session_chat_resources::read_entries(db, &key.0, &key.1)
            .into_iter()
            .filter(|entry| entry.kind == "page")
            .map(|entry| entry.id),
    );
    ids.iter_mut().for_each(|id| id.make_ascii_lowercase());
    ids.sort();
    ids.dedup();
    ids
}

/// The Live pages that wait for an answer in the chat.
pub(crate) fn open_page_ids(state: &AppState, db: &rusqlite::Connection, key: &Key) -> Vec<String> {
    let chat_ref = format!("{}:{}:{}", state.metadata.server_id, key.0, key.1);
    moved::open_pages(&state.paths.root_dir, &page_ids(db, key), &chat_ref)
        .into_iter()
        .map(|page| page.id)
        .collect()
}

/// Why the chat can't leave yet, asked before its agent is stopped.
pub(crate) fn refusal(
    state: &AppState,
    db: &rusqlite::Connection,
    key: &Key,
) -> Option<DomainStateError> {
    if crate::secret_requests::has_pending_for_session(&key.0, &key.1) {
        return Some(refuse(
            "It waits for a secret, which can't go along. Answer or dismiss that card first.",
        ));
    }
    if moved::answer_on_its_way(&state.paths.root_dir, &page_ids(db, key)) {
        return Some(refuse(
            "Your answer to its Live page is still being sent. Try again in a moment.",
        ));
    }
    None
}

impl OpenAsks {
    pub(crate) fn of(
        state: &AppState,
        db: &rusqlite::Connection,
        key: &Key,
        session: &Value,
    ) -> Result<Self, DomainStateError> {
        // One its person took off the list, or that is settled there, doesn't come back.
        let settled = |id: &String| {
            crate::session_chat_open_questions::removed_ids(session)
                .iter()
                .any(|removed| removed.eq_ignore_ascii_case(id))
                || crate::session_chat_resources::read_entries(db, &key.0, &key.1)
                    .iter()
                    .any(|entry| {
                        entry.kind == "page"
                            && entry.status != "waiting"
                            && entry.id.eq_ignore_ascii_case(id)
                    })
        };
        let mut waiting = page_ids(db, key);
        waiting.retain(|id| !settled(id));
        let mut needs_you = NeedsYouRecord::of(session);
        // Its button takes over a coordinator of this computer; there it would be a question whose
        // answer does nothing.
        let takeovers = crate::coordinators::main_import_confirm::pending_tags(db, key)?;
        let stays = |tag: &str| takeovers.iter().any(|it| it.eq_ignore_ascii_case(tag));
        needs_you.open.retain(|item| !stays(&item.tag));
        needs_you.settled.retain(|item| !stays(&item.tag));
        for item in &mut needs_you.open {
            // A window of this computer's desktop.
            item.screen_target = None;
        }
        Ok(Self {
            pages: moved::open_pages(
                &state.paths.root_dir,
                &waiting,
                &format!("{}:{}:{}", state.metadata.server_id, key.0, key.1),
            ),
            needs_you: (needs_you != NeedsYouRecord::default()).then_some(needs_you),
            reminders: crate::automations::pending_reminders(db, &key.0, &key.1)?
                .into_iter()
                .map(|(message, due_at)| CarriedReminder { message, due_at })
                .collect(),
        })
    }

    /// Whether a computer that would drop them must not take the chat.
    pub(crate) fn any_open(&self) -> bool {
        !self.pages.is_empty()
            || !self.reminders.is_empty()
            || self
                .needs_you
                .as_ref()
                .is_some_and(|record| !record.open.is_empty())
    }

    pub(crate) fn reminders(&self) -> usize {
        self.reminders.len()
    }

    pub(super) fn bytes(&self) -> usize {
        self.pages.iter().map(CarriedPage::bytes).sum()
    }

    /// Puts the to-dos on the chat's new row.
    pub(crate) fn write_to(&self, runtime: &mut Map<String, Value>) {
        if let Some(record) = &self.needs_you {
            runtime.insert(RUNTIME_KEY.into(), json!(record));
        }
    }

    /// Stores the pages and reminders for the chat's new row.
    pub(crate) fn place(
        mut self,
        state: &AppState,
        db: &rusqlite::Connection,
        repository: &crate::domain::DomainRepository<'_>,
        key: &Key,
    ) -> Result<(), DomainStateError> {
        let pages = self.place_pages(state, key)?;
        self.note(state, db, repository, key, &pages)
    }

    pub(crate) fn page_ids(&self) -> Vec<String> {
        self.pages.iter().map(|page| page.id.clone()).collect()
    }

    /// Whether the pages can be stored here, before anything is.
    pub(crate) fn check_pages(&self, state: &AppState) -> Result<(), DomainStateError> {
        let check = |page| moved::can_place(&state.paths.root_dir, page);
        self.pages.iter().try_for_each(check).map_err(not_placed)
    }

    /// Writes the pages' files, which show nowhere before [`note`](Self::note) names them on the
    /// chat's row. Answers their ids.
    pub(crate) fn place_pages(
        &mut self,
        state: &AppState,
        key: &Key,
    ) -> Result<Vec<String>, DomainStateError> {
        let chat_ref = format!("{}:{}:{}", state.metadata.server_id, key.0, key.1);
        let mut ids = Vec::new();
        for page in std::mem::take(&mut self.pages) {
            ids.push(page.id.clone());
            moved::place(&state.paths.root_dir, page, &chat_ref).map_err(not_placed)?;
        }
        Ok(ids)
    }

    /// Gives the chat's row its pages and reminders.
    pub(crate) fn note(
        &self,
        state: &AppState,
        db: &rusqlite::Connection,
        repository: &crate::domain::DomainRepository<'_>,
        key: &Key,
        pages: &[String],
    ) -> Result<(), DomainStateError> {
        for id in pages {
            crate::session_chat_open_questions::note_moved_in_page(state, db, key, id);
        }
        for reminder in &self.reminders {
            crate::automations::add_moved_reminder(
                db,
                repository,
                &key.0,
                &key.1,
                &reminder.message,
                &reminder.due_at,
            )?;
        }
        Ok(())
    }
}

fn not_placed(error: std::io::Error) -> DomainStateError {
    refuse(format!("Its Live page could not be moved: {error}"))
}

/// The chat is on the other computer: what went along no longer waits here.
pub(crate) fn let_go(state: &AppState, db: &rusqlite::Connection, key: &Key, to: &Elsewhere) {
    let chat_ref = format!("{}:{}:{}", state.metadata.server_id, key.0, key.1);
    for page in moved::open_pages(&state.paths.root_dir, &page_ids(db, key), &chat_ref) {
        moved::note_moved(&state.paths.root_dir, &page.id, to);
    }
    let _ = crate::automations::let_go_of_reminders(db, &key.0, &key.1, &to.computer);
}
