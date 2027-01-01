//! What the page draws: its title, the search with the filters, and the pages as cards by day.

use gpui::{
    AnyElement, Context, FontWeight, HighlightStyle, InteractiveElement as _, IntoElement,
    KeyDownEvent, ObjectFit, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, StyledText, Window, div, img,
    list, px,
};
use gpui_component::{ElementExt as _, h_flex, v_flex};

use super::model::{Line, LivePagesPage, Only, Page, now_ms};
use crate::app::helpers::workspace_column_background;
use crate::app::page_pictures::{self, PictureSize};
use crate::app::screenshot_mode::{mask_for_screen, masked_string};
use crate::app::window::native_modal_kit::{
    APP_SCROLLBAR_STRIP, ModalPalette, ModalSearchableSelectRow, ModalSelectKey,
    app_vertical_scrollbar, capture_child_bounds, hsla, modal_icon, modal_searchable_select_menu,
    modal_select_menu, modal_select_trigger, modal_text_input, ui_hover_wash,
};

const SIDE: f32 = 20.0;
const GAP: f32 = 14.0;
/// A card's hover wash and focus ring reach this far around it.
const CARD_EDGE: f32 = 7.0;
/// A card is at least this wide, and the row shares what is left.
const CARD: f32 = 210.0;

const ANSWERED: [&str; 3] = ["Answered or not", "Answered", "Not answered"];
const STARRED: [&str; 3] = ["Starred or not", "Starred", "Not starred"];

impl LivePagesPage {
    fn palette(&self, cx: &gpui::App) -> ModalPalette {
        match self.app.upgrade() {
            Some(app) => app.read(cx).gpui_native_panel_palette(),
            None => {
                ModalPalette::resolve(crate::app::helpers::chrome_uses_light_appearance(), None)
            }
        }
    }

