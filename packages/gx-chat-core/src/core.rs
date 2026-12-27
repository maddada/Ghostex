//! The state machine: events in, document plus effects out.
//!
//! One owner, no I/O, no clock read. The core holds a [`ChatState`], routes each event to the
//! family that owns it (`crate::dispatch`), and reassembles the [`Document`] from the whole state
//! afterwards (`crate::document::assemble`). The port fills the family handlers one directory at a
//! time (`docs/2026-09-21/rust-chat/PLAN.md` step 3) without this file changing.

use crate::dispatch::events;
use crate::document::{
    assemble, assemble_with, frame_parts, frame_parts_with_items, Document, Frame, FrameParts,
    ItemsSplice, MinimapMarker, RowDetails, TranscriptItem,
};
use crate::effect::Effect;
use crate::event::Event;
use crate::state::{ChatContext, ChatState};
use crate::transcript::items::ItemRows;

/// One chat's brain.
///
/// The host owns the socket, storage and timers, feeds this events, and hands [`ChatCore::frame`]
/// to the renderer. One instance per session lives in the store, so switching chats is a pointer
/// swap rather than a teardown.
#[derive(Clone, Debug, Default)]
pub struct ChatCore {
    state: ChatState,
    document: Document,
    parts: FrameParts,
    /// Bumped on every publish, so the host can ask for "only what changed since N".
    revision: u64,
    /// The clock and locale the host last passed in. The core never reads either itself.
    context: ChatContext,
    /// The context the published document was assembled at.
    ///
    /// The change test runs at THIS clock rather than the current one, which is what keeps the
    /// publish decision the TypeScript's: its document is a function of state and `Date.now()`, but
    /// it republishes only when the STATE changed, so a label that merely counts seconds never
    /// ships a new snapshot on its own.
    published_context: ChatContext,
    /// The moment the host was last told to wake at, in its epoch milliseconds, so a
    /// [`Effect::SetTimer`] is emitted only when the earliest deadline actually moved.
    ///
    /// CDXC:SessionChat 2026-09-25 WHY: A `Tick` forgets it. The backfill timer re-arms itself at
    /// 0 ms after every batch; compared with the wake the host had already spent, the re-arm looked
    /// unchanged, no `SetTimer` went out, and every row older than the first batch stayed a
    /// placeholder skeleton until some unrelated event moved the wake.
    /// CDXC:SessionChat 2026-10-23 WHY: Kept as a moment rather than a delay. The delay to an
    /// unchanged deadline shrinks as time passes, so every event re-sent the same wake and the
    /// host's `setTimer` count followed the events it handled rather than the timers that moved.
    armed_wake_at_ms: Option<f64>,
    /// What the host was last sent, so a frame carries only the changed window.
    sent: SentFrame,
    /// Bumped whenever `republish` rebuilds the frame parts, which stands in for the array
    /// identity `take` compares on.
    parts_revision: u64,
    /// Whether a publish has happened at all.
    ///
    /// `native-host.ts` started with its OWN empty `minimapMarkers` and `subagentItems` arrays
    /// (native-host.ts:145, :149) and replaced both inside `publish` with the projection's rail and
    /// the viewer's list. So a drain before the first publish shipped the module's arrays and the
    /// drain after it shipped the replacements, which are different objects however equal they are.
    /// The core has no identities, so the first publish clears those two pointers by hand.
    published_once: bool,
    /// Whether `parts.items` is the projection's current list, so a publish the projection did not
    /// rebuild for can keep it instead of copying and comparing every row again.
    parts_items_current: bool,
    parts_object_counter: u64,
    /// The document parts kept with their inputs, reused by every assembly while those hold.
    assemble_cache: crate::document::AssembleCache,
    /// A hidden chat's held-back rebuild ([`HiddenRebuild`]).
    hidden_rebuild: HiddenRebuild,
    /// A failed boot's error as read, and the screen mask its error document was built under, so
    /// turning Broadcast mode on or off afterwards builds it again (no controller ever publishes
    /// for it).
    boot_failure: Option<(String, Option<u64>)>,
}

/// How long a hidden chat may hold its document back after its last rebuild.
///
/// Backed off to 5 s (matching `STALL_CHECK_INTERVAL_MS`) so active off-screen chats whose paused
/// views do not drain frames avoid once-a-second full document rebuilds while `refresh_state()`
/// (composition, projection, read-aloud, announcements) still runs on every event and
/// `Event::Visibility { shown: true }` still flushes immediately.
const HIDDEN_REBUILD_MS: f64 = 5_000.0;

