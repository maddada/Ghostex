//! A file as a card and as a line with details.

use std::rc::Rc;

use ghostex_i18n::tr;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement as _,
    MouseButton, MouseDownEvent, ObjectFit, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, div, img, px,
};
use gpui_component::{h_flex, v_flex};

use super::groups::{GroupBy, Item, Sort};
use super::model::{LibraryPage, kind};
use super::render::{CARD_EDGE, CARD_WORDS, ROW, SIDE};
use crate::app::native_storage::format::bytes;
use crate::app::page_pictures::play_sign;
use crate::app::screenshot_mode::masked_string;
use crate::app::sound_player::{SoundLook, sound_player};
use crate::app::window::native_modal_kit::{ModalPalette, hsla, modal_icon, ui_hover_wash};

/// The columns of the details after the name: what each is called, sorts by, and its width.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Column {
    Project,
    Kind,
    Size,
    Created,
    Computer,
}

impl Column {
    const ALL: [Self; 5] = [
        Self::Project,
        Self::Kind,
        Self::Size,
        Self::Created,
        Self::Computer,
    ];

    fn words(self) -> &'static str {
        match self {
            Self::Project => tr("Project"),
            Self::Kind => tr("Type"),
            Self::Size => tr("Size"),
            Self::Created => tr("Created"),
            Self::Computer => tr("Computer"),
        }
    }

    fn sort(self) -> Option<Sort> {
        match self {
            Self::Kind => Some(Sort::Kind),
            Self::Size => Some(Sort::Size),
            Self::Created => Some(Sort::Created),
            Self::Project | Self::Computer => None,
        }
    }

    fn width(self) -> f32 {
        match self {
            Self::Project => 150.0,
            Self::Kind => 116.0,
            Self::Size => 74.0,
            Self::Created => 128.0,
            Self::Computer => 116.0,
        }
    }
}

const ROW_PICTURE: f32 = 32.0;
const MORE: f32 = 28.0;

impl LibraryPage {
    /// The columns there is room for.
    fn columns_shown(&self) -> impl Iterator<Item = Column> + use<> {
        let width = self.list_width();
        let several = self.several_computers();
        Column::ALL.into_iter().filter(move |column| match column {
            Column::Size => width >= 460.0,
            Column::Created => true,
            Column::Project => width >= 620.0,
            Column::Kind => width >= 760.0,
            Column::Computer => several && width >= 900.0,
        })
    }

    /// The columns' names over the details. A press sorts by one, and turns the order around.
    pub(super) fn render_columns(&self, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        let name = |words: &'static str, sort: Option<Sort>, cx: &mut Context<Self>| {
            let on = sort.is_some_and(|sort| sort == self.picks.sort);
            let hover = p.foreground;
            h_flex()
                .id(words)
                .gap(px(4.0))
                .items_center()
                .child(words)
                .when(on, |name| {
                    // The newest and the largest come first unless it is turned around.
                    let falls = matches!(sort, Some(Sort::Created | Sort::Size));
                    let icon = if falls != self.picks.reverse {
                        "titlebar/chevron-down.svg"
                    } else {
                        "titlebar/chevron-up.svg"
                    };
                    name.text_color(hsla(p.foreground))
                        .child(modal_icon(icon, 12.0, p.foreground))
                })
                .when_some(sort, |name, sort| {
                    name.role(gpui::Role::Button)
                        .cursor_pointer()
                        .hover(move |name| name.text_color(hsla(hover)))
                        .on_click(cx.listener(move |page, _, _, cx| {
                            page.set_picks(
                                |picks| {
                                    picks.reverse =
                                        picks.sort == sort && sort != Sort::Kind && !picks.reverse;
                                    picks.sort = sort;
                                },
                                cx,
                            );
                        }))
                })
        };
        h_flex()
            .flex_none()
            .w_full()
            .h(px(30.0))
            .px(px(SIDE))
            .gap(px(12.0))
            .items_center()
            .border_b_1()
            .border_color(hsla(p.hairline))
            .text_size(px(12.0))
            .text_color(hsla(p.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pl(px(ROW_PICTURE + 12.0))
                    .child(h_flex().child(name(tr("Name"), Some(Sort::Name), cx))),
            )
            .children(self.columns_shown().map(|column| {
                h_flex()
                    .flex_none()
                    .w(px(column.width()))
                    .when(column == Column::Size, |column| column.justify_end())
                    .child(name(column.words(), column.sort(), cx))
            }))
            .child(div().flex_none().w(px(MORE)))
            .into_any_element()
    }

