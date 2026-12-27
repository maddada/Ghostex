//! When "Say hello to Ghostex Flow" opens and what its buttons do. The window itself is
//! `app/window/flow_hello_modal/`, and who sees it `shared_settings/flow_hello.rs`.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui::{AppContext as _, Context};

use crate::GhostexGpuiApp;
use crate::app::model::GpuiAppModalKind;
use crate::app::window::{
    FLOW_HELLO_MODAL_INITIAL_HEIGHT, FLOW_HELLO_MODAL_WIDTH, FlowHelloCommand, FlowHelloHost,
    FlowHelloKind, FlowHelloModalConfig, FlowHelloPicture, GpuiFlowHelloModalWindow,
};
use crate::shared_settings::flow_hello;

/// What happens to people who update.
const PEOPLE_WHO_UPDATE: FlowHelloKind = FlowHelloKind::Offer;

/// The window has to have stood there this long with nothing else asking for the user.
const QUIET: Duration = Duration::from_secs(2);

/// Shown, or not for this user: nothing left to look at in this run.
static SETTLED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static QUIET_SINCE: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

fn pending_at_start() -> bool {
    static PENDING: OnceLock<bool> = OnceLock::new();
    *PENDING.get_or_init(flow_hello::pending)
}

impl GhostexGpuiApp {
    /// From every draw of a window, until it was shown or is not for this user.
    pub(crate) fn maybe_open_flow_hello(&mut self, cx: &mut Context<Self>) {
        if SETTLED.load(Ordering::Relaxed) || !self.is_lead_window() {
            return;
        }
        if !pending_at_start() {
            SETTLED.store(true, Ordering::Relaxed);
            return;
        }
        if self.islands_offered() {
            // Flow is on already.
            SETTLED.store(true, Ordering::Relaxed);
            flow_hello::mark_seen();
            return;
        }
        if !self.flow_hello_may_open(cx) {
            QUIET_SINCE.set(None);
            return;
        }
        match QUIET_SINCE.get() {
            None => {
                QUIET_SINCE.set(Some(Instant::now()));
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(QUIET).await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                })
                .detach();
            }
            Some(since) if since.elapsed() >= QUIET => {
                SETTLED.store(true, Ordering::Relaxed);
                // Saved before it opens, so closing it in any way, or a crash, counts as seen.
                if flow_hello::mark_seen() {
                    self.open_flow_hello(PEOPLE_WHO_UPDATE, false, cx);
                }
            }
            Some(_) => {}
        }
    }

    /// Everything is there, and nothing else is on screen that wants an answer.
    fn flow_hello_may_open(&self, cx: &Context<Self>) -> bool {
        let presentation = self.gx_store.core.presentation();
        let mut open_chats = self.gx_store.core.focus().visible_sessions.iter();
        self.native_sidebar.snapshot.is_some()
            && !self.gx_air_on()
            && !self.has_open_app_modal()
            && self.settings_window.is_none()
            && self.titlebar_popup_window.is_none()
            && self.app_notices.queue.is_empty()
            && !open_chats.any(|chat| {
                presentation
                    .session(chat)
                    .is_some_and(|chat| chat.awaiting_approval || chat.has_question())
            })
            && crate::app::window_activation::may_take_keyboard(cx)
    }

    /// `ghostex debug show-modal flow-hello`: as it looks, with buttons that only close it.
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) fn open_flow_hello_preview(&mut self, cx: &mut Context<Self>) {
        self.open_flow_hello(PEOPLE_WHO_UPDATE, true, cx);
    }

    fn open_flow_hello(&mut self, kind: FlowHelloKind, preview: bool, cx: &mut Context<Self>) {
        if kind == FlowHelloKind::Switched && !preview {
            self.turn_on_flow_for_install(cx);
        }
        let config = FlowHelloModalConfig {
            palette: self.gpui_native_dialog_palette(),
            kind,
            picture: FlowHelloPicture::OpensOut,
            motion: !cx.reduce_motion()
                && !crate::app::panel_motion::panel_motion_duration().is_zero(),
        };
        let host: FlowHelloHost = self.native_app_modal_host(cx, move |app, command, cx| {
            app.release_native_app_modal_window(GpuiAppModalKind::FlowHello, cx);
            cx.notify();
            if preview {
                return;
            }
            match (kind, command) {
                (FlowHelloKind::Offer, FlowHelloCommand::Flow) => app.turn_on_flow_for_install(cx),
                (FlowHelloKind::Switched, FlowHelloCommand::Classic) => {
                    app.set_islands_on(false, cx)
                }
                _ => {}
            }
        });
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| {
                app.open_native_app_modal(
                    GpuiAppModalKind::FlowHello,
                    FLOW_HELLO_MODAL_WIDTH,
                    FLOW_HELLO_MODAL_INITIAL_HEIGHT,
                    move |window, cx| {
                        cx.new(|cx| GpuiFlowHelloModalWindow::new(config, host, window, cx))
                    },
                    cx,
                );
            });
        });
    }

    /// Flow on for this install, and this window in it.
    fn turn_on_flow_for_install(&mut self, cx: &mut Context<Self>) {
        let mut settings = crate::shared_settings::shared_sidebar_settings_snapshot()
            .object()
            .clone();
        // TODO before the merge: flow::turn_on_for_install of feat/flow-default.
        settings.insert("islandsEnabled".into(), true.into());
        if let Err(error) = crate::shared_settings::write_shared_sidebar_settings_object(settings) {
            log::error!("Flow hello: could not turn on Flow: {error:?}");
            self.dispatch_gpui_app_modal_toast(
                "error",
                "Could not turn on Flow",
                "Your settings could not be saved. Turn it on in Settings > Interface > Flow.",
                cx,
            );
            return;
        }
        self.islands_settings_changed(cx);
        self.set_islands_on(true, cx);
    }
}