/// Cheap fields a standalone [`Event::Tick`] can mutate without emitting effects or calling
/// `request_publish`, used to recognize pure no-op ticks (such as idle 5 s `TIMER_STALL` checks)
/// and skip the full probe assembly in [`ChatCore::publish_if_moved`].
struct TickSnapshot {
    hidden_rebuild_owed: bool,
    compose_generation: u64,
    auto_reconnects: u32,
    last_watchdog_resync_at_ms: f64,
    working_started_at_ms: Option<f64>,
    has_settled_approval: bool,
    relayed_line_until: Option<f64>,
    announcement_seq: Option<u64>,
    read_aloud_utterance: u64,
    read_aloud_playing: bool,
    has_draft_handoff_model: bool,
    send_blocked_reason: Option<String>,
    account_switch: crate::menus::account_switch::AccountSwitchState,
    account_switch_visible: bool,
    option_grace_wake: Option<i64>,
}

fn account_switch_visible(state: &ChatState, now_ms: i64) -> bool {
    crate::menus::controls::switch_progress(state).is_some_and(|progress| {
        state
            .menus
            .account_switch
            .visible_id(&progress, now_ms)
            .is_some()
    })
}

impl TickSnapshot {
    fn capture(core: &ChatCore) -> Self {
        let state = &core.state;
        let published_now_ms = core.published_context.now_millis();
        Self {
            hidden_rebuild_owed: core.hidden_rebuild.owed_at_ms.is_some(),
            compose_generation: state.messages.compose_generation,
            auto_reconnects: state.messages.auto_reconnects,
            last_watchdog_resync_at_ms: state.messages.last_watchdog_resync_at_ms,
            working_started_at_ms: state.session.working_started_at_ms,
            has_settled_approval: state.questions.settled_approval.is_some(),
            relayed_line_until: state.extras.relayed_approvals.line_until,
            announcement_seq: state.announcements.current.as_ref().map(|a| a.seq),
            read_aloud_utterance: state.read_aloud.next_utterance,
            read_aloud_playing: state.read_aloud.current.is_some(),
            has_draft_handoff_model: state.pickers.draft_handoff_model.is_some(),
            send_blocked_reason: state.composer.send_blocked_reason.clone(),
            account_switch: state.menus.account_switch.clone(),
            account_switch_visible: account_switch_visible(state, published_now_ms),
            option_grace_wake: state.menus.options.next_wake_ms(),
        }
    }

    /// True only when this tick fired at most an idle `TIMER_STALL`, emitted zero effects,
    /// requested neither publish nor render, and left every clock-driven state field untouched.
    fn is_noop(&self, core: &ChatCore, effects: &[Effect]) -> bool {
        let state = &core.state;
        let published_now_ms = core.published_context.now_millis();
        !self.hidden_rebuild_owed
            && effects.is_empty()
            && state.read_aloud.outbox.is_empty()
            && !state.core.publish_requested
            && !state.core.render_requested
            && state
                .core
                .fired_timers
                .iter()
                .all(|key| key == crate::session::constants::TIMER_STALL)
            && state.messages.compose_generation == self.compose_generation
            && !state.transcript_view.projection_rebuilt
            && state.messages.auto_reconnects == self.auto_reconnects
            && state.messages.last_watchdog_resync_at_ms == self.last_watchdog_resync_at_ms
            && state.session.working_started_at_ms == self.working_started_at_ms
            && state.extras.loading_started_at_ms.is_none()
            && state.questions.settled_approval.is_some() == self.has_settled_approval
            && state.extras.relayed_approvals.line_until == self.relayed_line_until
            && state.announcements.current.as_ref().map(|a| a.seq) == self.announcement_seq
            && state.read_aloud.next_utterance == self.read_aloud_utterance
            && state.read_aloud.current.is_some() == self.read_aloud_playing
            && state.pickers.draft_handoff_model.is_some() == self.has_draft_handoff_model
            && state.composer.send_blocked_reason == self.send_blocked_reason
            && state.menus.account_switch == self.account_switch
            && account_switch_visible(state, published_now_ms) == self.account_switch_visible
            && state.menus.options.next_wake_ms() == self.option_grace_wake
            && state.core.unreachable_run.is_none()
            && state.extras.panels.composer_cards.stop_sent_at_ms.is_none()
    }
}