    /// What a file is called on the page: a Live page by its title, the rest by its name.
    pub(super) fn render_card(
        &mut self,
        group: usize,
        at: usize,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let width = self.card_width();
        let height = self.picture_height();
        let picture = div()
            .relative()
            .flex_none()
            .w_full()
            .h(px(height))
            .rounded(px(7.0))
            .overflow_hidden()
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.raised));
        let Some(item) = self.groups[group].item(at) else {
            // Its place, until it is here.
            return div()
                .flex_none()
                .w(px(width))
                .p(px(CARD_EDGE))
                .child(picture)
                .into_any_element();
        };
        let name = masked_string(item.name.clone());
        let hovered: SharedString = format!("library-{}-{}", item.on, item.id).into();
        let picked = self.is_picked(&item, cx);
        let wash = ui_hover_wash(p.foreground);
        let ring = p.foreground;
        let more = self.more_button(&item, Some(hovered.clone()), p, cx);
        let menu = item.clone();
        v_flex()
            .id(hovered.clone())
            .group(hovered)
            .role(gpui::Role::Button)
            .aria_label(name.clone())
            .tab_index(0)
            .flex_none()
            .w(px(width))
            .p(px(CARD_EDGE - 1.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(if picked {
                hsla(ring)
            } else {
                gpui::transparent_black()
            })
            .cursor_pointer()
            .hover(move |card| card.bg(hsla(wash)))
            .focus_visible(move |card| card.border_color(hsla(ring)))
            .on_click(cx.listener(move |page, _: &ClickEvent, window, cx| {
                page.press(group, at, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |page, event: &MouseDownEvent, window, cx| {
                    page.show_menu(&menu, event.position, window, cx);
                }),
            )
            .child(
                picture
                    .child(self.render_picture(&item, p, cx))
                    .child(div().absolute().top(px(4.0)).right(px(4.0)).child(more)),
            )
            .child(
                v_flex()
                    .w_full()
                    .h(px(CARD_WORDS))
                    .pt(px(6.0))
                    .gap(px(2.0))
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .text_size(px(13.0))
                            .line_height(px(17.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(p.foreground))
                            .child(name),
                    )
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .text_size(px(12.0))
                            .line_height(px(16.0))
                            .text_color(hsla(p.muted))
                            .child(masked_string(self.words_below(&item))),
                    ),
            )
            .into_any_element()
    }

    /// "Ghostex · Arch · 3h": what neither the heading nor a filter says already.
    fn words_below(&self, item: &Item) -> String {
        let known = self.grouped_by == GroupBy::Project || self.asked.project.is_some();
        let project = match item.project.as_str() {
            _ if known => "",
            "" => tr("No project"),
            project => project,
        };
        let last = if item.gone {
            tr("Moved or deleted").to_string()
        } else if self.picks.sort == Sort::Size {
            bytes(item.bytes)
        } else {
            age(item.created_ms)
        };
        [project, self.computer_name(item.on), &last]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    }

    /// The picture, a sound's player, or the sign of its kind with the file's ending.
    fn render_picture(
        &mut self,
        item: &Rc<Item>,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if item.kind == "sounds" || ghostex_gx_protocol::sound_file::is_sound_path(&item.name) {
            let mut look = SoundLook::of_palette(p);
            look.shows_name = false;
            // Playing is not opening the card under it.
            return v_flex()
                .size_full()
                .px(px(8.0))
                .items_center()
                .justify_center()
                .child(
                    div()
                        .w_full()
                        .block_mouse_except_scroll()
                        .child(sound_player(self.sound_source(item, cx), look)),
                )
                .into_any_element();
        }
        let film = is_film(item);
        match self.pictures.of(item) {
            Some(picture) => div()
                .size_full()
                .child(
                    img(picture)
                        .size_full()
                        .rounded(px(7.0))
                        .object_fit(ObjectFit::Cover),
                )
                .when(film, |el| el.child(play_sign(36.0)))
                .into_any_element(),
            None => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .child(modal_icon(kind(&item.kind).1, 26.0, p.muted))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(hsla(p.muted))
                        .child(item.ending().to_uppercase()),
                )
                .into_any_element(),
        }
    }

    /// The ⋯ of a file: over a card (`group`) while the pointer is on it, in a line always there.
    fn more_button(
        &self,
        item: &Rc<Item>,
        group: Option<SharedString>,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let menu = item.clone();
        let hidden = group
            .clone()
            .filter(|_| crate::app::native_chat::pointer_can_hover());
        let over = group.is_some();
        let glass = crate::app::helpers::window_glass_active();
        let look = crate::app::native_sidebar::tooltips::in_window_bubble(glass);
        let hover = p.raised_hover;
        h_flex()
            .id(SharedString::from(format!(
                "library-more-{}-{}",
                item.on, item.id
            )))
            .role(gpui::Role::Button)
            .aria_label(tr("More"))
            .size(px(26.0))
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .cursor_pointer()
            .when(over, |button| {
                button.bg(look.fill).border_1().border_color(look.border)
            })
            .hover(move |button| button.bg(hsla(hover)))
            .when_some(hidden, |button, group| {
                button
                    .invisible()
                    .group_hover(group, |button| button.visible())
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |page, event: &ClickEvent, window, cx| {
                cx.stop_propagation();
                page.show_menu(&menu, event.position(), window, cx);
            }))
            .child(modal_icon("titlebar/dots.svg", 16.0, p.foreground))
            .into_any_element()
    }

    pub(super) fn render_row(
        &mut self,
        group: usize,
        at: usize,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let line = h_flex()
            .w_full()
            .h(px(ROW))
            .px(px(SIDE))
            .gap(px(12.0))
            .items_center()
            .text_size(px(13.0));
        let small = div()
            .relative()
            .flex_none()
            .size(px(ROW_PICTURE))
            .rounded(px(5.0))
            .overflow_hidden()
            .bg(hsla(p.raised));
        let Some(item) = self.groups[group].item(at) else {
            return line.child(small).into_any_element();
        };
        let picture = match self.pictures.of(&item) {
            Some(picture) => img(picture)
                .size_full()
                .rounded(px(5.0))
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
            None => h_flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(modal_icon(kind(&item.kind).1, 17.0, p.muted))
                .into_any_element(),
        };
        let name = masked_string(item.name.clone());
        let id: SharedString = format!("library-{}-{}", item.on, item.id).into();
        let picked = self.is_picked(&item, cx);
        let wash = ui_hover_wash(p.foreground);
        let ring = p.foreground;
        let more = self.more_button(&item, None, p, cx);
        let menu = item.clone();
        let cells: Vec<AnyElement> = (self.columns_shown())
            .map(|column| {
                let words = match column {
                    Column::Project if item.project.is_empty() => tr("No project").to_string(),
                    Column::Project => item.project.clone(),
                    Column::Kind => kind(&item.kind).0.to_string(),
                    Column::Size => bytes(item.bytes),
                    Column::Created => moment(item.created_ms),
                    Column::Computer => match self.computer_name(item.on) {
                        "" => tr("This computer").to_string(),
                        name => name.to_string(),
                    },
                };
                div()
                    .flex_none()
                    .w(px(column.width()))
                    .truncate()
                    .text_size(px(12.5))
                    .text_color(hsla(p.muted))
                    .when(column == Column::Size, |cell| cell.text_right())
                    .child(masked_string(words))
                    .into_any_element()
            })
            .collect();
        line.id(id)
            .role(gpui::Role::Button)
            .aria_label(name.clone())
            .tab_index(0)
            .cursor_pointer()
            .border_1()
            .border_color(gpui::transparent_black())
            .when(picked, |line| line.bg(hsla(p.raised)))
            .hover(move |line| line.bg(hsla(wash)))
            .focus_visible(move |line| line.border_color(hsla(ring)))
            .on_click(cx.listener(move |page, _: &ClickEvent, window, cx| {
                page.press(group, at, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |page, event: &MouseDownEvent, window, cx| {
                    page.show_menu(&menu, event.position, window, cx);
                }),
            )
            .child(small.child(picture))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(8.0))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(hsla(p.foreground))
                            .child(name),
                    )
                    .when(item.gone, |el| {
                        el.child(
                            div()
                                .flex_none()
                                .text_size(px(12.0))
                                .text_color(hsla(p.muted))
                                .child(tr("Moved or deleted")),
                        )
                    }),
            )
            .children(cells)
            .child(div().flex_none().w(px(MORE)).child(more))
            .into_any_element()
    }

    fn is_picked(&self, item: &Item, cx: &gpui::App) -> bool {
        let Some(media) = self.media.as_ref().filter(|_| self.asked.media) else {
            return false;
        };
        item.media_id.is_some() && item.media_id.as_deref() == media.read(cx).picked()
    }
}

pub(super) fn is_film(item: &Item) -> bool {
    use ghostex_paths::agents_folder::AgentsFolderKind;
    AgentsFolderKind::of_file(&item.name) == AgentsFolderKind::Films
}

fn age(at: i64) -> String {
    ghostex_gx_chat_core::transcript::message_time::age_label(
        chrono::Local::now().timestamp_millis(),
        at,
    )
}

/// "30 Dec, 14:05", and with the year for another one's.
fn moment(at: i64) -> String {
    use chrono::{Datelike as _, TimeZone as _};
    let Some(then) = chrono::Local.timestamp_millis_opt(at).single() else {
        return String::new();
    };
    let format = if then.year() == chrono::Local::now().year() {
        "%-d %b, %H:%M"
    } else {
        "%-d %b %Y"
    };
    then.format(format).to_string()
}
