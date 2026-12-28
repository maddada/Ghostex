//! The Hub's frame: the strip of icons, the picked part's list and what is picked in it, side by
//! side, and the keys that walk the strip and the list. What they hold is library_parts.rs.
//!
//! CDXC:AgentLauncher 2026-12-28 DECISION:
//! User (Q3325, after "in the agents hub, keep the sidebar shown so i can switch between stuff"): picked "B. Parts, list and text side by side" with "Let's do B in narrow window in all cases. I like how the icons look on the left there": the parts are always a strip of icons, at every width, never a column with their names. "When you get into the page, show me the current": the Hub opens on Home as it was (library_home.rs), with the strip beside it, whether or not something needs attention. This supersedes "one page with no tabs" of 2026-12-21; Home keeps that page's order.
use super::super::native_modal_kit::{
    MODAL_RADIUS_CONTROL, MODAL_RADIUS_SECTION, app_vertical_scrollbar, hsla, ui_focus_ring_inset,
    ui_hover_wash,
};
use super::library_parts::*;
use super::library_ui::*;
use super::model::*;
use super::widgets::*;
use super::window::GpuiAgentsHubModalWindow;
use crate::app::element::{FollowsFocus, on_screen};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, FocusHandle, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, ParentElement as _,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Window, canvas, div,
    px,
};
use gpui_component::{h_flex, v_flex};
use std::cell::RefCell;

const STRIP_WIDTH: f32 = 42.0;
const LIST_WIDTH: f32 = 300.0;
/// Narrower than this the list and what is picked in it take turns.
const SIDE_BY_SIDE: f32 = 760.0;

#[derive(Default)]
pub(crate) struct Columns {
    /// The Hub's width as last drawn; 0 before that.
    width: f32,
    strip_scroll: ScrollHandle,
    pub(crate) list_scroll: ScrollHandle,
    strip_follows: FollowsFocus,
    list_follows: FollowsFocus,
    /// The rows as last drawn, top to bottom, for the arrow keys.
    strip_rows: RefCell<Vec<FocusHandle>>,
    list_rows: RefCell<Vec<FocusHandle>>,
    /// Which of the list's rows is the open one.
    list_open: RefCell<Option<usize>>,
}

impl GpuiAgentsHubModalWindow {
    fn wide(&self) -> bool {
        self.columns.width == 0.0 || self.columns.width >= SIDE_BY_SIDE
    }

    /// Whether `part` shows its list with what is picked beside it.
    pub(crate) fn side_by_side(&self, part: &HubView) -> bool {
        part.has_list() && self.wide()
    }

    /// Whether the part on screen does.
    pub(crate) fn columns_on(&self) -> bool {
        self.side_by_side(self.current_part())
    }

    fn list_has_keyboard(&self, window: &Window) -> bool {
        let rows = self.columns.list_rows.borrow();
        rows.iter().any(|row| row.is_focused(window))
    }

    /// Whether the keyboard is on something that stays when the page changes: the strip, or the list
    /// while it is beside the page.
    pub(crate) fn columns_keep_keyboard(&self, window: &Window) -> bool {
        let strip = self.columns.strip_rows.borrow();
        strip.iter().any(|row| row.is_focused(window))
            || (self.columns_on() && self.list_has_keyboard(window))
    }

    fn lead(&self, lead: &Lead) -> AnyElement {
        let hp = self.hp;
        match lead {
            Lead::Icon(path) => icon(path, 16.0, hp.ink(0.82)),
            Lead::Logo(id, name) => {
                agent_logo(id, 16.0, &hp).unwrap_or_else(|| lead_logo(&hp, id, name))
            }
            Lead::Dot => div()
                .size(px(16.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(attention_dot(&hp))
                .into_any_element(),
        }
    }

    /// A panel in the look of Settings' page list.
    fn panel(
        &self,
        id: &'static str,
        head: Option<AnyElement>,
        rows: Vec<AnyElement>,
        scroll: &ScrollHandle,
    ) -> gpui::Div {
        let hp = self.hp;
        v_flex()
            .h_full()
            .rounded(px(MODAL_RADIUS_SECTION))
            .border_1()
            .border_color(hsla(hp.line))
            .bg(hsla(hp.raised))
            .overflow_hidden()
            .children(head)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        div()
                            .id(id)
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(scroll)
                            .child(v_flex().w_full().p(px(3.0)).gap(px(4.0)).children(rows)),
                    )
                    .child(app_vertical_scrollbar(scroll)),
            )
    }