/// What a hidden chat owes its document.
///
/// CDXC:SessionChat 2026-11-10 WHY: with nine agents working and one chat on screen, the chat host
/// thread was 82% busy and `republish` was 83% of it, nearly all of that `assemble_with` (68%),
/// while the chats off screen were the ones doing most of it: one event cost a hidden chat about
/// 1 ms, 4.3 MB and 18,300 allocations (memharness soak, one chat shown and eight hidden) for a
/// document no view drains; held back it costs about half the time and allocations. A hidden
/// chat ([`crate::Event::Visibility`]) still dispatches every event and runs every state step of
/// `republish` (pending echoes, composition, the projection, read aloud), so its state, the host's
/// deliveries and everything it sends stay exactly as before; only the document assembly and the
/// frame parts wait, at most [`HIDDEN_REBUILD_MS`] after the last rebuild, on a wake of their own,
/// and run at once when the chat is shown again. The publish requests of the turns held back are
/// kept here, so the rebuild ships whatever one of them would have shipped.
#[derive(Clone, Debug, Default)]
struct HiddenRebuild {
    /// The host clock of the last full rebuild.
    rebuilt_at_ms: Option<f64>,
    /// When the held-back rebuild is due, while one is owed.
    owed_at_ms: Option<f64>,
    /// A held-back turn asked for a publish (`CoreState::request_publish`).
    publish: bool,
    /// A held-back turn asked for a render (`CoreState::request_render`).
    render: bool,
}

/// The parts the host already has, which is what turns a whole list into a splice.
///
/// `native-host.ts` kept one `sent…` variable per channel and compared by array identity; unchanged
/// items kept their identity there (`native-presentation.ts` cached its projection), so comparing
/// by value here is the same test.
#[derive(Clone, Debug, Default)]
pub struct SentFrame {
    /// The parts counter the host was last sent, so a drain after a publish ships all four
    /// channels and a drain without one ships none.
    parts_revision: u64,
    items: Option<std::sync::Arc<crate::transcript::items::TranscriptItems>>,
    item_identities: Vec<u64>,
    subagent_items: Option<Vec<TranscriptItem>>,
    minimap: Option<Vec<MinimapMarker>>,
    row_details: Option<RowDetails>,
}

impl ChatCore {
    /// A core with nothing loaded yet: the document says "loading" and draws the skeleton.
    ///
    /// Assembled rather than hand-built, so an event that changes nothing the document can see
    /// leaves the revision at zero and the host's first drain ships no snapshot, which is where the
    /// TypeScript starts too (`start` pushes its boot read and publishes nothing).
    pub fn new() -> Self {
        let mut core = Self::default();
        core.document = assemble(&core.state, &core.context);
        core.parts = frame_parts(&core.state, &core.context);
        core
    }

    /// Applies one event and returns what the host must do.
    ///
    /// `context` carries the host's clock and UTC offset for this turn; every deadline, elapsed
    /// label, retry backoff and local-midnight boundary is measured against it, which is what
    /// makes the same inputs produce the same document.
    pub fn handle(&mut self, mut event: Event, context: ChatContext) -> Vec<Effect> {
        self.context = context;
        if let Event::RpcSettled { outcome, .. } = &mut event {
            crate::session::reads::humanize_unreachable(
                outcome,
                crate::session::computer::unreachable_message(&self.state),
            );
            // Any call the service answers, not only a transcript read, says it is back; the
            // composer's own calls are often the first through once a busy gxserver recovers.
            let answered = match &**outcome {
                crate::wire::RpcOutcome::Ok { .. } => true,
                crate::wire::RpcOutcome::Err { code, .. } => {
                    !crate::session::reads::is_unreachable(code.as_deref())
                }
            };
            crate::session::unreachable_grace::note(&mut self.state, &self.context, answered);
            if answered && self.state.messages.unreachable_since_ms.is_some() {
                crate::session::reads::note_reachable(&mut self.state, &self.context, true);
            }
        }
        // Index zero of the turn's clock reads is `now_ms` itself.
        self.state.core.clock_cursor = 1;
        self.state.core.skip_probe_if_unrequested = false;
        // A tick is the host's timer firing, so the host holds no timer now: the wake it was told
        // is spent, and the next one must reach it even when it is the same delay.
        let tick_pre = if matches!(event, Event::Tick) {
            self.armed_wake_at_ms = None;
            Some(TickSnapshot::capture(self))
        } else {
            None
        };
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
        let shown_again =
            self.state.core.hidden && matches!(event, Event::Visibility { shown: true });
        for expanded in expand(event) {
            effects.extend(events::dispatch(&mut self.state, &expanded, &self.context));
        }
        if shown_again {
            effects.extend(events::dispatch(
                &mut self.state,
                &Event::Tick,
                &self.context,
            ));
        }
        // Any call that hands the agent a message ends the new chat's worktree tray, whichever
        // family made it (a form answer, Send now), before this turn's document is built.
        crate::menus::draft_worktree::note_first_message(&mut self.state, false, &effects);
        effects.extend(self.refresh_state());
        // An answered Live page's questions, for its receipt (`page_labels`), once the rows above
        // say which pages were answered.
        effects.extend(crate::transcript::page_labels::ask_missing(&mut self.state));
        // The text of a sent message its command does not show, for its card.
        effects.extend(crate::transcript::sent_texts::ask_missing(
            &mut self.state,
            &self.context,
        ));
        if tick_pre
            .as_ref()
            .is_some_and(|pre| pre.is_noop(self, &effects))
        {
            self.state.core.skip_probe_if_unrequested = true;
        }
        if self.holds_rebuild() {
            self.hold_rebuild();
        } else {
            self.publish_if_moved();
        }
        // Read aloud's speech rides after the publish that shows it (`read_aloud/playback.rs`).
        effects.append(&mut self.state.read_aloud.outbox);
        // One wake for the whole core, not one per timer: the table knows which key is earliest,
        // and the host only has to be asked again when that answer changed.
        let wake = self.next_wake_ms();
        // The delay is rounded to a millisecond, so two reads of one deadline land within one.
        let wake_at = wake.map(|delay| self.context.now_ms + delay as f64);
        let moved = match (wake_at, self.armed_wake_at_ms) {
            (Some(at), Some(armed)) => (at - armed).abs() >= 1.0,
            (None, None) => false,
            _ => true,
        };
        if moved {
            self.armed_wake_at_ms = wake_at;
            effects.push(Effect::SetTimer { delay_ms: wake });
        }
        effects
    }

