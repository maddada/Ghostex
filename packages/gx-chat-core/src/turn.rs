//! One event's work on a chat's state: everything a turn does except drawing it. [`crate::ChatCore`]
//! follows it with the document. A chat with no window (`crate::headless`) takes only
//! [`note_answer`] and [`refresh`]: what it can be asked to do is a few of the actions.
//!
//! CDXC:Inbox 2026-12-26 WHY:
//! gxserver runs chats with no window for the Inbox of every project. While they went through
//! `ChatCore::handle` they also built the whole document (menus, session details, minimap, frame
//! parts) that nothing there reads, and gxserver carried about 3 MB of code for it. So nothing in
//! this file may reach `crate::document`: what only a window needs belongs in `core.rs`.

use crate::dispatch::events;
use crate::effect::Effect;
use crate::event::Event;
use crate::state::{ChatContext, ChatState};
use crate::wire::RpcOutcome;

/// Routes one event to its owners and returns what the host must do.
pub(crate) fn dispatch(
    state: &mut ChatState,
    mut event: Event,
    context: &ChatContext,
) -> Vec<Effect> {
    if let Event::RpcSettled {
        request_id,
        outcome,
    } = &mut event
    {
        if !crate::session::computer::from_holder(state, *request_id, outcome) {
            note_answer(state, outcome, context);
        }
    }
    // Index zero of the turn's clock reads is `now_ms` itself.
    state.core.clock_cursor = 1;
    state.core.skip_probe_if_unrequested = false;
    // `dispatch` routes the event to its owner and then runs the six per-family settle hooks
    // in a fixed order, which is where every `useMemo` and `useEffect` of the TypeScript lives.
    //
    // A batch storage answer is ONE host round trip carrying several records, so it is
    // expanded into the per-key answers it stands for and dispatched in order. Every family's
    // existing arm then serves it unchanged, and the whole batch still publishes once: the
    // republish below runs after the last of them.
    let mut effects = Vec::new();
    // A hidden chat held its redraw clocks and its accounts poll; the tick right after the
    // show fires whatever they owe, so the document this turn publishes is already current.
    // A window uncovered again owes its git reads the same way, unless the chat is hidden.
    let shown_again = (state.core.hidden && matches!(event, Event::Visibility { shown: true }))
        || (!state.core.hidden
            && state.core.window_covered
            && matches!(event, Event::WindowCovered { covered: false }));
    for expanded in expand(event) {
        effects.extend(events::dispatch(state, &expanded, context));
    }
    if shown_again {
        effects.extend(events::dispatch(state, &Event::Tick, context));
    }
    // Any call that hands the agent a message ends the new chat's worktree tray, whichever
    // family made it (a form answer, Send now), before this turn's document is built.
    crate::menus::draft_worktree::note_first_message(state, false, &effects);
    effects
}

/// What any answer says about the service, whichever family asked: that it is there, or in what
/// words it is not.
pub(crate) fn note_answer(state: &mut ChatState, outcome: &mut RpcOutcome, context: &ChatContext) {
    crate::session::reads::humanize_unreachable(
        outcome,
        crate::session::computer::unreachable_message(state),
    );
    // Any call the service answers, not only a transcript read, says it is back; the
    // composer's own calls are often the first through once a busy gxserver recovers.
    let answered = match outcome {
        RpcOutcome::Ok { .. } => true,
        RpcOutcome::Err { code, .. } => !crate::session::reads::is_unreachable(code.as_deref()),
    };
    crate::session::unreachable_grace::note(state, context, answered);
    if answered && state.messages.unreachable_since_ms.is_some() {
        crate::session::reads::note_reachable(state, context, true);
    }
}

/// What every later turn reads of the state an event left: the messages as they are drawn, and
/// their rows.
pub(crate) fn refresh(state: &mut ChatState, context: &ChatContext) {
    crate::session::working::stamp_working_started(state, context.now_ms);
    // The two `useEffect`s the TypeScript ran before the composition read their state: the
    // pending echoes pruned against the authoritative list, and the pending tool row dropped
    // once the transcript retired it.
    crate::session::before_compose(state, context);
    let working = crate::session::working::is_working(state);
    crate::session::composition::compose_cached(state, None, working);
    // `presentation.update(state.messages, …)` runs here in `publish`, on the list the
    // composition above has just produced.
    crate::transcript::rows::refresh(state, context);
}

/// The texts the refreshed rows still miss, asked for once.
pub(crate) fn ask_missing(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    // An answered Live page's questions, for its receipt (`page_labels`), once the rows above
    // say which pages were answered.
    let mut effects = Vec::new();
    effects.extend(crate::transcript::page_labels::ask_missing(state));
    // The text of a sent message its command does not show, for its card.
    effects.extend(crate::transcript::sent_texts::ask_missing(state, context));
    effects
}

/// One event, or the per-key answers a batch answer stands for.
///
/// `composer('asyncQuestionRead')` and `composer('asyncQuestionRetire')` each touch two stores and
/// answer once, so the core asks for them as one effect and hears back one event. Every family
/// reads storage per key, so the answer is fanned out here rather than in six settle hooks.
fn expand(event: Event) -> Vec<Event> {
    match event {
        Event::StorageBatchLoaded { records } => records
            .into_iter()
            .map(|record| Event::StorageLoaded {
                key: record.key,
                value: record.value,
            })
            .collect(),
        Event::StorageBatchWritten { keys, error } => keys
            .into_iter()
            .map(|key| Event::StorageWritten {
                key,
                error: error.clone(),
            })
            .collect(),
        other => vec![other],
    }
}
