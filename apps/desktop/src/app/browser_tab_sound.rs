//! The speaker on a Browser tab whose page is heard, and Mute Tab. cef/shell/page_sound.rs knows
//! what is heard.

use gpui::{
    AnyElement, Context, Entity, InteractiveElement as _, IntoElement as _, MouseButton,
    ParentElement as _, SharedString, Styled as _, div, px,
};
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};

use crate::GhostexGpuiApp;
use crate::app::consts::WORKAREA_VIEW_TAB_CLOSE_SIZE;
use crate::app::element::cef_surface::CefSurface;
use crate::app::helpers::*;
use crate::app::model::{BrowserTab, BrowserTabId, TabSound};
use crate::app::render::view_tab_strip::view_tab_strip_tooltip_text;

const ICON: f32 = 13.0;

/// What the tab's speaker says; `None` for a tab without one. `runs` is whether its page is alive.
pub(crate) fn tab_sound(tab: &BrowserTab, runs: bool) -> Option<TabSound> {
    if tab.muted {
        return Some(TabSound::Muted);
    }
    (runs && tab.runtime_sounding).then_some(TabSound::Playing)
}

/// The title's tooltip of a tab. Beside a speaker it belongs to the label alone: a tooltip of the
/// whole tab would win over the speaker's own when the pointer lands there.
pub(crate) fn title_tooltip<E: ManagedTooltipExt>(element: E, title: impl Into<SharedString>) -> E {
    let title = title.into();
    element.managed_tooltip_with_placement(ManagedTooltipPlacement::Below, move |window, cx| {
        titlebar_tooltip(view_tab_strip_tooltip_text(&title), window, cx)
    })
}

pub(crate) fn sound_icon(sound: TabSound) -> AnyElement {
    titlebar_svg_icon(sound.icon(), ICON, titlebar_icon_color()).into_any_element()
}

impl GhostexGpuiApp {
    pub(crate) fn browser_tab_sound(&self, tab: BrowserTabId) -> Option<TabSound> {
        let runs = self.browser_surfaces.contains_key(&tab);
        tab_sound(self.browser_tabs.tab(tab)?, runs)
    }

    pub(crate) fn toggle_browser_tab_muted(&mut self, tab: BrowserTabId, cx: &mut Context<Self>) {
        let surface = self.browser_surfaces.get(&tab).cloned();
        if let Some(muted) = self.browser_tabs.toggle_tab_muted(tab) {
            mute(surface.as_ref(), muted, cx);
        }
    }

    /// The speaker of a tab of the project on screen.
    pub(crate) fn render_browser_tab_speaker(
        &self,
        tab: BrowserTabId,
        sound: TabSound,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        speaker(tab, sound)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    app.toggle_browser_tab_muted(tab, cx);
                }),
            )
            .into_any_element()
    }

    /// The same in a tab window, whose project may be off screen.
    pub(crate) fn render_project_tab_speaker(
        &self,
        project: &str,
        tab: BrowserTabId,
        sound: TabSound,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.side_panel_project_id() == Some(project) {
            return self.render_browser_tab_speaker(tab, sound, cx);
        }
        let project = project.to_string();
        speaker(tab, sound)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    let surface = app.parked_browser_surface(&project, tab);
                    let tabs = app.parked_browser_tabs_by_project.get_mut(&project);
                    if let Some(muted) = tabs.and_then(|tabs| tabs.toggle_tab_muted(tab)) {
                        mute(surface.as_ref(), muted, cx);
                    }
                }),
            )
            .into_any_element()
    }
}

pub(crate) fn mute(
    surface: Option<&Entity<CefSurface>>,
    muted: bool,
    cx: &mut Context<GhostexGpuiApp>,
) {
    if let Some(surface) = surface {
        surface.update(cx, |surface, _| surface.set_muted(muted));
    }
    cx.notify();
}

fn speaker(tab: BrowserTabId, sound: TabSound) -> gpui::Stateful<gpui::Div> {
    div()
        .id(("ghostex-gpui-browser-tab-speaker", tab.0))
        .flex()
        .flex_shrink_0()
        .size(px(WORKAREA_VIEW_TAB_CLOSE_SIZE))
        .items_center()
        .justify_center()
        .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL))
        .cursor_default()
        .hover(|speaker| speaker.bg(titlebar_button_hover_color()))
        .managed_tooltip_with_placement(ManagedTooltipPlacement::Below, move |window, cx| {
            titlebar_tooltip(sound.action(), window, cx)
        })
        .child(sound_icon(sound))
}
