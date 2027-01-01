//! What the page draws: its title line, the filters, the list, and with Media Gen on its box and
//! details. Every line of the list has a height known beforehand, so the list is as long as it will
//! ever be from its first draw, and only the lines in sight are drawn.

use std::ops::Range;
use std::rc::Rc;

use ghostex_i18n::{tr, tr_args};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{ElementExt as _, h_flex, v_flex};

use super::groups::{GroupBy, Sort};
use super::model::{KINDS, Laid, LibraryPage, Line, Menu, REMOVED, kind};
use crate::app::helpers::workspace_column_background;
use crate::app::native_media_gen::{DETAILS, OpenPicture};
use crate::app::window::native_modal_kit::{
    APP_SCROLLBAR_STRIP, ModalPalette, ModalSearchableSelectRow, ModalSelectKey,
    app_vertical_scrollbar, capture_child_bounds, hsla, modal_icon, modal_searchable_select_menu,
    modal_select_menu, modal_select_trigger, modal_text_input,
};

pub(super) const SIDE: f32 = 20.0;
const GAP: f32 = 14.0;
/// A card's hover wash and focus ring reach this far around it.
pub(super) const CARD_EDGE: f32 = 7.0;
/// A card is at least this wide, and the row shares what is left.
const CARD: f32 = 190.0;
/// What stands under a card's picture: the name and the line below it.
pub(super) const CARD_WORDS: f32 = 42.0;
const HEADING: f32 = 38.0;
pub(super) const ROW: f32 = 44.0;
/// Lines this far out of sight are drawn too, so that a flick shows no empty places.
const BEYOND: f32 = 500.0;

/// The order menu: what it sorts by, whether turned around, and its words.
const SORTS: [(Sort, bool, &str); 7] = [
    (Sort::Created, false, "Newest first"),
    (Sort::Created, true, "Oldest first"),
    (Sort::Name, false, "Name, A to Z"),
    (Sort::Name, true, "Name, Z to A"),
    (Sort::Size, false, "Largest first"),
    (Sort::Size, true, "Smallest first"),
    (Sort::Kind, false, "Type"),
];

const GROUPS: [(GroupBy, &str); 4] = [
    (GroupBy::Day, "By day"),
    (GroupBy::Project, "By project"),
    (GroupBy::Kind, "By type"),
    (GroupBy::Nothing, "Not grouped"),
];

impl LibraryPage {
    pub(super) fn palette(&self, cx: &gpui::App) -> ModalPalette {
        match self.app.upgrade() {
            Some(app) => app.read(cx).gpui_native_panel_palette(),
            None => {
                ModalPalette::resolve(crate::app::helpers::chrome_uses_light_appearance(), None)
            }
        }
    }

    fn narrow(&self) -> bool {
        self.width > 0.0 && self.width < 720.0
    }

    /// The room of the list: the page, without Media Gen's details beside it.
    pub(super) fn list_width(&self) -> f32 {
        if self.beside {
            self.width - DETAILS - SIDE
        } else {
            self.width
        }
    }

    pub(super) fn columns(&self) -> usize {
        let room = self.list_width() - 2.0 * (SIDE - CARD_EDGE) + GAP;
        ((room / (CARD + GAP)).floor() as usize).max(1)
    }

    /// The width a card has with its edge.
    pub(super) fn card_width(&self) -> f32 {
        let columns = self.columns() as f32;
        let room = self.list_width() - 2.0 * (SIDE - CARD_EDGE) - GAP * (columns - 1.0);
        (room / columns).floor().max(2.0 * CARD_EDGE + 1.0)
    }

    pub(super) fn picture_height(&self) -> f32 {
        ((self.card_width() - 2.0 * CARD_EDGE) / 1.5).round()
    }

