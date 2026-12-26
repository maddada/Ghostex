//! A suggestion an agent came across that a work item is already about: it becomes a step of that
//! item, so whoever works on it covers it, instead of a card in the user's Inbox.

use rusqlite::Connection;

use super::completion_gate::is_open_item;
use super::records::{now_iso, SessionKey};
use super::work::{list_work_items, write_work_item, WorkStep, WorkThread};
use crate::session_needs_you::SuggestionReport;

/// Puts "Also reported: <title>" on open item `number` as a step, with the rest of the agent's words
/// in the item's history. Returns the item's threads on this computer; `None` when the item is not
/// open any more.
pub(crate) fn report_on_item(
    db: &Connection,
    coordinator: &SessionKey,
    number: i64,
    report: &SuggestionReport,
) -> Option<Vec<SessionKey>> {
    let mut item = list_work_items(db, coordinator)
        .ok()?
        .into_iter()
        .find(|item| item.number == number && is_open_item(item))?;
    let now = now_iso();
    let text = format!("Also reported: {}", report.title);
    if !(item.steps.iter()).any(|step| step.text.eq_ignore_ascii_case(&text)) {
        item.steps.push(WorkStep {
            text: text.clone(),
            done: false,
            at: now.clone(),
            chore: false,
        });
        let words = if report.detail.is_empty() {
            text
        } else {
            format!("{text}. {}", report.detail)
        };
        item.record("step", words, &now);
        write_work_item(db, coordinator, &item).ok()?;
    }
    let here = |thread: &&WorkThread| thread.server_id.is_empty();
    Some(
        item.threads
            .iter()
            .filter(here)
            .map(|thread| (thread.project_id.clone(), thread.session_id.clone()))
            .collect(),
    )
}
