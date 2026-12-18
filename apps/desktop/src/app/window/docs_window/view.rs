//! The Docs window: Settings' frame and rail (section icons, the section's pages), one box over
//! the page that searches the docs and asks Ghostex AI, and the docs page itself from
//! ghostex.dev (CDXC:GhostexDocs 2026-12-18 in server/src/docs_site/mod.rs).

use super::super::native_modal_kit::*;
use super::super::settings_modal::fields::{icon, settings_icon};
use super::super::settings_modal::palette::SettingsPalette;
use super::super::settings_modal::rail::{rail_columns, rail_group, rail_heading, rail_page};
use super::super::settings_modal::shell::{BODY_PADDING, settings_layout, settings_surface};
use super::model::{DocsGroup, DocsHit, group_look, groups_from, hits_from};
use crate::app::element::CefSurface;
use crate::app::window::visual_page_modal::frame;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div,
    px,
};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{Sizable as _, Size as ComponentSize, h_flex, v_flex};
use serde_json::json;
use std::rc::Rc;
use std::time::Duration;

const ENDPOINT: &str = "/api/docs";
const SEARCH_DELAY: Duration = Duration::from_millis(120);
const PAGE_RADIUS: f32 = 10.0;

/// What the window asks the app to do.
pub(crate) enum DocsWindowCommand {
    Close,
    /// Send this question to Ghostex AI and show its chat in a popup.
    Ask(String),
    /// A link to another site, for the default browser.
    OpenExternal(String),
}

pub(crate) type DocsWindowHost = Rc<dyn Fn(DocsWindowCommand, &mut App)>;

pub(crate) struct DocsWindowConfig {
    pub(crate) palette: ModalPalette,
    pub(crate) route: String,
    pub(crate) section: Option<String>,
}

