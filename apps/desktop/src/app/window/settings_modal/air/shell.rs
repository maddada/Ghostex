//! The frame of the simple settings: the list of pages, the page's title, and the way back to Gx Max.

use super::super::super::native_modal_kit::*;
use super::super::computer_title::{back_to_this_computer, other_computer, title_word};
use super::super::fields::{icon, settings_icon};
use super::super::model::SettingsTabId;
use super::super::palette::SettingsPalette;
use super::super::shell::{GpuiSettingsModalWindow, settings_surface};
use super::main_computer::MainComputerView;
use super::{GENERAL, PAGES, page_title};
use crate::app::render::window_drag_region::child_window_move_region;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement as _, MouseButton, ParentElement as _, Role, ScrollHandle, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, div, point, px,
};
use gpui_component::{h_flex, v_flex};

const LIST_WIDTH: f32 = 218.0;
const LIST_PADDING: f32 = 13.0;
const ITEM_HEIGHT: f32 = 38.0;
const PAGE_PADDING: f32 = 32.0;
const TITLE_HEIGHT: f32 = 72.0;

/// The scroll place of the page that shows.
#[derive(Default)]
pub(crate) struct AirFrame {
    scroll: ScrollHandle,
    page: Option<SettingsTabId>,
    main_computer: Option<Entity<MainComputerView>>,
}

impl GpuiSettingsModalWindow {
    pub(crate) fn render_air(
        &mut self,
        p: &SettingsPalette,
        tab: SettingsTabId,
        page: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        if self.air.page.replace(tab) != Some(tab) {
            self.air.scroll.set_offset(point(px(0.0), px(0.0)));
        }
        let title = page_title(tab);
        let body = match title {
            Some(_) => {
                // The app draws the computers, the settings what is said about them.
                let below = (tab == SettingsTabId::Remote).then(|| {
                    let store = self.store.clone();
                    let view = &mut self.air.main_computer;
                    view.get_or_insert_with(|| cx.new(|cx| MainComputerView::new(store, cx)))
                        .clone()
                });
                self.air_page(page, below)
            }
            // Gx Max's own page scrolls by itself and has its title.
            None => div()
                .flex_1()
                .min_h_0()
                .w_full()
                .children(page)
                .into_any_element(),
        };
        settings_surface("settings-modal", p).child(
            h_flex()
                .size_full()
                .items_stretch()
                .child(self.air_list(p, tab, cx))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .bg(hsla(p.raised))
                        .border_l_1()
                        .border_color(hsla(p.hairline))
                        .child(self.air_title(p, tab, title, cx))
                        .child(body),
                ),
        )
    }

    fn air_list(
        &self,
        p: &SettingsPalette,
        tab: SettingsTabId,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let items = PAGES.map(|(page, title, picture)| {
            let press = bind_press(cx, move |shell: &mut Self, window, cx| {
                shell.select_page(page, window, cx)
            });
            list_item(p, page.id(), title, picture, 17.0, Some(page == tab), press)
        });
        let to_max = bind_press(cx, |shell: &mut Self, _, cx| {
            shell
                .store
                .update(cx, |store, cx| store.switch_to_gx_max(cx));
        });
        let max = "Switch to Sessions mode";
        v_flex()
            .w(px(LIST_WIDTH))
            .h_full()
            .flex_shrink_0()
            .px(px(LIST_PADDING))
            .pb(px(16.0))
            .gap(px(3.0))
            .child(
                child_window_move_region(div().id("air-settings-drag"))
                    .w_full()
                    .h(px(16.0))
                    .flex_shrink_0(),
            )
            .children(items)
            .child(div().flex_1())
            .child(list_item(
                p,
                "to-gx-max",
                max,
                "titlebar/switch-horizontal.svg",
                15.0,
                None,
                to_max,
            ))
            .into_any_element()
    }

    /// The title moves the window (CDXC:Settings 2026-12-05 in settings_modal/shell.rs).
    fn air_title(
        &self,
        p: &SettingsPalette,
        tab: SettingsTabId,
        title: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let back = title.is_none().then(|| {
            let press = bind_press(cx, |shell: &mut Self, window, cx| {
                shell.select_page(GENERAL, window, cx)
            });
            round_button(
                p,
                "air-settings-back",
                "Back",
                "modals/settings/arrow-left.svg",
                press,
            )
        });
        // A page can be another computer's (a sign-in or an update opened from a chat): the title says
        // whose, also of Gx Max's own pages, which then leave theirs out (`draws_title`).
        let other = other_computer(self.store.read(cx), tab);
        let here = other
            .is_some()
            .then(|| back_to_this_computer(p, &self.store.clone(), cx));
        let title_text = match &other {
            Some(name) => {
                let title = tr_text(title.unwrap_or(tab.title()));
                Some(format!("{title} {} {name}", title_word("on")).into())
            }
            None => title.map(tr_text),
        };
        let close = round_button(
            p,
            "air-settings-close",
            "Close",
            icon::X,
            bind_press(cx, |shell: &mut Self, window, cx| {
                shell.close_from_corner(window, cx)
            }),
        );
        h_flex()
            .w_full()
            .h(px(if title.is_some() { TITLE_HEIGHT } else { 48.0 }))
            .flex_shrink_0()
            .items_center()
            .pl(px(if back.is_some() { 16.0 } else { PAGE_PADDING }))
            .pr(px(PAGE_PADDING - 10.0))
            .children(back)
            .child(
                child_window_move_region(div().id("air-settings-title"))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .text_size(px(21.0))
                    .line_height(px(28.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .children(title_text.map(|title| div().min_w_0().truncate().child(title))),
            )
            .children(here.map(|here| div().flex_shrink_0().mr(px(8.0)).child(here)))
            .child(close)
            .into_any_element()
    }

    fn air_page(
        &self,
        page: Option<AnyElement>,
        below: Option<Entity<MainComputerView>>,
    ) -> AnyElement {
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                div()
                    .id("air-settings-page")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.air.scroll)
                    .child(
                        div()
                            .w_full()
                            .px(px(PAGE_PADDING))
                            .pb(px(PAGE_PADDING))
                            .children(page)
                            .children(below),
                    ),
            )
            .child(modal_edge_scrollbar(&self.air.scroll))
            .into_any_element()
    }
}