    /// Milliseconds until the core's earliest armed deadline, or `None` when nothing is armed.
    pub fn next_wake_ms(&self) -> Option<u64> {
        self.next_wake_ms_at(self.context.now_ms)
    }

    /// The earliest of the timers and a hidden chat's held-back rebuild, measured at `now_ms`.
    fn next_wake_ms_at(&self, now_ms: f64) -> Option<u64> {
        let timers = self.state.core.next_wake_ms(now_ms);
        // Rounded up, so the wake never lands before the rebuild is due and re-arms for nothing.
        let rebuild = self
            .hidden_rebuild
            .owed_at_ms
            .map(|due| (due - now_ms).max(0.0).ceil() as u64);
        match (timers, rebuild) {
            (Some(timers), Some(rebuild)) => Some(timers.min(rebuild)),
            (timers, rebuild) => timers.or(rebuild),
        }
    }

    /// Whether this turn's rebuild waits: the chat is hidden, it has published before, and its
    /// last rebuild was less than [`HIDDEN_REBUILD_MS`] ago. A show clears `hidden` in the
    /// dispatch, so the turn that shows a chat always rebuilds.
    fn holds_rebuild(&self) -> bool {
        let core = &self.state.core;
        core.hidden
            && self.published_once
            && core.controller_started
            && core.boot_error.is_none()
            && self
                .hidden_rebuild
                .rebuilt_at_ms
                .is_some_and(|at| self.context.now_ms - at < HIDDEN_REBUILD_MS)
    }

    /// Takes this held-back turn's publish requests into the owed rebuild and arms its wake.
    fn hold_rebuild(&mut self) {
        let core = &mut self.state.core;
        let requested = std::mem::take(&mut core.publish_requested);
        let rendered = std::mem::take(&mut core.render_requested);
        let skip_probe = std::mem::take(&mut core.skip_probe_if_unrequested);
        let chain_continued = std::mem::take(&mut core.chain_continued);
        // A pure no-op turn (e.g. an idle stall tick) changes nothing and must not schedule a
        // deferred hidden rebuild wake on its own.
        if skip_probe && !requested && !rendered && !self.state.transcript_view.projection_rebuilt {
            return;
        }
        // A turn whose chain continued without asking publishes nothing, as in `republish`.
        if !(chain_continued && !requested) {
            self.hidden_rebuild.publish |= requested;
            self.hidden_rebuild.render |= rendered;
        }
        if self.hidden_rebuild.owed_at_ms.is_none() {
            let since = self
                .hidden_rebuild
                .rebuilt_at_ms
                .unwrap_or(self.context.now_ms);
            self.hidden_rebuild.owed_at_ms = Some(since + HIDDEN_REBUILD_MS);
        }
    }

    /// The state every family reads.
    pub fn state(&self) -> &ChatState {
        &self.state
    }

    /// The state, for the host that seeds a core from what it had cached.
    pub fn state_mut(&mut self) -> &mut ChatState {
        &mut self.state
    }

    /// What the renderer should draw right now.
    pub fn document(&self) -> &Document {
        &self.document
    }

    /// The current publish revision.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The clock and locale the host last passed in.
    pub fn context(&self) -> &ChatContext {
        &self.context
    }

    /// The frame for a host whose last seen revision is `last_revision`.
    ///
    /// The document is left out when the host is already current, which is what keeps a
    /// once-a-second status frame from shipping the whole transcript.
    pub fn frame(&mut self, last_revision: u64) -> Frame {
        let now_ms = self.context.now_ms;
        self.frame_at(last_revision, now_ms)
    }

