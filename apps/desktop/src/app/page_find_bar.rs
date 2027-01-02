//! Find in a web page (Cmd+F, Ctrl+F on Windows and Linux): the find bar the Browser pane, a Live
//! page window and the Live page Catch up shows all draw (`page_find_bar`), and the state of one
//! page's find (`PageFind`) for the views that show a single page.
//!
//! The bar is a real row of the view's own layout above the page, never drawn over it: the page
//! is a native view on most setups, and nothing GPUI paints can sit above one. Matching runs in
//! Chromium (`CefSurface::find_text`), which reports the count back through the page's metadata
//! handler (`BrowserPageMetadataEvent::FindResult`); a Live page is searched by a script of its
//! own (`LIVE_PAGE_FIND`).
//!
//! CDXC:SessionChat 2026-12-12 DECISION:
//! User: "please add cmd + f search for live pages and when showing live pages in catch up". A Live page window and the page Catch up shows find in their page with the Browser's own find bar: the same look, Enter and Shift+Enter (or the arrows) for the next and previous match, the match count, and Escape to close it. In Catch up, Cmd+F finds in the page while one shows, instead of in the chat behind it.
//! SEE-ALSO: app/render/browser_workspace_layout.rs (the Browser's bar), app/window/visual_page_modal.rs (the Live page window), app/native_chat/catch_up_page.rs (Catch up), cef/shell/lifecycle.rs (Ctrl+F while a windowed page has the keyboard on Windows and Linux, `FindRequested`).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, Focusable as _, Hsla,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseUpEvent,
    ParentElement as _, Styled as _, Subscription, Task, Window, div, px,
};
use gpui_component::Sizable as _;
use gpui_component::Size as ComponentSize;
use gpui_component::h_flex;
use gpui_component::input::{Input, InputEvent, InputState};

use crate::app::consts::{FIND_BAR_CLOSE_BUTTON_WIDTH, FIND_BAR_HEIGHT, FIND_BAR_NAV_BUTTON_WIDTH};
use crate::app::element::CefSurface;
use crate::app::helpers::browser::*;
use crate::app::helpers::project::colors::*;
use crate::app::helpers::titlebar::urls_and_sessions::*;
use crate::app::model::GpuiBrowserFindState;

/// What a press in the find bar asks of the view that owns it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PageFindCommand {
    Next,
    Previous,
    Close,
}

/// What the bar runs a command with.
pub(crate) type PageFindHandler<V> =
    Rc<dyn Fn(&mut V, PageFindCommand, &mut Window, &mut Context<V>)>;

/// A button of the find bar (↑, ↓ and ✕), the look of the terminal's search buttons.
pub(crate) fn find_bar_button<V: 'static>(
    id: String,
    glyph: &'static str,
    width: f32,
    on_click: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    div()
        .id(id)
        .flex()
        .flex_shrink_0()
        .h_full()
        .w(px(width))
        .items_center()
        .justify_center()
        .border_l_1()
        .border_color(terminal_search_bar_border_color())
        .rounded(px(0.0))
        .text_size(px(12.0))
        .line_height(px(20.0))
        .text_color(terminal_search_bar_button_color())
        .bg(terminal_search_bar_button_background_color())
        .cursor_default()
        .hover(|this| this.bg(terminal_search_bar_button_hover_color()))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_this, _event: &MouseDownEvent, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |this, _event: &MouseUpEvent, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
                on_click(this, window, cx);
            }),
        )
        .child(div().child(glyph))
        .into_any_element()
}

