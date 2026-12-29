//! The desktop host of the Quick Access model: it hands the model the store, client storage and
//! the clock, and performs what the model asks for.
//!
//! CDXC:AppModal 2026-09-25 WHY:
//! The controller ran in the app runtime and reached Rust over two bridges: its snapshots over
//! `postNativeQuickAccessSnapshot`, its requests over the modal host's `sidebarCommand`. Both are
//! in-process now. A post and a modal open are deferred to the next turn, as the bridge delivered
//! them, so an effect never re-enters the controller while it is still answering (Reopen a Session
//! re-targets Quick Access, which is another `open` command). The frame the runtime's
//! `requestAnimationFrame` waited for is a 16 ms timer here, as it was in QuickJS.
//!
//! SEE-ALSO: packages/gx-core/src/quick_access/ (the model),
//! apps/desktop/src/app/quick_access_modal_lifecycle.rs (the window's open and close).

use std::time::Duration;

use crate::app::window::quick_access::model::QuickAccessUpdate as WindowUpdate;
use chrono::TimeZone;
use ghostex_gx_core::{
    MachineId, QuickAccessClock, QuickAccessContext, QuickAccessController, QuickAccessEffect,
    QuickAccessStoreGroup, QuickAccessUpdate,
};
use serde_json::{Value, json};
use web_time::Instant;

use super::storage::DesktopQuickAccessStorage;
use crate::GhostexGpuiApp;

/// Coalescing window for background `store_changed` bursts while Quick Access is open.
const PUBLISH_FRAME_MS: u64 = 16;

/// How long cached per-machine `QuickAccessStoreGroup`s can be reused across rapid keystrokes when
/// the presentation store has not moved.
const GROUPS_CACHE_TTL: Duration = Duration::from_secs(1);

pub(crate) type QuickAccessGroupsCacheKey = Vec<(MachineId, Option<i64>, bool)>;

pub(crate) struct QuickAccessGroupsCache {
    pub(crate) key: QuickAccessGroupsCacheKey,
    pub(crate) built_at: Instant,
    pub(crate) groups: Vec<QuickAccessStoreGroup>,
}

/// The controller and its short-lived per-machine groups cache across rapid keystrokes.
pub(crate) struct QuickAccessHost {
    pub(in crate::app) controller: QuickAccessController,
    pub(crate) opening: usize,
    pub(crate) groups_cache: Option<QuickAccessGroupsCache>,
}

impl Default for QuickAccessHost {
    fn default() -> Self {
        Self {
            controller: QuickAccessController::new(now_ms()),
            opening: 0,
            groups_cache: None,
        }
    }
}

impl QuickAccessHost {
    pub(crate) fn cached_groups(
        &self,
        key: &QuickAccessGroupsCacheKey,
    ) -> Option<Vec<QuickAccessStoreGroup>> {
        let cache = self.groups_cache.as_ref()?;
        if &cache.key == key && cache.built_at.elapsed() < GROUPS_CACHE_TTL {
            Some(cache.groups.clone())
        } else {
            None
        }
    }

    pub(crate) fn store_groups(
        &mut self,
        key: QuickAccessGroupsCacheKey,
        groups: Vec<QuickAccessStoreGroup>,
    ) {
        self.groups_cache = Some(QuickAccessGroupsCache {
            key,
            built_at: Instant::now(),
            groups,
        });
    }
}

fn now_ms() -> i64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

/// This computer's clock and time zone.
struct LocalClock {
    now_ms: i64,
}

impl QuickAccessClock for LocalClock {
    fn now_ms(&self) -> i64 {
        self.now_ms
    }

    fn utc_offset_ms_at(&self, ms: i64) -> i64 {
        chrono::Local
            .timestamp_millis_opt(ms)
            .single()
            .map(|stamp| i64::from(stamp.offset().local_minus_utc()) * 1_000)
            .unwrap_or(0)
    }
}

impl GhostexGpuiApp {
    fn with_quick_access(
        &mut self,
        cx: &gpui::App,
        run: impl FnOnce(
            &mut QuickAccessController,
            &mut QuickAccessContext<'_>,
        ) -> Vec<QuickAccessEffect>,
    ) -> Vec<QuickAccessEffect> {
        let now = now_ms();
        let mut data = self.gx_store_quick_access_data(now.max(0) as u64);
        // The Questions and pages group's count, and its place at the top while it is above zero.
        data.waiting_questions = self.focused_chat_waiting_count(cx);
        let mut storage = DesktopQuickAccessStorage { now_ms: now };
        let clock = LocalClock { now_ms: now };
        let mut context = QuickAccessContext {
            data: &data,
            storage: &mut storage,
            clock: &clock,
        };
        run(&mut self.quick_access.controller, &mut context)
    }

