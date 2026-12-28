//! A link that goes to the computer's default browser, from wherever it was clicked or chosen.
//!
//! CDXC:Browser 2026-12-28 DECISION:
//! User, of a link in the Inbox to a page on another computer: "i right lcicked on a link and picked "open on external browser" and it just openeded it in embedded one... please man this is wrong behavior ... not just siltently go and open it in the embedded browser". So a link that is asked for in the default browser (a menu's row, Shift+click, an Action's external link, or the setting "Open links in") never opens in Ghostex's Browser instead. Another computer's own localhost opens over that computer's connection (CDXC:Browser 2026-12-28 in browser_tunnel/passed_on_port.rs). When nothing answers there it gets the notice of CDXC:Browser 2026-12-28 in open_outside_notice.rs first, and asking for it again opens it. Supersedes the exception of 2026-09-24 that sent such links to the embedded Browser whatever was chosen.
//!
//! CDXC:Browser 2026-12-28 WHY:
//! A link has no button that stays under the pointer: its menu is gone after the choice, and an Action would run its command again. So this notice has Open anyway in it.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, MouseDownEvent,
    ParentElement as _, Pixels, Point, Styled as _, Subscription, Task, Window, deferred, div,
    point, px,
};

use crate::GhostexGpuiApp;
use crate::app::helpers::normalize_address;
use crate::app::helpers::remote::machine_urls::is_visual_page_path;
use crate::app::helpers::remote::outside_address::address_from_here;
use crate::app::open_outside::Leaving;
use crate::app::open_outside_notice::{
    GAP, MARGIN, OutsideAddress, STAYS, WIDTH, outside_notice_card,
};
use crate::app::window::native_modal_kit::{ModalButtonTone, modal_action_button};
use crate::app::window::visual_page_modal::GpuiVisualPageModalWindow;

/// The card with its button, for a link near the bottom of the window.
const HEIGHT: f32 = 112.0;

/// Where the link was.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinkIn {
    App,
    /// The floating Live page, which covers the app's own notices.
    PagePopup,
}

enum Step {
    /// Whether it answers over the computer's connection.
    Looking,
    Asked {
        /// `false` once a press elsewhere put the card away. The link's own next press does that too.
        shown: bool,
        _leaves: Task<()>,
        _escape: Subscription,
    },
}

pub(crate) struct LinkOutsideAsk {
    number: u64,
    address: String,
    computer: String,
    pointer: Point<Pixels>,
    step: Step,
}

impl GhostexGpuiApp {
    /// Opens `url` in the default browser. `machine_id` is the computer whose session, project or
    /// page has the link, `None` for this one.
    pub(crate) fn open_link_outside(
        &mut self,
        url: &str,
        machine_id: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        self.open_link_outside_from(LinkIn::App, url, machine_id, cx);
    }

    pub(crate) fn open_link_outside_from(
        &mut self,
        from: LinkIn,
        url: &str,
        machine_id: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(address) = normalize_address(url) else {
            return;
        };
        let (machine_id, computer) = match self.browser_tab_outside_address(&address, machine_id) {
            OutsideAddress::Opens(url) => return self.open_address_outside(url, cx),
            OutsideAddress::OnComputer { machine_id, name } => (machine_id, name),
        };
        // A Live page reaches this computer over its connection to the other one, so without that
        // there is nothing to open.
        let live_page = gpui::http_client::Url::parse(&address)
            .is_ok_and(|address| is_visual_page_path(address.path()));
        if live_page {
            self.dispatch_gpui_app_modal_toast(
                "warning",
                "This page is on another computer",
                &format!("Connect {computer} to open it."),
                cx,
            );
            return;
        }
        let asked = self.link_outside_ask.as_ref();
        match asked
            .filter(|ask| ask.address == address)
            .map(|ask| &ask.step)
        {
            Some(Step::Looking) => return,
            Some(Step::Asked { .. }) => return self.open_address_outside(address, cx),
            None => {}
        }
        self.end_outside_ask(cx);
        self.outside_asks += 1;
        let number = self.outside_asks;
        self.link_outside_ask = Some(LinkOutsideAsk {
            number,
            address: address.clone(),
            computer,
            pointer: Point::default(),
            step: Step::Looking,
        });
        cx.spawn(async move |this, cx| {
            let answers = address_from_here(this.clone(), address, machine_id, cx).await;
            let _ = this.update(cx, |this, cx| {
                if this.link_outside_ask_number() != Some(number) {
                    return;
                }
                match answers {
                    Some(url) => this.open_address_outside(url, cx),
                    None => this.ask_before_link_opens(from, number, cx),
                }
            });
        })
        .detach();
    }

