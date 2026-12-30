//! The Live page of an item, beside the Inbox's list: a browser view in the room the item has,
//! made the way a chat's Catch up makes its own (native_chat/catch_up_page.rs has the why of each
//! step). The pages that come next wait in browsers of their own (pages_ahead.rs); a page that was
//! not expected is loaded by the browser on screen. They all go with the Inbox. The GPUI web build
//! has live_page_web.rs in its place.

use std::{cell::RefCell, rc::Rc, time::Instant};

use ghostex_gx_core::SessionKey;
use gpui::{
    AnyElement, Context, Entity, InteractiveElement as _, IntoElement as _, KeyDownEvent,
    ParentElement as _, Styled as _, Task, WeakEntity, Window, div,
};
use gpui_component::v_flex;
use serde_json::{Value, json};

use super::page_bar::{PageBar, PageItem};
use super::pages_ahead::{PageOf, PagesAhead, SENDS};
use crate::app::element::CefSurface;
use crate::app::gx_store::PageAsk;
use crate::app::helpers::{GpuiRemoteProjectReference, cef_parent_native_view};
use crate::app::native_chat::card_deck::{CardDeck as _, PageBehind};
use crate::app::native_inbox::page::InboxPage;
use crate::app::native_inbox::parts::{at, icon_at};
use crate::app::page_change_box::{ChangeBoxSlot, ChangeBoxState, ChangePage, PageChangeHost};
use crate::app::page_find_bar::{PageFind, PageFindCommand};
use crate::app::visual_page_modal_lifecycle::{ResolvedVisualPageUrl, visual_page_reader_url};
use crate::app::window::native_modal_kit::{ModalPalette, hsla};
use crate::app::window::visual_page_modal::{
    ItemKind, PAGE_SUBMIT_SCRIPT, SendBar, VISUAL_PAGE_CEF_PROFILE_ID, page_id, page_shown,
};

/// Loads the page again without losing what was picked on it.
const RELOAD: &str =
    "try{window.ghostex&&ghostex.__flush&&ghostex.__flush();}finally{location.reload();}";

/// Says when the page stands still again after it was scrolled or used, for the picture that rides
/// out with its card (`carry_page_out` in native_chat/inbox_catch_up/look.rs).
const PAGE_RESTS_SCRIPT: &str = r#";(() => {
  if (window !== window.top) return;
  let soon = 0;
  const later = () => {
    clearTimeout(soon);
    soon = setTimeout(() => window.__ghostexPageBridge?.('{"type":"pageRests"}'), 150);
  };
  for (const kind of ['scroll', 'click', 'input', 'transitionend'])
    addEventListener(kind, later, { capture: true, passive: true });
})();"#;

/// Lets the page hand over its buttons and its count, and say when the pointer is at its top edge.
const CATCH_UP_BAR_SCRIPT: &str = include_str!("catch_up_bar.js");

/// What the page handed over, shared with its bridge: a page that is opened ahead of its turn has
/// said it by the time it is shown.
#[derive(Default)]
pub(super) struct HandedBar {
    bar: SendBar,
    /// The page was told that the row has no room for its two buttons. A new document starts
    /// without knowing.
    floats: bool,
}

/// The page on screen, shared with the browser's own handlers.
#[derive(Default)]
pub(super) struct Shown {
    pub(super) url: String,
    pub(super) remote: Option<GpuiRemoteProjectReference>,
    /// The reader has got to the page. One that waits for that can send nothing.
    pub(super) reached: bool,
    /// When the reader went on from it. What they sent just before still counts.
    pub(super) left: Option<Instant>,
}

impl Shown {
    fn may_send(&self) -> bool {
        self.reached && self.left.is_none_or(|left| left.elapsed() < SENDS)
    }
}

/// A page and the browser it is in.
#[derive(Default)]
pub(super) struct PageView {
    /// Whose page it is, and how its item stood when it was loaded.
    pub(super) of: Option<PageOf>,
    /// What the browser was last told to load.
    pub(super) load: String,
    pub(super) surface: Option<Entity<CefSurface>>,
    pub(super) shown: Rc<RefCell<Shown>>,
    pub(super) handed: Rc<RefCell<HandedBar>>,
    pub(super) broadcast: bool,
    /// The page was sent and taken back, and the browser still shows it as sent.
    pub(super) again: bool,
    /// What the browser was given of the background behind it.
    pub(super) behind: PageBehind,
    pub(super) _bridge: Option<Task<()>>,
}