    /// Gives every line its place.
    pub(super) fn lay_out(&mut self) {
        self.laid.clear();
        self.list_height = 0.0;
        if self.width <= 0.0 {
            return;
        }
        let columns = self.columns();
        let card = self.picture_height() + 2.0 * CARD_EDGE + CARD_WORDS + GAP / 2.0;
        let (laid, mut top) = (&mut self.laid, 0.0);
        let mut add = |line: Line, height: f32| {
            laid.push(Laid { line, top, height });
            top += height;
        };
        for (at, group) in self.groups.iter().enumerate() {
            let count = group.count();
            if self.grouped_by != GroupBy::Nothing {
                add(Line::Heading(at), HEADING);
            }
            if self.picks.details {
                (0..count).for_each(|file| add(Line::Row(at, file), ROW));
            } else {
                for from in (0..count).step_by(columns) {
                    add(Line::Cards(at, from..(from + columns).min(count)), card);
                }
            }
        }
        self.list_height = top + if self.asked.media { SIDE } else { SIDE + 84.0 };
    }

    /// The lines in sight and a little more.
    fn lines_in_sight(&self, window: &Window) -> Range<usize> {
        let from = -self.scroll.offset().y.as_f32() - BEYOND;
        let shown = self.scroll.bounds().size.height.as_f32();
        let shown = if shown > 0.0 {
            shown
        } else {
            window.viewport_size().height.as_f32()
        };
        let to = from + shown + 2.0 * BEYOND;
        let first = (self.laid).partition_point(|laid| laid.top + laid.height <= from);
        let last = self.laid.partition_point(|laid| laid.top < to);
        first..last.max(first)
    }