    /// The same frame, with `nextWakeMs` measured at the host's clock AT THE DRAIN.
    ///
    /// `take` in `native-host.ts` read `Date.now()` itself, so its wake is the remaining delay
    /// from the moment the host asks, not from the last event the core handled. A host that drains
    /// on a different turn from the one it last fed (which is every host: it ticks, then takes)
    /// would otherwise arm its timer that much too late.
    pub fn frame_at(&mut self, last_revision: u64, now_ms: f64) -> Frame {
        // `take` compared its four channels by IDENTITY, so a rebuild that reused every row
        // shipped the degenerate splice `{start: length, deleteCount: 0, items: []}`. The core's
        // projection revision stands in for that identity, and a splice that moves nothing is then
        // left out of the frame.
        // CDXC:SessionChat 2026-10-23 WHY: A channel that changes nothing on the receiver is not
        // sent: an empty splice, or an empty rail or row-detail map to a renderer that was never
        // sent one (it starts empty). Each still woke the view, which copied its whole row list
        // (desktop) or rebuilt it (phone) and redrew, and a backfill pass shipped one per pass.
        let rebuilt = self.sent.items.is_none() || self.parts_revision != self.sent.parts_revision;
        self.sent.parts_revision = self.parts_revision;
        let mut items_splice = None;
        if rebuilt {
            let moved = splice(
                self.sent
                    .items
                    .as_deref()
                    .map(|items| (items, self.sent.item_identities.as_slice())),
                (self.parts.items.as_ref(), &self.parts.item_identities),
            );
            self.sent.items = Some(std::sync::Arc::clone(&self.parts.items));
            self.sent.item_identities = self.parts.item_identities.clone();
            items_splice = (!moved.changes_nothing()).then_some(moved);
        }
        // The other three keep their identity when their content does: the minimap rail caches its
        // own projection, the subagent viewer hands back one stable list, and `rowDetails` is a
        // STRING, so `sentRowDetails === rowDetails` is a value comparison already.
        let subagent_splice =
            if self.sent.subagent_items.as_deref() == Some(self.parts.subagent_items.as_slice()) {
                None
            } else {
                let splice = splice(
                    self.sent
                        .subagent_items
                        .as_deref()
                        .map(|items| (items, &[][..])),
                    (self.parts.subagent_items.as_slice(), &[]),
                );
                self.sent.subagent_items = Some(self.parts.subagent_items.clone());
                (!splice.changes_nothing()).then_some(splice)
            };
        let minimap = if self.sent.minimap.as_deref() == Some(self.parts.minimap.as_slice()) {
            None
        } else {
            let first = self.sent.minimap.is_none();
            self.sent.minimap = Some(self.parts.minimap.clone());
            (!(first && self.parts.minimap.is_empty())).then(|| self.parts.minimap.clone())
        };
        let row_details = if self.sent.row_details.as_ref() == Some(&self.parts.row_details) {
            None
        } else {
            let first = self.sent.row_details.is_none();
            self.sent.row_details = Some(self.parts.row_details.clone());
            (!(first && self.parts.row_details.is_empty())).then(|| self.parts.row_details.clone())
        };
        Frame {
            items_splice,
            minimap,
            subagent_splice,
            row_details,
            revision: self.revision,
            snapshot: if last_revision == self.revision {
                None
            } else {
                Some(Box::new(self.document.clone()))
            },
            requests: Vec::new(),
            next_wake_ms: self.next_wake_ms_at(now_ms),
        }
    }

    /// Forgets what the host was last sent, so the next frame ships every channel whole.
    ///
    /// For a renderer that attaches to a core another renderer was drained from. The TypeScript
    /// never needed it, because each view booted its own brain with nothing sent; a host that keeps
    /// one core per session across views must call it, or the new view receives only the splice
    /// against the rows the OLD view held and draws an empty transcript.
    pub fn forget_sent(&mut self) {
        self.sent = SentFrame::default();
    }

    /// [`Self::frame_at`] for one of several renderers drawing the same chat, each keeping its own
    /// record of what it was sent. A new renderer starts from `SentFrame::default()` and so gets
    /// every channel whole.
    ///
    /// For a host that shows one chat in more than one window (the desktop's File > New Window):
    /// the splices are relative to what THIS renderer holds, so draining one renderer never
    /// leaves another splicing against rows it was not sent.
    pub fn frame_for(&mut self, sent: &mut SentFrame, last_revision: u64, now_ms: f64) -> Frame {
        std::mem::swap(&mut self.sent, sent);
        let frame = self.frame_at(last_revision, now_ms);
        std::mem::swap(&mut self.sent, sent);
        frame
    }

    /// The id for the next request the core asks for.
    ///
    /// One counter for the whole core, on the state, because every family draws from it and
    /// [`crate::Event::RpcSettled`] routes by id alone.
    pub fn allocate_request_id(&mut self) -> u64 {
        self.state.core.allocate_request_id()
    }