pub(crate) struct GpuiDocsWindow {
    pub(super) palette: SettingsPalette,
    pub(super) host: DocsWindowHost,
    groups: Vec<DocsGroup>,
    /// Why the section list could not be read (offline before the docs were ever loaded).
    load_error: Option<String>,
    /// The section whose pages the list shows.
    group: Option<String>,
    /// The page on screen.
    pub(super) route: String,
    pub(super) section: Option<String>,
    search_input: Entity<InputState>,
    query: String,
    hits: Vec<DocsHit>,
    /// The result row the arrow keys picked: 0 is Ask, then each hit.
    picked: usize,
    search: Option<Task<()>>,
    pub(super) surface: Option<Entity<CefSurface>>,
    pub(super) page_error: Option<String>,
    pub(super) _page_bridge: Option<Task<()>>,
    focus_handle: FocusHandle,
    icon_scroll: ScrollHandle,
    list_scroll: ScrollHandle,
    hits_scroll: ScrollHandle,
    frame_save: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl GpuiDocsWindow {
    pub(crate) fn new(
        config: DocsWindowConfig,
        host: DocsWindowHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search the docs, or ask Ghostex AI")
        });
        let input_events = cx.subscribe_in(
            &search_input,
            window,
            |this: &mut Self, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let query = input.read(cx).value().to_string();
                    this.set_query(query, window, cx);
                }
                InputEvent::PressEnter { .. } => this.run_picked(window, cx),
                _ => {}
            },
        );
        search_input.update(cx, |input, cx| input.focus(window, cx));
        let mut this = Self {
            palette: SettingsPalette::resolve(&config.palette),
            host,
            groups: Vec::new(),
            load_error: None,
            group: None,
            route: config.route,
            section: config.section,
            search_input,
            query: String::new(),
            hits: Vec::new(),
            picked: 0,
            search: None,
            surface: None,
            page_error: None,
            _page_bridge: None,
            focus_handle: cx.focus_handle(),
            icon_scroll: ScrollHandle::new(),
            list_scroll: ScrollHandle::new(),
            hits_scroll: ScrollHandle::new(),
            frame_save: None,
            _subscriptions: vec![input_events],
        };
        // Closes only on its X or Escape and opens where it was left, like Settings.
        this._subscriptions
            .extend(super::super::popup_dismissal::keep_open_across_app_switch(
                window,
                cx,
                |_, _, _| {},
            ));
        this._subscriptions.push(cx.observe_window_bounds(
            window,
            |this: &mut Self, window, cx| {
                if let Some(save) =
                    frame::keep_moved_frame(&frame::DOCS_WINDOW, window, cx, |_| true)
                {
                    this.frame_save = Some(save);
                }
            },
        ));
        cx.on_release(|this: &mut Self, _cx| {
            if this.frame_save.take().is_some() {
                frame::DOCS_WINDOW.save();
            }
        })
        .detach();
        this.load_index(false, cx);
        this.show_page(window, cx);
        this
    }

    /// Reads the section list (`fresh` downloads the docs again: Try again).
    fn load_index(&mut self, fresh: bool, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let answer = crate::app::gx_store::gx_rpc(
                None,
                ENDPOINT,
                json!({ "op": "index", "fresh": fresh }),
            )
            .await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(index) => {
                        this.groups = groups_from(&index);
                        this.load_error = None;
                        this.group = this.group_of(&this.route.clone());
                    }
                    Err(error) => this.load_error = Some(error.message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn group_of(&self, route: &str) -> Option<String> {
        self.groups
            .iter()
            .find(|group| group.pages.iter().any(|page| page.route == route))
            .or(self.groups.first())
            .map(|group| group.id.clone())
    }

    /// Shows `route` at `section`: `ghostex docs open`, a page row, a search result.
    pub(crate) fn go_to(
        &mut self,
        route: String,
        section: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.group = self.group_of(&route).or(self.group.take());
        self.route = route;
        self.section = section;
        self.clear_query(window, cx);
        self.show_page(window, cx);
        cx.notify();
    }

    /// The page moved by a link in it: the list follows, the page stays as it is.
    pub(super) fn page_moved(&mut self, route: String, section: String, cx: &mut Context<Self>) {
        if self.route == route && self.section.as_deref().unwrap_or("") == section {
            return;
        }
        if self.route != route {
            self.group = self.group_of(&route).or(self.group.take());
        }
        self.route = route;
        self.section = (!section.is_empty()).then_some(section);
        cx.notify();
    }

    fn clear_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.query.is_empty() {
            return;
        }
        self.search_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.set_query(String::new(), window, cx);
    }

    fn set_query(&mut self, query: String, _window: &mut Window, cx: &mut Context<Self>) {
        let showing_before = !self.query.trim().is_empty();
        self.query = query;
        self.picked = 0;
        let words = self.query.trim().to_string();
        if words.is_empty() {
            self.hits.clear();
            self.search = None;
        } else {
            self.search = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SEARCH_DELAY).await;
                let answer = crate::app::gx_store::gx_rpc(
                    None,
                    ENDPOINT,
                    json!({ "op": "search", "query": words, "limit": 12 }),
                )
                .await;
                let _ = this.update(cx, |this, cx| {
                    if this.query.trim() != words {
                        return;
                    }
                    this.hits = answer.map(|found| hits_from(&found)).unwrap_or_default();
                    this.picked = this.picked.min(this.hits.len());
                    cx.notify();
                });
            }));
        }
        // The page is a view of its own over the window, so it steps aside for the results.
        let showing = !self.query.trim().is_empty();
        if showing != showing_before {
            if let Some(surface) = &self.surface {
                surface.update(cx, |surface, _| surface.set_visible(!showing));
            }
        }
        cx.notify();
    }

    /// Enter in the box: the picked row, Ask when none is picked.
    fn run_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let words = self.query.trim().to_string();
        if words.is_empty() {
            return;
        }
        match self
            .picked
            .checked_sub(1)
            .and_then(|index| self.hits.get(index))
        {
            Some(hit) => {
                let (route, section) = (hit.route.clone(), hit.section.clone());
                self.go_to(route, (!section.is_empty()).then_some(section), window, cx);
            }
            None => self.ask(words, window, cx),
        }
    }

    fn ask(&mut self, question: String, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_query(window, cx);
        (self.host)(DocsWindowCommand::Ask(question), cx);
    }

    pub(super) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.remove_window();
        (self.host)(DocsWindowCommand::Close, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        match key {
            "escape" => {
                cx.stop_propagation();
                if self.query.is_empty() {
                    self.close(window, cx);
                } else {
                    self.clear_query(window, cx);
                }
            }
            "down" | "up" if !self.query.trim().is_empty() => {
                cx.stop_propagation();
                let last = self.hits.len();
                self.picked = if key == "down" {
                    (self.picked + 1).min(last)
                } else {
                    self.picked.saturating_sub(1)
                };
                cx.notify();
            }
            _ => {}
        }
    }

    fn render_rail(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.palette;
        let icon_buttons: Vec<AnyElement> = self
            .groups
            .iter()
            .map(|group| {
                let (label, glyph) = group_look(&group.id, &group.title);
                let id = group.id.clone();
                let first = group.pages.first().map(|page| page.route.clone());
                rail_group(
                    p,
                    &format!("docs-{}", group.id),
                    label,
                    label,
                    glyph,
                    self.group.as_deref() == Some(group.id.as_str()),
                    None,
                    bind_press(cx, move |this: &mut Self, window, cx| {
                        this.group = Some(id.clone());
                        if let Some(route) = first.clone() {
                            this.go_to(route, None, window, cx);
                        }
                    }),
                )
            })
            .collect();
        let mut rows: Vec<AnyElement> = Vec::new();
        if let Some(group) = self
            .groups
            .iter()
            .find(|group| Some(group.id.as_str()) == self.group.as_deref())
        {
            let (label, _) = group_look(&group.id, &group.title);
            rows.push(rail_heading(p, label));
            for page in &group.pages {
                let active = page.route == self.route;
                let route = page.route.clone();
                rows.push(
                    rail_page(
                        p,
                        &format!("docs-page-{}", page.route.replace('/', "-")),
                        &page.title,
                        "modals/settings/file-text.svg",
                        active,
                        false,
                        bind_press(cx, move |this: &mut Self, window, cx| {
                            this.go_to(route.clone(), None, window, cx)
                        }),
                    )
                    .into_any_element(),
                );
                if active {
                    for (anchor, heading) in &page.sections {
                        rows.push(self.render_section_row(&page.route, anchor, heading, cx));
                    }
                }
            }
        }
        rail_columns(
            p,
            icon_buttons,
            rows,
            true,
            &self.icon_scroll,
            &self.list_scroll,
        )
    }

    fn render_section_row(
        &self,
        route: &str,
        anchor: &str,
        heading: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = &self.palette;
        let here = self.section.as_deref() == Some(anchor);
        let (route, anchor_owned) = (route.to_string(), anchor.to_string());
        div()
            .id(SharedString::from(format!("docs-section-{anchor}")))
            .role(gpui::Role::Button)
            .aria_label(heading.to_string())
            .w_full()
            .min_w_0()
            .pl(px(29.0))
            .pr(px(6.0))
            .py(px(4.0))
            .rounded(px(MODAL_RADIUS_CONTROL))
            .cursor_pointer()
            .text_size(px(UI_TEXT_SMALL))
            .line_height(px(16.0))
            .text_color(hsla(if here { p.foreground } else { p.muted }))
            .hover(|this| {
                this.text_color(hsla(p.foreground))
                    .bg(hsla(ui_hover_wash(p.foreground)))
            })
            .on_press(cx, move |this: &mut Self, window, cx| {
                this.go_to(route.clone(), Some(anchor_owned.clone()), window, cx)
            })
            .child(heading.to_string())
            .into_any_element()
    }

    fn render_search(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.palette;
        let focused = self
            .search_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        let has_query = !self.query.is_empty();
        h_flex()
            .relative()
            .w_full()
            .flex_shrink_0()
            .h(px(32.0))
            .mb(px(12.0))
            .pl(px(12.0))
            .pr(px(36.0))
            .items_center()
            .rounded(px(MODAL_RADIUS_CONTROL))
            .border_1()
            .border_color(hsla(if focused { p.muted } else { p.hairline }))
            .bg(hsla(p.raised))
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.search_input)
                        .with_size(ComponentSize::Small)
                        .appearance(false)
                        .bordered(false)
                        .focus_bordered(false)
                        .w_full()
                        .px(px(0.0))
                        .py(px(0.0))
                        .text_size(px(14.0))
                        .text_color(hsla(p.foreground)),
                ),
            )
            .child(if has_query {
                div()
                    .id("docs-search-clear")
                    .role(gpui::Role::Button)
                    .aria_label("Clear search")
                    .absolute()
                    .right(px(8.0))
                    .top(px(3.0))
                    .size(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_press(cx, |this: &mut Self, window, cx| {
                        this.clear_query(window, cx);
                        this.search_input
                            .update(cx, |input, cx| input.focus(window, cx));
                    })
                    .child(settings_icon(icon::X, 16.0, p.muted))
                    .into_any_element()
            } else {
                div()
                    .absolute()
                    .right(px(12.0))
                    .top(px(7.0))
                    .child(settings_icon(icon::SEARCH, 16.0, p.muted))
                    .into_any_element()
            })
            .into_any_element()
    }

    /// The rows under the box while it holds words: Ask Ghostex AI first, then the docs' parts
    /// that match, best first.
    fn render_results(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.palette;
        let words = self.query.trim().to_string();
        let row = |id: SharedString, picked: bool| {
            v_flex()
                .id(id)
                .role(gpui::Role::Button)
                .w_full()
                .px(px(12.0))
                .py(px(9.0))
                .gap(px(2.0))
                .rounded(px(MODAL_RADIUS_CONTROL))
                .cursor_pointer()
                .when(picked, |this| this.bg(hsla(p.raised_hover)))
                .hover(|this| this.bg(hsla(ui_hover_wash(p.foreground))))
        };
        let ask_words = words.clone();
        let mut rows: Vec<AnyElement> = vec![
            row("docs-ask".into(), self.picked == 0)
                .aria_label(format!("Ask Ghostex AI: {words}"))
                .on_press(cx, move |this: &mut Self, window, cx| {
                    this.ask(ask_words.clone(), window, cx)
                })
                .child(
                    h_flex()
                        .gap(px(8.0))
                        .items_center()
                        .child(modal_icon("titlebar/sparkles.svg", 16.0, p.foreground))
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .child(format!("Ask Ghostex AI: “{words}”")),
                        ),
                )
                .child(
                    div()
                        .pl(px(24.0))
                        .text_size(px(UI_TEXT_SMALL))
                        .text_color(hsla(p.muted))
                        .child("Press Enter. It answers in its chat and can take you to the right part of the docs."),
                )
                .into_any_element(),
        ];
        for (index, hit) in self.hits.iter().enumerate() {
            let title = if hit.heading.is_empty() {
                hit.page_title.clone()
            } else {
                format!("{} › {}", hit.page_title, hit.heading)
            };
            let (route, section) = (hit.route.clone(), hit.section.clone());
            rows.push(
                row(
                    SharedString::from(format!("docs-hit-{index}")),
                    self.picked == index + 1,
                )
                .aria_label(title.clone())
                .on_press(cx, move |this: &mut Self, window, cx| {
                    this.go_to(
                        route.clone(),
                        (!section.is_empty()).then(|| section.clone()),
                        window,
                        cx,
                    )
                })
                .child(
                    h_flex()
                        .gap(px(8.0))
                        .items_baseline()
                        .child(div().min_w_0().font_weight(FontWeight::MEDIUM).child(title))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(UI_TEXT_SMALL))
                                .text_color(hsla(p.muted))
                                .child(hit.group.clone()),
                        ),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .text_color(hsla(p.foreground_alpha(0.72)))
                        .child(hit.snippet.clone()),
                )
                .into_any_element(),
            );
        }
        if self.hits.is_empty() && self.search.is_some() {
            rows.push(
                div()
                    .px(px(12.0))
                    .py(px(9.0))
                    .text_color(hsla(p.muted))
                    .child("No part of the docs matches these words. Ask Ghostex AI instead.")
                    .into_any_element(),
            );
        }
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                div()
                    .id("docs-results")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.hits_scroll)
                    .child(v_flex().w_full().gap(px(2.0)).children(rows)),
            )
            .child(app_vertical_scrollbar(&self.hits_scroll))
            .into_any_element()
    }

    fn render_notice(&self, title: &str, text: String, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.palette;
        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .child(title.to_string()),
            )
            .child(
                div()
                    .max_w(px(420.0))
                    .text_center()
                    .text_color(hsla(p.muted))
                    .child(text),
            )
            .child(
                div()
                    .id("docs-try-again")
                    .role(gpui::Role::Button)
                    .mt(px(4.0))
                    .px(px(12.0))
                    .py(px(5.0))
                    .rounded(px(MODAL_RADIUS_CONTROL))
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .cursor_pointer()
                    .hover(|this| this.bg(hsla(ui_hover_wash(p.foreground))))
                    .on_press(cx, |this: &mut Self, window, cx| {
                        this.load_index(true, cx);
                        this.page_error = None;
                        this.surface = None;
                        this.show_page(window, cx);
                        cx.notify();
                    })
                    .child("Try again"),
            )
            .into_any_element()
    }
}

impl Focusable for GpuiDocsWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for GpuiDocsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette.clone();
        let rail = self.render_rail(cx);
        let search = self.render_search(window, cx);
        let body = if !self.query.trim().is_empty() {
            self.render_results(cx)
        } else if let Some(error) = self.page_error.clone() {
            self.render_notice("The docs didn't load", error, cx)
        } else if let (Some(error), true) = (self.load_error.clone(), self.groups.is_empty()) {
            self.render_notice("The docs didn't load", error, cx)
        } else {
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .rounded(px(PAGE_RADIUS))
                .overflow_hidden()
                .border_1()
                .border_color(hsla(p.hairline))
                .children(self.surface.clone())
                .into_any_element()
        };
        settings_surface("docs-window", &p)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(settings_layout(
                rail,
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pr(px(BODY_PADDING))
                    .child(search)
                    .child(body),
            ))
    }
}

impl ModalCornerClose for GpuiDocsWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
    }

    /// The page is a view of its own that takes every pointer move, so the corner never sees one.
    fn always_shows_corner_close(&self, _cx: &App) -> bool {
        true
    }
}
