//! Back/Forward's conversation with gxserver: it records the stop the sidebar is on, walks the
//! trail when an arrow, a hotkey or a swipe asks, and focuses the stop it lands on.
//!
//! CDXC:Navigation 2026-09-25 WHY:
//! This was the runtime's `NavigationHistoryController`, fed from `postActiveProjectContext` and
//! reached through a `ghostex-gpui-sidebar-navigation-history-command` page event; the titlebar
//! only painted the availability it posted back. The app runtime port (family F6) runs it here on
//! the store's own sidebar model, with the same rules: an unchanged stop costs one comparison, a
//! changed one waits 150 ms and only one visit is ever in flight, a navigation first flushes the
//! pending visit so the daemon walks back from where the user really is, a stop that no longer
//! exists is forgotten and the walk continues (at most 12 tries), a second click while one hop is
//! still activating is queued once, and for up to 4 s after a landing the focus changes the
//! landing itself causes are not recorded (`NavigationTrail::record_visit`). The focus itself still goes out as the `focusSession` / `focusGroup` a
//! sidebar click sends. Only `gx_rpc`, gx-core and GPUI are used, so the web build can compile it.
//!
//! SEE-ALSO: packages/gx-core/src/navigation_history.rs (the bookkeeping and the wire contract),
//! apps/desktop/src/app/gx_store/activation_focus.rs (the focus commands).

use std::time::Duration;

#[cfg(not(ghostex_web))]
use ghostex_gx_core::SessionKey;
use ghostex_gx_core::navigation_history::{
    MAX_NAVIGATION_ATTEMPTS, NAVIGATION_HISTORY_NAVIGATE_ENDPOINT,
    NAVIGATION_HISTORY_READ_ENDPOINT, NAVIGATION_HISTORY_SCOPE_FLOW, NAVIGATION_HISTORY_SCOPE_GPUI,
    NAVIGATION_HISTORY_VISIT_ENDPOINT, NAVIGATION_PAGE_STOP, NAVIGATION_VISIT_DEBOUNCE_MS,
    NavigationHistoryButtons, NavigationHistoryEntry, NavigationTrail, navigation_history_buttons,
    navigation_history_target,
};
use serde_json::{Value, json};

use super::GpuiNavigationHistoryState;
use crate::GhostexGpuiApp;
use crate::app::gx_store::gx_rpc;

/// Whose Back and Forward: the window's two layouts each have a trail of their own, so what is opened
/// in Ghostex Flow is no stop of Classic's, and the other way round.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layout {
    Classic,
    Flow,
}

impl Layout {
    fn scope(self) -> &'static str {
        match self {
            Self::Classic => NAVIGATION_HISTORY_SCOPE_GPUI,
            Self::Flow => NAVIGATION_HISTORY_SCOPE_FLOW,
        }
    }
}

#[derive(Default)]
pub(crate) struct NavigationHistoryHost {
    classic: Walk,
    flow: Walk,
}

impl NavigationHistoryHost {
    fn of(&mut self, layout: Layout) -> &mut Walk {
        match layout {
            Layout::Classic => &mut self.classic,
            Layout::Flow => &mut self.flow,
        }
    }
}

/// One press.
#[derive(Clone, Copy)]
struct Step {
    direction: &'static str,
    /// Web pages are stops too; else the walk goes past them.
    ///
    /// CDXC:Navigation 2026-12-26 WHY:
    /// Flow's buttons go through every pane. The hotkeys, mouse 4/5 and swipes belong to a web page that has the focus (CDXC:Navigation 2026-10-01 in mod.rs), so a walk with them that stopped on a page could not leave it again.
    pages: bool,
}

/// One trail's client state. The buttons of the layout on screen are `navigation_history_state`.
#[derive(Default)]
struct Walk {
    trail: NavigationTrail,
    /// Bumped to cancel an armed debounce.
    visit_timer: u64,
    visit_timer_armed: bool,
    visit_in_flight: bool,
    navigating: bool,
    queued: Option<Step>,
    /// A navigation waiting for the visits in flight to land first.
    after_visit: Option<Step>,
    buttons: GpuiNavigationHistoryState,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

impl GhostexGpuiApp {
    /// Adopts the trail this scope already has, so Back works across an app restart. Run when
    /// this computer's stream goes live.
    pub(crate) fn navigation_history_refresh(&mut self, cx: &mut gpui::Context<Self>) {
        self.read_navigation_history(Layout::Classic, cx);
        #[cfg(not(ghostex_web))]
        if self.islands_offered() {
            self.read_navigation_history(Layout::Flow, cx);
        }
    }