    fn render_top(&self, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        let left = self.old_files_left();
        let coming_in = (left > 0 && !self.asked.media && !self.narrow()).then(|| {
            let left = left.to_string();
            div()
                .min_w_0()
                .truncate()
                .text_size(px(12.5))
                .text_color(hsla(p.muted))
                .child(tr_args(
                    "Older files are coming in, {left} chats and pages to go",
                    &[("left", &left)],
                ))
        });
        let tools = (self.media.as_ref())
            .filter(|_| self.asked.media)
            .cloned()
            .map(|media| media.update(cx, |media, cx| media.render_tools(p, cx)));
        h_flex()
            .flex_shrink_0()
            .w_full()
            .h(px(52.0))
            .px(px(SIDE))
            .gap(px(8.0))
            .items_center()
            .child(modal_icon("titlebar/folders.svg", 18.0, p.foreground))
            .child(
                div()
                    .flex_none()
                    .text_size(px(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(p.foreground))
                    .child(tr("Library")),
            )
            .children((!self.loading).then(|| {
                div()
                    .id("library-count")
                    .flex_none()
                    .text_size(px(13.0))
                    .text_color(hsla(p.muted))
                    .child(self.total().to_string())
            }))
            .children(coming_in)
            .child(div().flex_1())
            .children(tools)
            .children(self.asked.media.then(|| self.media_close_button(p, cx)))
            .child(self.view_switch(p, cx))
            .children(self.folder_button(p, cx))
            .into_any_element()
    }

    fn media_close_button(&self, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        let hover = p.raised_hover;
        let words = tr("Show all files again");
        h_flex()
            .id("library-media-gen")
            .role(gpui::Role::Button)
            .aria_label("Media Gen")
            .aria_toggled(gpui::Toggled::True)
            .flex_none()
            .h(px(32.0))
            .px(px(12.0))
            .gap(px(6.0))
            .items_center()
            .rounded(px(8.0))
            .border_1()
            .border_color(hsla(p.foreground))
            .bg(hsla(p.raised_hover))
            .text_size(px(14.0))
            .text_color(hsla(p.foreground))
            .cursor_pointer()
            .hover(move |button| button.bg(hsla(hover)))
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(words).build(window, cx)
            })
            .on_click(cx.listener(|page, _, window, cx| {
                page.set_media(false, window, cx);
            }))
            .child(modal_icon("titlebar/x.svg", 14.0, p.foreground))
            .when(!self.narrow(), |button| button.child("Media Gen"))
            .into_any_element()
    }

    // CDXC:Library 2026-12-30 DECISION:
    // User (Q3954): "Also, please, MediaGen, not a button on the top right. I want a circle
    // bottom right that I click to generate. It should say MediaGen or something, so it's bigger
    // and more prominent bottom right of the file thingy."
    fn media_fab(&self, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        let (fill, hover_fill, ink) = if p.light {
            (
                gpui::rgb(0x1d6ce0),
                gpui::rgb(0x185ec4),
                gpui::rgb(0xffffff),
            )
        } else {
            (
                gpui::rgb(0xe5e5e5),
                gpui::rgb(0xffffff),
                gpui::rgb(0x171717),
            )
        };
        let words = tr("Show what Media Gen made, and make more");
        h_flex()
            .id("library-media-gen")
            .occlude()
            .role(gpui::Role::Button)
            .aria_label("Media Gen")
            .aria_toggled(gpui::Toggled::False)
            .absolute()
            .right(px(24.0))
            .bottom(px(24.0))
            .h(px(52.0))
            .px(px(20.0))
            .gap(px(8.0))
            .items_center()
            .justify_center()
            .rounded_full()
            .border_1()
            .border_color(hsla(fill))
            .bg(hsla(fill))
            .shadow_lg()
            .text_size(px(14.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(hsla(ink))
            .cursor_pointer()
            .hover(move |button| button.bg(hsla(hover_fill)))
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(words).build(window, cx)
            })
            .on_click(cx.listener(|page, _, window, cx| {
                page.set_media(true, window, cx);
            }))
            .child(modal_icon("titlebar/wand.svg", 18.0, ink))
            .child("Media Gen")
            .into_any_element()
    }

    /// Thumbnails or details.
    fn view_switch(&self, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        let views = [
            (false, tr("Thumbnails"), "titlebar/layout-grid.svg"),
            (true, tr("Details"), "titlebar/list-details.svg"),
        ];
        h_flex()
            .flex_none()
            .h(px(32.0))
            .p(px(2.0))
            .gap(px(2.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.raised))
            .children(views.map(|(details, words, icon)| {
                let on = self.picks.details == details;
                let hover = p.raised_hover;
                h_flex()
                    .id(words)
                    .role(gpui::Role::RadioButton)
                    .aria_label(words)
                    .w(px(32.0))
                    .h_full()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.0))
                    .when(on, |view| view.bg(hsla(hover)))
                    .when(!on, |view| {
                        view.cursor_pointer()
                            .hover(move |view| view.bg(hsla(hover).opacity(0.5)))
                    })
                    .tooltip(move |window, cx| {
                        crate::app::screenshot_mode::tooltip(words).build(window, cx)
                    })
                    .on_click(cx.listener(move |page, _, _, cx| {
                        page.set_picks(|picks| picks.details = details, cx);
                    }))
                    .child(modal_icon(
                        icon,
                        16.0,
                        if on { p.foreground } else { p.muted },
                    ))
            }))
            .into_any_element()
    }

    /// Opens the folder itself. A browser has no folders to open.
    fn folder_button(&self, p: &ModalPalette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if cfg!(ghostex_web) {
            return None;
        }
        let hover = p.raised_hover;
        let words = tr("Open the Agents folder");
        Some(
            h_flex()
                .id("library-folder")
                .role(gpui::Role::Button)
                .aria_label(words)
                .flex_none()
                .size(px(32.0))
                .items_center()
                .justify_center()
                .rounded(px(8.0))
                .cursor_pointer()
                .hover(move |button| button.bg(hsla(hover)))
                .tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(words).build(window, cx)
                })
                .on_click(cx.listener(|page, _, window, cx| page.open_folder(window, cx)))
                .child(modal_icon("titlebar/folder-open.svg", 17.0, p.muted))
                .into_any_element(),
        )
    }

    fn trigger(
        &self,
        p: &ModalPalette,
        menu: Menu,
        value: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (id, placeholder, width) = match menu {
            Menu::Kind => ("library-kind", tr("All types"), 150.0),
            Menu::Project => ("library-project", tr("All projects"), 180.0),
            Menu::Group => ("library-group", tr("Not grouped"), 136.0),
            Menu::Sort => ("library-sort", tr("Newest first"), 150.0),
        };
        let select = &self.menus[menu as usize];
        let trigger = modal_select_trigger(
            p,
            select,
            id,
            value,
            placeholder,
            false,
            move |page: &mut Self, window, cx| page.toggle_menu(menu, window, cx),
            cx,
        );
        h_flex()
            .flex_shrink_0()
            .w(px(width))
            .on_children_prepainted(capture_child_bounds(select.trigger_bounds.clone(), 0))
            .child(trigger)
            .into_any_element()
    }

    fn render_filters(
        &mut self,
        p: &ModalPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Media Gen's tabs say what is shown too, so they stand in the type's place.
        let tabs = (self.media.as_ref())
            .filter(|_| self.asked.media)
            .cloned()
            .map(|media| media.update(cx, |media, cx| media.render_tabs(p, cx)));
        let which = match tabs {
            Some(tabs) => div().flex_shrink_0().child(tabs).into_any_element(),
            None => {
                let picked = self.asked.kind.map(|id| kind(id).0.to_string());
                self.trigger(p, Menu::Kind, picked, cx)
            }
        };
        let grouped = GROUPS[self.picked_group()].1;
        let sorted = SORTS[self.picked_sort()].2;
        let project = (self.asked.project.as_deref())
            .map(|name| super::model::project_label(name).to_string());
        h_flex()
            .flex_shrink_0()
            .w_full()
            .px(px(SIDE))
            .pb(px(12.0))
            .gap(px(8.0))
            .flex_wrap()
            .items_center()
            .child(div().flex_1().min_w(px(230.0)).child(modal_text_input(
                p,
                &self.search,
                false,
                window,
                cx,
            )))
            .child(which)
            .child(self.trigger(p, Menu::Project, project, cx))
            .child(self.trigger(p, Menu::Group, Some(tr(grouped).to_string()), cx))
            .child(self.trigger(p, Menu::Sort, Some(tr(sorted).to_string()), cx))
            .into_any_element()
    }

    fn picked_group(&self) -> usize {
        GROUPS
            .iter()
            .position(|(by, _)| *by == self.picks.by)
            .unwrap_or(0)
    }

    fn picked_sort(&self) -> usize {
        let picks = self.picks;
        SORTS
            .iter()
            .position(|(sort, reverse, _)| (*sort, *reverse) == (picks.sort, picks.reverse))
            .or_else(|| SORTS.iter().position(|(sort, ..)| *sort == picks.sort))
            .unwrap_or(0)
    }

    fn open_select(&self) -> Option<Menu> {
        Menu::ALL
            .into_iter()
            .find(|menu| self.menus[*menu as usize].open)
    }

    fn toggle_menu(&mut self, menu: Menu, window: &mut Window, cx: &mut Context<Self>) {
        let open = !self.menus[menu as usize].open;
        for select in &mut self.menus {
            select.close();
        }
        if open {
            let picked = match menu {
                Menu::Kind => self.picked_kind(),
                Menu::Project => 0,
                Menu::Group => self.picked_group(),
                Menu::Sort => self.picked_sort(),
            };
            self.menus[menu as usize].toggle(Some(picked));
            if menu == Menu::Project {
                self.project_search.update(cx, |input, cx| {
                    input.set_value("", window, cx);
                    input.focus(window, cx);
                });
            }
        }
        cx.notify();
    }

    fn pick(&mut self, menu: Menu, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.menus[menu as usize].close();
        match menu {
            Menu::Kind => {
                self.asked.kind = row.checked_sub(1).and_then(|at| {
                    let removed = self.lists_removed().then_some(REMOVED);
                    KINDS.get(at).map(|(id, ..)| *id).or(removed)
                });
                self.ask(std::time::Duration::ZERO, true, cx);
            }
            Menu::Project => {
                if let Some(row) = self.project_rows(cx).get(row) {
                    self.asked.project = row.map(|at| self.projects[at].0.clone());
                    self.ask(std::time::Duration::ZERO, true, cx);
                }
                window.focus(&self.focus, cx);
            }
            Menu::Group => {
                if let Some((by, _)) = GROUPS.get(row) {
                    self.set_picks(|picks| picks.by = *by, cx);
                }
            }
            Menu::Sort => {
                if let Some((sort, reverse, _)) = SORTS.get(row) {
                    self.set_picks(|picks| (picks.sort, picks.reverse) = (*sort, *reverse), cx);
                }
            }
        }
        cx.notify();
    }

    fn picked_kind(&self) -> usize {
        self.asked.kind.map_or(0, |id| {
            let at = KINDS.iter().position(|(kind, ..)| *kind == id);
            at.unwrap_or(KINDS.len()) + 1
        })
    }

    /// Whether the type menu has the row for what was taken out of the list.
    fn lists_removed(&self) -> bool {
        !self.asked.media && (self.asked.kind == Some(REMOVED) || self.kind_count(REMOVED) > 0)
    }

    /// Row 0 of the project menu is every project, the ones after it are what its search leaves.
    fn project_rows(&self, cx: &gpui::App) -> Vec<Option<usize>> {
        let every = self.project_search.read(cx).value().trim().is_empty();
        (every.then_some(None).into_iter())
            .chain(self.listed_projects(cx).into_iter().map(Some))
            .collect()
    }

    fn menu_rows(&self, menu: Menu, cx: &gpui::App) -> Vec<String> {
        match menu {
            Menu::Kind => std::iter::once(tr("All types").to_string())
                .chain(
                    (KINDS.iter().map(|(id, ..)| *id))
                        .chain(self.lists_removed().then_some(REMOVED))
                        .map(|id| format!("{} ({})", kind(id).0, self.kind_count(id))),
                )
                .collect(),
            Menu::Project => (self.project_rows(cx).into_iter())
                .map(|row| match row {
                    None => tr("All projects").to_string(),
                    Some(at) => format!(
                        "{} ({})",
                        super::model::project_label(&self.projects[at].0),
                        self.projects[at].1
                    ),
                })
                .collect(),
            Menu::Group => GROUPS.map(|(_, words)| tr(words).to_string()).to_vec(),
            Menu::Sort => SORTS.map(|(.., words)| tr(words).to_string()).to_vec(),
        }
    }

    fn render_select(
        &mut self,
        p: &ModalPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.open_select()?;
        let rows = self.menu_rows(menu, cx);
        let select = &self.menus[menu as usize];
        let choose =
            move |page: &mut Self, row: usize, window: &mut Window, cx: &mut Context<Self>| {
                page.pick(menu, row, window, cx);
            };
        let dismiss = move |page: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
            page.menus[menu as usize].close();
            cx.notify();
        };
        if menu == Menu::Project {
            let rows: Vec<ModalSearchableSelectRow> = (rows.into_iter())
                .map(|label| ModalSearchableSelectRow {
                    label,
                    note: None,
                    disabled: false,
                })
                .collect();
            return modal_searchable_select_menu(
                p,
                select,
                "library-project-menu",
                &self.project_search,
                &rows,
                tr("No project matches"),
                choose,
                |page: &mut Self, window, cx| {
                    page.project_search
                        .update(cx, |input, cx| input.set_value("", window, cx));
                },
                dismiss,
                window,
                cx,
            );
        }
        let picked = match menu {
            Menu::Group => self.picked_group(),
            Menu::Sort => self.picked_sort(),
            _ => self.picked_kind(),
        };
        modal_select_menu(
            p,
            select,
            "library-menu",
            &rows,
            Some(picked),
            choose,
            dismiss,
            window,
            cx,
        )
    }

    /// The keys: a question first, then an open menu, Media Gen's own, and Escape's way out.
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if event.keystroke.modifiers.modified() {
            return;
        }
        if self.dialog.is_some() {
            match key {
                "escape" => self.close_dialog(window, cx),
                "enter" => self.confirm_dialog(cx),
                _ => return,
            }
        } else if let Some(menu) = self.open_select() {
            if menu == Menu::Project && !matches!(key, "up" | "down" | "enter" | "escape") {
                return;
            }
            let count = self.menu_rows(menu, cx).len();
            match self.menus[menu as usize].handle_key(key, count) {
                ModalSelectKey::Choose(row) => self.pick(menu, row, window, cx),
                _ if menu == Menu::Project && !self.menus[menu as usize].open => {
                    window.focus(&self.focus, cx);
                }
                _ => {}
            }
        } else if self.media_key(key, cx) {
        } else if key == "escape" {
            if self.search.read(cx).value().is_empty() {
                self.leave(cx);
            } else {
                self.search
                    .update(cx, |input, cx| input.set_value("", window, cx));
                self.asked.words.clear();
                self.ask(std::time::Duration::ZERO, true, cx);
            }
        } else if key == "enter" && self.focus.is_focused(window) {
            // The best match.
            self.press(0, 0, window, cx);
        } else {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn media_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let media = (self.media.clone()).filter(|_| self.asked.media);
        media.is_some_and(|media| media.update(cx, |media, cx| media.key(key, cx)))
    }

    /// What stands in the list's place while there is nothing in it.
    fn render_nothing(&self, p: &ModalPalette) -> AnyElement {
        let (title, words) = if self.loading {
            (tr("Loading..."), None)
        } else if self.asked.filters() {
            (tr("No file fits this"), None)
        } else if self.asked.media {
            (
                tr("Nothing here yet"),
                Some(tr(
                    "Write below what you want, or ask any agent for it. Everything made on any of your computers shows up here.",
                )),
            )
        } else {
            (
                tr("Nothing here yet"),
                Some(tr(
                    "Pictures, videos, sounds, documents and pages your agents show you are kept here and in your Agents folder.",
                )),
            )
        };
        v_flex()
            .w_full()
            .pt(px(72.0))
            .px(px(SIDE))
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(p.foreground))
                    .child(title),
            )
            .children(words.map(|words| {
                div()
                    .max_w(px(480.0))
                    .text_center()
                    .text_size(px(13.0))
                    .text_color(hsla(p.muted))
                    .child(words)
            }))
            .into_any_element()
    }

    fn render_list(
        &mut self,
        p: &ModalPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.total() == 0 {
            return self.render_nothing(p);
        }
        let seen = self.lines_in_sight(window);
        self.ask_for(seen.clone(), cx);
        let mut lines = Vec::with_capacity(seen.len());
        for at in seen {
            let Laid { line, top, height } = &self.laid[at];
            let (line, top, height) = (line.clone(), *top, *height);
            lines.push(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(top))
                    .h(px(height))
                    .child(self.render_line(line, p, cx)),
            );
        }
        self.ask_for_pictures(cx);
        div()
            .relative()
            .size_full()
            .child(
                div()
                    .id("library-list")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(self.list_height))
                            .children(lines),
                    ),
            )
            .child(app_vertical_scrollbar(&self.scroll).id("library-scrollbar"))
            .into_any_element()
    }

    fn render_line(&mut self, line: Line, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        match line {
            Line::Heading(group) => h_flex()
                .w_full()
                .h_full()
                .px(px(SIDE))
                .pb(px(8.0))
                .gap(px(8.0))
                .items_end()
                .text_size(px(13.0))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(p.foreground))
                        .child(self.group_name(group)),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(hsla(p.muted))
                        .child(self.groups[group].count().to_string()),
                )
                .into_any_element(),
            Line::Cards(group, files) => h_flex()
                .w_full()
                .px(px(SIDE - CARD_EDGE))
                .gap(px(GAP))
                .items_start()
                .children(
                    files
                        .map(|at| self.render_card(group, at, p, cx))
                        .collect::<Vec<_>>(),
                )
                .into_any_element(),
            Line::Row(group, at) => self.render_row(group, at, p, cx),
        }
    }

    fn group_name(&self, group: usize) -> gpui::SharedString {
        let key = self.groups[group].key.as_str();
        match self.grouped_by {
            GroupBy::Day => day(key).into(),
            GroupBy::Kind => kind(key).0.into(),
            GroupBy::Project | GroupBy::Nothing if super::model::is_no_project(key) => {
                tr("No project").into()
            }
            GroupBy::Project | GroupBy::Nothing => {
                crate::app::screenshot_mode::masked_string(key.to_string()).into()
            }
        }
    }

    fn render_notes(&self, p: &ModalPalette) -> Option<AnyElement> {
        let notes = self.notes();
        (!notes.is_empty()).then(|| {
            v_flex()
                .flex_none()
                .w_full()
                .px(px(SIDE))
                .py(px(8.0))
                .gap(px(4.0))
                .border_t_1()
                .border_color(hsla(p.hairline))
                .text_size(px(12.5))
                .text_color(hsla(p.muted))
                .children(notes)
                .into_any_element()
        })
    }

    /// Media Gen's details of what is picked, with the Library's picture of it.
    fn render_details(&mut self, p: &ModalPalette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let media = self.media.clone().filter(|_| self.asked.media)?;
        let picked = media.read(cx).picked()?.to_string();
        let item = self.picked_item(&picked);
        let shown = item.map(|item| {
            let small = self.pictures.of(&item);
            let page = cx.weak_entity();
            OpenPicture {
                small,
                open: Rc::new(move |window, cx| {
                    let _ = page.update(cx, |page, cx| page.open(&item, window, cx));
                }),
            }
        });
        media.update(cx, |media, cx| media.render_details(p, shown, cx))
    }

    /// As wide as the page is now.
    fn fit(&mut self, width: f32, cx: &mut Context<Self>) {
        if (width - self.width).abs() > 0.5 {
            self.width = width;
            self.lay_out();
            cx.notify();
        }
    }
}

