//! Plan work: the prepared prompt in Ghostex AI's chat box, unsent.

use rusqlite::Connection;
use uuid::Uuid;

use super::record::Ask;
use super::words::{self, Shown};
use crate::accounts::reset_watch::LAST_CALL_MINUTES;
use crate::domain::DomainStateError;
use crate::server::AppState;
use crate::session_chat_draft_versions::{self as drafts, DraftVersion};

/// How the prepared prompt begins, to find it again after text of the user's own.
const PROMPT_START: &str = "Look at all my projects and give me one choices page";

/// The `originClientId` of a prompt Ghostex prepares. The chat core writes a draft from it straight
/// into the chat box when that loses nothing typed there (`PREPARED_DRAFT_CLIENT_ID` in
/// packages/gx-chat-core/src/composer/draft_sync.rs).
const PREPARED_DRAFT_CLIENT_ID: &str = "gxserver-prepared";

/// The user's own request that started this (24 Dec: "look at all my projects and give me a choices
/// page with everything you recommend we tackle to burn all my tokens so we use these resets
/// well"), with the facts Ghostex AI needs. Everything in it is theirs to change before it is sent.
fn prompt(ask: &Ask, shown: &[Shown]) -> String {
    let one = words::count(shown) == 1;
    let (these, each) = if one {
        ("this reset", "it")
    } else {
        ("these resets", "each one")
    };
    let resets: Vec<String> = shown
        .iter()
        .map(|reset| format!("- {}", words::reset_line(reset, true)))
        .collect();
    let scoped: Vec<&str> = shown.iter().filter_map(|r| r.scope.as_deref()).collect();
    let model = match scoped.first() {
        Some(model) => format!("\n- Work for a {model} reset runs on {model}."),
        None => String::new(),
    };
    format!(
        "{PROMPT_START} with everything you recommend we tackle, so we use {these} well.\n\nMy {} {}:\n{}\n\nGhostex uses {each} by itself when that account's weekly limit runs out, or {LAST_CALL_MINUTES} minutes before it expires. So there is room for what is left of the week now, and a full week after.\n\n- Ask each project's main coordinator what is open, and look yourself where there is none.\n- Say how big each piece of work is, and mark what you recommend.\n- When I have picked, have each project's main coordinator start it on the accounts above.{model}\n- Merging and releasing still ask me first.",
        words::provider_name(ask.provider),
        if one { "reset" } else { "resets" },
        resets.join("\n"),
    )
}

/// The prompt after what the user wrote and has not sent. An earlier prompt nobody changed
/// (`untouched`) gives way to this one.
fn after_own_text(draft: &str, untouched: bool, prompt: String) -> String {
    let own = match draft.find(PROMPT_START) {
        Some(start) if untouched => &draft[..start],
        _ => draft,
    }
    .trim_end();
    if own.is_empty() {
        prompt
    } else {
        format!("{own}\n\n{prompt}")
    }
}

/// Puts the prompt in the chat box. Text the user has not sent yet stays, with the prompt after it.
pub(super) fn prepare(
    state: &AppState,
    db: &Connection,
    ask: &Ask,
    shown: &[Shown],
) -> Result<(), DomainStateError> {
    let prompt = prompt(ask, shown);
    let unsent = drafts::read(db, &ask.project_id, &ask.session_id)?
        .filter(|draft| !draft.parked && !draft.content.trim().is_empty());
    let fresh = || DraftVersion {
        draft_id: Uuid::new_v4().to_string(),
        revision: 1,
    };
    let (content, version) = match unsent {
        Some(draft) => (
            after_own_text(
                &draft.content,
                draft.origin_client_id == PREPARED_DRAFT_CLIENT_ID,
                prompt,
            ),
            // The same draft one revision on, so sending it retires the user's own text too.
            draft.version.map_or_else(fresh, |version| DraftVersion {
                draft_id: version.draft_id,
                revision: version.revision + 1,
            }),
        ),
        None => (prompt, fresh()),
    };
    drafts::save(
        db,
        &ask.project_id,
        &ask.session_id,
        PREPARED_DRAFT_CLIENT_ID,
        &content,
        &version,
    )?;
    crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
        state,
        &ask.project_id,
        &ask.session_id,
    );
    Ok(())
}
