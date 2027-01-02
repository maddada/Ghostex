//! Ghostex pages put aside: a page window hidden by a click outside it, its Hide button, a link
//! that opened in the app's browser, or another page opening (window/visual_page_modal.rs). It
//! keeps running with its window ordered out, and a pill in the pills bar above the chat box of
//! the chat whose card opened it (native_chat/minimized_pages.rs) brings it back or closes it for
//! good.
//!
//! CDXC:SessionChat 2026-11-11 DECISION:
//! User's picks on the hide-page mockup (page-links/hide-page.html): one button per hidden page, shown only in the chat the page came from and only while it is hidden. Pointing at it shows an x that closes the page for good (option A), with the user's note: "but please make the x appear like the one we show on toasts (floating on top right of it, appears on hover, doesn't push the text etc)": the toasts' round x, smaller, floating over the button's corner on the side the toasts' x is on (`close_buttons_on_left`), never moving or shortening its text. A hidden page is kept running (option A), so its button brings it back at once, where it was, at its size, scrolled where it was, with every pick and note as it was. Closing a hidden page keeps its saved answers with the page, so its card opens it again with them. A page whose answers are sent closes itself, which takes its button away.
//!
//! CDXC:SessionChat 2026-11-12 DECISION:
//! User, of the hidden page's tab squeezed and cut off in the chat's header between the back and forward buttons and the agent's buttons: "when we minimize the page there's no space for the minimized page here at the top. please move them to the pills bar above the composer instead, make the pill have preset width not too wide and make sure it makes sense in terms turning to icon with qs answered only on narrow screen". The button is a pill in the pills bar above the chat box, no longer a tab in the header: a preset width with the page's icon, its title cut short and its answered count ("3/16"), dropping the title on a narrow chat and the count on the narrowest, where a dot says questions are unanswered (native_chat/minimized_pages.rs). Supersedes the header tab (option C) and its count-less dot (option C) of 2026-11-11.

use crate::app::core::*;
use crate::app::model::app_modal_kind::*;
use crate::app::native_app_modal_lifecycle::{NativeAppModal, modal_root};
use crate::app::native_chat::minimized_pages::{MinimizedPage, PageOwnerChat};
use crate::app::open_outside::{Closed, Leaving};
use crate::app::window::visual_page_modal::GpuiVisualPageModalWindow;
use ghostex_gx_chat_core::PageStep;
use gpui::{Entity, WindowHandle};
use gpui_component::Root;

/// A hidden page window, kept running.
pub(crate) struct HiddenVisualPage {
    pub(crate) key: u64,
    window: WindowHandle<Root>,
    view: Entity<GpuiVisualPageModalWindow>,
}

impl HiddenVisualPage {
    /// Whether `window` is this page's, ordered out while the page is hidden.
    pub(crate) fn is_window(&self, window: gpui::AnyWindowHandle) -> bool {
        gpui::AnyWindowHandle::from(self.window) == window
    }

    /// The page window, still running.
    pub(crate) fn view(&self) -> Entity<GpuiVisualPageModalWindow> {
        self.view.clone()
    }
}

/// The window's native view, for `ghostex_capture::platform`'s hide and show.
fn native_view(window: WindowHandle<Root>, cx: &mut gpui::App) -> Option<usize> {
    window
        .update(cx, |_, window, _| {
            crate::app::helpers::cef_parent_native_view(window)
                .ok()
                .map(|native| native as usize)
        })
        .ok()
        .flatten()
}

/// Puts the page's window in front of the Chat Resources list, which the click on one of its rows
/// brought to the front (`ChatOptionMenu::stay_open`).
fn bring_page_over_list(window: WindowHandle<Root>, cx: &mut gpui::App) {
    if !crate::app::window::popup_dismissal::a_list_stays_open() {
        return;
    }
    cx.defer(move |cx| {
        // macOS would put it over the app the user went to meanwhile.
        if cfg!(target_os = "macos") && cx.active_window().is_none() {
            return;
        }
        if let Some(native) = native_view(window, cx) {
            crate::app::ghostex_capture::platform::raise_among_own(native);
        }
    });
}

impl GhostexGpuiApp {
    /// The shown page window, when the open app modal is one.
    fn shown_visual_page(&self) -> Option<(WindowHandle<Root>, Entity<GpuiVisualPageModalWindow>)> {
        let modal = self.native_app_modal.as_ref()?;
        let view = modal.view.clone().downcast().ok()?;
        Some((modal.window, view))
    }

    /// Its key.
    pub(crate) fn shown_visual_page_key(&self, cx: &gpui::App) -> Option<u64> {
        Some(self.shown_visual_page()?.1.read(cx).key())
    }