/// The find bar: a row as wide as the page, with the field, the match count and ↑ ↓ ✕ at its
/// right. `row_background` fills the rest of the row (`None` lets the view's own backdrop show).
/// Escape closes it and the arrows move between matches; Enter and Shift+Enter come from the
/// field itself (`InputEvent::PressEnter`).
pub(crate) fn page_find_bar<V: 'static>(
    id: &str,
    input: Option<Entity<InputState>>,
    count_label: String,
    row_background: Option<Hsla>,
    on: PageFindHandler<V>,
    cx: &mut Context<V>,
) -> AnyElement {
    let on_key = on.clone();
    let on_previous = on.clone();
    let on_next = on.clone();
    let on_close = on;
    h_flex()
        .id(format!("{id}-row"))
        .flex_shrink_0()
        .w_full()
        .h(px(FIND_BAR_HEIGHT))
        .items_center()
        .justify_end()
        .pl(px(8.0))
        .when_some(row_background, |this, background| {
            this.bg(background)
                .border_b_1()
                .border_color(terminal_search_bar_divider_color())
        })
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            let command = match event.keystroke.key.as_str() {
                "escape" => PageFindCommand::Close,
                "up" => PageFindCommand::Previous,
                "down" => PageFindCommand::Next,
                _ => return,
            };
            cx.stop_propagation();
            on_key(this, command, window, cx);
        }))
        .child(
            h_flex()
                .id(format!("{id}-bar"))
                .w(px(300.0))
                .max_w_full()
                .h_full()
                .items_center()
                .gap(px(4.0))
                .border_l_1()
                .border_color(terminal_search_bar_border_color())
                .when(row_background.is_none(), |this| {
                    this.border_b_1()
                        .border_color(terminal_search_bar_border_color())
                })
                .bg(terminal_search_bar_background_color())
                .pl(px(9.0))
                .when_some(input, |this, input| {
                    this.child(
                        div().flex_1().min_w_0().overflow_hidden().child(
                            Input::new(&input)
                                .with_size(ComponentSize::XSmall)
                                .appearance(false)
                                .bordered(false)
                                .focus_bordered(false)
                                .w_full()
                                .px(px(0.0))
                                .py(px(0.0))
                                .text_size(px(13.0))
                                .text_color(terminal_search_bar_text_color()),
                        ),
                    )
                })
                .when(!count_label.is_empty(), |this| {
                    this.child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.0))
                            .text_color(terminal_search_bar_count_color())
                            .child(count_label),
                    )
                })
                .child(
                    h_flex()
                        .h_full()
                        .flex_shrink_0()
                        .child(find_bar_button(
                            format!("{id}-prev"),
                            "↑",
                            FIND_BAR_NAV_BUTTON_WIDTH,
                            move |this, window, cx| {
                                on_previous(this, PageFindCommand::Previous, window, cx)
                            },
                            cx,
                        ))
                        .child(find_bar_button(
                            format!("{id}-next"),
                            "↓",
                            FIND_BAR_NAV_BUTTON_WIDTH,
                            move |this, window, cx| {
                                on_next(this, PageFindCommand::Next, window, cx)
                            },
                            cx,
                        ))
                        .child(find_bar_button(
                            format!("{id}-close"),
                            "✕",
                            FIND_BAR_CLOSE_BUTTON_WIDTH,
                            move |this, window, cx| {
                                on_close(this, PageFindCommand::Close, window, cx)
                            },
                            cx,
                        )),
                ),
        )
        .into_any_element()
}

/// Gives the window's own view the native keyboard, which a windowed page's Chromium view holds
/// while the reader is in the page: a GPUI focus alone does not move it (CDXC:FocusRouting
/// 2026-09-17 in app/native_chat/focus.rs).
fn reclaim_window_keyboard(window: &Window) {
    if let Ok(root) = cef_parent_native_view(window) {
        crate::cef::focus_gpui_root_view(root);
    }
}

/// One page's find, for a view that shows a single page (a Live page window, Catch up).
#[derive(Default)]
pub(crate) struct PageFind {
    open: bool,
    /// The field takes the keyboard on the next draw (`sync`), which has the window.
    focus_pending: bool,
    input: Option<Entity<InputState>>,
    _subscription: Option<Subscription>,
    state: GpuiBrowserFindState,
    /// Brings what a Live page found (its query, how many, which one) to the view that owns this.
    found: Option<LivePageFound>,
    /// Waits for what the page found (`ask_live_page`). It ends with the bar, which also closes when
    /// another page comes, so no answer from the page before arrives.
    asking: Cell<Option<Task<()>>>,
}

type LivePageFound = Rc<dyn Fn(String, i32, i32, &mut App)>;

