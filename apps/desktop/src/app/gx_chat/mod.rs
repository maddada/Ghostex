//! The chat host for `packages/gx-chat-core`: the Rust chat brain's socket, storage and timers.
//!
//! `docs/2026-09-21/rust-chat/PLAN.md` step 4. The core performs no I/O and reads no clock, so this
//! directory is everything around it: one [`ChatCore`](ghostex_gx_chat_core::ChatCore) per retained
//! session, the effects it asks for, the client-storage records it does not own, the chat socket,
//! and the frame envelope `apps/desktop/src/app/native_chat/` already consumes.
//!
//! **Both apps compile it.** `apps/gpui-web/src/app/gx_chat/` links every file here except three it
//! replaces with browser twins: `worker.rs` (a page-thread runner instead of a background thread),
//! `storage_backend.rs` (the page's `packages/client-storage` instead of SQLite) and `platform.rs`
//! (the page's clock and `crypto`). Anything that is not about threads, disks or the OS belongs in
//! the shared files.
//!
//! **The renderer does not change.** `state.rs`'s `apply_output` destructures the exact object
//! `nativeChat.take(lastRevision)` returned, so [`frame::envelope`] builds that same object from
//! [`Frame`](ghostex_gx_chat_core::Frame) and turns the effects the UI thread must perform into the
//! same `requests` entries the QuickJS brain pushed. Only the two transcript splices leave it: they
//! reach the view typed, beside the object. Everything else the host performs itself.
//!
//! Per-concern files:
//!
//! - `identity.rs` names a retained chat and builds its storage session key.
//! - `world.rs` is the host (every chat, its effects, its drains); `worker.rs` runs it and is the
//!   per-view handle; `store.rs` is the retained map and its retention limits.
//! - `transport.rs` connects the chats to `packages/gx-chat-client`'s socket: follows, frames, the
//!   pushed model catalog and the context preferences one chat writes for the others.
//! - `events.rs` turns the renderer's calls and gxserver's frames into `Event`s, `effects.rs`
//!   performs or forwards each `Effect`, `frame.rs` builds the drained envelope, `queries.rs`
//!   answers the five pure helpers.
//! - `storage.rs` is the chat half of `packages/client-storage/catalog.ts`, `storage_backend.rs`
//!   where its rows live; `host_records.rs` owns the four records the core left to the host;
//!   `boot.rs` answers `Effect::ReadComposerBoot`.
//! - `retained.rs` is the transcript cache a reopened chat draws before its snapshot arrives.
//! - `draft_ops.rs` performs the three draft operations the core names as stores, `outbox.rs` is
//!   the durable save outbox and its retry ladder, `saves.rs` connects that queue to a chat,
//!   `dismissals.rs` folds the recovery markers a retirement leaves into ranges, `locale.rs` the
//!   two formatted stamps the host owes the core.
//! - `platform.rs` is the clock, the timezone and the random source.
//! - `session_directory.rs` is the sidebar store's session list, which names the other session on
//!   a message between agents.
//! - `read_aloud.rs` tells every chat what only the app knows about Read aloud and drives the
//!   app's one speaker (`crate::app::read_aloud`, a twin in the web build).
//! - `diagnostics.rs` writes the periodic counters, behind the usual two gates; `refusals.rs` names
//!   a refused request and an unrouted call with code constants.

mod boot;
pub(crate) mod chat_extensions;
pub(crate) mod computers;
mod diagnostics;
mod dismissals;
mod draft_ops;
mod effects;
mod events;
mod frame;
mod host_records;
mod identity;
mod locale;
mod outbox;
pub(crate) mod platform;
// Random bytes from the platform's source (the GBot API key's one-time nonce, window/gbot_settings_modal/bot_api.rs).
pub(crate) use platform::random_bytes;
mod queries;
mod read_aloud;
mod refusals;
mod retained;
pub(crate) mod saved_prompt_records;
mod saves;
pub(crate) mod session_directory;
mod storage;
mod storage_backend;
mod store;
mod transport;
mod worker;
mod world;

pub(crate) use frame::DrainedFrame;
pub(crate) use identity::LOCAL_MACHINE_ID;
/// Read aloud's inputs from the app; the web build has no Dictate or voice agent to report.
#[allow(unused_imports)]
pub(crate) use read_aloud::{
    read_aloud_dictating, read_aloud_on_screen, read_aloud_speech_ended, read_aloud_stop,
    read_aloud_voice_conversation,
};
#[cfg(not(ghostex_web))]
pub(crate) use saves::SAVE_BEFORE_MESSAGE;
pub(crate) use transport::current_model_catalog_value;
pub(crate) use transport::{
    current_model_catalog, model_favorites, toggle_model_favorite, write_model_favorites,
};
#[cfg(not(ghostex_web))]
pub(crate) use worker::flush_pending_writes;
pub(crate) use worker::{ChatHostHandle, nudge_settings, set_endpoint};
pub(crate) use world::ChatHostOutput;

/// The context the host hands a core for `state`: its clock, timezone and formatted stamps. For
/// the view's own projection of a message it just sent (`native_chat/send_watch.rs`), so that row
/// reads its time as the core's row will.
pub(crate) fn chat_context(
    state: &ghostex_gx_chat_core::ChatState,
) -> ghostex_gx_chat_core::ChatContext {
    world::context(state)
}

/// How long a message can be taken back, in ms: Settings > Chat > Unsend, 0 while it is off.
pub(crate) fn unsend_wait_ms() -> u64 {
    ghostex_gx_chat_core::composer::unsend::wait_from_settings(
        crate::shared_settings::shared_sidebar_settings_snapshot().object(),
    )
}

/// How long an answer from the Inbox, Catch up or a Live page can be taken back, in ms: as long as
/// Unsend, 5 seconds while that is off.
pub(crate) fn undo_wait_ms() -> u64 {
    ghostex_gx_chat_core::composer::unsend::answer_wait_from_settings(
        crate::shared_settings::shared_sidebar_settings_snapshot().object(),
    )
}

/// The host's session list, which names the sessions a message mentions.
pub(crate) fn known_sessions() -> std::sync::Arc<Vec<ghostex_gx_chat_core::KnownSession>> {
    session_directory::current().1
}

/// The chat host's clock in epoch milliseconds (the page's on the web build), for what the chat
/// words by age (`native_chat/questions_list.rs`).
pub(crate) fn now_millis() -> i64 {
    platform::now_millis()
}
