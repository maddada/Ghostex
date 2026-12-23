//! Family b's uniform settle hook: the projection refresh, the backfill timer, and the answers to
//! the three calls the transcript's own row actions make.
//!
//! [`crate::transcript::document`] and [`crate::transcript::rows`] are pure, so everything that is
//! carried rather than derived runs here, once per event, before `crate::document::assemble`:
//! `NativeChatPresentation.update` stored the item list and the placeholder queue
//! (`packages/shared/session-chat-controller/native-presentation.ts`), `scheduleBackfill` walked
//! that queue on a zero-delay timer, and `NativeChatMessageActions` and `loadWork` finished on the
//! request they issued.

use crate::effect::Effect;
use crate::event::Event;
use crate::state::{ChatContext, ChatState};

/// The backfill timer's key in `state.core.timers`. Zero delay, exactly as `setTimeout(…, 0)`.
pub const BACKFILL_TIMER: &str = "b:backfill";

/// Settles family b's carried state for this event.
pub fn settle(state: &mut ChatState, event: &Event, context: &ChatContext) -> Vec<Effect> {
    let mut effects = Vec::new();
    if let Event::RpcSettled {
        request_id,
        outcome,
    } = event
    {
        if let Some(answer) =
            crate::transcript::view_sync::settle_rpc(state, *request_id, outcome.as_ref())
        {
            effects.extend(answer);
        } else if let Some(answer) =
            crate::transcript::picture_reads::settle_rpc(state, *request_id, outcome.as_ref())
        {
            effects.extend(answer);
        } else {
            match crate::transcript::page_thumbnails::settle_rpc(
                state,
                *request_id,
                outcome.as_ref(),
            ) {
                Some(answer) => effects.extend(answer),
                None if crate::transcript::gbot_cards::settle_rpc(
                    state,
                    *request_id,
                    outcome.as_ref(),
                ) => {}
                None => effects.extend(crate::transcript::actions::settle_rpc(
                    state,
                    *request_id,
                    outcome.as_ref(),
                )),
            }
        }
    }
    effects.extend(crate::transcript::picture_reads::settle(state, context));
    // The two transcript modes change when their write lands, which is what `await
    // composer('summary'|'verbose', …)` does.
    if let Event::StorageWritten { key, error } = event {
        if key.store == crate::composer::storage::SUMMARY_STORE {
            if let (Some(next), None) = (state.transcript_view.pending_summary_mode.take(), error) {
                state.transcript_view.summary_mode = next;
                // `update` sees `summary !== this.summary` and rebuilds the list; the projection
                // cache is NOT thrown away (only a new agent path or working directory does that),
                // so the rows that were whole stay whole in the other mode.
                state.transcript_view.projection_inputs = None;
            }
        }
        if key.store == crate::composer::storage::QUIET_VIEW_STORE {
            if let (Some(next), None) = (
                state.transcript_view.pending_quiet_view_override.take(),
                error,
            ) {
                state.transcript_view.quiet_view_override = next;
                crate::transcript::quiet_view::sync(state);
            }
        }
        if key.store == crate::composer::storage::VERBOSE_STORE {
            if let (Some(next), None) =
                (state.transcript_view.pending_verbose_override.take(), error)
            {
                state.transcript_view.verbose_override = next;
            }
        }
        if key.store == crate::composer::storage::SIMPLE_STORE {
            if let (Some(next), None) =
                (state.transcript_view.pending_simple_override.take(), error)
            {
                state.transcript_view.simple_override = next;
            }
        }
    }
    // A read carried the chat's view as its computer keeps it (`view_sync.rs`).
    effects.extend(crate::transcript::view_sync::settle(state));
    // `presentation.update(...)` runs inside `publish`, AFTER the controller has composed the
    // message list it projects, so `ChatCore::republish` calls `rows::refresh` rather than this
    // hook: calling it here would project the previous turn's transcript.
    // `scheduleBackfill` is a zero-delay timer that promotes 24 placeholders per pass, newest
    // first, and re-arms itself while any are left.
    // The bar's "Worked for" minute is up: the newest turn's fold gets its time back
    // (`rows::worked_line_shown`).
    if matches!(event, Event::Tick)
        && state
            .core
            .timer_fired(crate::transcript::rows::WORKED_LINE_TIMER)
    {
        state.core.request_publish();
    }
    if matches!(event, Event::Tick) && state.core.timer_fired(BACKFILL_TIMER) {
        crate::transcript::rows::advance(state, context);
        // The TypeScript's `onBackfill` published without a state change of its own.
        state.core.request_publish();
    }
    if state.transcript_view.has_pending_backfill() {
        state
            .core
            .timers
            .arm_once(BACKFILL_TIMER, context.now_ms, 0.0);
    } else {
        state.core.timers.cancel(BACKFILL_TIMER);
    }
    effects
}