    /// Opens the Live page on screen in the browser, then closes it in its window or beside the
    /// chat (CDXC:Browser 2026-12-27 DECISION in open_outside.rs). A question on it stays in the
    /// Inbox.
    pub(crate) fn open_visual_page_outside(
        &mut self,
        url: String,
        key: u64,
        cx: &mut gpui::Context<Self>,
    ) {
        let view = match self.gx_air_page_key() == Some(key) {
            true => self.gx_air_page_view(),
            false => self.native_app_modal.as_ref().and_then(|modal| {
                let view = modal.view.clone();
                view.downcast::<GpuiVisualPageModalWindow>().ok()
            }),
        };
        let page = view.and_then(|view| view.read(cx).page_surface().cloned());
        self.open_outside(
            Leaving::web(url, page.as_ref(), move |this, _, cx| {
                if this.gx_air_page_key() == Some(key) {
                    this.gx_air_close_page(cx);
                } else if this.shown_visual_page_key(cx) == Some(key) {
                    this.close_native_app_modal_from_bridge(cx);
                } else {
                    // Put aside meanwhile: it goes with its pill.
                    this.close_hidden_visual_page(key, cx);
                }
                Closed::Done
            }),
            cx,
        );
    }

    /// The shown page window's address.
    pub(crate) fn shown_visual_page_url(&self, cx: &gpui::App) -> Option<String> {
        Some(self.shown_visual_page()?.1.read(cx).url().to_string())
    }

    /// Puts the shown page window aside, still running. False when no page window is shown.
    pub(crate) fn hide_visual_page_modal(&mut self, cx: &mut gpui::Context<Self>) -> bool {
        if self.native_app_modal_kind() != Some(GpuiAppModalKind::VisualPage) {
            return false;
        }
        let Some(modal) = self.native_app_modal.take() else {
            return false;
        };
        let Ok(view) = modal.view.clone().downcast::<GpuiVisualPageModalWindow>() else {
            self.native_app_modal = Some(modal);
            return false;
        };
        let key = view.read(cx).key();
        view.update(cx, |view, cx| view.set_hidden(true, cx));
        if let Some(native) = native_view(modal.window, cx) {
            crate::app::ghostex_capture::platform::detach_from_parent(native);
            crate::app::ghostex_capture::platform::hide_window(native);
        }
        self.hidden_visual_pages.push(HiddenVisualPage {
            key,
            window: modal.window,
            view,
        });
        self.sync_app_modal_over_chat(cx);
        self.restore_keyboard_focus_after_app_modal(cx);
        self.notify_minimized_page_chats(cx);
        cx.notify();
        true
    }

    /// Brings a hidden page back where it was. Another page shown meanwhile is put aside in its
    /// place; any other app modal closes, as opening a modal over it would.
    pub(crate) fn show_hidden_visual_page(&mut self, key: u64, cx: &mut gpui::Context<Self>) {
        let Some(index) = self
            .hidden_visual_pages
            .iter()
            .position(|page| page.key == key)
        else {
            return;
        };
        let page = self.hidden_visual_pages.remove(index);
        self.notify_minimized_page_chats(cx);
        if !self.hide_visual_page_modal(cx) {
            self.remove_gpui_app_modal_window_without_focus_restore(cx);
            self.remove_native_app_modal_window(cx);
        }
        let Some(native) = native_view(page.window, cx) else {
            // Its window is gone.
            cx.notify();
            return;
        };
        page.view.update(cx, |view, cx| view.set_hidden(false, cx));
        let take_focus = crate::app::window_activation::may_take_keyboard(cx);
        // On macOS, `show_window(native, false)` calls `orderFrontRegardless`, which would pop the
        // page over another app; `attach_to_main_window` below orders it relative to the main
        // window when Ghostex is not frontmost.
        if take_focus || !cfg!(target_os = "macos") {
            crate::app::ghostex_capture::platform::show_window(native, take_focus);
        }
        // It was taken off the main window when hidden (`detach_from_parent`); it moves with the
        // main window again, unless it was left on another display, where it stays a window of its
        // own (CDXC:SessionChat 2026-12-01 in app/window/visual_page_modal/frame.rs).
        let main_window_native_view = self.parent_ns_view;
        let view = page.view.clone();
        let _ = page.window.update(cx, |_, window, cx| {
            crate::app::window::visual_page_modal::frame::attach_to_main_window(
                window,
                main_window_native_view,
            );
            crate::app::window_activation::activate_window_if_frontmost(
                window,
                cx,
                "hidden Live page restored",
            );
            // A hidden page skips the glass check, so a theme, tint or wallpaper changed meanwhile
            // reaches it now rather than on the next check.
            view.update(cx, |view, cx| {
                view.refresh_page_glass(window, cx);
                view.renew_window_fit(window, cx);
            });
        });
        self.native_app_modal = Some(NativeAppModal {
            kind: GpuiAppModalKind::VisualPage,
            window: page.window,
            view: page.view.into_any(),
        });
        self.sync_app_modal_over_chat(cx);
        cx.notify();
    }

    /// Closes a hidden page for good; what it saved stays with the page.
    pub(crate) fn close_hidden_visual_page(&mut self, key: u64, cx: &mut gpui::Context<Self>) {
        let Some(index) = self
            .hidden_visual_pages
            .iter()
            .position(|page| page.key == key)
        else {
            return;
        };
        let page = self.hidden_visual_pages.remove(index);
        let _ = page
            .window
            .update(cx, |_, window, _| window.remove_window());
        self.notify_minimized_page_chats(cx);
        cx.notify();
    }

