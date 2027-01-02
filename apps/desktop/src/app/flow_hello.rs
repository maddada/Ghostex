//! When "Say hello to Ghostex Flow" opens and what its buttons do. The window itself is
//! `app/window/flow_hello_modal/`, and who sees it `shared_settings/flow_hello.rs`.

mod reason;

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui::{AppContext as _, Context, Window};

use crate::GhostexGpuiApp;
use crate::app::model::{GpuiAppModalKind, ShellFocusTarget};
use crate::app::voice_agent::typing;
use crate::app::window::{
    FLOW_HELLO_MODAL_INITIAL_HEIGHT, FLOW_HELLO_MODAL_WIDTH, FlowHelloCommand, FlowHelloHost,
    FlowHelloKind, FlowHelloModalConfig, FlowHelloShortcuts, GpuiFlowHelloModalWindow,
};
use crate::shared_settings::flow_hello::{self, ToldTo};

/// The window has to have stood there this long with nothing else asking for the user.
const QUIET: Duration = Duration::from_secs(2);

/// Shown, or not for this user: nothing left to look at in this run.
static SETTLED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static QUIET_SINCE: Cell<Option<Instant>> = const { Cell::new(None) };
    /// A draw is on its way that looks again.
    static LOOKS_AGAIN: Cell<bool> = const { Cell::new(false) };
}

fn pending_at_start() -> Option<ToldTo> {
    static PENDING: OnceLock<Option<ToldTo>> = OnceLock::new();
    *PENDING.get_or_init(flow_hello::pending)
}

