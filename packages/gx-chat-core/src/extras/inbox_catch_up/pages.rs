//! Undo on a Live page sent from its card in Catch up. The app that took the page's answers does the
//! waiting (`undoMs` on `pageSubmitPending` and `pageChangePending`, given only by the app whose
//! Catch up it was sent from); the run's notice, or a toast once the run is closed, has the Undo.
//! SEE-ALSO: apps/desktop/src/app/pending_actions.rs and
//! apps/mobile/app/src/chat/native/cards/pageAnswers.ts (the wait, and `undoPage`).

use serde_json::{json, Value};

use super::steps::{self, Step};
use super::{text, Took};
use crate::action::{ActionKind, UserAction};
use crate::effect::Effect;
use crate::state::{ChatContext, ChatState};

/// A page that was sent and can still be taken back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SentPage {
    /// Which press this is, so a renderer shows one notice per press.
    pub id: u64,
    page: String,
    /// The run's item it is.
    item: String,
    what: String,
    title: String,
    pub(super) until_ms: i64,
    change: bool,
}

/// The page `page` is on its way, as `action` says.
pub(in crate::extras) fn sent(
    state: &mut ChatState,
    context: &ChatContext,
    action: &UserAction,
    page: &str,
) {
    let wait = (action.param("undoMs"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let run = &state.extras.panels.inbox_catch_up;
    if wait <= 0 || !run.open || run.pages.iter().any(|sent| sent.page == page) {
        return;
    }
    let of_page = |id: &str, row: &Value| {
        id.eq_ignore_ascii_case(page)
            || text(&row["open"]["page"], "pageId").eq_ignore_ascii_case(page)
    };
    let Some((item, title)) = (run.rows.iter())
        .find(|(id, row)| of_page(id, row))
        .map(|(id, row)| (id.clone(), text(row, "title").to_string()))
    else {
        return;
    };
    let change = action.kind == ActionKind::PageChangePending;
    let what = if change { "Asked for changes" } else { "Sent" };
    let until_ms = context.now_millis() + wait;
    let id = state.core.allocate_request_id();
    state.extras.panels.inbox_catch_up.pages.push(SentPage {
        id,
        page: page.to_string(),
        item: item.clone(),
        what: what.to_string(),
        title: title.clone(),
        until_ms,
        change,
    });
    let mut step = Step::new(Took::Page, vec![item.clone()], what, &title);
    step.until_ms = Some(until_ms);
    steps::note(state, context, step.from(Some(item)));
}

/// The page went out, or came back: nothing of it can be taken back any more.
pub(in crate::extras) fn over(state: &mut ChatState, page: &str, came_back: bool) {
    let run = &mut state.extras.panels.inbox_catch_up;
    let Some(at) = run.pages.iter().position(|sent| sent.page == page) else {
        return;
    };
    let sent = run.pages.remove(at);
    if came_back {
        (run.steps).retain(|step| step.took != Took::Page || !step.ids.contains(&sent.item));
    }
}

/// Undo on the page that is the run's item `item`.
pub(super) fn undo_item(state: &mut ChatState, context: &ChatContext, item: &str) -> Vec<Effect> {
    let sent = &state.extras.panels.inbox_catch_up.pages;
    let page = sent.iter().find(|sent| sent.item == item);
    let page = page.map(|sent| sent.page.clone());
    page.map(|page| undo(state, context, &page, false))
        .unwrap_or_default()
}

/// Undo on the page `page`: the app drops what waits, and the page is open again at once. `reopen`
/// has the app show it, once the run it was sent from is closed.
pub(super) fn undo(
    state: &mut ChatState,
    context: &ChatContext,
    page: &str,
    reopen: bool,
) -> Vec<Effect> {
    let sent = (state.extras.panels.inbox_catch_up.pages.iter())
        .find(|sent| sent.page == page)
        .cloned();
    let Some(sent) = sent.filter(|sent| sent.until_ms > context.now_millis()) else {
        return vec![Effect::Toast {
            level: "error".to_string(),
            message: "Too late to undo. Your answer was already sent.".to_string(),
        }];
    };
    over(state, page, true);
    let back = if sent.change {
        ActionKind::PageChangeFailed
    } else {
        ActionKind::PageSubmitFailed
    };
    let mut back = UserAction::new(back);
    back.params.insert("pageId".to_string(), json!(page));
    let mut effects = crate::dispatch::actions::dispatch(state, &back, context);
    effects.push(Effect::HostAction {
        action: "undoPage".to_string(),
        params: Box::new(json!({ "pageId": page, "reopen": reopen })),
    });
    effects
}

/// The newest page that can be taken back once the run is closed, for the dock's `undoToast`.
pub(in crate::extras) fn undo_toast(state: &ChatState, now_ms: i64) -> Option<Value> {
    let run = &state.extras.panels.inbox_catch_up;
    let sent = (run.pages.iter().rev())
        .find(|sent| sent.until_ms > now_ms)
        .filter(|_| !run.open)?;
    Some(json!({
        "id": sent.id,
        "label": sent.what,
        "detail": sent.title,
        "undoLabel": "Undo",
        "remainingMs": sent.until_ms - now_ms,
        "endsOnTime": true,
        "command": { "type": "inboxCatchUp", "op": "undoPage", "page": sent.page },
    }))
}
