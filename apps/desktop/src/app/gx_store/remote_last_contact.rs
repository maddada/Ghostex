//! When this app last heard from each other computer: the time the chat's "Can't reach <computer>"
//! row and the security notice show (`remote_conn/chat_computers.rs`).
//!
//! CDXC:RemoteMachines 2026-12-26 WHY:
//! User, on that row for a computer they had used the same day: "the time shown there is wrong i
//! was just connected to arch today". The time was `updatedAt` of the stored copy of the
//! computer's sidebar rows (`remote_last_seen.rs`), which is written only when those rows change
//! and is refused past its size bound, so it could be days behind a link that worked the whole
//! time; a computer reached over an approved link had no time at all. It is now noted whenever the
//! other computer really answers: a finished connect, each watchdog check, a chat's own check, a
//! linked computer's list. An ending link is never noted, since after a sleep the last answer is
//! hours older. A computer with nothing noted yet shows no time.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, OnceLock};

use super::sidebar_ui_storage::{read_preference_value, write_client_document_value};
use crate::GhostexGpuiApp;

/// `remoteLastContact` in `packages/client-storage/catalog.ts`: machine id to epoch milliseconds.
const STORAGE_KEY: &str = "ghostex.remoteLastContact.v1";
/// How far the stored time may fall behind while a computer keeps answering.
const WRITE_EVERY_MS: i64 = 60_000;

#[derive(Default)]
struct Contacts {
    heard: BTreeMap<String, i64>,
    /// What the store holds, so a computer that answers every few seconds is written once a minute.
    stored: BTreeMap<String, i64>,
    /// The store was read. Until then nothing is written, or the times it holds would be lost.
    loaded: bool,
}

impl Contacts {
    fn load(&mut self) {
        let Ok(raw) = read_preference_value(STORAGE_KEY) else {
            return;
        };
        self.stored = raw
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        for (machine_id, at) in &self.stored {
            self.heard.entry(machine_id.clone()).or_insert(*at);
        }
        self.loaded = true;
    }
}

fn contacts() -> MutexGuard<'static, Contacts> {
    static CONTACTS: OnceLock<Mutex<Contacts>> = OnceLock::new();
    let mut contacts = CONTACTS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !contacts.loaded {
        contacts.load();
    }
    contacts
}

/// When this app last heard from the computer, or `None` when it never noted it.
pub(crate) fn remote_last_contact_ms(machine_id: &str) -> Option<i64> {
    contacts().heard.get(machine_id).copied()
}

impl GhostexGpuiApp {
    /// The computer just answered.
    pub(crate) fn note_remote_contact(&self, machine_id: &str, cx: &mut gpui::Context<Self>) {
        let now = super::host::now_ms() as i64;
        let raw = {
            let mut contacts = contacts();
            contacts.heard.insert(machine_id.to_string(), now);
            // A clock set back makes the stored time a later one: write that too.
            if !contacts.loaded
                || contacts
                    .stored
                    .get(machine_id)
                    .is_some_and(|at| (0..WRITE_EVERY_MS).contains(&(now - at)))
            {
                return;
            }
            contacts.stored = contacts.heard.clone();
            serde_json::to_string(&contacts.stored).ok()
        };
        store(raw, cx);
    }

    /// Forgets the computers that are neither saved nor linked any more.
    pub(super) fn keep_remote_contacts(
        &self,
        known: impl Fn(&str) -> bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let raw = {
            let mut contacts = contacts();
            let before = contacts.heard.len();
            contacts.heard.retain(|machine_id, _| known(machine_id));
            if !contacts.loaded || contacts.heard.len() == before {
                return;
            }
            contacts.stored = contacts.heard.clone();
            serde_json::to_string(&contacts.stored).ok()
        };
        store(raw, cx);
    }
}

/// A write that fails is made good by the next one, a minute later.
fn store(raw: Option<String>, cx: &mut gpui::Context<GhostexGpuiApp>) {
    let Some(raw) = raw else {
        return;
    };
    cx.background_executor()
        .spawn(async move {
            let _ = write_client_document_value(STORAGE_KEY, Some(&raw));
        })
        .detach();
}