    fn open_address_outside(&mut self, url: String, cx: &mut Context<Self>) {
        self.end_link_outside_ask(cx);
        let open = move || crate::app::helpers::gpui_open_external_http_url_confirmed(&url);
        let leaving = Leaving {
            page: None,
            open: Box::new(open),
            close: None,
        };
        self.open_outside(leaving, cx);
    }

    fn link_outside_ask_number(&self) -> Option<u64> {
        self.link_outside_ask.as_ref().map(|ask| ask.number)
    }

    pub(crate) fn end_link_outside_ask(&mut self, cx: &mut Context<Self>) {
        if self.link_outside_ask.take().is_some() {
            cx.notify();
        }
    }

    fn ask_before_link_opens(&mut self, from: LinkIn, number: u64, cx: &mut Context<Self>) {
        self.defer_in_main_window(cx, move |this, window, cx| {
            if this.link_outside_ask_number() != Some(number) {
                return;
            }
            let leaves = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(STAYS).await;
                let _ = this.update(cx, |this, cx| {
                    if this.link_outside_ask_number() == Some(number) {
                        this.end_link_outside_ask(cx);
                    }
                });
            });
            let app = cx.weak_entity();
            let escape = cx.intercept_keystrokes(move |event, _, cx| {
                if event.keystroke.key != "escape" || event.keystroke.modifiers.modified() {
                    return;
                }
                let was_shown = app.update(cx, |app, cx| {
                    let shown = app.link_outside_card_shown();
                    app.end_link_outside_ask(cx);
                    shown
                });
                if was_shown.unwrap_or(false) {
                    cx.stop_propagation();
                }
            });
            let popup = (from == LinkIn::PagePopup)
                .then(|| this.native_app_modal.as_ref())
                .flatten()
                .and_then(|modal| {
                    let view = modal.view.clone();
                    view.downcast::<GpuiVisualPageModalWindow>().ok()
                });
            let Some(ask) = &mut this.link_outside_ask else {
                return;
            };
            ask.pointer = window.mouse_position();
            ask.step = Step::Asked {
                shown: popup.is_none(),
                _leaves: leaves,
                _escape: escape,
            };
            if let Some(popup) = popup {
                let words = ghostex_i18n::tr_args(
                    "This page runs on {computer}. Choose it again to open it anyway.",
                    &[("computer", &ask.computer)],
                );
                popup.update(cx, |popup, cx| popup.show_notice(words, cx));
            }
            cx.notify();
        });
    }

    fn link_outside_card_shown(&self) -> bool {
        self.link_outside_ask
            .as_ref()
            .is_some_and(|ask| matches!(ask.step, Step::Asked { shown: true, .. }))
    }

    pub(crate) fn render_link_outside_notice(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let ask = self.link_outside_ask.as_ref()?;
        let here = gpui::Window::window_handle(window).window_id();
        if !self.link_outside_card_shown()
            || self.main_window_handle.map(|main| main.window_id()) != Some(here)
        {
            return None;
        }
        let room = window.viewport_size();
        let width = px(WIDTH).min(room.width - px(2.0 * MARGIN));
        let at = point(
            (ask.pointer.x - width / 2.0)
                .min(room.width - width - px(MARGIN))
                .max(px(MARGIN)),
            (ask.pointer.y + px(GAP))
                .min(room.height - px(HEIGHT + MARGIN))
                .max(px(MARGIN)),
        );
        let title = ghostex_i18n::tr_args(
            "This page runs on {computer}",
            &[("computer", &ask.computer)],
        );
        let open = modal_action_button(
            &self.gpui_native_modal_palette(),
            "open-link-outside-anyway",
            "Open anyway",
            None,
            ModalButtonTone::Neutral,
            false,
            |app: &mut Self, _, cx| {
                if let Some(ask) = app.link_outside_ask.take() {
                    app.open_address_outside(ask.address, cx);
                }
            },
            cx,
        );
        let words = ghostex_i18n::tr("It might not work in the external browser.").to_string();
        let card = outside_notice_card(title, words, at, width)
            .child(div().pt(px(6.0)).flex().justify_end().child(open))
            .on_mouse_down_out(cx.listener(|app, _: &MouseDownEvent, _, cx| {
                if let Some(LinkOutsideAsk {
                    step: Step::Asked { shown, .. },
                    ..
                }) = &mut app.link_outside_ask
                {
                    *shown = false;
                    cx.notify();
                }
            }));
        Some(deferred(card).with_priority(24).into_any_element())
    }
}