impl GhostexGpuiApp {
    /// From every draw of a window, until it was shown or is not for this user.
    pub(crate) fn maybe_open_flow_hello(&mut self, window: &Window, cx: &mut Context<Self>) {
        if SETTLED.load(Ordering::Relaxed) || !self.is_lead_window() {
            return;
        }
        let Some(told_to) = pending_at_start() else {
            SETTLED.store(true, Ordering::Relaxed);
            return;
        };
        let (kind, settled) = match told_to {
            // Flow is on already.
            ToldTo::WhoUpdates => (FlowHelloKind::Offer, self.islands_offered()),
            // Flow was turned off meanwhile.
            ToldTo::NewUser => (FlowHelloKind::NewUser, !self.islands_offered()),
        };
        if settled {
            SETTLED.store(true, Ordering::Relaxed);
            flow_hello::mark_seen();
            return;
        }
        if !window.is_window_active() || !self.flow_hello_may_open(cx) {
            QUIET_SINCE.set(None);
            return;
        }
        // It takes the keyboard, so never in the middle of a sentence.
        if typing::user_is_typing() || typing::typing_in_page() {
            QUIET_SINCE.set(None);
            self.look_again_for_flow_hello(typing::USER_TYPING_WINDOW, cx);
            return;
        }
        match QUIET_SINCE.get() {
            None => {
                QUIET_SINCE.set(Some(Instant::now()));
                self.look_again_for_flow_hello(QUIET, cx);
            }
            Some(since) if since.elapsed() >= QUIET => {
                SETTLED.store(true, Ordering::Relaxed);
                // After this draw. What opened meanwhile goes first.
                let app = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = app.update(cx, |app, cx| {
                        if !app.flow_hello_may_open(cx) {
                            QUIET_SINCE.set(None);
                            SETTLED.store(false, Ordering::Relaxed);
                        } else if flow_hello::mark_seen() {
                            // Saved before it opens, so closing it in any way, or a crash,
                            // counts as seen.
                            app.open_flow_hello(kind, false, cx);
                        }
                    });
                });
            }
            Some(_) => self.look_again_for_flow_hello(QUIET, cx),
        }
    }

    fn look_again_for_flow_hello(&self, after: Duration, cx: &mut Context<Self>) {
        if LOOKS_AGAIN.replace(true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(after).await;
            LOOKS_AGAIN.set(false);
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// Everything is there, and nothing else is on screen that wants an answer.
    fn flow_hello_may_open(&self, cx: &Context<Self>) -> bool {
        let presentation = self.gx_store.core.presentation();
        let mut open_chats = self.gx_store.core.focus().visible_sessions.iter();
        self.native_sidebar.snapshot.is_some()
            && !self.gx_air_on()
            // A new user sees it over the window it is about.
            && self.islands_offered() == self.islands_on()
            && !self.has_open_app_modal()
            && self.settings_window.is_none()
            && self.titlebar_popup_window.is_none()
            && self.native_sidebar.menu.is_none()
            && self.app_notices.queue.is_empty()
            // "Loading sessions…" is one of them.
            && self.app_toasts.is_empty()
            && !open_chats.any(|chat| {
                presentation
                    .session(chat)
                    .is_some_and(|chat| chat.awaiting_approval || chat.has_question())
            })
            // Keys an editor takes are not seen by `user_is_typing`.
            && matches!(
                self.shell_focus,
                ShellFocusTarget::AgentsPane(_) | ShellFocusTarget::CommandPane
            )
            && !self.in_first_setup()
            // "How Ghostex works" comes first.
            && !crate::app::onboarding_wrap_up::onboarding_wrap_up_pending()
            && crate::app::window_activation::may_take_keyboard(cx)
    }

    /// Someone in Classic asked for it: the sidebar's row, the ☰ menu or the search. It counts as
    /// shown, so it does not open by itself afterwards.
    pub(crate) fn open_flow_hello_from_classic(&mut self, cx: &mut Context<Self>) {
        if !self.may_check_out_flow() {
            return;
        }
        SETTLED.store(true, Ordering::Relaxed);
        flow_hello::mark_seen();
        self.open_flow_hello(FlowHelloKind::Offer, false, cx);
    }

    /// `ghostex debug show-modal flow-hello`: as it looks for this user, with buttons that only
    /// close it, and nowhere to send anything.
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) fn open_flow_hello_preview(&mut self, cx: &mut Context<Self>) {
        let kind = match self.islands_on() {
            true => FlowHelloKind::NewUser,
            false => FlowHelloKind::Offer,
        };
        self.open_flow_hello(kind, true, cx);
    }

    fn open_flow_hello(&mut self, kind: FlowHelloKind, preview: bool, cx: &mut Context<Self>) {
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        let config = FlowHelloModalConfig {
            palette: self.gpui_native_dialog_palette(),
            kind,
            spaces: ghostex_settings_catalog::spaces::enabled(settings.object()),
            shortcuts: FlowHelloShortcuts::new(
                |key| Some(settings.object().get(key)?.as_str()?.to_owned()),
                ["focusLeft", "focusRight", "focusUp", "focusDown"]
                    .iter()
                    .any(|id| {
                        crate::app::hotkeys::gpui_customized_normal_hotkey_key_in(&settings, id)
                            .is_some()
                    }),
            ),
            motion: !cx.reduce_motion()
                && !crate::app::panel_motion::panel_motion_duration().is_zero(),
            post: (kind == FlowHelloKind::Offer && !preview).then(reason::reason_post),
        };
        let host: FlowHelloHost = self.native_app_modal_host(cx, move |app, command, cx| {
            app.release_native_app_modal_window(GpuiAppModalKind::FlowHello, cx);
            cx.notify();
            if matches!(command, FlowHelloCommand::Flow) && !preview {
                // With Flow on already, only this window changes, as from the rail.
                if !app.islands_offered() {
                    app.turn_flow_on_for_install(cx);
                }
                // Says once how to get back to Classic.
                app.choose_window_kind(true, cx);
            }
        });
        self.open_native_app_modal(
            GpuiAppModalKind::FlowHello,
            FLOW_HELLO_MODAL_WIDTH,
            FLOW_HELLO_MODAL_INITIAL_HEIGHT,
            move |window, cx| cx.new(|cx| GpuiFlowHelloModalWindow::new(config, host, window, cx)),
            cx,
        );
    }
}