/// Finds in a Live page (`window.__gxFind`).
///
/// CDXC:LivePages 2026-12-29 WHY: Chromium's own find, which the Browser keeps, never scrolled to a match in Ghostex (CEF 158, seen on Linux), so on a long page only the places already on screen could be reached, and it leaves out what a page's tab hides. A Live page is searched as on the phone instead.
const LIVE_PAGE_FIND: &str = include_str!("live_page_find.js");

fn look_in_live_page(query: &str) -> String {
    let query = serde_json::Value::from(query);
    format!("{LIVE_PAGE_FIND}\nwindow.__gxFind?.look({query});")
}

fn is_live_page(surface: &Entity<CefSurface>, cx: &App) -> bool {
    let url = surface.read(cx).page_url();
    crate::app::window::visual_page_modal::page_id(&url).is_some()
}

/// Takes the marks off the page.
fn stop_finding(surface: &Entity<CefSurface>, cx: &mut App) {
    let live = is_live_page(surface, cx);
    surface.update(cx, |surface, _| {
        if live {
            surface.execute_app_owned_script("window.__gxFind?.close();");
        } else {
            surface.stop_finding(true);
        }
    });
}

impl PageFind {
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    /// Cmd+F: shows the bar, or gives its field the keyboard again with its query selected.
    pub(crate) fn open(&mut self) {
        self.open = true;
        self.focus_pending = true;
    }

    /// Hides the bar and clears the page's highlights.
    pub(crate) fn close(&mut self, surface: Option<&Entity<CefSurface>>, cx: &mut App) {
        if !self.open {
            return;
        }
        if let Some(surface) = surface {
            stop_finding(surface, cx);
        }
        *self = Self::default();
    }

    /// Closes the bar and hands the keyboard back to the page.
    pub(crate) fn close_to_page(
        &mut self,
        surface: Option<&Entity<CefSurface>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.close(surface, cx);
        if let Some(surface) = surface {
            let focus = surface.read(cx).focus_handle.clone();
            surface.update(cx, |surface, _| surface.focus());
            focus.focus(window, cx);
        }
    }