    /// A row of the strip or the list: one of each is where Tab stops, and the arrow keys go on
    /// from there.
    #[allow(clippy::too_many_arguments)]
    fn column_row(
        &self,
        id: String,
        height: f32,
        active: bool,
        tab_stop: bool,
        content: gpui::Div,
        tooltip: Option<String>,
        open: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        in_list: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hp = self.hp;
        let id = SharedString::from(id);
        let focus = self
            .row_focus
            .borrow_mut()
            .entry(id.clone())
            .or_insert_with(|| cx.focus_handle())
            .clone()
            .tab_stop(tab_stop);
        let columns = &self.columns;
        let (rows, scroll, follows) = if in_list {
            (
                &columns.list_rows,
                &columns.list_scroll,
                &columns.list_follows,
            )
        } else {
            (
                &columns.strip_rows,
                &columns.strip_scroll,
                &columns.strip_follows,
            )
        };
        rows.borrow_mut().push(focus.clone());
        let ring = ui_focus_ring_inset(hp.modal.focus_border);
        let wash = hsla(ui_hover_wash(hp.foreground));
        let row = content
            .id(id)
            .size_full()
            .rounded(px(MODAL_RADIUS_CONTROL))
            .cursor_pointer()
            .text_color(hsla(if active { hp.foreground } else { hp.ink(0.82) }))
            .when(active, |row| row.bg(hsla(hp.ink(0.12))))
            .when(!active, |row| row.hover(move |row| row.bg(wash)))
            .track_focus(&focus)
            .focus_visible(move |row| row.shadow(ring))
            .when_some(tooltip, |row, tooltip| {
                row.tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(tooltip.clone()).build(window, cx)
                })
            })
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                focus.focus(window, cx);
                open(this, window, cx)
            }))
            .into_any_element();
        on_screen(px(height), move |_, _| row)
            .always(true)
            .follows_focus(scroll, follows)
            .into_any_element()
    }

    fn strip_line(&self) -> AnyElement {
        div()
            .mx(px(5.0))
            .my(px(3.0))
            .h(px(1.0))
            .flex_shrink_0()
            .bg(hsla(self.hp.line))
            .into_any_element()
    }

    fn render_strip(&self, library: &HubAnswer, cx: &mut Context<Self>) -> AnyElement {
        let parts = self.parts(library);
        let current = self.current_part();
        let known = parts.iter().any(|part| part.view == *current);
        self.columns.strip_rows.borrow_mut().clear();
        let home = Part {
            view: HubView::Home,
            title: HubView::Home.back_label(),
            lead: Lead::Icon(ICON_HOME),
            count: None,
            apart: false,
        };
        let mut rows = Vec::new();
        for (index, part) in std::iter::once(home).chain(parts).enumerate() {
            if part.apart || index == 1 {
                rows.push(self.strip_line());
            }
            let active = *current == part.view;
            let tooltip = match part.count {
                Some(count) => format!("{} · {count}", part.title),
                None => part.title,
            };
            let content = div()
                .flex()
                .items_center()
                .justify_center()
                .child(self.lead(&part.lead));
            rows.push(self.column_row(
                format!("agents-hub-part-{:?}", part.view),
                34.0,
                active,
                active || (index == 0 && !known),
                content,
                Some(tooltip),
                move |this, window, cx| this.pick_part(part.view.clone(), window, cx),
                false,
                cx,
            ));
        }
        self.panel("agents-hub-strip", None, rows, &self.columns.strip_scroll)
            .w(px(STRIP_WIDTH))
            .flex_shrink_0()
            .into_any_element()
    }

    fn group_name(&self, name: &str, count: Option<usize>) -> AnyElement {
        h_flex()
            .flex_shrink_0()
            .px(px(5.0))
            .pt(px(6.0))
            .pb(px(1.0))
            .gap(px(6.0))
            .text_size(px(12.0))
            .line_height(px(17.0))
            .text_color(hsla(self.hp.muted))
            .child(div().min_w_0().truncate().child(masked(name)))
            .children(count.map(|count| div().flex_shrink_0().child(count.to_string())))
            .into_any_element()
    }

    fn list_entry(
        &self,
        part: &HubView,
        entry: ListEntry,
        index: usize,
        tab_stop: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hp = self.hp;
        let active = self.is_open(&entry);
        if active {
            *self.columns.list_open.borrow_mut() = Some(self.columns.list_rows.borrow().len());
        }
        let line = |text: &str| div().min_w_0().truncate().child(masked(text));
        let has_sub = !entry.sub.is_empty();
        let content = h_flex()
            .pl(px(5.0))
            .pr(px(7.0))
            .gap(px(8.0))
            .items_center()
            .text_size(px(13.0))
            .line_height(px(18.0))
            .when(active, |row| row.font_weight(FontWeight::MEDIUM))
            .child(self.lead(&entry.lead))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        h_flex()
                            .min_w_0()
                            .gap(px(8.0))
                            .child(line(&entry.title).flex_1())
                            .children(entry.note.as_ref().map(|note| {
                                div()
                                    .flex_shrink_0()
                                    .font_weight(FontWeight::NORMAL)
                                    .text_size(px(12.0))
                                    .text_color(hsla(hp.muted))
                                    .child(note.clone())
                            })),
                    )
                    .when(has_sub, |column| {
                        column.child(
                            line(&entry.sub)
                                .font_weight(FontWeight::NORMAL)
                                .text_size(px(12.0))
                                .line_height(px(17.0))
                                .text_color(hsla(hp.muted)),
                        )
                    }),
            );
        let (part, opens) = (part.clone(), entry.opens);
        self.column_row(
            format!("agents-hub-list-{part:?}-{index}"),
            if has_sub { 47.0 } else { 32.0 },
            active,
            tab_stop,
            content,
            None,
            move |this, window, cx| match &opens {
                RowOpens::View(view) => {
                    this.show_in_part(part.clone(), Some(view.clone()), window, cx)
                }
                RowOpens::CreateEveryProjectRules => this.create_every_project_rules(cx),
            },
            true,
            cx,
        )
    }

    /// Whether `entry` is what the page beside the list shows, or was opened from.
    fn is_open(&self, entry: &ListEntry) -> bool {
        let open = self
            .part_index()
            .and_then(|index| self.views.get(index + 1));
        matches!((&entry.opens, open), (RowOpens::View(view), Some(open)) if view.same_thing(open))
    }

    fn internal_files_row(&self, count: usize, cx: &mut Context<Self>) -> AnyElement {
        let hp = self.hp;
        let chevron = if self.internal_files_open {
            ICON_CHEVRON_DOWN
        } else {
            ICON_CHEVRON_RIGHT
        };
        let content = h_flex()
            .pl(px(5.0))
            .pr(px(7.0))
            .gap(px(8.0))
            .items_center()
            .text_size(px(13.0))
            .line_height(px(18.0))
            .child(icon(chevron, 16.0, hp.muted))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(format!("Files agents keep for themselves · {count}")),
            );
        self.column_row(
            "agents-hub-list-internal".into(),
            32.0,
            false,
            false,
            content,
            Some(
                "Agents write these on their own. Change them only when you know what they hold."
                    .into(),
            ),
            |this, _window, cx| {
                this.internal_files_open = !this.internal_files_open;
                cx.notify();
            },
            true,
            cx,
        )
    }

    /// The search with the picked part's things under it, or what the search found.
    fn render_list(
        &self,
        library: &HubAnswer,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let hp = self.hp;
        let current = self.current_part().clone();
        self.columns.list_rows.borrow_mut().clear();
        *self.columns.list_open.borrow_mut() = None;
        let groups: Vec<(HubView, String, Option<usize>, Vec<ListRow>)> =
            if self.query.trim().is_empty() {
                let part = self
                    .parts(library)
                    .into_iter()
                    .find(|part| part.view == current);
                let (title, count) = part.map_or_else(
                    || (current.back_label(), None),
                    |part| (part.title, part.count),
                );
                let rows = self.part_rows(library, &current);
                vec![(current, title, count, rows)]
            } else {
                self.found(library)
                    .into_iter()
                    .map(|(part, entries)| {
                        let count = entries.len();
                        let rows = entries.into_iter().map(ListRow::Entry).collect();
                        (part.view, part.title, Some(count), rows)
                    })
                    .collect()
            };
        // Tab stops at the open row, or at the first while none is.
        let entries = || {
            groups
                .iter()
                .flat_map(|(.., rows)| rows)
                .filter_map(ListRow::entry)
        };
        let stop = entries().position(|entry| self.is_open(entry)).unwrap_or(0);
        let nothing = entries().next().is_none();
        let mut drawn = 0;
        let mut rows = Vec::new();
        for (part, title, count, of_part) in groups {
            rows.push(self.group_name(&title, count));
            for (index, row) in of_part.into_iter().enumerate() {
                rows.push(match row {
                    ListRow::Group(name) => self.group_name(&name, None),
                    ListRow::Entry(entry) => {
                        drawn += 1;
                        self.list_entry(&part, entry, index, drawn - 1 == stop, cx)
                    }
                    ListRow::InternalFiles { count } => self.internal_files_row(count, cx),
                });
            }
        }
        if nothing {
            let text = if self.library.is_none() {
                "Reading your agents' files…".to_string()
            } else if self.query.trim().is_empty() {
                "None yet.".to_string()
            } else {
                format!("Nothing matches “{}”.", self.query.trim())
            };
            rows.push(
                div()
                    .px(px(5.0))
                    .py(px(6.0))
                    .child(note(&hp, text))
                    .into_any_element(),
            );
        }
        let head = h_flex()
            .p(px(3.0))
            .gap(px(4.0))
            .flex_shrink_0()
            .child(div().flex_1().min_w_0().child(hub_search_input(
                &hp,
                &self.inputs.search,
                window,
                cx,
            )))
            .child(
                hub_button(
                    &hp,
                    "agents-hub-list-add",
                    HubButtonVariant::Quiet,
                    HubButtonSize::Default,
                    Some(ICON_PLUS),
                    None,
                    self.library.is_none(),
                    |this: &mut Self, window, cx| this.open_add(window, cx),
                    cx,
                )
                .tooltip(|window, cx| {
                    crate::app::screenshot_mode::tooltip("Add skill").build(window, cx)
                }),
            )
            .into_any_element();
        self.panel(
            "agents-hub-list",
            Some(head),
            rows,
            &self.columns.list_scroll,
        )
    }

    /// The shown view, in the Hub's frame.
    pub(crate) fn render_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let library = self.library.clone().unwrap_or_default();
        let current = self.current_view().clone();
        let columns = self.columns_on();
        if columns && current.has_list() && self.columns.width > 0.0 {
            // Something is always picked while there is room to show it.
            if let Some(first) = self.first_in_part(&library, &current) {
                cx.defer_in(window, move |this, window, cx| {
                    if *this.current_view() == current {
                        this.push_view(first, window, cx);
                    }
                });
            }
        }
        let known = self.columns.width;
        let entity = cx.weak_entity();
        let measure = canvas(
            move |bounds, window, cx| {
                let width = f32::from(bounds.size.width);
                if (width - known).abs() > 0.5 {
                    let entity = entity.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = entity.update(cx, |this, cx| {
                            this.columns.width = width;
                            // The list leaves a narrow window while something is open; Escape
                            // would go with it.
                            if !this.columns_on()
                                && !this.current_view().has_list()
                                && this.list_has_keyboard(window)
                            {
                                this.focus_handle.focus(window, cx);
                            }
                            cx.notify();
                        });
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let strip = self.render_strip(&library, cx);
        let alone = !columns && self.current_view().has_list();
        let list = (columns || alone).then(|| {
            let list = self.render_list(&library, window, cx);
            if alone {
                list.flex_1().min_w_0()
            } else {
                list.w(px(LIST_WIDTH)).flex_shrink_0()
            }
        });
        if list.is_none() {
            self.columns.list_rows.borrow_mut().clear();
        }
        let page = (!alone).then(|| {
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .overflow_hidden()
                .child(self.render_page(window, cx))
        });
        hub_frame(&self.hp)
            .child(measure)
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .items_stretch()
                    .p(px(8.0))
                    .gap(px(6.0))
                    .child(strip)
                    .children(list)
                    .children(page),
            )
            .into_any_element()
    }

    /// Up and Down walk the strip or the list, wherever the keyboard is in them; Down in the search
    /// goes into the list, and Up at the list's top back to the search. Enter opens (the rows' own
    /// click).
    pub(crate) fn walk_columns(
        &self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let keystroke = &event.keystroke;
        if keystroke.modifiers.modified() || self.dialog.is_some() {
            return false;
        }
        let down = match keystroke.key.as_str() {
            "down" => true,
            "up" => false,
            _ => return false,
        };
        let search = self.inputs.search.focus_handle(cx);
        let list = self.columns.list_rows.borrow();
        let strip = self.columns.strip_rows.borrow();
        let next = if search.is_focused(window) {
            list.first().filter(|_| down).cloned()
        } else if let Some(at) = list.iter().position(|row| row.is_focused(window)) {
            match (at, down) {
                (0, false) => Some(search),
                (at, false) => list.get(at - 1).cloned(),
                (at, true) => list.get(at + 1).cloned(),
            }
        } else if let Some(at) = strip.iter().position(|row| row.is_focused(window)) {
            if down {
                strip.get(at + 1).cloned()
            } else {
                at.checked_sub(1).and_then(|at| strip.get(at).cloned())
            }
        } else if self.focus_handle.is_focused(window) {
            list.get(self.columns.list_open.borrow().unwrap_or(0))
                .cloned()
        } else {
            return false;
        };
        let Some(next) = next else {
            return false;
        };
        next.focus(window, cx);
        cx.notify();
        true
    }
}