    /// One command from the Quick Access window (open, a keystroke, a click, a menu item).
    /// Flushes any `SchedulePublish` immediately on the same `QuickAccessData` snapshot instead of
    /// sleeping 16 ms and rebuilding every machine's `SidebarViewModel` a second time.
    pub(crate) fn quick_access_command(
        &mut self,
        command: Value,
        origin: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        let tab = self.quick_access.controller.tab();
        let effects = self.with_quick_access(cx, |controller, context| {
            let mut effects = controller.command_from_window(&command, origin, context);
            let mut flush_now = false;
            effects.retain(|effect| {
                if matches!(effect, QuickAccessEffect::SchedulePublish) {
                    flush_now = true;
                    false
                } else {
                    true
                }
            });
            if flush_now {
                effects.extend(controller.flush_publish(context));
            }
            effects
        });
        if command["type"] == "open" || self.quick_access.controller.tab() != tab {
            self.quick_access.opening += 1;
        }
        self.perform_quick_access_effects(effects, cx);
    }

    /// An answer to a request Quick Access posted (recent projects, a sessions page, transcript
    /// sizes, saved prompts and their tags).
    pub(crate) fn quick_access_receive(
        &mut self,
        mut message: Value,
        cx: &mut gpui::Context<Self>,
    ) {
        if message["type"] == "recentProjectsResult" {
            self.gx_store_add_chosen_project_icons(&mut message);
        }
        let effects = self.with_quick_access(cx, |controller, context| {
            let mut effects = controller.receive(&message, context);
            let mut flush_now = false;
            effects.retain(|effect| {
                if matches!(effect, QuickAccessEffect::SchedulePublish) {
                    flush_now = true;
                    false
                } else {
                    true
                }
            });
            if flush_now {
                effects.extend(controller.flush_publish(context));
            }
            effects
        });
        self.perform_quick_access_effects(effects, cx);
    }

    /// The store moved: invalidate the groups cache and coalesce republishes while open.
    pub(crate) fn gx_store_quick_access_store_changed(
        &mut self,
        changed: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if !changed {
            return;
        }
        self.quick_access.groups_cache = None;
        if !self.quick_access.controller.is_open() {
            return;
        }
        let effects = self.quick_access.controller.store_changed();
        self.perform_quick_access_effects(effects, cx);
    }

    fn flush_quick_access_publish(&mut self, cx: &mut gpui::Context<Self>) {
        let effects =
            self.with_quick_access(cx, |controller, context| controller.flush_publish(context));
        self.perform_quick_access_effects(effects, cx);
    }

    fn fire_quick_access_sessions_timer(&mut self, token: u64, cx: &mut gpui::Context<Self>) {
        let effects = self.with_quick_access(cx, |controller, context| {
            controller.sessions_timer_fired(token, context)
        });
        self.perform_quick_access_effects(effects, cx);
    }

    fn perform_quick_access_effects(
        &mut self,
        effects: Vec<QuickAccessEffect>,
        cx: &mut gpui::Context<Self>,
    ) {
        for effect in effects {
            match effect {
                QuickAccessEffect::Update(update) => self.apply_quick_access_update(update, cx),
                QuickAccessEffect::Post(message) => {
                    crate::app::native_achievements::note_found_chat(&message, cx);
                    self.defer_in_main_window(cx, move |app, window, cx| {
                        app.handle_gpui_app_modal_sidebar_command(
                            json!({ "message": message }),
                            window,
                            cx,
                        );
                    });
                }
                QuickAccessEffect::OpenModal(message) => {
                    self.defer_in_main_window(cx, move |app, _window, cx| {
                        app.open_app_modal_from_bridge(message, cx);
                    });
                }
                QuickAccessEffect::CopyText(text) => {
                    self.gpui_copy_session_details_text(&text, None, cx)
                }
                QuickAccessEffect::CopyPath { path, computer } => {
                    crate::app::helpers::gpui_copy_path_to_clipboard(path, computer.as_deref(), cx)
                }
                QuickAccessEffect::SchedulePublish => {
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(PUBLISH_FRAME_MS))
                            .await;
                        let _ = this.update(cx, |app, cx| app.flush_quick_access_publish(cx));
                    })
                    .detach();
                }
                QuickAccessEffect::ScheduleSessionsRequest { token, delay_ms } => {
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(delay_ms))
                            .await;
                        let _ = this.update(cx, |app, cx| {
                            app.fire_quick_access_sessions_timer(token, cx)
                        });
                    })
                    .detach();
                }
                QuickAccessEffect::RepublishAfter { delay_ms } => {
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(delay_ms))
                            .await;
                        let _ = this.update(cx, |app, cx| {
                            let effects = app.quick_access.controller.store_changed();
                            app.perform_quick_access_effects(effects, cx);
                        });
                    })
                    .detach();
                }
            }
        }
    }

    fn apply_quick_access_update(
        &mut self,
        update: QuickAccessUpdate,
        cx: &mut gpui::Context<Self>,
    ) {
        match serde_json::from_value(update.to_json()) {
            Ok(mut update) => {
                if let WindowUpdate::Snapshot(snapshot) = &mut update {
                    self.gx_store_draw_chosen_tiles(snapshot);
                }
                self.apply_native_quick_access_update(update, cx)
            }
            Err(error) => crate::support_logs::append(
                crate::support_logs::GpuiSupportLog::SidebarRefresh,
                "gpui.quickAccess.invalidSnapshot",
                json!({ "error": error.to_string() }),
            ),
        }
    }
}