/// "Today", "Yesterday", "Sunday 27 December", and with the year for another one's. `key` is the
/// day as the computer with the files names it, `2026-12-27`.
fn day(key: &str) -> String {
    let Ok(then) = chrono::NaiveDate::parse_from_str(key, "%Y-%m-%d") else {
        return key.to_string();
    };
    let now = chrono::Local::now().date_naive();
    match (now - then).num_days() {
        ..=0 => tr("Today").to_string(),
        1 => tr("Yesterday").to_string(),
        _ => {
            use chrono::Datelike as _;
            let format = if then.year() == now.year() {
                "%A %-d %B"
            } else {
                "%A %-d %B %Y"
            };
            then.format(format).to_string()
        }
    }
}

impl Render for LibraryPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let page = cx.entity().downgrade();
        if let Some(media) = &self.media {
            media.read(cx).fit(self.width);
        }
        let details = self.render_details(&p, cx);
        let narrow = self.narrow();
        let beside = details.is_some() && !narrow;
        if beside != self.beside {
            self.beside = beside;
            self.lay_out();
        }
        let top = self.render_top(&p, cx);
        let filters = self.render_filters(&p, window, cx);
        // A narrow page has room for one of the two.
        let list = (details.is_none() || !narrow).then(|| {
            let columns =
                (self.picks.details && self.total() > 0).then(|| self.render_columns(&p, cx));
            let list = self.render_list(&p, window, cx);
            v_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .children(columns)
                .child(div().flex_1().min_h_0().w_full().child(list))
        });
        let details = details.map(|details| {
            div()
                .id("library-details")
                .h_full()
                .overflow_y_scroll()
                .pb(px(SIDE))
                .map(|el| match narrow {
                    true => el.w_full().px(px(SIDE)),
                    false => el
                        .flex_none()
                        .w(px(DETAILS + SIDE))
                        .pr(px(SIDE.max(APP_SCROLLBAR_STRIP))),
                })
                .child(details)
        });
        let media = self.media.clone().filter(|_| self.asked.media);
        let (media_box, media_menu) = match media {
            Some(media) => {
                let (media_box, menu) =
                    media.update(cx, |media, cx| media.render_box(&p, window, cx));
                (Some(media_box), menu)
            }
            None => (None, None),
        };
        let media_fab = (!self.asked.media).then(|| self.media_fab(&p, cx));
        let select = self.render_select(&p, window, cx);
        let dialog = self.render_dialog(&p, window, cx);
        v_flex()
            .id("ghostex-library")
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
                    let _ = page.update(cx, |page, cx| {
                        page.bounds = Some(bounds);
                        page.fit(width, cx);
                    });
                });
            })
            .child(top)
            .child(filters)
            .child(
                h_flex()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .items_start()
                    .children(list)
                    .children(details)
                    .children(media_fab),
            )
            .children(self.render_notes(&p))
            .children(media_box)
            .children(select)
            .children(media_menu)
            .children(dialog)
    }
}
