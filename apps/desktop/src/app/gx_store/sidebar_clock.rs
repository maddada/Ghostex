//! The sidebar's own once-a-second tick, and the armed Delayed Send / Close After Done labels the
//! chat's working row draws.
//!
//! CDXC:Sidebar 2026-09-21 WHY:
//! The old projection ran a timer once a second for the life of the app and published a clock row
//! per session. Two things rode that tick and nothing else has their
//! cadence: the armed-timer labels every open chat draws, and the re-read of the two client-storage
//! values the menus need, which a titlebar Keep Awake or an agent launched from another surface
//! moves without the store or a publish ever reporting it. The LIST's own labels do not ride it:
//! the view model says exactly when the next one reads differently and the host books one timer for
//! that moment (`gx_store_book_sidebar_deadline`), so an idle sidebar still wakes once an hour
//! rather than three thousand six hundred times.

use std::time::Duration;

use crate::GhostexGpuiApp;

use super::host::now_ms;

/// The projection's own cadence while startup readiness is settling or any armed countdown is
/// active: a label that says `00:31` must read `00:30` a second later.
const FAST_TICK: Duration = Duration::from_secs(1);
/// Housekeeping cadence when the sidebar is ready and no session has an armed action; settings
/// edits, tunnel transitions, window focus and menu opens trigger immediate forced refreshes.
const IDLE_TICK: Duration = Duration::from_secs(12);

impl GhostexGpuiApp {
    /// Whether the sidebar clock needs the 1s cadence right now: only while the sidebar list is
    /// still waiting to become ready or at least one session has an armed timer label.
    pub(super) fn gx_store_sidebar_clock_fast(&self) -> bool {
        !self.gx_store_sidebar_list_ready()
            || self.gx_store.sidebar_list.has_armed_actions
            || !self.native_sidebar.armed_actions.is_empty()
    }

    /// Starts the adaptive clock once. Called from the store's bootstrap, whether or not a daemon
    /// transport is configured yet.
    pub(super) fn gx_store_start_sidebar_clock(&mut self, cx: &mut gpui::Context<Self>) {
        if self.gx_store.sidebar_list.clock_started {
            return;
        }
        self.gx_store.sidebar_list.clock_started = true;
        self.watch_links(cx);
        // The wait for the two legs the list needs starts here, with the app
        // (gx_store/sidebar_ready.rs).
        self.gx_store.sidebar_list.ready_recovery_mut().start();
        self.gx_store_schedule_sidebar_clock(cx);
    }