#[derive(Default)]
pub(in crate::app::native_inbox) struct LivePage {
    /// The page on screen, or the last one that was.
    pub(super) view: PageView,
    pub(super) ahead: PagesAhead,
    pub(super) hidden: bool,
    making: bool,
    pub(super) failed: bool,
    find: PageFind,
    /// Escape in a text field of the page: the run takes the keyboard at the next draw.
    keys_back: bool,
    change_box: ChangeBoxSlot,
}

impl LivePage {
    pub(super) fn behind(&mut self) -> &mut PageBehind {
        &mut self.view.behind
    }

    pub(super) fn surface(&self) -> Option<Entity<CefSurface>> {
        self.view.surface.clone()
    }

    pub(super) fn load_url(&self) -> &str {
        &self.view.load
    }

    /// Puts `next` in the place of the page on screen, and gives that one.
    pub(super) fn change_view(&mut self, next: PageView, cx: &mut gpui::App) -> PageView {
        self.find.close(self.view.surface.as_ref(), cx);
        if let Some(state) = self.change_box.put_away()
            && let Some(surface) = &self.view.surface
        {
            surface.update(cx, |surface, _| {
                surface.execute_app_owned_script(&state.script())
            });
        }
        std::mem::replace(&mut self.view, next)
    }
}

/// The keyboard back from a browser view, which holds it natively.
pub(super) fn reclaim_keyboard(window: &Window) {
    if let Ok(root) = cef_parent_native_view(window) {
        crate::cef::focus_gpui_root_view(root);
    }
}

impl PageChangeHost for InboxPage {
    fn change_box(&mut self) -> &mut ChangeBoxSlot {
        &mut self.run_view.live.change_box
    }

    fn tell_page(&mut self, state: ChangeBoxState, cx: &mut Context<Self>) {
        if let Some(surface) = &self.run_view.live.view.surface {
            surface.update(cx, |surface, _| {
                surface.execute_app_owned_script(&state.script())
            });
        }
    }

    /// The run goes on by itself: it was told the page is being changed.
    fn close_asked_page(&mut self, _: &mut Context<Self>) {}
}

/// An address without its fragment, which names a place in the page.
pub(super) fn base_of(load: &str) -> &str {
    load.split('#').next().unwrap_or_default()
}

pub(super) fn load_url(url: &str, light: bool) -> Option<String> {
    let url = visual_page_reader_url(url, light)?;
    let (base, fragment) = url.split_once('#').unwrap_or((url.as_str(), ""));
    let and = if base.contains('?') { '&' } else { '?' };
    let base = format!("{base}{and}gx-surface=catch_up&gx-bar=1");
    Some(if fragment.is_empty() {
        base
    } else {
        format!("{base}#{fragment}")
    })
}