    /// Whether the bar's field has the keyboard.
    pub(crate) fn input_focused(&self, window: &Window, cx: &App) -> bool {
        self.input
            .as_ref()
            .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window))
    }

    /// The next or previous match of the query. Answers whether there was a query to find.
    pub(crate) fn navigate(
        &self,
        forward: bool,
        surface: Option<&Entity<CefSurface>>,
        cx: &mut App,
    ) -> bool {
        let query = self.state.query.trim().to_string();
        if !self.open || query.is_empty() {
            return false;
        }
        let Some(surface) = surface else {
            return false;
        };
        if is_live_page(surface, cx) {
            let step = if forward { 1 } else { -1 };
            // A page that loaded anew since is searched from the start.
            let script = format!(
                "if (window.__gxFind) window.__gxFind.step({step});\nelse {{ {} }}",
                look_in_live_page(&self.state.query)
            );
            self.ask_live_page(surface, script, cx);
        } else {
            surface.update(cx, |surface, _| surface.find_text(&query, forward, true));
        }
        true
    }

    /// What Chromium counted for the query (`BrowserPageMetadataEvent::FindResult`). Answers
    /// whether the bar shows it.
    pub(crate) fn take_result(
        &mut self,
        match_count: i32,
        active_match_ordinal: i32,
        final_update: bool,
    ) -> bool {
        if !self.open || self.state.query.trim().is_empty() {
            return false;
        }
        if self.state.match_count == match_count
            && self.state.active_match_ordinal == active_match_ordinal
            && self.state.final_update == final_update
        {
            return false;
        }
        self.state.match_count = match_count.max(0);
        self.state.active_match_ordinal = active_match_ordinal.max(0);
        self.state.final_update = final_update;
        true
    }

    fn query_changed(&mut self, query: String, surface: Option<&Entity<CefSurface>>, cx: &mut App) {
        self.state.query = query.clone();
        self.state.match_count = 0;
        self.state.active_match_ordinal = 0;
        self.state.final_update = false;
        let Some(surface) = surface else {
            return;
        };
        if query.trim().is_empty() {
            stop_finding(surface, cx);
        } else if is_live_page(surface, cx) {
            self.ask_live_page(surface, look_in_live_page(&query), cx);
        } else {
            surface.update(cx, |surface, _| surface.find_text(&query, true, false));
        }
    }

    /// Runs `script` in a Live page and shows what it found then, unless the reader looks for
    /// something else by the time it answers. Stays on for the count: the page can change while
    /// the bar is open. The next `script` takes over from it (`changed` in live_page_find.js).
    fn ask_live_page(&self, surface: &Entity<CefSurface>, script: String, cx: &mut App) {
        let Some(found) = self.found.clone() else {
            return;
        };
        let script = format!("{script}\nwindow.__gxFind?.found() ?? ''");
        // At once, so a bar that closes next still takes the marks off after it.
        let mut asked = surface.read(cx).evaluate_page_script(&script);
        let surface = surface.downgrade();
        let asking = cx.spawn(async move |cx| {
            while let Some(mut pending) = asked {
                let answer = (&mut pending.settled).await.ok().flatten();
                drop(pending);
                let Some(answer) = answer else {
                    return;
                };
                let Ok((query, count, at)) = serde_json::from_str(&answer) else {
                    return;
                };
                cx.update(|cx| found(query, count, at, cx));
                // A page with a `__gxFind` of its own could answer without end.
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let known = serde_json::Value::from(answer);
                let script = format!("window.__gxFind?.changed({known}) ?? ''");
                asked = surface
                    .read_with(cx, |surface, _| surface.evaluate_page_script(&script))
                    .ok()
                    .flatten();
            }
        });
        self.asking.set(Some(asking));
    }

    /// What a Live page found for `query`. Answers whether the bar shows it.
    fn take_found(&mut self, query: &str, count: i32, at: i32) -> bool {
        self.state.query == query && self.take_result(count, at, true)
    }

    /// Makes the field the first time the open bar is drawn and gives it the keyboard when asked.
    /// `find_of` and `surface_of` reach this find and its page from the owning view; `enter_moves`
    /// is false where the owner already reads Enter from its own keys (the chat's, which turn
    /// Enter in any of its fields into one of its commands first).
    pub(crate) fn sync<V: 'static>(
        &mut self,
        find_of: fn(&mut V) -> &mut PageFind,
        surface_of: fn(&V) -> Option<Entity<CefSurface>>,
        enter_moves: bool,
        window: &mut Window,
        cx: &mut Context<V>,
    ) {
        if !self.open {
            return;
        }
        if self.found.is_none() {
            let view = cx.weak_entity();
            self.found = Some(Rc::new(move |query, count, at, cx| {
                let _ = view.update(cx, |view, cx| {
                    if find_of(view).take_found(&query, count, at) {
                        cx.notify();
                    }
                });
            }));
        }
        if self.input.is_none() {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Find in page")
                    .default_value(&self.state.query)
            });
            self._subscription = Some(cx.subscribe_in(
                &input,
                window,
                move |this: &mut V, input, event: &InputEvent, window, cx| {
                    let surface = surface_of(this);
                    match event {
                        InputEvent::Change => {
                            let query = input.read(cx).value().to_string();
                            find_of(this).query_changed(query, surface.as_ref(), cx);
                            cx.notify();
                        }
                        InputEvent::PressEnter { shift, .. } if enter_moves => {
                            find_of(this).navigate(!*shift, surface.as_ref(), cx);
                        }
                        InputEvent::Focus => reclaim_window_keyboard(window),
                        _ => {}
                    }
                },
            ));
            self.input = Some(input);
        }
        if std::mem::take(&mut self.focus_pending)
            && let Some(input) = self.input.clone()
        {
            reclaim_window_keyboard(window);
            let end = input.read(cx).value().len();
            input.update(cx, |input, cx| {
                input.focus(window, cx);
                input.set_selected_range(0..end, cx);
            });
        }
    }

    /// The bar, while it is open.
    pub(crate) fn render<V: 'static>(
        &self,
        id: &str,
        row_background: Option<Hsla>,
        on: PageFindHandler<V>,
        cx: &mut Context<V>,
    ) -> Option<AnyElement> {
        if !self.open {
            return None;
        }
        Some(page_find_bar(
            id,
            self.input.clone(),
            browser_find_count_label(&self.state),
            row_background,
            on,
            cx,
        ))
    }
}
