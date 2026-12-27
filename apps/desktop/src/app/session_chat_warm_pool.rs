use crate::app::core::*;
use crate::app::model::agents_terminal_startup::runtime_sessions::*;
use crate::app::model::session_chat_parking::*;
use crate::app::native_chat::state::NativeChatView;
use crate::prelude::*;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use crate::app::session_chat_prewarm::NATIVE_CHAT_WARM_VIEWS_TOTAL;
/// How often hidden views are paused and the pool trimmed.
const NATIVE_CHAT_POOL_PASS_INTERVAL: Duration = Duration::from_secs(3);
/// A view pauses its subscription and trims view-only caches after being off screen this long,
/// so flipping between a few sessions keeps them all live.
pub(crate) const NATIVE_CHAT_PAUSE_AFTER_HIDDEN: Duration = Duration::from_secs(20);
/// Transcript row threshold above which an idle hidden view is evicted early so `ChatStore::prune`
/// can reclaim the oversize `ChatCore` (`MAX_RETAINED_MESSAGES` in `gx_chat/store.rs`).
const NATIVE_CHAT_OVERSIZE_ITEMS: usize = 1_200;
/// Hidden duration after which an evictable oversize (>1,200 rows) view is dropped cleanly.
const NATIVE_CHAT_EVICT_OVERSIZE_AFTER_HIDDEN: Duration = Duration::from_secs(60);
/// Hidden duration after which any evictable idle view is dropped cleanly so `ChatStore::prune`
/// can reclaim detached chats (`IDLE_RETENTION` in `gx_chat/store.rs`).
const NATIVE_CHAT_EVICT_IDLE_AFTER_HIDDEN: Duration = Duration::from_secs(5 * 60);

/// How long an idle view is kept once it is off screen.
pub(crate) fn hidden_chat_stays_for(view: &NativeChatView) -> Duration {
    match chat_is_oversize(view) {
        true => NATIVE_CHAT_EVICT_OVERSIZE_AFTER_HIDDEN,
        false => NATIVE_CHAT_EVICT_IDLE_AFTER_HIDDEN,
    }
}

fn chat_is_oversize(view: &NativeChatView) -> bool {
    view.items.len() > NATIVE_CHAT_OVERSIZE_ITEMS
        || view
            .runtime
            .as_ref()
            .is_some_and(|runtime| runtime.is_oversized())
}

struct HiddenChatView {
    last_render: Option<Instant>,
    project_id: Option<String>,
    session_id: TerminalSessionId,
    generation: u64,
    evictable: bool,
    oversize: bool,
    hidden_for: Duration,
}

thread_local! {
    /// When each runtime generation was last seen hidden by the pool pass, per workspace window:
    /// one window's pass must not forget another window's hidden chats (app/workspace_windows/).
    static HIDDEN_SINCE: RefCell<HashMap<gpui::EntityId, HashMap<u64, Instant>>> =
        RefCell::new(HashMap::new());
    /// `(project_id, session_id)` pairs evicted by the warm pool so background prewarm does not
    /// churn them back into memory until the user opens them again.
    static EVICTED_PREWARM_SUPPRESSED: RefCell<
        HashMap<gpui::EntityId, HashSet<(Option<String>, TerminalSessionId)>>,
    > = RefCell::new(HashMap::new());
}

