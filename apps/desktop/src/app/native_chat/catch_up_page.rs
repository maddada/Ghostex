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
use super::state::NativeChatView;
use crate::app::element::CefSurface;
use crate::app::helpers::{GpuiRemoteProjectReference, PageBackdrop};
use crate::app::page_change_box::{ChangeBoxSlot, ChangeBoxState, ChangePage, PageChangeHost};
use crate::app::visual_page_modal_lifecycle::{
    ResolvedVisualPageUrl, resolve_visual_page_url_with_target, visual_page_reader_url,
};
use crate::app::window::visual_page_modal::{
    in_window_look_script, in_window_picture_script, page_zoom_factor,
};

/// Answers once the page asked for is laid out with its fonts and pictures (or a second passed):
/// "other" from the page the browser showed before it.
const PAGE_LAID_OUT_SCRIPT: &str = r#"(async () => {
  if (location.href.split('#')[0] !== __URL__) return 'other';
  const late = new Promise((done) => setTimeout(done, 1000));
  const loaded = (async () => {
    if (document.readyState !== 'complete') await new Promise((done) => addEventListener('load', done, { once: true }));
    if (document.fonts) await document.fonts.ready;
    await Promise.all(Array.from(document.images, (img) => (img.complete ? null : img.decode().catch(() => null))));
    await new Promise((done) => setTimeout(done, 60));
  })();
  await Promise.race([loaded, late]);
  return 'ready';
})()"#;

