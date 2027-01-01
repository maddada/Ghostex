//! Posts the Finished cards whose hold ended without the last piece of their task posting one
//! (coordinators/held_done_cards.rs says why).

use super::coordinator_runtime::{
    demoted_done_page_ids, finished_link_purposes, item_has_status_page, rolled_up_done_card,
};
use super::*;
use crate::coordinators::{self, CompletionGateOutcome, SessionKey};

/// BLOCKING. Asks the gate again about every held card of `coordinator` and posts the ones nothing
/// holds any more. Cheap when none is held: one keyed read.
pub(super) fn post_released_done_cards(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    coordinator: &SessionKey,
) {
    for released in coordinators::take_released_done_cards(db, coordinator) {
        let item = &released.item;
        let result = json!({
            "createdAt": item.created_at,
            "links": coordinators::normalized_links(item),
            "now": item.now,
            "threads": item.threads,
        });
        // A report page the thread published meanwhile already tells the user.
        if item_has_status_page(
            state,
            db,
            false,
            coordinator,
            &coordinator.0,
            &coordinator.1,
            &result,
        ) {
            continue;
        }
        let mut links = coordinators::normalized_links(item);
        let (landed, release, note) = match released.gate {
            CompletionGateOutcome::PostConsolidated {
                pieces,
                best_landed,
                best_release,
                extra_links,
            } => rolled_up_done_card(
                &item.landed,
                &item.release,
                &released.card.note,
                &pieces,
                best_landed,
                best_release,
                extra_links,
                &mut links,
            ),
            _ => (
                item.landed.clone(),
                item.release.clone(),
                released.card.note.clone(),
            ),
        };
        let headline = match released.card.headline.trim() {
            "" => item.title.as_str(),
            headline => headline,
        };
        let card = coordinators::build_done_card(
            headline,
            &item.now,
            &note,
            &landed,
            &release,
            &item.reference(),
            &links,
            &finished_link_purposes(state, &links, &[]),
            &demoted_done_page_ids(state, db, &coordinator.0, &coordinator.1, &links),
        );
        let _ = crate::session_needs_you::add_auto_status_note_with_extras(
            state,
            db,
            repository,
            &coordinator.0,
            &coordinator.1,
            &card.title,
            &card.body,
            &released.card.thread,
            "done",
            &item.reference(),
            crate::session_needs_you::StatusNoteExtras {
                availability: card.availability,
                details: card.details,
                action: card.action,
                ..Default::default()
            },
        );
    }
}