impl GhostexGpuiApp {
    /// Runs the pool pass on a timer; a no-op when it is already running.
    pub(crate) fn ensure_native_chat_pool_pass(&mut self, cx: &mut gpui::Context<Self>) {
        if self.native_chat_pool_pass_scheduled {
            return;
        }
        self.native_chat_pool_pass_scheduled = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(NATIVE_CHAT_POOL_PASS_INTERVAL)
                    .await;
                if this
                    .update(cx, |this, cx| this.native_chat_pool_pass(cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    /// Whether background prewarm should skip `(project_id, session_id)` because the warm pool
    /// evicted it while hidden; cleared once the user shows that session again.
    pub(crate) fn is_native_chat_prewarm_suppressed(
        &self,
        window_app: gpui::EntityId,
        project_id: Option<&str>,
        session_id: TerminalSessionId,
    ) -> bool {
        EVICTED_PREWARM_SUPPRESSED.with_borrow(|suppressed| {
            suppressed.get(&window_app).is_some_and(|set| {
                set.iter()
                    .any(|(project, id)| *id == session_id && project.as_deref() == project_id)
            })
        })
    }

    /// CDXC:SessionChat 2026-09-19 WHY:
    /// Every native chat view kept its own runtime alive and subscribed for as long as its session existed: the ones the user opened, the prewarmed ones, and every view of every project switched away from. Thirty of them were live at once, and with eighteen sessions streaming the service thread spent most of its time relaying frames nobody was looking at, which is what made the app burn CPU.
    /// A view that is not in a visible pane has its document paused (`pause_session_chat_runtime`): its chat stays retained and followed in the Rust chat host, view-only caches are released, and the view gets everything it missed in one drain the moment it is shown again, so switching stays fast. Beyond the app-wide total, or once hidden past the oversize (60s) / idle (5m) thresholds, evictable hidden views are dropped cleanly so `ChatHostHandle::drop` sends `Detach` (`listeners -> 0`) and re-enables `ChatStore::prune()`; views holding unsent text, unfinished requests, or an unrecorded send (#1050) are never evicted.
    fn native_chat_pool_pass(&mut self, cx: &mut gpui::Context<Self>) {
        let visible = self.native_chat_visible_sessions.clone();
        let window_app = cx.entity_id();
        let active_project = self.agents_workspace_project_id.clone();
        if !visible.is_empty() {
            EVICTED_PREWARM_SUPPRESSED.with_borrow_mut(|suppressed| {
                if let Some(set) = suppressed.get_mut(&window_app) {
                    set.retain(|(project, session_id)| {
                        !(project == &active_project && visible.contains(session_id))
                    });
                }
            });
        }
        let mut hidden: Vec<HiddenChatView> = Vec::new();
        for (session_id, view) in &self.native_chat_views {
            if visible.contains(session_id) {
                continue;
            }
            let Some(state) = self.agents_chat_page_states.get(session_id) else {
                continue;
            };
            let (last_render, evictable, oversize) = Self::native_chat_pool_facts(view, state, cx);
            hidden.push(HiddenChatView {
                last_render,
                project_id: None,
                session_id: *session_id,
                generation: state.generation,
                evictable,
                oversize,
                hidden_for: Duration::ZERO,
            });
        }
        for (project_id, parked) in &self.parked_agents_chat_runtimes_by_project {
            for (session_id, view) in &parked.native_views {
                let Some(state) = parked.page_states.get(session_id) else {
                    continue;
                };
                let (last_render, evictable, oversize) =
                    Self::native_chat_pool_facts(view, state, cx);
                hidden.push(HiddenChatView {
                    last_render,
                    project_id: Some(project_id.clone()),
                    session_id: *session_id,
                    generation: state.generation,
                    evictable,
                    oversize,
                    hidden_for: Duration::ZERO,
                });
            }
        }
        let now = Instant::now();
        HIDDEN_SINCE.with_borrow_mut(|since| {
            let since = since.entry(window_app).or_default();
            let hidden_generations = hidden
                .iter()
                .map(|entry| entry.generation)
                .collect::<HashSet<_>>();
            since.retain(|generation, _| hidden_generations.contains(generation));
            for entry in &mut hidden {
                let tracked = now.duration_since(*since.entry(entry.generation).or_insert(now));
                // A view drawn recently inside a floating sessions panel resets its effective
                // hidden age so neither pause-trim nor idle eviction drops an actively viewed pane.
                entry.hidden_for = match entry.last_render {
                    Some(last) => tracked.min(now.saturating_duration_since(last)),
                    None => tracked,
                };
            }
        });
        let due_pause = hidden
            .iter()
            .filter(|entry| entry.hidden_for >= NATIVE_CHAT_PAUSE_AFTER_HIDDEN)
            .map(|entry| entry.generation)
            .collect::<Vec<_>>();
        for generation in due_pause {
            if !self.session_chat_paused_generations.contains(&generation) {
                self.pause_session_chat_runtime(generation, cx);
            } else if let Some(view) = self.native_chat_for_generation(generation)
                && !view.read(cx).text_view_cache_empty()
            {
                view.update(cx, |view, cx| view.trim_caches_for_pause(cx));
            }
        }
        let mut remaining = Vec::with_capacity(hidden.len());
        for entry in hidden {
            let timed_evict = entry.evictable
                && ((entry.oversize
                    && entry.hidden_for >= NATIVE_CHAT_EVICT_OVERSIZE_AFTER_HIDDEN)
                    || entry.hidden_for >= NATIVE_CHAT_EVICT_IDLE_AFTER_HIDDEN);
            if timed_evict {
                self.evict_hidden_chat_view(
                    window_app,
                    active_project.as_deref(),
                    entry.project_id.as_deref(),
                    entry.session_id,
                    entry.generation,
                    cx,
                );
            } else {
                remaining.push(entry);
            }
        }
        let total = self.native_chat_views_total();
        let mut excess = total.saturating_sub(NATIVE_CHAT_WARM_VIEWS_TOTAL);
        if excess == 0 {
            return;
        }
        remaining.sort_by_key(|entry| entry.last_render);
        for entry in remaining {
            if excess == 0 {
                break;
            }
            if !entry.evictable {
                continue;
            }
            self.evict_hidden_chat_view(
                window_app,
                active_project.as_deref(),
                entry.project_id.as_deref(),
                entry.session_id,
                entry.generation,
                cx,
            );
            excess -= 1;
        }
    }

    fn evict_hidden_chat_view(
        &mut self,
        window_app: gpui::EntityId,
        active_project: Option<&str>,
        project_id: Option<&str>,
        session_id: TerminalSessionId,
        generation: u64,
        cx: &mut gpui::Context<Self>,
    ) {
        match project_id {
            None => self.evict_native_chat_view(session_id, cx),
            Some(project_id) => self.evict_parked_native_chat_view(project_id, session_id, cx),
        }
        let suppressed_project = project_id.or(active_project).map(str::to_owned);
        EVICTED_PREWARM_SUPPRESSED.with_borrow_mut(|suppressed| {
            suppressed
                .entry(window_app)
                .or_default()
                .insert((suppressed_project, session_id));
        });
        HIDDEN_SINCE.with_borrow_mut(|since| {
            if let Some(entries) = since.get_mut(&window_app) {
                entries.remove(&generation);
            }
        });
    }

    fn native_chat_pool_facts(
        view: &Entity<NativeChatView>,
        state: &SessionChatPageState,
        cx: &gpui::App,
    ) -> (Option<Instant>, bool, bool) {
        let view = view.read(cx);
        let evictable = view.draft.trim().is_empty()
            && state.pending_native_requests == 0
            && !view.has_work_on_its_way();
        (view.last_render, evictable, chat_is_oversize(view))
    }

    /// Stops a hidden view's document and releases view-only caches: the chat stays retained and
    /// followed, and the view is sent only the requests it must perform until it is shown again.
    pub(crate) fn pause_session_chat_runtime(
        &mut self,
        generation: u64,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.session_chat_paused_generations.contains(&generation) {
            return;
        }
        let Some(view) = self.native_chat_for_generation(generation) else {
            return;
        };
        self.session_chat_paused_generations.insert(generation);
        view.update(cx, |view, cx| {
            view.set_document_paused(true, cx);
            view.trim_caches_for_pause(cx);
        });
    }

    /// Restarts a paused view's document, which drains everything it missed in one frame.
    pub(crate) fn resume_session_chat_runtime(
        &mut self,
        generation: u64,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.session_chat_paused_generations.remove(&generation) {
            return;
        }
        if let Some(view) = self.native_chat_for_generation(generation) {
            view.update(cx, |view, cx| {
                view.set_document_paused(false, cx);
                cx.notify();
            });
        }
    }

    /// Resumes every runtime whose view is in a visible pane; called after the reconcile computes that set and when a view paints.
    pub(crate) fn resume_visible_native_chat_runtimes(&mut self, cx: &mut gpui::Context<Self>) {
        if !self.native_chat_visible_sessions.is_empty() {
            let window_app = cx.entity_id();
            let active_project = self.agents_workspace_project_id.as_deref();
            let visible = &self.native_chat_visible_sessions;
            EVICTED_PREWARM_SUPPRESSED.with_borrow_mut(|suppressed| {
                if let Some(set) = suppressed.get_mut(&window_app) {
                    set.retain(|(project, session_id)| {
                        !(project.as_deref() == active_project && visible.contains(session_id))
                    });
                }
            });
        }
        if self.session_chat_paused_generations.is_empty() {
            return;
        }
        let generations = self
            .native_chat_visible_sessions
            .iter()
            .filter_map(|session_id| self.agents_chat_page_states.get(session_id))
            .map(|state| state.generation)
            .collect::<Vec<_>>();
        for generation in generations {
            self.resume_session_chat_runtime(generation, cx);
        }
    }

    /// Takes down the child windows of every view whose pane is not on screen, which is also what
    /// keeps a warmed-up view that was never shown from opening one.
    pub(crate) fn dismiss_native_chat_windows_leaving_view(
        &mut self,
        visible: &HashSet<TerminalSessionId>,
        cx: &mut gpui::Context<Self>,
    ) {
        let hidden = self
            .native_chat_views
            .iter()
            .filter(|(session_id, _)| !visible.contains(*session_id))
            .map(|(_, view)| view.clone())
            .collect::<Vec<_>>();
        for view in hidden {
            view.update(cx, |view, cx| view.dismiss_windows_for_hidden_pane(cx));
        }
    }

    /// Reopens the modals of views whose pane is on screen again, on its current frame. Views that
    /// never lost their pane answer this with nothing to do.
    pub(crate) fn restore_native_chat_windows_entering_view(
        &mut self,
        visible: &HashSet<TerminalSessionId>,
        cx: &mut gpui::Context<Self>,
    ) {
        let shown = visible
            .iter()
            .filter_map(|session_id| self.native_chat_views.get(session_id).cloned())
            .collect::<Vec<_>>();
        for view in shown {
            view.update(cx, |view, cx| view.restore_windows_for_shown_pane(cx));
        }
    }

    /// A painted pane is on screen by definition: resume its runtime and give it back the modals it
    /// was holding, even if no reconcile ran since it was selected.
    pub(crate) fn note_native_chat_pane_painted(
        &mut self,
        session_id: TerminalSessionId,
        cx: &mut gpui::Context<Self>,
    ) {
        self.resume_native_chat_runtime_for_session(session_id, cx);
        if let Some(view) = self.native_chat_views.get(&session_id).cloned() {
            view.update(cx, |view, cx| view.restore_windows_for_shown_pane(cx));
        }
    }

    /// A painted view is visible by definition; resume it even if no reconcile ran since it was selected.
    pub(crate) fn resume_native_chat_runtime_for_session(
        &mut self,
        session_id: TerminalSessionId,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(generation) = self
            .agents_chat_page_states
            .get(&session_id)
            .map(|state| state.generation)
        else {
            return;
        };
        let window_app = cx.entity_id();
        let active_project = self.agents_workspace_project_id.as_deref();
        EVICTED_PREWARM_SUPPRESSED.with_borrow_mut(|suppressed| {
            if let Some(set) = suppressed.get_mut(&window_app) {
                set.retain(|(project, id)| {
                    !(*id == session_id && project.as_deref() == active_project)
                });
            }
        });
        self.native_chat_visible_sessions.insert(session_id);
        self.resume_session_chat_runtime(generation, cx);
    }

    /// Drops a hidden view of the active project while keeping the session's chat mode, so showing it again recreates the view.
    fn evict_native_chat_view(
        &mut self,
        session_id: TerminalSessionId,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(view) = self.native_chat_views.remove(&session_id) {
            view.update(cx, |view, cx| view.dismiss_windows_for_hidden_pane(cx));
        }
        self.session_chat_composer_ready_sessions
            .remove(&session_id);
        self.session_chat_composer_empty_reports.remove(&session_id);
        if let Some(state) = self.agents_chat_page_states.remove(&session_id) {
            self.session_chat_paused_generations
                .remove(&state.generation);
        }
        self.record_session_chat_lifecycle(session_id, "sessionChat.nativePageRemoved", "warmPool");
    }

    fn evict_parked_native_chat_view(
        &mut self,
        project_id: &str,
        session_id: TerminalSessionId,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(parked) = self
            .parked_agents_chat_runtimes_by_project
            .get_mut(project_id)
        else {
            return;
        };
        let removed_view = parked.native_views.remove(&session_id);
        parked.composer_ready_sessions.remove(&session_id);
        parked.composer_empty_reports.remove(&session_id);
        let state = parked.page_states.remove(&session_id);
        if let Some(view) = removed_view {
            view.update(cx, |view, cx| view.dismiss_windows_for_hidden_pane(cx));
        }
        if let Some(state) = state {
            self.session_chat_paused_generations
                .remove(&state.generation);
        }
    }

    /// Native chat views alive across the active and parked projects.
    pub(crate) fn native_chat_views_total(&self) -> usize {
        self.native_chat_views.len()
            + self
                .parked_agents_chat_runtimes_by_project
                .values()
                .map(|parked| parked.native_views.len())
                .sum::<usize>()
    }
}