    /// Reassembles the document and bumps the revision when it changed.
    ///
    /// Only a real change bumps, because the revision is what the host's change gate reads: a bump
    /// with identical content would ship the whole document once a second for nothing.
    pub fn republish(&mut self) {
        let _ = self.refresh_state();
        self.publish_if_moved();
    }

    /// The state steps of a publish, which later dispatches read and a hidden chat still runs on
    /// every turn ([`HiddenRebuild`]).
    fn refresh_state(&mut self) -> Vec<Effect> {
        crate::session::working::stamp_working_started(&mut self.state, self.context.now_ms);
        // The two `useEffect`s the TypeScript ran before the composition read their state: the
        // pending echoes pruned against the authoritative list, and the pending tool row dropped
        // once the transcript retired it.
        crate::session::before_compose(&mut self.state, &self.context);
        let working = crate::session::working::is_working(&self.state);
        crate::session::composition::compose_cached(&mut self.state, None, working);
        // `presentation.update(state.messages, …)` runs here in `publish`, on the list the
        // composition above has just produced.
        crate::transcript::rows::refresh(&mut self.state, &self.context);
        // Transcript search reads the rows `rows::refresh` just built and may ask for an older page.
        let effects = crate::extras::settle::settle_search(&mut self.state, &self.context);
        // A "Go to chat" on a Resources item older than the loaded rows scrolls once they hold it.
        crate::questions::resource_modal::after_refresh(&mut self.state, &self.context);
        // Auto-read reads the `finalIds` the refresh above just computed.
        crate::read_aloud::observe(&mut self.state, &self.context);
        // Screen reader announcements observe settled replies, prompts, working state and errors.
        crate::announcements::observe(&mut self.state, &self.context);
        effects
    }

