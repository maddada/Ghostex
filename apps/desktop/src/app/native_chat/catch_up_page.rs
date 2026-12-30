//! The Live page Catch up shows inside its centered card (inbox_catch_up.rs): the page itself, a
//! browser view placed in the card, to read, scroll and answer there. The GPUI web build has its
//! own copy of this file (apps/gpui-web/src/app/native_chat/catch_up_page.rs), a frame over its
//! canvas.
//!
//! CDXC:Coordinators 2026-12-08 WHY:
//! The page is made the way the Files view makes a published page (native_docs/published_page.rs):
//! the floating page window's own browser profile, no bridge into the app, `?gx-page-script=1` for
//! its picture viewer and scroll memory, and answers the page posts to its own gxserver route. A
//! browser view is a native view drawn above everything GPUI paints in the window, so it lives
//! only while the card shows it: it is dropped when the card moves to another card, closes, or
//! the chat's pane is hidden, never left behind at its last place.

use std::{cell::RefCell, rc::Rc};

use gpui::{
    AnyElement, Context, Entity, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Styled as _, Task, Window, div, px, svg,
};
use serde_json::{Value, json};

use super::appearance::ChatAppearance;
use super::card_deck::{CardDeck as _, PageBehind};
use super::state::NativeChatView;
use crate::app::element::CefSurface;
use crate::app::helpers::GpuiRemoteProjectReference;
use crate::app::page_change_box::{ChangeBoxSlot, ChangeBoxState, ChangePage, PageChangeHost};
use crate::app::pending_actions::{PageSentFrom, answer_hand_off, is_hand_off_in_time};
use crate::app::visual_page_modal_lifecycle::{
    ResolvedVisualPageUrl, resolve_visual_page_url_with_target, visual_page_reader_url,
};
use crate::app::window::visual_page_modal::page_shown;

/// The page Catch up shows now, once its browser is made. Reused across cards in a Catch up run
/// (`load_url`) so stepping between Live pages does not tear down and recreate Chromium each time;
/// dropped when Catch up closes or the chat's pane hides (`drop_catch_up_page`).
#[derive(Default)]
pub(super) struct CatchUpPage {
    url: String,
    pub(super) load_url: String,
    pub(super) surface: Option<Entity<CefSurface>>,
    /// The resolved page URL currently loaded, shared with the submit bridge.
    current_url: Rc<RefCell<String>>,
    /// Reads Live page Send / Archive handoffs from `PAGE_SUBMIT_SCRIPT` so Catch up clears
    /// and advances in the same frame via `pending_actions`.
    _page_bridge: Option<Task<()>>,
    /// The computer that owns the card currently shown, shared with the surface's link handler so
    /// reusing one browser across cards from different computers routes links accurately.
    remote_project: Rc<RefCell<Option<GpuiRemoteProjectReference>>>,
    /// Hidden while Catch up shows a non-page card (keeps the browser warm for the next page card).
    hidden: bool,
    /// Making the browser is on its way (the next turn of the loop).
    making: bool,
    /// The browser could not be made; the card shows the page's picture instead.
    failed: bool,
    /// Find in the page, Cmd+F while it shows (app/page_find_bar.rs).
    find: crate::app::page_find_bar::PageFind,
    /// Whether Broadcast mode was on when the page was last loaded.
    broadcast_loaded: bool,
    /// The page was sent and taken back, and the browser still shows it as sent.
    again: bool,
    /// The page's "Ask for changes" box, under it (app/page_change_box.rs).
    pub(super) change_box: ChangeBoxSlot,
    /// What the browser was given of the background behind it (look.rs).
    pub(super) behind: PageBehind,
}

impl PageChangeHost for NativeChatView {
    fn change_box(&mut self) -> &mut ChangeBoxSlot {
        &mut self.board.catch_up_page.change_box
    }

    fn tell_page(&mut self, state: ChangeBoxState, cx: &mut Context<Self>) {
        if let Some(surface) = &self.board.catch_up_page.surface {
            surface.update(cx, |surface, _| {
                surface.execute_app_owned_script(&state.script())
            });
        }
    }