impl InboxPage {
    /// The page at `url`; `None` while its browser is being made or could not be.
    pub(super) fn live_page_element(
        &mut self,
        session: &SessionKey,
        url: &str,
        p: &ModalPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let machine = session
            .machine
            .remote_id()
            .unwrap_or(ghostex_gx_core::LOCAL_MACHINE_ID);
        let resolved = self
            .app
            .upgrade()?
            .read(cx)
            .resolve_machine_visual_page_url(machine, &session.project_id, url);
        let (url, remote) = match resolved {
            ResolvedVisualPageUrl::Ready {
                url,
                remote_project,
                ..
            } => (url, remote_project),
            ResolvedVisualPageUrl::Disconnected { machine_name } => {
                self.hide_live_page(cx);
                self.catch_up_page_away(cx);
                return Some(away(format!("Connect {machine_name} to view it."), p));
            }
            ResolvedVisualPageUrl::MachineLoopback { .. } => {
                self.hide_live_page(cx);
                return None;
            }
        };
        let Some(load) = load_url(&url, p.light) else {
            self.hide_live_page(cx);
            return None;
        };
        self.catch_up_page_back(cx);
        let live = &mut self.run_view.live;
        live.hidden = false;
        live.change_box.keep_for(page_id(&url).as_deref());
        *live.view.shown.borrow_mut() = Shown {
            url,
            remote,
            reached: true,
            left: None,
        };
        let Some(surface) = live.view.surface.clone() else {
            live.view.load = load;
            self.make_live_page(window, cx);
            return None;
        };
        // gxserver masks a page when it is loaded, so it is loaded again when that flips.
        let broadcast = crate::app::screenshot_mode::screenshot_mode_on();
        let flipped = std::mem::replace(&mut live.view.broadcast, broadcast) != broadcast;
        let changed = live.view.load != load;
        let again =
            std::mem::take(&mut live.view.again) && base_of(&live.view.load) == base_of(&load);
        if flipped || changed || again {
            self.keep_catch_up_backdrop(cx);
        }
        if again {
            CefSurface::hold_until_first_paint(&surface, cx);
        }
        let live = &mut self.run_view.live;
        if changed {
            let other = base_of(&live.view.load) != base_of(&load);
            live.view.load = load.clone();
            if other {
                CefSurface::hold_until_first_paint(&surface, cx);
                live.find.close(Some(&surface), cx);
            }
            surface.update(cx, |surface, _| {
                surface.set_visible(true);
                surface.load_url(&load);
            });
        } else {
            if flipped {
                surface.update(cx, |surface, _| surface.execute_app_owned_script(RELOAD));
            }
            if !surface.read(cx).is_visible() {
                surface.update(cx, |surface, _| surface.set_visible(true));
            }
        }
        if again {
            surface.update(cx, |surface, _| surface.reload());
        }
        self.place_page_buttons(&surface, cx);
        if self.look_mut().wants_picture() {
            self.picture_new_page(cx);
        }
        if std::mem::take(&mut self.run_view.live.keys_back) {
            self.take_keyboard_after_draw(window, cx);
        }
        self.run_view.live.find.sync(
            |this: &mut Self| &mut this.run_view.live.find,
            |this: &Self| this.run_view.live.view.surface.clone(),
            false,
            window,
            cx,
        );
        let live = &self.run_view.live;
        let find = live.find.render(
            "inbox-run-page-find",
            Some(crate::app::helpers::terminal_search_bar_row_color()),
            Rc::new(|this: &mut Self, command, window, cx| this.live_find(command, window, cx)),
            cx,
        );
        Some(
            v_flex()
                .id("inbox-run-page")
                .size_full()
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .children(find)
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_hidden()
                        .child(surface),
                )
                .children(self.run_view.live.change_box.shown())
                .into_any_element(),
        )
    }

    /// Makes the browser on the next turn of the loop, for whatever page is asked for by then.
    /// On cold start (for example when reopening a Live page right after a restart), CEF may still
    /// be initializing: request the runtime and wait for `context_initialized()` instead of
    /// permanently latching `failed = true`.
    fn make_live_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let live = &mut self.run_view.live;
        if live.failed || live.making {
            return;
        }
        if cef_parent_native_view(window).is_err() {
            return;
        }
        live.making = true;
        cx.spawn_in(window, async move |this, cx| {
            if !crate::cef::context_initialized() && !crate::cef::init_permanently_failed() {
                crate::cef::request_runtime();
                while !crate::cef::context_initialized() && !crate::cef::init_permanently_failed() {
                    if this.upgrade().is_none() {
                        return;
                    }
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(50))
                        .await;
                }
            }
            let _ = this.update_in(cx, |this, window, cx| {
                let live = &mut this.run_view.live;
                live.making = false;
                if live.hidden || live.view.load.is_empty() || live.view.surface.is_some() {
                    return;
                }
                let Ok(parent) = cef_parent_native_view(window) else {
                    return;
                };
                let mut view = std::mem::take(&mut live.view);
                let made = this.make_page_browser(&mut view, parent, cx);
                this.run_view.live.view = view;
                this.run_view.live.failed = !made;
                if made {
                    this.keep_catch_up_backdrop(cx);
                    if this.look_mut().wants_picture() {
                        this.picture_new_page(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Makes the browser of `view`, which loads its page. It goes on screen from the paint that
    /// places it. Whether there is one.
    pub(super) fn make_page_browser(
        &mut self,
        view: &mut PageView,
        parent: *mut std::ffi::c_void,
        cx: &mut Context<Self>,
    ) -> bool {
        view.broadcast = crate::app::screenshot_mode::screenshot_mode_on();
        let links = self.live_page_links(view.shown.clone(), cx);
        // The keys stay with the run, or with the page before it that is being typed in: this one
        // may be made ahead of its turn (CDXC:FocusRouting 2026-12-28 on
        // `create_without_activating_window`).
        let made = crate::cef::create_without_activating_window(|| {
            CefSurface::try_new(
                "ghostex-gpui-inbox-page".to_string(),
                parent,
                view.load.clone(),
                VISUAL_PAGE_CEF_PROFILE_ID.to_string(),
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
                self.take_page_browser(view, surface, cx);
                true
            }
            Err(error) => {
                crate::support_logs::append_always(
                    crate::support_logs::GpuiSupportLog::AppModal,
                    "gpui.inbox.pageFailed",
                    json!({ "error": error }),
                );
                false
            }
        }
    }

    /// A link in the page opens where a link to a page opens, on the page's own computer.
    fn live_page_links(
        &self,
        shown: Rc<RefCell<Shown>>,
        cx: &mut Context<Self>,
    ) -> crate::cef::BrowserPopupOpenHandler {
        let app = self.app.clone();
        let async_cx = cx.to_async();
        let foreground = cx.foreground_executor().clone();
        Rc::new(move |href, _| {
            let app = app.clone();
            let remote = shown.borrow().remote.clone();
            let mut async_cx = async_cx.clone();
            foreground
                .spawn(async move {
                    let _ = app.update(&mut async_cx, |app, cx| {
                        app.open_visual_page_link(href, remote, cx);
                    });
                })
                .detach();
        })
    }

    fn take_page_browser(
        &mut self,
        view: &mut PageView,
        surface: Entity<CefSurface>,
        cx: &mut Context<Self>,
    ) {
        CefSurface::hold_until_first_paint(&surface, cx);
        let callbacks = find_callbacks(view.shown.clone(), cx);
        surface.read(cx).set_find_callbacks(Some(callbacks));
        if let Some(mut bridge) = CefSurface::install_page_bridge(
            &surface,
            &format!("{PAGE_SUBMIT_SCRIPT}{PAGE_RESTS_SCRIPT}\n{CATCH_UP_BAR_SCRIPT}"),
            cx,
        ) {
            let (shown, handed) = (view.shown.clone(), view.handed.clone());
            let page = surface.downgrade();
            view._bridge = Some(cx.spawn(async move |this, cx| {
                while let Some(said) = bridge.next().await {
                    let Ok(said) = serde_json::from_str::<Value>(&said) else {
                        continue;
                    };
                    if said["type"] == "sendBar" {
                        let mut handed = handed.borrow_mut();
                        if said["state"].is_null() {
                            *handed = HandedBar::default();
                        } else {
                            handed.bar.read(&said["state"]);
                        }
                    }
                    if this
                        .update(cx, |this, cx| this.live_page_said(&shown, &page, &said, cx))
                        .is_err()
                    {
                        return;
                    }
                }
            }));
        }
        surface.update(cx, |surface, _| {
            surface.show_when_placed();
            surface.set_visible(true);
        });
        view.surface = Some(surface);
    }

    /// The page sent its answers, was put away, or asks for its "Ask for changes" box.
    /// `shown` is that page: one that has just made room for the next can still say something.
    /// `page` is the browser it is in.
    fn live_page_said(
        &mut self,
        shown: &Rc<RefCell<Shown>>,
        page: &WeakEntity<CefSurface>,
        said: &Value,
        cx: &mut Context<Self>,
    ) {
        use crate::app::pending_actions;
        let live = &self.run_view.live;
        let on_screen = Rc::ptr_eq(shown, &live.view.shown) && !live.hidden;
        if said["type"] == "sendBar" {
            if on_screen {
                cx.notify();
            }
            return;
        }
        if said["type"] == "resized" {
            if on_screen && self.look_mut().page_resized() {
                cx.notify();
            }
            return;
        }
        if said["type"] == "topEdge" {
            if on_screen {
                self.peek_top_row(cx);
            }
            return;
        }
        if said["type"] == "pageRests" {
            if let Some(surface) = live.view.surface.clone().filter(|_| on_screen) {
                surface.update(cx, |surface, cx| {
                    surface.take_picture_if_due(std::time::Duration::ZERO, cx)
                });
            }
            return;
        }
        let for_box = crate::app::page_change_box::is_change_box_message(said);
        if !for_box && !pending_actions::is_page_hand_off(said) {
            return;
        }
        let page = page.upgrade();
        let not_taken = |cx: &mut Context<Self>| {
            if !for_box {
                pending_actions::answer_hand_off(page.as_ref(), said, false, cx);
            }
        };
        // The page may have moved on to its newer version in here (`page_shown`).
        let opened = shown.borrow().url.clone();
        let address = (page.as_ref()).and_then(|page| page.read(cx).address());
        let Some((id, url)) = address
            .and_then(|address| page_shown(&opened, &address))
            .filter(|(id, _)| said["path"].as_str().and_then(page_id).as_ref() == Some(id))
        else {
            not_taken(cx);
            return;
        };
        let machine = shown
            .borrow()
            .remote
            .as_ref()
            .map(|remote| remote.remote_machine_id.clone());
        let title = match said["title"].as_str().map(str::trim) {
            None | Some("") => "Page",
            Some(title) => title,
        }
        .to_string();
        if for_box {
            if on_screen {
                let remote = machine
                    .as_deref()
                    .and_then(|machine| pending_actions::remote_target(machine, cx));
                let page = ChangePage {
                    id,
                    url,
                    machine_id: machine,
                    remote,
                    title,
                    sent_from: pending_actions::PageSentFrom::InboxRun,
                };
                crate::app::page_change_box::take_page_message(self, page, said, cx);
            }
            return;
        }
        // What the reader sent still counts when they are at the next page before it is packed.
        if !shown.borrow().may_send() {
            not_taken(cx);
            self.leave_page_out(shown, cx);
            return;
        }
        let Some(body) = said["body"].as_str().map(str::to_string) else {
            not_taken(cx);
            return;
        };
        if !pending_actions::is_hand_off_in_time(said) {
            not_taken(cx);
            return;
        }
        pending_actions::answer_hand_off(page.as_ref(), said, true, cx);
        let said = said.clone();
        // The one its card was opened on, where the page moved on to its newer version in here: the
        // card leaves with the send, although another page's answers go out.
        let replaced = page_id(&opened).filter(|opened| *opened != id);
        // Sending tells the Inbox at once, which this page may be drawing.
        cx.defer(move |cx| {
            if let Some(replaced) = replaced {
                pending_actions::tell_inbox_page_asked(&replaced, PageAsk::Taken, cx);
            }
            pending_actions::enqueue_live_page_hand_off(
                &said,
                &id,
                &url,
                &body,
                title,
                machine,
                pending_actions::PageSentFrom::InboxRun,
                cx,
            );
        });
    }

    /// The page's two buttons stand in the row under it, or float over it where the row has no room
    /// for them or isn't there.
    fn place_page_buttons(&mut self, surface: &Entity<CefSurface>, cx: &mut Context<Self>) {
        let floats = self.look().is_bare() || !self.row_takes_page_buttons();
        let mut handed = self.run_view.live.view.handed.borrow_mut();
        if !handed.bar.page_has_bar() || handed.floats == floats {
            return;
        }
        handed.floats = floats;
        let script = format!(
            "window.__ghostexKit&&__ghostexKit.barSends&&__ghostexKit.barSends({});",
            !floats
        );
        surface.update(cx, |surface, _| surface.execute_app_owned_script(&script));
    }

    /// What the page on screen says in Catch up's own rows. A page of an older server never hands
    /// over the two buttons, which float over it.
    pub(super) fn page_bar(&self) -> Option<PageBar> {
        let live = &self.run_view.live;
        if live.hidden {
            return None;
        }
        let handed = live.view.handed.borrow();
        let item = |id: &'static str| {
            let item = handed.bar.item(id).filter(|item| !item.label.is_empty())?;
            Some(PageItem {
                id,
                label: item.label.clone(),
                short: match item.short.is_empty() {
                    true => item.label.clone(),
                    false => item.short.clone(),
                },
                tip: item.tip.clone(),
                good: item.tone == "good",
                bad: item.tone == "error",
                presses: item.kind != ItemKind::Text && !item.disabled,
                disabled: item.disabled,
                focused: item.focused,
            })
        };
        // The box under the page has its own Send.
        let writes = live.change_box.shown().is_some();
        Some(PageBar {
            count: item("status").or_else(|| item("count")),
            ask: item("ask").filter(|_| !writes),
            send: item("send").filter(|_| !writes),
        })
    }

    /// Presses the page's own button.
    pub(super) fn press_page(&mut self, id: &'static str, cx: &mut Context<Self>) {
        let Some(surface) = self.live_page_on_screen() else {
            return;
        };
        surface.update(cx, |surface, _| {
            // What a press opens is in the page, and typing and Escape go there.
            surface.focus();
            surface.execute_app_owned_script(&format!(
                "window.__ghostexKit&&__ghostexKit.barPress&&__ghostexKit.barPress({});",
                json!(id)
            ));
        });
    }

    /// Opens the "Ask for changes" box under the page, before the page itself could ask for it.
    pub(super) fn ask_for_change(&mut self, title: &str, cx: &mut Context<Self>) {
        let live = &self.run_view.live;
        let shown = live.view.shown.borrow().url.clone();
        let Some(id) = page_id(&shown).filter(|_| !live.hidden) else {
            return;
        };
        let machine_id = (live.view.shown.borrow().remote.as_ref())
            .map(|remote| remote.remote_machine_id.clone());
        let remote = machine_id
            .as_deref()
            .and_then(|machine| crate::app::pending_actions::remote_target(machine, cx));
        let page = ChangePage {
            id,
            url: shown,
            machine_id,
            remote,
            title: title.to_string(),
            sent_from: crate::app::pending_actions::PageSentFrom::InboxRun,
        };
        let asks = json!({ "type": "askChanges" });
        crate::app::page_change_box::take_page_message(self, page, &asks, cx);
    }

    /// The browser of the open item's page, for Export as PDF.
    pub(in crate::app::native_inbox) fn live_page_on_screen(&self) -> Option<Entity<CefSurface>> {
        let live = &self.run_view.live;
        live.view.surface.clone().filter(|_| !live.hidden)
    }

    /// Whether Find in page has a page to look through.
    pub(super) fn live_page_finds(&self) -> bool {
        self.live_page_on_screen().is_some()
    }

    /// Reload in the open item's ⋯ menu, under More.
    pub(in crate::app::native_inbox) fn reload_live_page(&mut self, cx: &mut Context<Self>) {
        if let Some(surface) = self.live_page_on_screen() {
            surface.update(cx, |surface, _| surface.execute_app_owned_script(RELOAD));
        }
    }

    /// Find in page in the open item's ⋯ menu, under More, and its key. Answers whether a page is open.
    pub(in crate::app::native_inbox) fn find_in_live_page(
        &mut self,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.live_page_on_screen().is_none() {
            return false;
        }
        self.run_view.live.find.open();
        cx.notify();
        true
    }

    pub(super) fn live_page_failed(&self) -> bool {
        self.run_view.live.failed
    }

    /// The item on screen has no page: the one before it waits for a way back to it, and its browser
    /// for a page that was not opened ahead.
    pub(super) fn hide_live_page(&mut self, cx: &mut Context<Self>) {
        let live = &mut self.run_view.live;
        if live.hidden {
            return;
        }
        live.hidden = true;
        let left = live.change_view(PageView::default(), cx);
        self.put_page_away(left, cx);
    }

    /// The find bar's and the change box's own keys. `Some(true)` when a key was used
    /// here, `Some(false)` when it belongs to the field that has the keyboard.
    pub(super) fn live_page_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let keys = &event.keystroke;
        let live = &mut self.run_view.live;
        if live.hidden || live.view.surface.is_none() {
            return None;
        }
        if live.change_box.has_keyboard(window, cx) {
            return Some(false);
        }
        if live.find.input_focused(window, cx) {
            let command = match keys.key.as_str() {
                "enter" if keys.modifiers.shift => PageFindCommand::Previous,
                "enter" | "down" => PageFindCommand::Next,
                "up" => PageFindCommand::Previous,
                "escape" => PageFindCommand::Close,
                _ => return Some(false),
            };
            self.live_find(command, window, cx);
            return Some(true);
        }
        None
    }

    /// Whether the page, or a field of its bar or box, has the window's keyboard.
    ///
    /// CDXC:FocusRouting 2026-12-28 WHY:
    /// User: "i can't type in it my input goes away from it instantly when i focus it", of a box in a Live page in Catch up. With Windowless web views on, the page is drawn in the window and a click gives it GPUI's own focus, and the run took the keyboard back on every mouse-up in the Inbox. A page in a browser view of its own keeps the mouse to itself, so there nothing was wrong.
    pub(super) fn live_page_types(&self, window: &Window, cx: &gpui::App) -> bool {
        let live = &self.run_view.live;
        live.change_box.has_keyboard(window, cx)
            || live.find.input_focused(window, cx)
            || (live.view.surface.as_ref())
                .is_some_and(|surface| surface.read(cx).focus_handle.contains_focused(window, cx))
    }

    /// Runs `leave` for the X or Escape, unless the page shows something large: then only that
    /// closes.
    pub(super) fn leave_past_preview(
        &mut self,
        cx: &mut Context<Self>,
        leave: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        let live = &self.run_view.live;
        match live.view.surface.clone().filter(|_| !live.hidden) {
            Some(page) => {
                let asked = page.entity_id();
                crate::app::page_preview::close_preview_or(Some(page), cx, move |this, cx| {
                    // The run went on to another item meanwhile: the press was not for that one.
                    let shown = this.run_view.live.view.surface.as_ref();
                    if shown.is_none_or(|shown| shown.entity_id() == asked) {
                        leave(this, cx)
                    }
                })
            }
            None => leave(self, cx),
        }
    }

    /// Whether the reader is in the page itself, which can hold the keyboard natively.
    pub(crate) fn live_page_has_keyboard(&self, cx: &gpui::App) -> bool {
        let live = &self.run_view.live;
        !live.hidden
            && (live.view.surface.as_ref()).is_some_and(|surface| surface.read(cx).has_keyboard())
    }

    fn live_find(&mut self, command: PageFindCommand, window: &mut Window, cx: &mut Context<Self>) {
        let live = &mut self.run_view.live;
        let surface = live.view.surface.clone();
        match command {
            // Back to the run: the page has the keyboard only after a click in it.
            PageFindCommand::Close => {
                live.find.close(surface.as_ref(), cx);
                self.take_keyboard(window, cx);
            }
            PageFindCommand::Next => {
                live.find.navigate(true, surface.as_ref(), cx);
            }
            PageFindCommand::Previous => {
                live.find.navigate(false, surface.as_ref(), cx);
            }
        };
        cx.notify();
    }
}

/// A page of a computer that is not connected.
fn away(words: String, p: &ModalPalette) -> AnyElement {
    v_flex()
        .id("inbox-run-page-away")
        .size_full()
        .items_center()
        .justify_center()
        .gap(at(6.0))
        .px(at(24.0))
        .text_size(at(14.0))
        .text_color(hsla(p.muted))
        .child(icon_at("titlebar/file.svg", 22.0, p.muted))
        .child(
            div()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(hsla(p.foreground))
                .child("This page is on another computer"),
        )
        .child(words)
        .into_any_element()
}

/// Ctrl+F and Escape in the page and Chromium's counts, all from inside its message pump, so they reach the
/// Inbox on the next turn of the loop.
fn find_callbacks(
    shown: Rc<RefCell<Shown>>,
    cx: &mut Context<InboxPage>,
) -> crate::cef::BrowserFindCallbacks {
    let later = |cx: &mut Context<InboxPage>| {
        let page = cx.weak_entity();
        let async_cx = cx.to_async();
        let foreground = cx.foreground_executor().clone();
        move |run: Box<dyn FnOnce(&mut InboxPage, &mut Context<InboxPage>)>| {
            let page = page.clone();
            let mut async_cx = async_cx.clone();
            foreground
                .spawn(async move {
                    let _ = page.update(&mut async_cx, |page, cx| run(page, cx));
                })
                .detach();
        }
    };
    let (ask, count, escape) = (later(cx), later(cx), later(cx));
    let of_page = shown.clone();
    crate::cef::BrowserFindCallbacks {
        requested: Rc::new(move || {
            ask(Box::new(|page, cx| {
                if !page.run_view.live.hidden {
                    page.run_view.live.find.open();
                    cx.notify();
                }
            }))
        }),
        result: Rc::new(move |matches, active, last| {
            let shown = shown.clone();
            count(Box::new(move |page, cx| {
                let live = &mut page.run_view.live;
                if Rc::ptr_eq(&shown, &live.view.shown)
                    && live.find.take_result(matches, active, last)
                {
                    cx.notify();
                }
            }))
        }),
        // As in the Reply box: from a text field it only gives the keys back.
        escaped: Rc::new(move |in_field| {
            let shown = of_page.clone();
            escape(Box::new(move |page, cx| {
                let live = &mut page.run_view.live;
                if live.hidden || !Rc::ptr_eq(&shown, &live.view.shown) {
                    return;
                }
                if in_field {
                    live.keys_back = true;
                    cx.notify();
                } else {
                    page.leave_past_preview(cx, |page, cx| {
                        if !page.leave_full_page(cx) {
                            page.stop_run(cx);
                        }
                    });
                }
            }))
        }),
    }
}
