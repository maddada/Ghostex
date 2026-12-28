//! Opening a page that runs on another computer in this computer's browser: the notice right under
//! the button that says it might not work there.
//!
//! CDXC:Browser 2026-12-28 DECISION:
//! User, of the button that refused such a page with a message far away from it: "pls make it still open but it should require clicking twice, first click it shows notice below this saying that the page might not work cuz it's from the remote machine 2nd click on the button it opens fine". So the second click always opens it. Supersedes the refusal "This page runs on <computer>, which only Ghostex's Browser reaches".
//!
//! CDXC:Browser 2026-12-28 DECISION:
//! User, of the notice's words "It might not work in your browser": "It might not work in the external browser". The menus say "Open in External Browser" too.
//!
//! CDXC:Browser 2026-12-28 WHY:
//! The notice never takes the keyboard. Taking it would close an address that is being typed in Flow, and the button would move away from under the pointer before the second click.
//!
//! CDXC:Browser 2026-12-28 WHY:
//! Not from the user's words: a page that answers at that computer's own private-network address opens there with the first click, without the notice, because it works there.
//! SEE-ALSO: helpers/remote/outside_address.rs (where such a page answers).

use std::time::Duration;

use gpui::{
    AnyElement, Bounds, Context, FontWeight, InteractiveElement as _, IntoElement as _,
    MouseDownEvent, ParentElement as _, Pixels, Point, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, Window, deferred, div, point, prelude::FluentBuilder as _, px,
    size,
};

use crate::GhostexGpuiApp;
use crate::app::element::CefSurface;
use crate::app::helpers::chrome_palette::*;
use crate::app::helpers::remote::outside_address::answering_address;
use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::model::{BrowserTab, BrowserTabId};
use crate::app::open_outside::{Closed, Leaving};

/// Long enough to read it twice.
pub(crate) const STAYS: Duration = Duration::from_secs(12);
pub(crate) const WIDTH: f32 = 284.0;
pub(crate) const GAP: f32 = 6.0;
pub(crate) const MARGIN: f32 = 8.0;

/// What the page was asked for with.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutsideFrom {
    Button,
    Menu,
}

/// Where a page's address leads outside Ghostex.
pub(crate) enum OutsideAddress {
    Opens(String),
    /// It is another computer's own address.
    OnComputer {
        machine_id: String,
        name: String,
    },
}

/// A tab with its project. Two projects can have a tab of the same id.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct OutsidePage {
    pub(crate) project: Option<String>,
    pub(crate) tab: BrowserTabId,
}

enum Step {
    /// Whether it answers at the computer's own address.
    Looking,
    Shown {
        _leaves: Task<()>,
        _escape: Subscription,
    },
    /// Put away by this press, which may open the menu to choose it from again.
    Pressed(Point<Pixels>),
    InMenu,
}

pub(crate) struct OutsideAsk {
    number: u64,
    page: OutsidePage,
    address: String,
    computer: String,
    from: OutsideFrom,
    /// Where the pointer was, for a page with no button on screen.
    pointer: Point<Pixels>,
    step: Step,
}