    /// Books the next adaptive wake: `FAST_TICK` (1s) while loading or while armed countdowns are
    /// active, and `IDLE_TICK` (12s) otherwise. Bumping `clock_generation` supersedes any prior
    /// idle timer when a newly armed action arrives mid-sleep.
    fn gx_store_schedule_sidebar_clock(&mut self, cx: &mut gpui::Context<Self>) {
        let fast = self.gx_store_sidebar_clock_fast();
        let list = &mut self.gx_store.sidebar_list;
        list.clock_generation = list.clock_generation.wrapping_add(1);
        let generation = list.clock_generation;
        list.clock_fast_mode = fast;
        let delay = if fast { FAST_TICK } else { IDLE_TICK };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |this, cx| {
                if this.gx_store.sidebar_list.clock_generation != generation {
                    return;
                }
                this.gx_store_sidebar_clock_tick(cx);
                this.gx_store_schedule_sidebar_clock(cx);
            });
        })
        .detach();
    }

    /// Recomputes `has_armed_actions` after store snapshots/deltas or delayed-send mutations,
    /// immediately updates armed labels on transitions, and switches the clock from idle to 1s
    /// without waiting out the idle sleep when a timer becomes armed.
    pub(super) fn gx_store_sync_armed_actions_clock(&mut self, cx: &mut gpui::Context<Self>) {
        let has_armed = ghostex_gx_core::has_armed_actions(
            &self.gx_store.core,
            &self.gx_store.sidebar_list.last_inputs.host,
        );
        let was_armed = self.gx_store.sidebar_list.has_armed_actions;
        self.gx_store.sidebar_list.has_armed_actions = has_armed;
        if has_armed || was_armed || !self.native_sidebar.armed_actions.is_empty() {
            self.gx_store_refresh_armed_actions(cx);
        }
        if self.gx_store.sidebar_list.clock_started
            && self.gx_store_sidebar_clock_fast()
            && !self.gx_store.sidebar_list.clock_fast_mode
        {
            self.gx_store_schedule_sidebar_clock(cx);
        }
    }

    fn gx_store_sidebar_clock_tick(&mut self, cx: &mut gpui::Context<Self>) {
        // A leg the list is still waiting for after a few seconds is declared absent, so the
        // loading skeleton has an end (gx_store/sidebar_ready.rs). First, because everything below
        // asks whether the list is ready.
        self.gx_store_check_sidebar_ready_recovery(cx);
        // The machine tabs: the settings say which machines exist and the connect states say how
        // they are doing, so a tab the sidebar no longer offers falls back to this computer here.
        // Reused for `TABS_MAX_AGE` (10s) on ticks; settings edits, connect/disconnect transitions,
        // window focus and bootstrap still force it immediately.
        self.gx_store_sync_remote_clients(false, cx);
        self.gx_store.sidebar_list.has_armed_actions = ghostex_gx_core::has_armed_actions(
            &self.gx_store.core,
            &self.gx_store.sidebar_list.last_inputs.host,
        );
        if self.gx_store.sidebar_list.has_armed_actions
            || !self.native_sidebar.armed_actions.is_empty()
        {
            self.gx_store_refresh_armed_actions(cx);
        }
        // Notices out-of-band Keep Awake or launcher writes on the housekeeping cadence; settings
        // edits, window focus and menu opens force it immediately (gx_store/sidebar_menus.rs).
        self.gx_store_poll_menu_host(false, cx);
        // Every periodic counter the store owns. It rode the old projection's comparison until
        // M4d part 2 step 7, which is what a publish drove; this is the cadence that survives the
        // page (gx_store/sidebar_self_check.rs). The records rate-limit themselves to once a
        // minute and write nothing while routine logging is off.
        self.gx_store_sidebar_summaries();
    }

    /// Rebuilds the armed-timer labels of every session and hands the changed ones to the open
    /// chats. Keyed by sidebar session id, in the shape `working_strip.rs` and
    /// `session-chat-working-strip.tsx` draw, so neither renderer changes.
    ///
    /// CDXC:SessionChat 2026-09-21 WHY:
    /// Computed for EVERY session rather than for the drawn rows, which is why it walks the
    /// presentation rather than the sidebar view: a session the machine filter, the Space, a tag
    /// filter or Show Hidden leaves out still has a chat open on it. That is the same reason
    /// the page's own clock walked the zustand store's `sessionsById` instead of the published list.
    pub(super) fn gx_store_refresh_armed_actions(&mut self, cx: &mut gpui::Context<Self>) {
        let now_ms = now_ms();
        let armed = {
            let store = &self.gx_store;
            ghostex_gx_core::armed_actions_by_session(
                &store.core,
                &store.sidebar_list.last_inputs.host,
                now_ms,
            )
        };
        let mut changed = armed.len() != self.native_sidebar.armed_actions.len();
        let mut next = std::collections::HashMap::with_capacity(armed.len());
        for (session_id, actions) in armed {
            let value = serde_json::Value::Array(
                actions
                    .iter()
                    .map(|action| serde_json::json!({ "id": action.id, "label": action.label }))
                    .collect(),
            );
            changed |= self.native_sidebar.armed_actions.get(&session_id) != Some(&value);
            next.insert(session_id, value);
        }
        if !changed {
            return;
        }
        self.native_sidebar.armed_actions = next;
        self.sync_session_chat_armed_actions(cx);
    }
}