    /// The page window on screen that was opened from Chat Resources. The next page opened from
    /// there, by its row or by Previous and Next, takes its place and closes it: going through many
    /// pages leaves no row of pills behind. Its draft stays with it, as on ×.
    pub(crate) fn shown_resources_page(&self, cx: &gpui::App) -> Option<u64> {
        let (_, view) = self.shown_visual_page()?;
        let page = view.read(cx);
        page.step().is_some().then(|| page.key())
    }

    /// Whether the page a row, Previous or Next asks for is the one on screen, or the one on its way
    /// there.
    pub(crate) fn resources_page_there_already(
        &self,
        url: &str,
        shown: bool,
        step: Option<PageStep>,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some((window, view)) = self.shown_visual_page() else {
            return false;
        };
        if shown {
            view.update(cx, |page, cx| {
                page.drop_next_page();
                page.set_step(step, cx);
            });
            bring_page_over_list(window, cx);
            return true;
        }
        (view.read(cx).next_page()).is_some_and(|next| same_page(next.read(cx).url(), url))
    }

    /// Loads the page `build` makes under the one on screen, in its window (next_page.rs).
    pub(crate) fn load_next_resources_page(
        &mut self,
        build: impl FnOnce(&mut gpui::Window, &mut gpui::App) -> Entity<GpuiVisualPageModalWindow>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some((window, shown)) = self.shown_visual_page() else {
            return;
        };
        let _ = gpui::AnyWindowHandle::from(window).update(cx, |_, window, cx| {
            let keyboard = window.focused(cx);
            let page = build(window, cx);
            // The page on screen has it until then.
            if let Some(keyboard) = keyboard {
                keyboard.focus(window, cx);
            }
            shown.update(cx, |shown, cx| shown.load_under(page, cx));
        });
    }

    /// The page that loaded under the one on screen takes its place. That one closes.
    pub(crate) fn show_next_resources_page(&mut self, key: u64, cx: &mut gpui::Context<Self>) {
        let Some((window, old)) = self.shown_visual_page() else {
            return;
        };
        let Some(page) = old.update(cx, |old, cx| old.take_next_page(key, cx)) else {
            return;
        };
        let palette = self.gpui_native_modal_palette();
        let _ = gpui::AnyWindowHandle::from(window).update(cx, |_, window, cx| {
            window.replace_root(cx, |window, cx| {
                modal_root(page.clone(), palette, true, None, window, cx)
            });
            page.update(cx, |page, cx| page.take_over(window, cx));
            crate::app::window_activation::activate_window_if_frontmost(
                window,
                cx,
                "next Live page",
            );
            old.update(cx, |old, cx| old.set_hidden(true, cx));
        });
        self.native_app_modal = Some(NativeAppModal {
            kind: GpuiAppModalKind::VisualPage,
            window,
            view: page.into_any(),
        });
        bring_page_over_list(window, cx);
        self.notify_minimized_page_chats(cx);
        cx.notify();
    }

    /// Whether the press in Ghostex at `at` put a page opened from Chat Resources aside.
    pub(crate) fn press_put_resources_page_aside(
        &self,
        at: std::time::Instant,
        cx: &gpui::App,
    ) -> bool {
        let shown = self.shown_visual_page().map(|(_, view)| view);
        (self.hidden_visual_pages.iter().map(|page| &page.view))
            .chain(&shown)
            .any(|view| {
                let page = view.read(cx);
                page.step().is_some() && page.put_aside_by(at)
            })
    }

    /// The hidden page showing `url`, to bring back instead of opening the page a second time.
    pub(crate) fn hidden_visual_page_showing(&self, url: &str, cx: &gpui::App) -> Option<u64> {
        self.hidden_visual_pages
            .iter()
            .find(|page| same_page(page.view.read(cx).url(), url))
            .map(|page| page.key)
    }

    /// The pills of the pages `owner`'s cards opened that are hidden, oldest first
    /// (native_chat/minimized_pages.rs reads them through its `visual_popup.rs`).
    pub(crate) fn minimized_page_pills(
        &self,
        owner: &PageOwnerChat,
        cx: &gpui::App,
    ) -> Vec<MinimizedPage> {
        self.hidden_visual_pages
            .iter()
            .filter_map(|page| {
                let view = page.view.read(cx);
                (view.owner_chat() == Some(owner)).then(|| MinimizedPage {
                    key: page.key,
                    title: view.title().to_string(),
                    questions_left: view.questions_left(),
                    counts: view.question_counts(),
                })
            })
            .collect()
    }

    /// The chats draw their pills from the hidden pages, so they draw again when those change.
    pub(crate) fn notify_minimized_page_chats(&self, cx: &mut gpui::Context<Self>) {
        for view in self
            .native_chat_views
            .values()
            .chain(self.side_panel_chat_views())
            .chain(self.island_chat_views())
        {
            view.update(cx, |_, cx| cx.notify());
        }
    }
}

/// Whether two page addresses name the same page (whatever their fragments say).
pub(crate) fn same_page(a: &str, b: &str) -> bool {
    a.split('#').next() == b.split('#').next()
}