    fn read_navigation_history(&mut self, layout: Layout, cx: &mut gpui::Context<Self>) {
        cx.spawn(async move |this, cx| {
            let response = gx_rpc(
                None,
                NAVIGATION_HISTORY_READ_ENDPOINT,
                json!({ "scopeId": layout.scope() }),
            )
            .await;
            if let Ok(response) = response {
                let _ = this.update(cx, |app, cx| {
                    app.apply_navigation_history(layout, &response, cx)
                });
            }
        })
        .detach();
    }

    fn navigation_layout(&self) -> Layout {
        #[cfg(not(ghostex_web))]
        if self.islands_on() {
            return Layout::Flow;
        }
        Layout::Classic
    }

    /// The window shows its other layout now: Back and Forward are that one's.
    #[cfg(not(ghostex_web))]
    pub(crate) fn navigation_history_layout_changed(&mut self) {
        let layout = self.navigation_layout();
        self.navigation_history_state = self.navigation_history.of(layout).buttons.clone();
    }

    /// The stop the layout on screen is on. Flow's is the pane with the focus: a chat or terminal,
    /// also one Classic's list does not have, such as an ungrouped chat, a web page or a view.
    fn navigation_history_stop(&self) -> Option<NavigationHistoryEntry> {
        #[cfg(not(ghostex_web))]
        if self.islands_on() {
            return self.islands_navigation_stop();
        }
        self.gx_store_navigation_entry()
    }

    /// The sidebar list was rebuilt, or the focus in Flow moved: record the stop the window is on.
    pub(crate) fn navigation_history_sidebar_changed(&mut self, cx: &mut gpui::Context<Self>) {
        let layout = self.navigation_layout();
        let Some(entry) = self.navigation_history_stop() else {
            return;
        };
        let walk = self.navigation_history.of(layout);
        if walk.trail.record_visit(entry, now_ms()) {
            self.arm_navigation_visit(layout, cx);
        }
    }

    /// The user clicked a session's row, or did what stands for a click on it.
    pub(crate) fn navigation_history_session_clicked(&mut self, session_id: &str) {
        let layout = self.navigation_layout();
        let walk = self.navigation_history.of(layout);
        walk.trail.session_clicked(session_id);
    }

    /// One arrow click, hotkey or swipe. `pages`: whether it stops on Flow's web pages.
    pub(crate) fn navigate_history(
        &mut self,
        direction: &'static str,
        pages: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let step = Step { direction, pages };
        self.walk_navigation_history(self.navigation_layout(), step, cx);
    }

    fn walk_navigation_history(
        &mut self,
        layout: Layout,
        step: Step,
        cx: &mut gpui::Context<Self>,
    ) {
        let host = self.navigation_history.of(layout);
        if host.navigating {
            // One queued click covers a double click while the first hop activates.
            host.queued = Some(step);
            return;
        }
        host.navigating = true;
        host.visit_timer += 1;
        host.visit_timer_armed = false;
        if host.visit_in_flight || host.trail.has_pending() {
            host.after_visit = Some(step);
            if !host.visit_in_flight {
                self.send_navigation_visit(layout, cx);
            }
            return;
        }
        self.navigation_history_step(layout, step, Vec::new(), cx);
    }