    fn render_top(&self, p: &ModalPalette) -> AnyElement {
        let total = self.total();
        h_flex()
            .flex_shrink_0()
            .w_full()
            .px(px(SIDE))
            .pt(px(16.0))
            .gap(px(9.0))
            .items_center()
            .child(modal_icon(
                "titlebar/file-type-html.svg",
                18.0,
                p.foreground,
            ))
            .child(
                div()
                    .text_size(px(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(p.foreground))
                    .child("Live pages"),
            )
            .children((!self.loading).then(|| {
                div()
                    .id("live-pages-count")
                    .text_size(px(13.0))
                    .text_color(hsla(p.muted))
                    .child(total.to_string())
            }))
            .into_any_element()
    }

    fn render_filters(
        &mut self,
        p: &ModalPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let project = self.asked.project.as_ref().map(|one| one.name.clone());
        let project_trigger = modal_select_trigger(
            p,
            &self.project_menu,
            "live-pages-project",
            project,
            "All projects",
            false,
            |page: &mut Self, window, cx| page.toggle_project_menu(window, cx),
            cx,
        );
        let answered_trigger = modal_select_trigger(
            p,
            &self.answered_menu,
            "live-pages-answered",
            chosen(&ANSWERED, self.asked.answered),
            ANSWERED[0],
            false,
            |page: &mut Self, _, cx| {
                page.close_menus();
                page.answered_menu.toggle(Some(page.asked.answered.index()));
                cx.notify();
            },
            cx,
        );
        let starred_trigger = modal_select_trigger(
            p,
            &self.starred_menu,
            "live-pages-starred",
            chosen(&STARRED, self.asked.starred),
            STARRED[0],
            false,
            |page: &mut Self, _, cx| {
                page.close_menus();
                page.starred_menu.toggle(Some(page.asked.starred.index()));
                cx.notify();
            },
            cx,
        );
        let held = |menu: &crate::app::window::native_modal_kit::ModalSelect,
                    width: f32,
                    trigger: AnyElement| {
            h_flex()
                .flex_shrink_0()
                .w(px(width))
                .on_children_prepainted(capture_child_bounds(menu.trigger_bounds.clone(), 0))
                .child(trigger)
        };
        h_flex()
            .flex_shrink_0()
            .w_full()
            .px(px(SIDE))
            .py(px(12.0))
            .gap(px(8.0))
            .flex_wrap()
            .items_center()
            .child(div().flex_1().min_w(px(260.0)).child(modal_text_input(
                p,
                &self.search,
                false,
                window,
                cx,
            )))
            .child(held(&self.project_menu, 180.0, project_trigger))
            .child(held(&self.answered_menu, 168.0, answered_trigger))
            .child(held(&self.starred_menu, 152.0, starred_trigger))
            .child(self.video_button(p, cx))
            .into_any_element()
    }

    fn video_button(&self, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        let on = self.asked.video;
        let hover = p.raised_hover;
        h_flex()
            .id("live-pages-video")
            .role(gpui::Role::Button)
            .aria_label("With a video")
            .aria_toggled(if on {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .flex_shrink_0()
            .h(px(32.0))
            .px(px(12.0))
            .gap(px(6.0))
            .items_center()
            .rounded(px(8.0))
            .border_1()
            .border_color(hsla(if on { p.foreground } else { p.hairline }))
            .bg(hsla(if on { p.raised_hover } else { p.raised }))
            .text_size(px(14.0))
            .text_color(hsla(p.foreground))
            .cursor_pointer()
            .hover(move |button| button.bg(hsla(hover)))
            .on_click(cx.listener(|page, _, _, cx| {
                page.asked.video = !page.asked.video;
                page.look(cx);
            }))
            .child(modal_icon("titlebar/player-play.svg", 14.0, p.foreground))
            .child("With a video")
            .into_any_element()
    }

    fn close_menus(&mut self) {
        self.project_menu.close();
        self.answered_menu.close();
        self.starred_menu.close();
    }

    fn toggle_project_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = !self.project_menu.open;
        self.close_menus();
        if open {
            self.project_menu.toggle(Some(0));
            self.project_search.update(cx, |input, cx| {
                input.set_value("", window, cx);
                input.focus(window, cx);
            });
        }
        cx.notify();
    }

    /// Row 0 of the menu is every project, the ones after it are what its search leaves.
    fn pick_project(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let listed = self.project_rows(cx);
        self.project_menu.close();
        if let Some(row) = listed.get(row) {
            self.asked.project = row.map(|at| self.projects[at].clone());
        }
        window.focus(&self.focus, cx);
        self.look(cx);
    }

    fn project_rows(&self, cx: &gpui::App) -> Vec<Option<usize>> {
        let listed = self.listed_projects(cx);
        let every = self.project_search.read(cx).value().trim().is_empty();
        (every.then_some(None).into_iter())
            .chain(listed.into_iter().map(Some))
            .collect()
    }

    fn render_menus(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.palette(cx);
        let rows: Vec<ModalSearchableSelectRow> = (self.project_rows(cx).into_iter())
            .map(|row| ModalSearchableSelectRow {
                label: match row {
                    None => "All projects".to_string(),
                    Some(at) => {
                        let project = &self.projects[at];
                        format!("{} ({})", project.name, project.count)
                    }
                },
                note: row.and_then(|at| self.projects[at].note.clone()),
                disabled: false,
            })
            .collect();
        let project = modal_searchable_select_menu(
            &p,
            &self.project_menu,
            "live-pages-project-menu",
            &self.project_search,
            &rows,
            "No project matches",
            |page: &mut Self, row, window, cx| page.pick_project(row, window, cx),
            |page: &mut Self, window, cx| {
                page.project_search
                    .update(cx, |input, cx| input.set_value("", window, cx));
            },
            |page: &mut Self, _, cx| {
                page.project_menu.close();
                cx.notify();
            },
            window,
            cx,
        );
        let answered = modal_select_menu(
            &p,
            &self.answered_menu,
            "live-pages-answered-menu",
            &ANSWERED.map(str::to_string),
            Some(self.asked.answered.index()),
            |page: &mut Self, row, _, cx| page.pick_answered(row, cx),
            |page: &mut Self, _, cx| {
                page.answered_menu.close();
                cx.notify();
            },
            window,
            cx,
        );
        let starred = modal_select_menu(
            &p,
            &self.starred_menu,
            "live-pages-starred-menu",
            &STARRED.map(str::to_string),
            Some(self.asked.starred.index()),
            |page: &mut Self, row, _, cx| page.pick_starred(row, cx),
            |page: &mut Self, _, cx| {
                page.starred_menu.close();
                cx.notify();
            },
            window,
            cx,
        );
        [project, answered, starred].into_iter().flatten().collect()
    }

    fn pick_answered(&mut self, row: usize, cx: &mut Context<Self>) {
        self.answered_menu.close();
        self.asked.answered = Only::at(row);
        self.look(cx);
    }

    fn pick_starred(&mut self, row: usize, cx: &mut Context<Self>) {
        self.starred_menu.close();
        self.asked.starred = Only::at(row);
        self.look(cx);
    }

    /// The keys of an open menu, and Escape: the menu, then what is typed, then the page.
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if event.keystroke.modifiers.modified() {
            return;
        }
        if self.project_menu.open {
            if !matches!(key, "up" | "down" | "enter" | "escape") {
                return;
            }
            let count = self.project_rows(cx).len();
            if let ModalSelectKey::Choose(row) = self.project_menu.handle_key(key, count) {
                self.pick_project(row, window, cx);
            } else if !self.project_menu.open {
                window.focus(&self.focus, cx);
            }
        } else if self.answered_menu.open {
            if let ModalSelectKey::Choose(row) = self.answered_menu.handle_key(key, ANSWERED.len())
            {
                self.pick_answered(row, cx);
            }
        } else if self.starred_menu.open {
            if let ModalSelectKey::Choose(row) = self.starred_menu.handle_key(key, STARRED.len()) {
                self.pick_starred(row, cx);
            }
        } else if key == "escape" {
            if self.search.read(cx).value().is_empty() {
                self.leave(cx);
            } else {
                self.search
                    .update(cx, |input, cx| input.set_value("", window, cx));
                self.asked.query.clear();
                self.look(cx);
            }
        } else if key == "enter" && self.focus.is_focused(window) {
            // The best match, once the answer is for what is typed.
            self.open(0, cx);
        } else {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn render_line(&mut self, at: usize, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        // The last lines are in sight or nearly: the next pages are asked for.
        if at + 3 >= self.lines.len() {
            let page = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = page.update(cx, |page, cx| page.ask_more(cx));
            });
        }
        let quiet = |text: String| {
            div()
                .w_full()
                .px(px(SIDE))
                .py(px(8.0))
                .text_size(px(13.0))
                .text_color(hsla(p.muted))
                .child(text)
                .into_any_element()
        };
        match self.lines.get(at).cloned() {
            Some(Line::Heading(day)) => div()
                .w_full()
                .px(px(SIDE))
                .pt(px(if at == 0 { 4.0 } else { 14.0 }))
                .pb(px(8.0))
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(p.foreground))
                .child(day)
                .into_any_element(),
            Some(Line::Cards(cards)) => {
                let missing = self.columns.max(1).saturating_sub(cards.len());
                h_flex()
                    .w_full()
                    .px(px(SIDE - CARD_EDGE))
                    .pb(px(GAP))
                    .gap(px(GAP))
                    .items_start()
                    .children(
                        cards
                            .map(|at| self.render_card(at, p, cx))
                            .collect::<Vec<_>>(),
                    )
                    // A row that is not full keeps its cards as wide as the others: the empty places
                    // have a card's edge, which counts in its width.
                    .children((0..missing).map(|_| div().flex_1().min_w_0().px(px(CARD_EDGE))))
                    .into_any_element()
            }
            Some(Line::Note(note)) => quiet(note),
            Some(Line::More) => quiet("Loading\u{2026}".to_string()),
            None => div().into_any_element(),
        }
    }