/// `picked` is `None` for a row that is not a page.
fn list_item(
    p: &SettingsPalette,
    id: &str,
    title: &'static str,
    picture: &'static str,
    picture_size: f32,
    picked: Option<bool>,
    press: BoundPress,
) -> Stateful<gpui::Div> {
    let id: SharedString = format!("air-settings-{id}").into();
    let title = tr_text(title);
    let ink = if picked.is_some() {
        p.foreground
    } else {
        p.muted
    };
    let wash = ui_hover_wash(p.foreground);
    let pressed = p.foreground_alpha(0.14);
    let ring = ui_focus_ring_inset(p.ring);
    let is_picked = picked == Some(true);
    h_flex()
        .id(id.clone())
        .accessibility_id(id)
        .role(Role::Button)
        .aria_label(title.clone())
        .when_some(picked, |item, picked| item.aria_selected(picked))
        .w_full()
        .h(px(ITEM_HEIGHT))
        .flex_shrink_0()
        .px(px(12.0))
        .gap(px(12.0))
        .items_center()
        .rounded(px(UI_RADIUS_PANEL))
        .cursor_pointer()
        .text_size(px(if picked.is_some() { 14.5 } else { 13.0 }))
        .text_color(hsla(ink))
        .when(is_picked, |item| item.bg(hsla(p.foreground_alpha(0.11))))
        .when(!is_picked, |item| {
            item.hover(move |item| item.bg(hsla(wash)))
        })
        .active(move |item| item.bg(hsla(pressed)))
        .focusable()
        .tab_stop(true)
        .focus_visible(move |item| item.shadow(ring))
        // A press by mouse leaves the keyboard where it was.
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .on_bound_press(press)
        .child(
            div()
                .w(px(18.0))
                .flex()
                .justify_center()
                .child(settings_icon(picture, picture_size, ink)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                // The way to the other mode is a whole sentence, longer still in other languages.
                .map(|words| match picked.is_some() {
                    true => words.truncate(),
                    false => words.line_height(gpui::relative(1.2)).line_clamp(2),
                })
                .child(title),
        )
}

fn round_button(
    p: &SettingsPalette,
    id: &'static str,
    label: &'static str,
    picture: &'static str,
    press: BoundPress,
) -> AnyElement {
    let hover = ui_hover_wash(p.foreground);
    let pressed = p.foreground_alpha(0.14);
    let ring = ui_focus_ring(p.ring);
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(tr_text(label))
        .size(px(32.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .hover(move |button| button.bg(hsla(hover)))
        .active(move |button| button.bg(hsla(pressed)))
        .focusable()
        .tab_stop(true)
        .focus_visible(move |button| button.shadow(ring))
        .on_bound_press(press)
        .child(settings_icon(picture, 17.0, p.muted))
        .into_any_element()
}