impl GhostexGpuiApp {
    /// Opens `tab` in the default browser, then `close`s it. One that runs on another computer is
    /// asked for twice.
    pub(crate) fn open_browser_page_externally(
        &mut self,
        tab: &BrowserTab,
        project: Option<String>,
        from: OutsideFrom,
        surface: Option<&gpui::Entity<CefSurface>>,
        cx: &mut Context<Self>,
        close: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) -> Closed + 'static,
    ) {
        let page = OutsidePage {
            project,
            tab: tab.id,
        };
        let address = tab.url.clone();
        let (machine_id, computer) =
            match self.browser_tab_outside_address(&address, tab.remote_machine_id.as_deref()) {
                OutsideAddress::Opens(url) => {
                    self.end_outside_ask(cx);
                    self.open_outside(Leaving::web(url, surface, close), cx);
                    return;
                }
                OutsideAddress::OnComputer { machine_id, name } => (machine_id, name),
            };
        let asked = self
            .outside_ask
            .as_ref()
            .filter(|ask| ask.page == page && ask.address == address);
        match asked.map(|ask| &ask.step) {
            Some(Step::Looking) => return,
            Some(Step::Shown { .. }) => {
                self.end_outside_ask(cx);
                self.open_outside(Leaving::web(address, surface, close), cx);
                return;
            }
            Some(Step::InMenu) if from == OutsideFrom::Menu => {
                self.end_outside_ask(cx);
                self.open_outside(Leaving::web(address, surface, close), cx);
                return;
            }
            _ => {}
        }
        self.end_link_outside_ask(cx);
        self.outside_asks += 1;
        let number = self.outside_asks;
        self.outside_ask = Some(OutsideAsk {
            number,
            page,
            address: address.clone(),
            computer,
            from,
            pointer: Point::default(),
            step: Step::Looking,
        });
        let surface = surface.map(gpui::Entity::downgrade);
        cx.spawn(async move |this, cx| {
            let look = async move { answering_address(&address, &machine_id) };
            let answers = cx.background_executor().spawn(look).await;
            let _ = this.update(cx, |this, cx| {
                if this.outside_ask_number() != Some(number) {
                    return;
                }
                let Some(url) = answers else {
                    this.show_outside_notice(number, cx);
                    return;
                };
                this.end_outside_ask(cx);
                let surface = surface.and_then(|surface| surface.upgrade());
                this.open_outside(Leaving::web(url, surface.as_ref(), close), cx);
            });
        })
        .detach();
    }

    fn outside_page_is_open(&self, page: &OutsidePage) -> bool {
        if self.islands_on() {
            return self.island_shows_outside_page(page);
        }
        self.browser_tabs_project_id == page.project && self.browser_tabs.tab(page.tab).is_some()
    }

    fn outside_ask_number(&self) -> Option<u64> {
        self.outside_ask.as_ref().map(|ask| ask.number)
    }

    fn show_outside_notice(&mut self, number: u64, cx: &mut Context<Self>) {
        self.defer_in_main_window(cx, move |this, window, cx| {
            let ask = this.outside_ask.as_ref().filter(|ask| ask.number == number);
            let Some(ask) = ask else {
                return;
            };
            if !this.outside_page_is_open(&ask.page) {
                this.end_outside_ask(cx);
                return;
            }
            let leaves = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(STAYS).await;
                let _ = this.update(cx, |this, cx| {
                    if this.outside_ask_number() == Some(number) {
                        this.end_outside_ask(cx);
                    }
                });
            });
            let app = cx.weak_entity();
            let escape = cx.intercept_keystrokes(move |event, _, cx| {
                if event.keystroke.key != "escape" || event.keystroke.modifiers.modified() {
                    return;
                }
                let closed = app.update(cx, |app, cx| app.close_outside_notice(cx));
                if closed.unwrap_or(false) {
                    cx.stop_propagation();
                }
            });
            if let Some(ask) = &mut this.outside_ask {
                ask.pointer = window.mouse_position();
                ask.step = Step::Shown {
                    _leaves: leaves,
                    _escape: escape,
                };
                cx.notify();
            }
        });
    }

    /// The next click is a first one again. `false` when no notice was up.
    pub(crate) fn close_outside_notice(&mut self, cx: &mut Context<Self>) -> bool {
        let ask = self.outside_ask.as_ref();
        let shown = ask.is_some_and(|ask| matches!(ask.step, Step::Shown { .. }));
        if shown {
            self.end_outside_ask(cx);
        }
        shown
    }

    pub(crate) fn end_outside_ask(&mut self, cx: &mut Context<Self>) {
        if self.outside_ask.take().is_some() {
            cx.notify();
        }
    }

    /// A page's menu opens with a press at `press`. The row in it is the second click when that
    /// press is the one that put its notice away.
    pub(crate) fn outside_notice_meets_menu(&mut self, press: Option<Point<Pixels>>) {
        let Some(ask) = &mut self.outside_ask else {
            return;
        };
        match ask.step {
            Step::Pressed(at) if Some(at) == press => ask.step = Step::InMenu,
            Step::Pressed(_) | Step::InMenu => self.outside_ask = None,
            Step::Looking | Step::Shown { .. } => {}
        }
    }

    /// The button the notice hangs from, when it is in `window`. `None` when that is another one's.
    fn outside_notice_anchor(
        &self,
        ask: &OutsideAsk,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let here = gpui::Window::window_handle(window).window_id();
        let main = self.main_window_handle.map(|main| main.window_id()) == Some(here);
        // A button that is not drawn has no notice. A menu's row is gone when its notice comes.
        let at_pointer = (ask.from == OutsideFrom::Menu)
            .then(|| Bounds::new(ask.pointer, size(px(1.0), px(1.0))));
        if self.islands_on() {
            let button = self.island_outside_button(&ask.page, ask.from, cx);
            return button.or(at_pointer).filter(|_| main);
        }
        if ask.from == OutsideFrom::Menu {
            return at_pointer.filter(|_| main);
        }
        let buttons = self.browser_outside_buttons.borrow();
        let button = buttons
            .iter()
            .find(|(pane, _)| {
                self.browser_tabs.active_tab_id_for_pane(**pane) == Some(ask.page.tab)
            })
            .map(|(_, button)| *button);
        button.and_then(|(drawn_in, at)| (drawn_in == here).then_some(at))
    }

    pub(crate) fn render_outside_notice(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let Some(ask) = self.outside_ask.as_ref() else {
            return self.render_link_outside_notice(window, cx);
        };
        if !matches!(ask.step, Step::Shown { .. }) {
            return None;
        }
        let button = self.outside_notice_anchor(ask, window, cx)?;
        let room = window.viewport_size().width;
        let width = px(WIDTH).min(room - px(2.0 * MARGIN));
        let left = (button.center().x - width / 2.0)
            .min(room - width - px(MARGIN))
            .max(px(MARGIN));
        let at = point(left, button.bottom() + px(GAP));
        let from = ask.from;
        let title = ghostex_i18n::tr_args(
            "This page runs on {computer}",
            &[("computer", &ask.computer)],
        );
        let again = match from {
            OutsideFrom::Button => ghostex_i18n::tr(
                "It might not work in the external browser. Click again to open it anyway.",
            ),
            OutsideFrom::Menu => ghostex_i18n::tr(
                "It might not work in the external browser. Choose it again to open it anyway.",
            ),
        };
        let card = outside_notice_card(title, again.to_string(), at, width).on_mouse_down_out(
            cx.listener(move |app, event: &MouseDownEvent, _, cx| {
                // The second click.
                if from == OutsideFrom::Button && button.contains(&event.position) {
                    return;
                }
                if from == OutsideFrom::Button {
                    app.end_outside_ask(cx);
                } else if let Some(ask) = &mut app.outside_ask {
                    ask.step = Step::Pressed(event.position);
                    cx.notify();
                }
            }),
        );
        Some(deferred(card).with_priority(24).into_any_element())
    }
}