    /// Nothing to do: the chat was told the page is being changed (`page_change_asked`), and Catch
    /// up goes on to its next card.
    fn close_asked_page(&mut self, _: &mut Context<Self>) {}
}

impl NativeChatView {
    /// The Live page browser currently mounted in this chat's Catch up panel, if any.
    pub(crate) fn catch_up_live_surface(&self) -> Option<Entity<CefSurface>> {
        self.board.catch_up_page.surface.clone()
    }

    /// The page at `url` for the card, `None` while its browser is being made or could not be
    /// (the card shows the page's picture meanwhile). A remote computer's page resolves through
    /// the same tunnel path as the chat's page card (`resolve_machine_visual_page_url`), never
    /// against this computer's 127.0.0.1.
    pub(super) fn catch_up_page_element(
        &mut self,
        url: &str,
        light: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let resolved = self
            .config
            .app
            .as_ref()
            .and_then(|app| {
                app.read_with(cx, |app, _| {
                    app.resolve_machine_visual_page_url(
                        &self.config.machine_id,
                        &self.config.project_id,
                        url,
                    )
                })
                .ok()
            })
            .unwrap_or_else(|| {
                resolve_visual_page_url_with_target(
                    &self.config.machine_id,
                    &self.config.project_id,
                    self.config.remote.as_ref(),
                    url,
                )
            });
        let (resolved_url, remote_project) = match resolved {
            ResolvedVisualPageUrl::Ready {
                url,
                remote_project,
                ..
            } => (url, remote_project),
            ResolvedVisualPageUrl::Disconnected { machine_name } => {
                self.hide_catch_up_page(cx);
                self.catch_up_page_away(cx);
                let p = ChatAppearance::current(&self.snapshot);
                let s = p.scale;
                return Some(
                    div()
                        .id("inbox-catch-up-page-disconnected")
                        .size_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(6.0 * s))
                        .px(px(24.0 * s))
                        .child(
                            svg()
                                .path("titlebar/file.svg")
                                .size(px(22.0 * s))
                                .text_color(p.card_muted),
                        )
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.foreground)
                                .child("This page is on another computer"),
                        )
                        .child(
                            div()
                                .text_color(p.card_muted)
                                .child(format!("Connect {machine_name} to view it.")),
                        )
                        .into_any_element(),
                );
            }
            ResolvedVisualPageUrl::MachineLoopback { .. } => {
                self.hide_catch_up_page(cx);
                return None;
            }
        };
        let Some(load) = visual_page_reader_url(&resolved_url, light).map(|url| {
            let (base, fragment) = url.split_once('#').unwrap_or((url.as_str(), ""));
            let sep = if base.contains('?') { '&' } else { '?' };
            if fragment.is_empty() {
                format!("{base}{sep}gx-surface=catch_up&gx-bar=1")
            } else {
                format!("{base}{sep}gx-surface=catch_up&gx-bar=1#{fragment}")
            }
        }) else {
            self.hide_catch_up_page(cx);
            return None;
        };

        self.catch_up_page_back(cx);
        *self.board.catch_up_page.remote_project.borrow_mut() = remote_project;
        *self.board.catch_up_page.current_url.borrow_mut() = resolved_url.clone();
        self.board.catch_up_page.hidden = false;
        self.board
            .catch_up_page
            .change_box
            .keep_for(crate::app::window::visual_page_modal::page_id(&resolved_url).as_deref());

        if let Some(surface) = self.board.catch_up_page.surface.clone() {
            // CDXC:ScreenshotMode 2026-12-18 WHY: gxserver masks a page when it is loaded
            // (server/src/visual_pages/broadcast_mask.rs), so the page is loaded again when
            // Broadcast mode flips, as the Live page window does (`visual_page_modal.rs`).
            let broadcast = crate::app::screenshot_mode::screenshot_mode_on();
            let flipped = self.board.catch_up_page.broadcast_loaded != broadcast;
            self.board.catch_up_page.broadcast_loaded = broadcast;
            let url_changed = self.board.catch_up_page.load_url != load;
            // Loading the same address with its `#fragment` only scrolls the page, so a flip on
            // an unchanged address reloads it outright (keeping its drafts, as the Live page
            // window does with `RELOAD_AFTER_FLUSH`).
            if flipped && !url_changed {
                surface.update(cx, |surface, _| {
                    surface.execute_app_owned_script(
                        "try{window.ghostex&&ghostex.__flush&&ghostex.__flush();}finally{location.reload();}",
                    );
                });
            }
            let base_changed =
                self.board.catch_up_page.load_url.split('#').next() != load.split('#').next();
            let again = std::mem::take(&mut self.board.catch_up_page.again) && !base_changed;
            if flipped || url_changed || again {
                self.keep_catch_up_backdrop(cx);
            }
            if again {
                CefSurface::hold_until_first_paint(&surface, cx);
            }
            if url_changed {
                self.board.catch_up_page.url = resolved_url;
                self.board.catch_up_page.load_url = load.clone();
                if base_changed {
                    CefSurface::hold_until_first_paint(&surface, cx);
                    // Another card's page: its find starts afresh.
                    self.board.catch_up_page.find.close(Some(&surface), cx);
                }
                surface.update(cx, |surface, _| {
                    surface.set_visible(true);
                    surface.load_url(&load);
                });
            } else {
                self.board.catch_up_page.url = resolved_url;
                if !surface.read(cx).is_visible() {
                    surface.update(cx, |surface, _| surface.set_visible(true));
                }
            }
            if again {
                surface.update(cx, |surface, _| surface.reload());
            }
            if self.look_mut().wants_picture() {
                self.picture_new_page(cx);
            }
            let find_bar = self.board.catch_up_page.find.render(
                "inbox-catch-up-page-find",
                Some(crate::app::helpers::terminal_search_bar_row_color()),
                Rc::new(|this: &mut Self, command, window, cx| {
                    this.catch_up_find_command(command, window, cx)
                }),
                cx,
            );
            return Some(
                div()
                    .id("inbox-catch-up-page")
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .children(find_bar)
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .overflow_hidden()
                            .child(surface),
                    )
                    .children(self.board.catch_up_page.change_box.shown())
                    .into_any_element(),
            );
        }

        if self.board.catch_up_page.url != resolved_url || self.board.catch_up_page.load_url != load
        {
            self.board.catch_up_page.url = resolved_url;
            self.board.catch_up_page.load_url = load;
            self.board.catch_up_page.failed = false;
        }
        let page = &mut self.board.catch_up_page;
        if page.failed || page.making {
            return None;
        }
        if self.drawn_page_parent.is_none() {
            return None;
        }
        page.making = true;
        // Made on the next turn of the loop: making a browser waits for Chromium, and this runs
        // while the card is drawn. Reads the latest `load_url` when it runs so rapid stepping
        // before creation finishes opens the current card directly. Also waits for CEF context
        // initialization on cold start (for example when reopening a card after a restart).
        cx.spawn(async move |this, cx| {
            if !crate::cef::context_initialized() && !crate::cef::init_permanently_failed() {
                crate::cef::request_runtime();
                while !crate::cef::context_initialized() && !crate::cef::init_permanently_failed()
                {
                    if this.upgrade().is_none() {
                        return;
                    }
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(50))
                        .await;
                }
            }
            let _ = this.update(cx, |this, cx| {
                let page = &mut this.board.catch_up_page;
                if !page.making || page.hidden || page.load_url.is_empty() {
                    page.making = false;
                    return;
                }
                page.making = false;
                let Some(parent) = this.drawn_page_parent else {
                    return;
                };
                let load = page.load_url.clone();
                page.broadcast_loaded = crate::app::screenshot_mode::screenshot_mode_on();
                let remote_project_cell = page.remote_project.clone();
                let app = this.config.app.clone();
                let chat = cx.weak_entity();
                let async_cx = cx.to_async();
                let foreground = cx.foreground_executor().clone();
                // A link the page opens goes through the page window's and Files view's shared
                // link router (`open_visual_page_link`), routed by the computer the page came from.
                let links: crate::cef::BrowserPopupOpenHandler =
                    std::rc::Rc::new(move |href, _| {
                        let app = app.clone();
                        let remote_project = remote_project_cell.borrow().clone();
                        let chat = chat.clone();
                        let mut async_cx = async_cx.clone();
                        foreground
                            .spawn(async move {
                                if let Some(app) = app {
                                    let _ = app.update(&mut async_cx, |app, cx| {
                                        app.open_visual_page_link(href, remote_project, cx);
                                    });
                                } else {
                                    let _ = chat.update(&mut async_cx, |chat, cx| {
                                        chat.invoke(
                                            json!({"type": "openMarkdownLink", "href": href, "external": true}),
                                            cx,
                                        );
                                    });
                                }
                            })
                            .detach();
                    });
                // The keys stay with Catch up until the reader clicks in the page.
                let made = crate::cef::create_without_activating_window(|| {
                    CefSurface::try_new(
                        "ghostex-gpui-catch-up-page".to_string(),
                        parent,
                        load,
                        crate::app::window::visual_page_modal::VISUAL_PAGE_CEF_PROFILE_ID.to_string(),
                        crate::app::helpers::pane_prepaint_background_color(),
                        false,
                        gpui::transparent_black(),
                        None,
                        false,
                        Some(links),
                        None,
                        None,
                        None,
                        None,
                        None,
                        None,
                        None,
                        None,
                        cx,
                    )
                });
                match made {
                    Ok(surface) => {
                        CefSurface::hold_until_first_paint(&surface, cx);
                        let callbacks = catch_up_find_callbacks(cx);
                        surface.read(cx).set_find_callbacks(Some(callbacks));
                        if let Some(mut bridge) = CefSurface::install_page_bridge(
                            &surface,
                            crate::app::window::visual_page_modal::PAGE_SUBMIT_SCRIPT,
                            cx,
                        ) {
                            let page_surface = surface.downgrade();
                            let url_cell = this.board.catch_up_page.current_url.clone();
                            let remote_cell = this.board.catch_up_page.remote_project.clone();
                            let chat_machine_id = this.config.machine_id.clone();
                            this.board.catch_up_page._page_bridge =
                                Some(cx.spawn(async move |chat, cx| {
                                    while let Some(raw) = bridge.next().await {
                                        let Ok(message) = serde_json::from_str::<Value>(&raw)
                                        else {
                                            continue;
                                        };
                                        let for_box =
                                            crate::app::page_change_box::is_change_box_message(
                                                &message,
                                            );
                                        if !for_box
                                            && !crate::app::pending_actions::is_page_hand_off(
                                                &message,
                                            )
                                        {
                                            continue;
                                        }
                                        // The page may have moved on to its newer version in
                                        // here (`page_shown`).
                                        let opened = url_cell.borrow().clone();
                                        let shown = page_surface
                                            .read_with(cx, |surface, _| surface.address())
                                            .ok()
                                            .flatten()
                                            .and_then(|address| page_shown(&opened, &address));
                                        let from_this_page = shown.as_ref().is_some_and(|(id, _)| {
                                            message["path"]
                                                .as_str()
                                                .and_then(
                                                    crate::app::window::visual_page_modal::page_id,
                                                )
                                                .is_some_and(|path| path == *id)
                                        });
                                        let took = from_this_page
                                            && message["body"].is_string()
                                            && is_hand_off_in_time(&message);
                                        if !for_box {
                                            cx.update(|cx| {
                                                answer_hand_off(
                                                    page_surface.upgrade().as_ref(),
                                                    &message,
                                                    took,
                                                    cx,
                                                )
                                            });
                                        }
                                        let Some((current_id, current_url)) = shown else {
                                            continue;
                                        };
                                        if for_box {
                                            if from_this_page {
                                                let _ = chat.update(cx, |chat, cx| {
                                                    chat.take_change_box_message(
                                                        current_id,
                                                        current_url,
                                                        &message,
                                                        cx,
                                                    )
                                                });
                                            }
                                            continue;
                                        }
                                        let Some(body) =
                                            message["body"].as_str().filter(|_| took)
                                        else {
                                            continue;
                                        };
                                        let subject = message["title"]
                                            .as_str()
                                            .map(str::trim)
                                            .filter(|title| !title.is_empty())
                                            .unwrap_or("Page")
                                            .to_string();
                                        let machine_id = remote_cell
                                            .borrow()
                                            .as_ref()
                                            .map(|remote| remote.remote_machine_id.clone())
                                            .or_else(|| {
                                                (!chat_machine_id.is_empty()
                                                    && chat_machine_id
                                                        != ghostex_gx_core::LOCAL_MACHINE_ID)
                                                    .then(|| chat_machine_id.clone())
                                            });
                                        let body = body.to_string();
                                        let _ = chat.update(cx, |chat, cx| {
                                            chat.catch_up_page_answered(cx);
                                        });
                                        let _ = cx.update(|cx| {
                                            crate::app::pending_actions::enqueue_live_page_hand_off(
                                                &message,
                                                &current_id,
                                                &current_url,
                                                &body,
                                                subject,
                                                machine_id,
                                                PageSentFrom::CatchUp(chat.clone()),
                                                cx,
                                            );
                                        });
                                    }
                                }));
                        }
                        surface.update(cx, |surface, _| {
                            surface.show_when_placed();
                            surface.set_visible(true);
                        });
                        this.board.catch_up_page.surface = Some(surface);
                        this.give_catch_up_backdrop(cx);
                        this.keep_catch_up_backdrop(cx);
                        if this.look_mut().wants_picture() {
                            this.picture_new_page(cx);
                        }
                    }
                    Err(error) => {
                        crate::support_logs::append_always(
                            crate::support_logs::GpuiSupportLog::AppModal,
                            "gpui.catchUp.pageFailed",
                            json!({ "error": error }),
                        );
                        this.board.catch_up_page.failed = true;
                    }
                }
                cx.notify();
                // The card may be drawn by the chat box's own host, which the line above leaves out:
                // a browser slower than the card's growth then waited there for some other redraw.
                this.redraw_deck(cx);
            });
        })
        .detach();
        None
    }

    /// The page on the card was answered from here: Catch up goes on once it leaves the Inbox.
    fn catch_up_page_answered(&mut self, cx: &mut Context<Self>) {
        self.invoke(json!({"type": "inboxCatchUp", "op": "sent"}), cx);
    }

    /// Undo on a page sent from here (`undoPage`): it is loaded again when its card is back, as it
    /// still looks sent, or opens on its own when Catch up is closed (`reopen`).
    pub(super) fn undo_catch_up_page(&mut self, params: &Value, cx: &mut Context<Self>) {
        let page_id = params["pageId"].as_str().unwrap_or_default().to_string();
        let page = &mut self.board.catch_up_page;
        page.again = crate::app::window::visual_page_modal::page_id(&page.load_url)
            .is_some_and(|id| id.eq_ignore_ascii_case(&page_id));
        let machine = self.config.machine_id.clone();
        let reopen = params["reopen"] == true;
        cx.defer(move |cx| {
            crate::app::pending_actions::undo_page(&page_id, Some(&machine), reopen, cx)
        });
        cx.notify();
    }

    /// The page's "Ask for changes" (app/page_change_box.rs), from the page on screen only.
    fn take_change_box_message(
        &mut self,
        id: String,
        url: String,
        message: &Value,
        cx: &mut Context<Self>,
    ) {
        if self.board.catch_up_page.hidden {
            return;
        }
        self.catch_up_page_answered(cx);
        let machine_id = self
            .board
            .catch_up_page
            .remote_project
            .borrow()
            .as_ref()
            .map(|remote| remote.remote_machine_id.clone())
            .or_else(|| {
                (!self.config.machine_id.is_empty()
                    && self.config.machine_id != ghostex_gx_core::LOCAL_MACHINE_ID)
                    .then(|| self.config.machine_id.clone())
            });
        let remote = machine_id
            .as_deref()
            .and_then(|machine_id| crate::app::pending_actions::remote_target(machine_id, cx));
        let title = message["title"].as_str().map(str::trim).unwrap_or_default();
        let page = ChangePage {
            id,
            url,
            machine_id,
            remote,
            title: if title.is_empty() { "Page" } else { title }.to_string(),
            sent_from: PageSentFrom::CatchUp(cx.weak_entity()),
        };
        crate::app::page_change_box::take_page_message(self, page, message, cx);
    }

    /// Hides the page's browser while Catch up shows a non-page card, keeping the surface warm so
    /// the next Live page card navigates in place without recreating Chromium.
    pub(super) fn hide_catch_up_page(&mut self, cx: &mut Context<Self>) {
        self.board.catch_up_page.hidden = true;
        self.board.catch_up_page.change_box.close();
        let surface = self.board.catch_up_page.surface.clone();
        self.board.catch_up_page.find.close(surface.as_ref(), cx);
        if let Some(surface) = &self.board.catch_up_page.surface {
            surface.update(cx, |surface, _| surface.set_visible(false));
        }
    }

    /// Takes the page's browser down (Catch up closed or the chat's pane hid): its view leaves the
    /// screen at once, and the browser goes with the entity.
    pub(super) fn drop_catch_up_page(&mut self, cx: &mut Context<Self>) {
        let page = std::mem::take(&mut self.board.catch_up_page);
        if let Some(surface) = page.surface {
            surface.update(cx, |surface, _| surface.set_visible(false));
        }
    }

    /// Whether Catch up shows a Live page now.
    pub(super) fn catch_up_page_on_screen(&self, cx: &gpui::App) -> bool {
        let page = &self.board.catch_up_page;
        !page.hidden && (page.surface.as_ref()).is_some_and(|page| page.read(cx).is_visible())
    }

    /// Cmd+F while Catch up shows a Live page: finds in the page rather than in the chat behind
    /// it (CDXC:SessionChat 2026-12-12 DECISION in app/page_find_bar.rs). Answers whether a page
    /// was there to find in.
    pub(super) fn open_catch_up_page_find(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.catch_up_page_on_screen(cx) {
            return false;
        }
        self.board.catch_up_page.find.open();
        cx.notify();
        true
    }

    /// Whether the page itself has the keyboard: the reader clicked into it.
    pub(super) fn catch_up_page_has_keyboard(&self, cx: &gpui::App) -> bool {
        (self.board.catch_up_page.surface.as_ref()).is_some_and(|page| page.read(cx).has_keyboard())
    }

    /// Escape the page left alone closes Catch up. From a text field of the page it only gives
    /// Catch up the keys, as in the Inbox's Reply box, so the next one closes it.
    fn catch_up_page_escaped(&mut self, in_field: bool, cx: &mut Context<Self>) {
        if self.board.catch_up_page.surface.is_none() || !self.inbox_catch_up().is_object() {
            return;
        }
        if in_field {
            self.ask_catch_up_keys_back(cx);
        } else {
            self.close_catch_up_past_preview(cx);
        }
    }

    /// The X or Escape: what the page shows large closes first, then Catch up.
    pub(super) fn close_catch_up_past_preview(&mut self, cx: &mut Context<Self>) {
        let page = self.board.catch_up_page.surface.clone();
        crate::app::page_preview::close_preview_or(page, cx, |this, cx| {
            let close = this.inbox_catch_up()["close"].clone();
            this.invoke(close, cx);
        });
    }

    /// Whether the find bar or the "Ask for changes" box over the page is being typed in.
    pub(super) fn catch_up_page_writes(&self, window: &Window, cx: &gpui::App) -> bool {
        let page = &self.board.catch_up_page;
        page.find.input_focused(window, cx) || page.change_box.has_keyboard(window, cx)
    }

    /// Makes the find bar's field and gives it the keyboard when Cmd+F asked (from the chat's
    /// draw, which has the window).
    pub(super) fn sync_catch_up_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.board.catch_up_page.find.sync(
            |this: &mut Self| &mut this.board.catch_up_page.find,
            |this: &Self| this.board.catch_up_page.surface.clone(),
            false,
            window,
            cx,
        );
    }

    /// The chat's keys while the find bar's field has them: Enter and Shift+Enter, the arrows
    /// and Escape run the bar; every other key is the field's, never Catch up's (→, ←, Z) or the
    /// chat box's. `None` while the field does not have the keyboard.
    pub(super) fn catch_up_find_key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        use crate::app::page_find_bar::PageFindCommand;
        if !self.board.catch_up_page.find.input_focused(window, cx) {
            return None;
        }
        let key = &event.keystroke;
        let command = match key.key.as_str() {
            "enter" if key.modifiers.shift => PageFindCommand::Previous,
            "enter" | "down" => PageFindCommand::Next,
            "up" => PageFindCommand::Previous,
            "escape" => PageFindCommand::Close,
            _ => return Some(false),
        };
        self.catch_up_find_command(command, window, cx);
        Some(true)
    }

    fn catch_up_find_command(
        &mut self,
        command: crate::app::page_find_bar::PageFindCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::app::page_find_bar::PageFindCommand;
        let surface = self.board.catch_up_page.surface.clone();
        let find = &mut self.board.catch_up_page.find;
        match command {
            // The keyboard goes back to Catch up: the page has it only after a click in it.
            PageFindCommand::Close => {
                find.close(surface.as_ref(), cx);
                self.take_catch_up_keys(window, cx);
            }
            PageFindCommand::Next => {
                find.navigate(true, surface.as_ref(), cx);
            }
            PageFindCommand::Previous => {
                find.navigate(false, surface.as_ref(), cx);
            }
        }
        cx.notify();
    }
}