    /// Assembles the document and the frame parts, and bumps the revision when the document moved.
    fn publish_if_moved(&mut self) {
        // Whatever a hidden chat held back is part of this rebuild.
        let held = std::mem::take(&mut self.hidden_rebuild);
        self.hidden_rebuild.rebuilt_at_ms = Some(self.context.now_ms);
        // The test is "did the STATE change", asked in the only terms the core has: assemble the
        // new state at the clock the published document was assembled at. Equal means nothing but
        // the clock moved, and the TypeScript would not have published either, so the host keeps
        // the snapshot it has (its `snapshot` variable is not refreshed without a publish).
        let requested = std::mem::take(&mut self.state.core.publish_requested) || held.publish;
        let rendered = std::mem::take(&mut self.state.core.render_requested) || held.render;
        let chain_continued = std::mem::take(&mut self.state.core.chain_continued);
        // `start`'s `.catch`: `transcriptItems = []; snapshot = {status: 'error', error};
        // revision++`. It runs with no controller at all, so it is decided before the gate below
        // and replaces the document rather than assembling one.
        if let Some(error) = self.state.core.boot_error.take() {
            let mask = crate::transcript::screen_mask::mask_key(&self.state);
            self.document = boot_error_document(&error, mask);
            self.boot_failure = Some((error, mask));
            self.parts = FrameParts::default();
            self.parts_items_current = false;
            self.state.transcript_view.projection_revision += 1;
            self.parts_revision = self.state.transcript_view.projection_revision;
            self.published_context = self.context.clone();
            self.revision += 1;
            return;
        }
        // `if (controller) publish(...)`: before the boot read answers there is no controller, so
        // nothing the core has done can ship yet and the host's first drain is empty.
        if !self.state.core.controller_started {
            // A failed boot's error is masked like any document, also when Broadcast mode or the
            // private values change after it failed (ninth review).
            let mask = crate::transcript::screen_mask::mask_key(&self.state);
            if let Some((error, built)) = &mut self.boot_failure {
                if *built != mask {
                    *built = mask;
                    self.document = boot_error_document(error, mask);
                    self.revision += 1;
                }
            }
            return;
        }
        self.boot_failure = None;
        let skip_probe = std::mem::take(&mut self.state.core.skip_probe_if_unrequested);
        if chain_continued && !requested {
            return;
        }
        // A rebuilt projection is a publish of its own: `update` rebuilds only when one of its
        // inputs changed identity, every one of those is a `useState` value the lifecycle
        // republishes on, and `take` then ships the new (if equal) array as a degenerate splice.
        // Holding the flag until the next real change shipped that splice a turn late.
        let rebuilt = self.state.transcript_view.projection_rebuilt;
        // The transcript items only move on a rebuild, so the probe compares the three small
        // channels and leaves the items alone: cloning every projected row twice per event was
        // most of a state frame's cost on a long chat.
        // The minimap rail is written only by the projection rebuild, which is `rebuilt` itself,
        // so it is not serialized again here to be compared on every other event; the subagent
        // list is compared where it is stored instead of through a copy.
        let parts_moved = rebuilt
            || !self
                .state
                .extras
                .subagent
                .view
                .items
                .eq_slice(&self.parts.subagent_items)
            || crate::transcript::row_details(&self.state, &self.published_context)
                != self.parts.row_details;
        if skip_probe
            && !requested
            && !parts_moved
            && self.published_once
            && held.owed_at_ms.is_none()
        {
            self.hidden_rebuild.rebuilt_at_ms = held.rebuilt_at_ms;
            return;
        }
        // CDXC:SessionChat 2026-11-10 WHY: the probe (the whole document assembled again at the published clock) only answers whether the state moved, and that answer is read twice below: by the gate, which a requested publish or moved parts pass anyway, and by the panel clock, which a render, a quiet action or a first publish decide on their own. When both are decided it is not built, which left one assembly instead of two on most events of a working chat (a frame asks for a render).
        let decided = (requested || parts_moved)
            && (rendered || self.state.core.quiet_action || !self.published_once);
        let mut probe = None;
        let state_moved = decided || {
            let mut assembled = assemble_with(
                &self.state,
                &self.published_context,
                &mut self.assemble_cache,
            );
            // `probe.reactive() != self.document.reactive()` without copying both documents: the
            // one key `reactive` blanks is made equal on the probe, and given back if it is kept.
            let async_questions = std::mem::replace(
                &mut assembled.async_questions,
                self.document.async_questions.clone(),
            );
            let moved = assembled != self.document;
            if moved {
                assembled.async_questions = async_questions;
                probe = Some(assembled);
            }
            moved
        };
        if !requested && !parts_moved && !state_moved {
            return;
        }
        // A publish that follows a state change re-rendered the controller, and the render is
        // where `nativeAccountPanel` reads the clock; one that did not (a fleet tick, a backfill
        // batch, an action's close) ships the last render's panel.
        let quiet = std::mem::take(&mut self.state.core.quiet_action);
        let panel_clock = self.state.menus.panel_clock_ms;
        if rendered || (state_moved && !quiet) || !self.published_once {
            // The LAST render of the call is the one that published, and a call that renders
            // twice (a page answer, then the loading flag) reads its panel clock twice.
            self.state.menus.panel_clock_ms = Some(self.context.clock_read(usize::MAX));
        }
        // CDXC:SessionChat 2026-11-26 WHY: a chat that settles several answers in one drive runs
        // them within the same millisecond, and each one assembled the document twice: the probe
        // at the published clock, then the document at this turn's. When the two clocks read the
        // same and the panel clock stayed put, the probe IS that document (`assemble_with` reads
        // only the state and these context fields), so it is kept instead of built again.
        let same_clock = self.state.menus.panel_clock_ms == panel_clock
            && self.context.now_ms == self.published_context.now_ms
            && self.context.utc_offset_minutes == self.published_context.utc_offset_minutes
            && self.context.clock_reads == self.published_context.clock_reads
            && self.context.formatted_times == self.published_context.formatted_times;
        let mut document = match probe {
            Some(probe) if same_clock => probe,
            _ => assemble_with(&self.state, &self.context, &mut self.assemble_cache),
        };
        // What came into the Inbox joins an open Catch up (`inbox_catch_up::arrivals`).
        let joined = match &document.work_dock {
            ghostex_gx_protocol::Tri::Value(dock) => {
                crate::extras::inbox_catch_up::arrivals::take_in(&mut self.state, dock)
            }
            _ => false,
        };
        if joined {
            document = assemble_with(&self.state, &self.context, &mut self.assemble_cache);
        }
        // An Inbox that new rows opened again forgets the reader's fold (`inbox_fold`).
        crate::extras::inbox_fold::forget_reopened_fold(&mut self.state, &document);
        // The rows only change when the projection rebuilt (`transcript::rows` hands back its
        // list), so without a rebuild the list already held is kept: copying it and comparing it
        // row by row on every publish was most of a keystroke's cost on a long chat.
        let keep_items =
            !rebuilt && self.parts_items_current && !self.state.transcript_view.items.is_empty();
        // No projection and no new pending/deferred objects: the rail and row
        // identities are identical. Only the side viewer and detail panel can move.
        let reuse = keep_items
            && !crate::composer::page_box::is_page_box(&self.state)
            && self.parts_object_counter == self.state.messages.deferred_object_counter;
        let parts = if reuse {
            let subagent_items = crate::extras::subagent_rows(&self.state, &self.context);
            let row_details = crate::transcript::row_details(&self.state, &self.context);
            if self.published_once
                && document == self.document
                && subagent_items == self.parts.subagent_items
                && row_details == self.parts.row_details
            {
                return;
            }
            FrameParts {
                subagent_items,
                row_details,
                ..std::mem::take(&mut self.parts)
            }
        } else if keep_items {
            let items = std::mem::take(&mut self.parts.items);
            frame_parts_with_items(&self.state, &self.context, items)
        } else {
            frame_parts(&self.state, &self.context)
        };
        // CDXC:SessionChat 2026-10-01 WHY: The imperative publishes above (`requested`) ship
        // whether or not anything moved, and every keystroke asks for one (`composerSelection`
        // follows the caret, the composer measures itself), so a typing user received about ten
        // snapshots a second identical to the one before, and a streaming reply shipped the
        // unchanged document again beside every row splice; each one redraws the whole chat on the
        // desktop, the web build and the phone. The revision, which is what puts the document in a
        // frame, now moves only when the document did; the rows, the minimap, the subagent list and
        // the row details still ship whenever they change, on their own channels.
        let document_moved = !self.published_once || document != self.document;
        // Compared only when the answer matters: a rebuild publishes whatever the parts say.
        let parts_unchanged = !reuse
            && !document_moved
            && !rebuilt
            && if keep_items {
                parts.item_identities == self.parts.item_identities
                    && parts.subagent_items == self.parts.subagent_items
                    && parts.minimap == self.parts.minimap
                    && parts.row_details == self.parts.row_details
            } else {
                parts == self.parts
            };
        if parts_unchanged {
            if keep_items {
                self.parts.items = parts.items;
            }
            return;
        }
        self.document = document;
        self.parts = parts;
        self.parts_object_counter = self.state.messages.deferred_object_counter;
        self.parts_items_current = !self.state.transcript_view.items.is_empty();
        if std::mem::take(&mut self.state.transcript_view.projection_rebuilt) {
            self.state.transcript_view.projection_revision += 1;
        }
        self.parts_revision = self.state.transcript_view.projection_revision;
        self.published_context = self.context.clone();
        if document_moved {
            self.revision += 1;
        }
        if !self.published_once {
            self.published_once = true;
            self.sent.minimap = None;
            self.sent.subagent_items = None;
        }
    }