    fn arm_navigation_visit(&mut self, layout: Layout, cx: &mut gpui::Context<Self>) {
        let host = self.navigation_history.of(layout);
        if host.visit_timer_armed {
            return;
        }
        host.visit_timer_armed = true;
        let token = host.visit_timer;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(NAVIGATION_VISIT_DEBOUNCE_MS))
                .await;
            let _ = this.update(cx, |app, cx| {
                let host = app.navigation_history.of(layout);
                if host.visit_timer != token {
                    return;
                }
                host.visit_timer_armed = false;
                if !host.visit_in_flight {
                    app.send_navigation_visit(layout, cx);
                }
            });
        })
        .detach();
    }

    fn send_navigation_visit(&mut self, layout: Layout, cx: &mut gpui::Context<Self>) {
        let host = self.navigation_history.of(layout);
        let Some((entry, replace_current)) = host.trail.take_pending() else {
            self.navigation_history_visits_settled(layout, cx);
            return;
        };
        host.visit_in_flight = true;
        let mut params = json!({
            "entry": entry.to_json(),
            "scopeId": layout.scope(),
        });
        if replace_current {
            params["replaceCurrent"] = json!(true);
        }
        cx.spawn(async move |this, cx| {
            let response = gx_rpc(None, NAVIGATION_HISTORY_VISIT_ENDPOINT, params).await;
            let _ = this.update(cx, |app, cx| {
                app.navigation_history.of(layout).visit_in_flight = false;
                match response {
                    Ok(response) => app.apply_navigation_history(layout, &response, cx),
                    Err(_) => app.navigation_history.of(layout).trail.visit_failed(),
                }
                // A stop that changed while this one was in flight goes next.
                if app.navigation_history.of(layout).trail.has_pending() {
                    app.send_navigation_visit(layout, cx);
                } else {
                    app.navigation_history_visits_settled(layout, cx);
                }
            });
        })
        .detach();
    }

    /// No visit is pending or in flight: a navigation that waited for them goes now.
    fn navigation_history_visits_settled(&mut self, layout: Layout, cx: &mut gpui::Context<Self>) {
        if let Some(step) = self.navigation_history.of(layout).after_visit.take() {
            self.navigation_history_step(layout, step, Vec::new(), cx);
        }
    }

    /// One `navigateHistory` call, and the activation of the stop it answers with.
    fn navigation_history_step(
        &mut self,
        layout: Layout,
        step: Step,
        forget_keys: Vec<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        let mut params = json!({ "direction": step.direction, "scopeId": layout.scope() });
        if layout == Layout::Flow && !step.pages {
            params["skipSessionPrefix"] = json!(NAVIGATION_PAGE_STOP);
        }
        if !forget_keys.is_empty() {
            params["forgetKeys"] = json!(forget_keys);
        }
        cx.spawn(async move |this, cx| {
            let response = gx_rpc(None, NAVIGATION_HISTORY_NAVIGATE_ENDPOINT, params).await;
            let _ = this.update(cx, |app, cx| {
                let Ok(response) = response else {
                    app.finish_navigation_history(layout, cx);
                    return;
                };
                app.apply_navigation_history(layout, &response, cx);
                let target = navigation_history_target(&response);
                // The window went to its other layout meanwhile, which this stop is none of.
                let Some(target) = target.filter(|_| app.navigation_layout() == layout) else {
                    app.finish_navigation_history(layout, cx);
                    return;
                };
                let current = app.navigation_history_stop();
                let trail = &app.navigation_history.of(layout).trail;
                let left = trail.leaving(current.as_ref(), now_ms());
                if app.activate_navigation_history_entry(&target, cx) {
                    let active = app.navigation_history_stop();
                    let host = app.navigation_history.of(layout);
                    host.trail.landed(target, active.as_ref(), left, now_ms());
                    host.visit_timer += 1;
                    host.visit_timer_armed = false;
                    app.finish_navigation_history(layout, cx);
                    return;
                }
                let mut forget_keys = forget_keys;
                forget_keys.push(target.key());
                if forget_keys.len() < MAX_NAVIGATION_ATTEMPTS {
                    app.navigation_history_step(layout, step, forget_keys, cx);
                } else {
                    app.finish_navigation_history(layout, cx);
                }
            });
        })
        .detach();
    }

    fn finish_navigation_history(&mut self, layout: Layout, cx: &mut gpui::Context<Self>) {
        let host = self.navigation_history.of(layout);
        host.navigating = false;
        if let Some(step) = host.queued.take() {
            self.walk_navigation_history(layout, step, cx);
        }
    }

    /// Focuses a stop, or reports it gone so the daemon drops it. A stop's session wins over its
    /// group: the session is what the user was looking at.
    fn activate_navigation_history_entry(
        &mut self,
        entry: &NavigationHistoryEntry,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        #[cfg(not(ghostex_web))]
        if self.islands_on() {
            if let Some(went) = self.islands_go_to_pane_stop(entry, cx) {
                return went;
            }
            let id = entry.session_id.as_deref().unwrap_or_default();
            let session = SessionKey::parse_sidebar_session_id(id);
            let presentation = self.gx_store.core.presentation();
            let exists = session.is_some_and(|key| presentation.session(&key).is_some());
            if !exists {
                return false;
            }
            // As a click on its row: a chat that a click put another one in the place of comes back in
            // that place, not in one more pane.
            self.note_row_click(id, false);
            return self.gx_store_focus_activated_session(id, cx);
        }
        let groups = self.gx_store.sidebar_list.model().built_groups();
        if let Some(session_id) = entry.session_id.as_deref() {
            let exists = groups
                .iter()
                .any(|(_, rows)| rows.iter().any(|row| row.sidebar_session_id == session_id));
            drop(groups);
            let shown = exists && self.gx_store_focus_activated_session(session_id, cx);
            if shown {
                self.show_session_row_in_sidebar(session_id, cx);
            }
            return shown;
        }
        let Some(group_id) = entry.group_id.as_deref() else {
            return false;
        };
        let exists = groups.iter().any(|(group, _)| group.group_id == group_id);
        drop(groups);
        exists && self.gx_store_focus_activated_group(group_id, cx)
    }

    fn apply_navigation_history(
        &mut self,
        layout: Layout,
        response: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let NavigationHistoryButtons {
            can_go_back,
            can_go_forward,
        } = navigation_history_buttons(response);
        let state = GpuiNavigationHistoryState {
            can_go_back,
            can_go_forward,
        };
        self.navigation_history.of(layout).buttons = state.clone();
        if self.navigation_layout() == layout && self.navigation_history_state != state {
            self.navigation_history_state = state;
            cx.notify();
        }
    }
}