/// Ctrl+F in the page (Windows and Linux), Escape and Chromium's counts, which reach the page's chat on
/// the next turn of the loop: all are called from inside CEF's message pump.
fn catch_up_find_callbacks(cx: &mut Context<NativeChatView>) -> crate::cef::BrowserFindCallbacks {
    let requested = {
        let chat = cx.weak_entity();
        let async_cx = cx.to_async();
        let foreground = cx.foreground_executor().clone();
        Rc::new(move || {
            let chat = chat.clone();
            let mut async_cx = async_cx.clone();
            foreground
                .spawn(async move {
                    let _ = chat.update(&mut async_cx, |chat, cx| {
                        chat.open_catch_up_page_find(cx);
                    });
                })
                .detach();
        })
    };
    let result = {
        let chat = cx.weak_entity();
        let async_cx = cx.to_async();
        let foreground = cx.foreground_executor().clone();
        Rc::new(move |matches: i32, active: i32, last: bool| {
            let chat = chat.clone();
            let mut async_cx = async_cx.clone();
            foreground
                .spawn(async move {
                    let _ = chat.update(&mut async_cx, |chat, cx| {
                        if chat
                            .board
                            .catch_up_page
                            .find
                            .take_result(matches, active, last)
                        {
                            cx.notify();
                        }
                    });
                })
                .detach();
        })
    };
    let escaped = {
        let chat = cx.weak_entity();
        let async_cx = cx.to_async();
        let foreground = cx.foreground_executor().clone();
        Rc::new(move |in_field: bool| {
            let chat = chat.clone();
            let mut async_cx = async_cx.clone();
            foreground
                .spawn(async move {
                    let _ = chat.update(&mut async_cx, |chat, cx| {
                        chat.catch_up_page_escaped(in_field, cx);
                    });
                })
                .detach();
        })
    };
    crate::cef::BrowserFindCallbacks {
        requested,
        result,
        escaped,
    }
}