    /// Replaces the document and bumps the revision, for a host seeding a cached frame.
    pub fn publish(&mut self, document: Document) {
        self.document = document;
        self.published_context = self.context.clone();
        self.revision += 1;
    }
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

/// `itemsSplice(previous, next)`: replace `deleteCount` items at `start` with `items`.
///
/// CDXC:SessionChat 2026-09-18 WHY:
/// A live status row changes once a second, and shipping the whole transcript for it cost about 1MB
/// of JSON per frame on a 139-message session. Only the changed window ships; GPUI
/// splices its item list and list state the same way.
/// SEE-ALSO: apps/desktop/src/app/native_chat/state.rs (pump).
///
/// Each side is the items and their identities ([`FrameParts::item_identities`]): an item is the
/// same object only when its value AND its identity are unchanged.
///
/// A row both lists hold from one shared chunk (the settled turns, `transcript/items.rs`) is the same
/// value, so only its identity is compared.
fn splice<Rows: ItemRows + ?Sized>(
    previous: Option<(&Rows, &[u64])>,
    next: (&Rows, &[u64]),
) -> ItemsSplice {
    let (next, next_identities) = next;
    let Some((previous, previous_identities)) = previous else {
        return ItemsSplice {
            start: 0,
            delete_count: 0,
            items: (0..next.row_count())
                .map(|at| next.row(at).clone())
                .collect(),
            length: next.row_count(),
        };
    };
    let identity = |identities: &[u64], at: usize| identities.get(at).copied().unwrap_or_default();
    let same = |left: usize, right: usize| {
        identity(previous_identities, left) == identity(next_identities, right)
            && (previous.same_row(left, next, right) || previous.row(left) == next.row(right))
    };
    let (previous_len, next_len) = (previous.row_count(), next.row_count());
    let limit = previous_len.min(next_len);
    let mut start = 0;
    while start < limit && same(start, start) {
        start += 1;
    }
    let mut end = 0;
    while end < limit - start && same(previous_len - 1 - end, next_len - 1 - end) {
        end += 1;
    }
    ItemsSplice {
        start,
        delete_count: previous_len - start - end,
        items: (start..next_len - end)
            .map(|at| next.row(at).clone())
            .collect(),
        length: next_len,
    }
}

/// The document of a chat whose boot read failed: `{status: 'error', error}`, masked while the
/// screen mask is on, since the read's error can name a host, an address or a path.
fn boot_error_document(error: &str, mask: Option<u64>) -> Document {
    let mut document = Document {
        status: "error".to_string(),
        error: ghostex_gx_protocol::Tri::Value(error.to_string()),
        ..Default::default()
    };
    if mask.is_some() {
        crate::transcript::screen_mask::mask_document(
            &mut document,
            &mut crate::transcript::screen_mask::MaskedParts::default(),
        );
    }
    document
}