    fn render_card(&self, at: usize, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        let Some(page) = self.pages.get(at).cloned() else {
            return div().into_any_element();
        };
        let picture =
            page_pictures::picture(&page.machine, &page.id, PictureSize::Card, p.light, cx);
        let wash = ui_hover_wash(p.foreground);
        let ring = p.foreground;
        let title = masked_string(page.title.clone());
        v_flex()
            .id(SharedString::from(format!(
                "live-page-{}-{}",
                page.machine, page.id
            )))
            .role(gpui::Role::Button)
            .aria_label(title.clone())
            .tab_index(0)
            .flex_1()
            .min_w_0()
            .p(px(CARD_EDGE - 1.0))
            .gap(px(3.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(gpui::transparent_black())
            .cursor_pointer()
            .hover(move |card| card.bg(hsla(wash)))
            .focus_visible(move |card| card.border_color(hsla(ring)))
            .on_click(cx.listener(move |view, _, _, cx| view.open(at, cx)))
            .child(self.render_picture(&page, picture, p))
            .child(
                div()
                    .w_full()
                    .mt(px(4.0))
                    .text_size(px(13.0))
                    .line_height(px(17.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(p.foreground))
                    .line_clamp(2)
                    .child(title),
            )
            .children(page.found.as_ref().map(|found| found_line(found, p)))
            .child(self.render_detail(&page, p))
            .into_any_element()
    }

    fn render_picture(
        &self,
        page: &Page,
        picture: Option<std::sync::Arc<gpui::RenderImage>>,
        p: &ModalPalette,
    ) -> AnyElement {
        div()
            .relative()
            .w_full()
            .aspect_ratio(1.6)
            .rounded(px(7.0))
            .overflow_hidden()
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.raised))
            .child(match picture {
                Some(picture) => img(picture)
                    .size_full()
                    .rounded(px(7.0))
                    .object_fit(ObjectFit::Cover)
                    .into_any_element(),
                None => h_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .children(
                        (!page.video)
                            .then(|| modal_icon("titlebar/file-type-html.svg", 28.0, p.muted)),
                    )
                    .into_any_element(),
            })
            .children(page.video.then(|| page_pictures::play_sign(36.0)))
            .into_any_element()
    }

    /// "Ghostex · Arch · 3h", with a star and whether it waits for an answer or has one.
    fn render_detail(&self, page: &Page, p: &ModalPalette) -> AnyElement {
        let age = ghostex_gx_chat_core::transcript::message_time::age_label(now_ms(), page.at);
        let project = if page.project.is_empty() {
            "No project"
        } else {
            &page.project
        };
        let detail = [project, self.computer_name(&page.machine), &age]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let state = if page.waiting {
            Some(("Not answered", p.foreground))
        } else if page.answered {
            Some(("Answered", p.muted))
        } else {
            None
        };
        h_flex()
            .w_full()
            .gap(px(5.0))
            .items_center()
            .text_size(px(12.0))
            .line_height(px(16.0))
            .text_color(hsla(p.muted))
            .children(
                page.starred
                    .then(|| modal_icon("titlebar/star-filled.svg", 12.0, p.muted).flex_shrink_0()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(masked_string(detail)),
            )
            .children(
                state.map(|(state, color)| {
                    div().flex_shrink_0().text_color(hsla(color)).child(state)
                }),
            )
            .into_any_element()
    }

    /// What stands in the list's place while there is nothing in it.
    fn render_nothing(&self, p: &ModalPalette) -> AnyElement {
        let text = if self.loading {
            "Loading\u{2026}"
        } else if !self.asked.query.is_empty() {
            "No Live page has these words"
        } else if self.asked.filters() {
            "No Live page fits these filters"
        } else {
            "Pages your agents make for you are kept here"
        };
        v_flex()
            .w_full()
            .py(px(56.0))
            .items_center()
            .text_size(px(14.0))
            .text_color(hsla(p.muted))
            .child(text)
            .into_any_element()
    }

    /// As many cards beside each other as the page has room for.
    fn fit(&mut self, width: f32, cx: &mut Context<Self>) {
        let room = width - 2.0 * (SIDE - CARD_EDGE) + GAP;
        let columns = ((room / (CARD + GAP)).floor() as usize).max(1);
        if columns != self.columns {
            self.columns = columns;
            self.lay_out(false);
            cx.notify();
        }
    }
}

/// The filter's words while it is on; its placeholder says that it is not.
fn chosen(words: &[&str; 3], only: Only) -> Option<String> {
    (only != Only::Both).then(|| words[only.index()].to_string())
}

/// The words the page was found by, marked in the text around them.
fn found_line(
    (yours, text, marks): &(bool, String, Vec<[usize; 2]>),
    p: &ModalPalette,
) -> AnyElement {
    let before = if *yours { "You: " } else { "" };
    let whole = format!("{before}{text}");
    let line = match mask_for_screen(&whole) {
        std::borrow::Cow::Owned(masked) => StyledText::new(masked),
        std::borrow::Cow::Borrowed(_) => {
            let style = HighlightStyle {
                color: Some(hsla(p.foreground)),
                font_weight: Some(FontWeight::SEMIBOLD),
                ..Default::default()
            };
            let marks: Vec<_> = (marks.iter())
                .map(|[from, to]| from + before.len()..to + before.len())
                .filter(|mark| mark.start < mark.end && whole.get(mark.clone()).is_some())
                .map(|mark| (mark, style))
                .collect();
            StyledText::new(whole.clone()).with_highlights(marks)
        }
    };
    div()
        .w_full()
        .text_size(px(12.0))
        .line_height(px(16.0))
        .text_color(hsla(p.muted))
        .line_clamp(2)
        .child(line)
        .into_any_element()
}

impl Render for LivePagesPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let page = cx.entity().downgrade();
        let filters = self.render_filters(&p, window, cx);
        let menus = self.render_menus(window, cx);
        let body = if self.pages.is_empty() {
            let notes = (self.lines.iter())
                .filter_map(|line| match line {
                    Line::Note(note) => Some(note.clone()),
                    _ => None,
                })
                .map(|note| {
                    div()
                        .w_full()
                        .text_center()
                        .text_size(px(13.0))
                        .text_color(hsla(p.muted))
                        .child(note)
                });
            v_flex()
                .size_full()
                .px(px(SIDE))
                .child(self.render_nothing(&p))
                .children(notes)
                .into_any_element()
        } else {
            div()
                .relative()
                .size_full()
                .child(
                    list(
                        self.list.clone(),
                        cx.processor(move |page, at, _, cx| page.render_line(at, &p, cx)),
                    )
                    .size_full()
                    .pr(px((APP_SCROLLBAR_STRIP - SIDE).max(0.0))),
                )
                .child(app_vertical_scrollbar(&self.list).id("live-pages-scrollbar"))
                .into_any_element()
        };
        v_flex()
            .id("ghostex-live-pages")
            .relative()
            .size_full()
            .bg(workspace_column_background())
            .capture_key_down(cx.listener(|page, event: &KeyDownEvent, window, cx| {
                page.key(event, window, cx);
            }))
            .on_prepaint(move |bounds, _, cx| {
                let width = bounds.size.width.as_f32();
                let page = page.clone();
                cx.defer(move |cx| {
                    let _ = page.update(cx, |page, cx| page.fit(width, cx));
                });
            })
            .child(self.render_top(&p))
            .child(filters)
            .child(div().flex_1().min_h_0().w_full().child(body))
            .children(menus)
    }
}