/// The page Catch up shows now, once its browser is made. Reused across cards in a Catch up run
/// (`load_url`) so stepping between Live pages does not tear down and recreate Chromium each time;
/// dropped when Catch up closes or the chat's pane hides (`drop_catch_up_page`).
#[derive(Default)]
pub(super) struct CatchUpPage {
    url: String,
    load_url: String,
    surface: Option<Entity<CefSurface>>,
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
    /// The page's "Ask for changes" box, under it (app/page_change_box.rs).
    pub(super) change_box: ChangeBoxSlot,
    /// Where the page ends up in the window, which its background is cut for (look.rs).
    place: Option<(gpui::Point<gpui::Pixels>, bool)>,
    /// The picture and the look the browser was given: the current page's, and the one kept for
    /// the pages it loads later.
    given_picture: Option<std::sync::Arc<Vec<u8>>>,
    given_look: Option<(PageBackdrop, bool)>,
    kept_look: Option<(PageBackdrop, bool)>,
    /// The page's picture being taken for its card (`picture_new_page`).
    picturing: Option<Task<()>>,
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
            if flipped || url_changed {
                self.keep_catch_up_backdrop(cx);
            }
            if url_changed {
                let base_changed =
                    self.board.catch_up_page.load_url.split('#').next() != load.split('#').next();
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
            if self.board.catch_up_look.wants_picture() {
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
        let Some(parent) = self.drawn_native_view else {
            return None;
        };
        page.making = true;
        // Made on the next turn of the loop: making a browser waits for Chromium, and this runs
        // while the card is drawn. Reads the latest `load_url` when it runs so rapid stepping
        // before creation finishes opens the current card directly.
        cx.spawn(async move |this, cx| {
            let _ = this.update(cx, |this, cx| {
                let page = &mut this.board.catch_up_page;
                if !page.making || page.hidden || page.load_url.is_empty() {
                    page.making = false;
                    return;
                }
                page.making = false;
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
                match CefSurface::try_new(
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
                ) {
                    Ok(surface) => {
                        CefSurface::hold_until_first_paint(&surface, cx);
                        let callbacks = catch_up_find_callbacks(cx);
                        surface.read(cx).set_find_callbacks(Some(callbacks));
                        if let Some(mut bridge) = CefSurface::install_page_bridge(
                            &surface,
                            crate::app::window::visual_page_modal::PAGE_SUBMIT_SCRIPT,
                            cx,
                        ) {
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
                                        let current_url = url_cell.borrow().clone();
                                        let Some(current_id) =
                                            crate::app::window::visual_page_modal::page_id(
                                                &current_url,
                                            )
                                        else {
                                            continue;
                                        };
                                        let from_this_page = message["path"]
                                            .as_str()
                                            .and_then(
                                                crate::app::window::visual_page_modal::page_id,
                                            )
                                            .is_some_and(|id| id == current_id);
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
                                            message["body"].as_str().filter(|_| from_this_page)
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
                                        let _ = cx.update(|cx| {
                                            crate::app::pending_actions::enqueue_live_page_hand_off(
                                                &message,
                                                &current_id,
                                                &current_url,
                                                &body,
                                                subject,
                                                machine_id,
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
                        if this.board.catch_up_look.wants_picture() {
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
            });
        })
        .detach();
        None
    }

    /// Notes where the page ends up in the window, and gives it its part of the background.
    pub(super) fn place_catch_up_backdrop(
        &mut self,
        at: gpui::Point<gpui::Pixels>,
        light: bool,
        cx: &mut Context<Self>,
    ) {
        self.board.catch_up_page.place = Some((at, light));
        self.give_catch_up_backdrop(cx);
    }

    /// Hands the page the picture behind Catch up and its place in it, when either changed.
    fn give_catch_up_backdrop(&mut self, cx: &mut Context<Self>) -> Option<(PageBackdrop, bool)> {
        let (at, light) = self.board.catch_up_page.place?;
        let surface = self.board.catch_up_page.surface.clone()?;
        let zoom = page_zoom_factor(surface.read(cx).zoom_level());
        let look = (self.catch_up_backdrop(at, light, zoom), light);
        let glass = self.board.catch_up_look.glass();
        let picture = glass
            .map(|glass| glass.jpeg.clone())
            .unwrap_or_else(Default::default);
        let new_picture = self
            .board
            .catch_up_page
            .given_picture
            .as_ref()
            .is_none_or(|given| {
                !std::sync::Arc::ptr_eq(given, &picture) && given.as_ref() != picture.as_ref()
            });
        // A script added to the browser runs in its page now and in every one it loads later.
        if new_picture {
            surface
                .read(cx)
                .add_page_script(&in_window_picture_script(glass));
            self.board.catch_up_page.given_picture = Some(picture);
        }
        if self.board.catch_up_page.given_look != Some(look) {
            self.board.catch_up_page.given_look = Some(look);
            surface.update(cx, |surface, _| {
                surface.execute_app_owned_script(&in_window_look_script(look.0, look.1))
            });
        }
        Some(look)
    }

    /// Keeps the background's place for the pages the browser loads later. Not for each step of a
    /// window being resized: every script it is given stays.
    pub(super) fn keep_catch_up_backdrop(&mut self, cx: &mut Context<Self>) {
        let Some(look) = self.give_catch_up_backdrop(cx) else {
            return;
        };
        if self.board.catch_up_page.kept_look == Some(look) {
            return;
        }
        if let Some(surface) = &self.board.catch_up_page.surface {
            surface
                .read(cx)
                .add_page_script(&in_window_look_script(look.0, look.1));
            self.board.catch_up_page.kept_look = Some(look);
        }
    }

    /// Takes the picture its card grows over, once the page just asked for is laid out.
    fn picture_new_page(&mut self, cx: &mut Context<Self>) {
        let Some(surface) = self.board.catch_up_page.surface.clone() else {
            return;
        };
        // The browser may still show the page before this one: only the one asked for answers.
        let wanted = self
            .board
            .catch_up_page
            .load_url
            .split('#')
            .next()
            .unwrap_or_default()
            .to_string();
        let script = PAGE_LAID_OUT_SCRIPT.replace("__URL__", &json!(wanted).to_string());
        let card = self.board.catch_up_look.card().to_string();
        self.board.catch_up_page.picturing = Some(cx.spawn(async move |this, cx| {
            for _ in 0..60 {
                let asked =
                    surface.read_with(cx, |surface, _| surface.evaluate_page_script(&script));
                if let Some(mut asked) = asked
                    && let Ok(Some(answer)) = (&mut asked.settled).await
                    && answer == "ready"
                {
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(40))
                    .await;
            }
            let Ok(picture) = this.update(cx, |this, cx| this.picture_catch_up_page(cx)) else {
                return;
            };
            let picture = match picture {
                Some(picture) => picture.await,
                None => None,
            };
            let _ = this.update(cx, |this, cx| {
                if this.board.catch_up_look.card() != card {
                    return;
                }
                this.board.catch_up_look.page_is_ready(picture);
                this.notify_composer(cx);
            });
        }));
    }

    /// The page as it stands now.
    pub(super) fn picture_catch_up_page(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<Task<Option<std::sync::Arc<gpui::RenderImage>>>> {
        let shot = self
            .board
            .catch_up_page
            .surface
            .as_ref()?
            .read(cx)
            .browser()
            .capture_viewport()?;
        Some(cx.spawn(async move |_, cx| {
            // Moved in whole: dropping the rest of it would stop listening for its answer.
            let mut shot = shot;
            let answer = (&mut shot.picture).await;
            drop(shot);
            let data = answer.ok().flatten()?;
            cx.background_executor()
                .spawn(async move { crate::app::element::decode_page_picture(&data).ok() })
                .await
        }))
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

    /// Cmd+F while Catch up shows a Live page: finds in the page rather than in the chat behind
    /// it (CDXC:SessionChat 2026-12-12 DECISION in app/page_find_bar.rs). Answers whether a page
    /// was there to find in.
    pub(super) fn open_catch_up_page_find(&mut self, cx: &mut Context<Self>) -> bool {
        let page = &mut self.board.catch_up_page;
        let shown = page
            .surface
            .as_ref()
            .is_some_and(|surface| surface.read(cx).is_visible());
        if page.hidden || !shown {
            return false;
        }
        page.find.open();
        cx.notify();
        true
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
            PageFindCommand::Close => find.close_to_page(surface.as_ref(), window, cx),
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

/// Ctrl+F in the page (Windows and Linux) and Chromium's counts, which reach the page's chat on
/// the next turn of the loop: both are called from inside CEF's message pump.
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
    crate::cef::BrowserFindCallbacks { requested, result }
}