/// The notice itself, with its corner at `at`.
pub(crate) fn outside_notice_card(
    title: String,
    words: String,
    at: Point<Pixels>,
    width: Pixels,
) -> gpui::Stateful<gpui::Div> {
    let fill = titlebar_popup_menu_background();
    let radius = px(POPUP_MENU_RADIUS);
    let backdrop = crate::app::helpers::floating_glass_backdrop(
        gpui::Corners::all(radius),
        fill,
        chrome_uses_light_appearance(),
    );
    div()
        .id("open-outside-notice")
        .role(gpui::Role::Alert)
        .aria_label(title.clone())
        .absolute()
        .left(at.x)
        .top(at.y)
        .w(width)
        .occlude()
        .cursor_default()
        // The chat follows a press anywhere in the window for its text selection.
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_up(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .rounded(radius)
        .border_1()
        .border_color(titlebar_popup_menu_border_color())
        .shadow_lg()
        .when(backdrop.is_none(), |card| card.bg(fill))
        .children(backdrop)
        .child(crate::app::element::page_cover())
        .px(px(12.0))
        .py(px(10.0))
        .flex()
        .flex_col()
        .gap(px(3.0))
        .child(
            div()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(titlebar_active_text_color())
                .child(title),
        )
        .child(
            div()
                .text_size(px(12.5))
                .line_height(px(17.0))
                .text_color(titlebar_text_color())
                .child(words),
        )
}
