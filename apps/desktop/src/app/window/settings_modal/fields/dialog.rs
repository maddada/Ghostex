//! A dialog opened from inside Settings (`DialogContent className='ghostex-settings-shadcn ...'
//! nested`): the 12px-rounded panel on the theme's dialog surface (`SettingsPalette::dialog_surface`) with a
//! hairline edge and a 1px foreground/10 ring, 16px padding and 12px between its parts, a 15/16
//! medium title, a 13/20 muted description (the dialogs' text sizes, CDXC:DesignSystem 2026-12-09), the page's body and a right-aligned footer. A
//! `nested` dialog also lays its own dark scrim over the whole Settings window (rail, search
//! and page); clicking the backdrop or pressing Escape dismisses it, as Base UI's `onOpenChange`.
use super::super::super::native_modal_kit::*;
use super::super::palette::SettingsPalette;
use super::info::InfoIcon;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnchoredPositionMode, AnyElement, Context, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement, KeyDownEvent, MouseDownEvent, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, anchored, deferred, div, point, px,
};
use gpui_component::{h_flex, v_flex};
use std::rc::Rc;

/// `max-w-lg`: the stock shadcn dialog width.
pub(crate) const DIALOG_WIDTH: f32 = 512.0;
/// `bg-black/30` resolved by the Settings host CSS to `rgba(0, 0, 0, 0.65)`.
const BACKDROP_ALPHA: f32 = 0.65;

/// How wide the text behind a dialog's (i) gets.
pub(super) const DIALOG_INFO_WIDTH: f32 = 380.0;

/// What the dialog shows around its body.
pub(crate) struct SettingsDialogSpec {
    pub(crate) id: SharedString,
    pub(crate) width: f32,
    pub(crate) title: SharedString,
    /// What the dialog is for, behind the (i) after its title.
    pub(crate) about: Option<SharedString>,
    /// What the user has to know before they answer: what goes away, what starts. In view under the
    /// title; an explanation is `about`.
    pub(crate) description: Option<AnyElement>,
    /// A control on the title's line (the QR preview's close button).
    pub(crate) header_trailing: Option<AnyElement>,
    /// `nested`: the dialog's own backdrop over the whole window.
    pub(crate) backdrop: bool,
    /// The dialog's padding and gap (`p-5 gap-4` on the QR preview; 16/12 by default).
    pub(crate) padding: f32,
    pub(crate) gap: f32,
    /// Return dismisses the dialog like Escape: Cancel is its default button (the settings
    /// import's confirm, where a stray Return must not overwrite settings).
    pub(crate) enter_cancels: bool,
}

impl SettingsDialogSpec {
    pub(crate) fn new(id: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            width: DIALOG_WIDTH,
            title: title.into(),
            about: None,
            description: None,
            header_trailing: None,
            backdrop: true,
            padding: 16.0,
            gap: 12.0,
            enter_cancels: false,
        }
    }

    pub(crate) fn enter_cancels(mut self) -> Self {
        self.enter_cancels = true;
        self
    }

    pub(crate) fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    pub(crate) fn about(mut self, about: impl Into<SharedString>) -> Self {
        self.about = Some(about.into());
        self
    }

    pub(crate) fn description(mut self, description: impl IntoElement) -> Self {
        self.description = Some(description.into_any_element());
        self
    }

    pub(crate) fn header_trailing(mut self, trailing: impl IntoElement) -> Self {
        self.header_trailing = Some(trailing.into_any_element());
        self
    }

    pub(crate) fn backdrop(mut self, backdrop: bool) -> Self {
        self.backdrop = backdrop;
        self
    }

    pub(crate) fn spacing(mut self, padding: f32, gap: f32) -> Self {
        self.padding = padding;
        self.gap = gap;
        self
    }
}

/// The dialog's surface colour (`SettingsPalette::dialog_surface`).
pub(crate) fn dialog_background(p: &SettingsPalette) -> gpui::Rgba {
    p.dialog_surface()
}

/// The one surface every dialog a Settings page opens is drawn on: the 12px corners, Settings'
/// own hairline, Settings' surface (`SettingsPalette::dialog_surface`) and a soft drop shadow
/// that lifts it off the dimmed page. Over an art theme the dialog shows the Settings window's own
/// frosted artwork behind its content, lined up with the artwork (CDXC:Settings 2026-12-08 on
/// `SettingsPalette::dialog_surface`), so it must be given its children after this call.
pub(crate) fn settings_dialog_surface<E: gpui::Styled + gpui::ParentElement>(
    p: &SettingsPalette,
    panel: E,
) -> E {
    let shadow_alpha = if p.light { 0.16 } else { 0.4 };
    let glass = crate::app::helpers::art_window_glass_backdrop(
        gpui::Corners::all(px(MODAL_RADIUS_SECTION)),
        p.light,
    );
    panel
        .relative()
        .rounded(px(MODAL_RADIUS_SECTION))
        .border_1()
        .border_color(hsla(p.hairline))
        .bg(hsla(dialog_background(p)))
        .children(glass)
        .shadow(vec![
            gpui::BoxShadow {
                color: hsla(modal_rgba(0x000000, shadow_alpha)),
                offset: point(px(0.0), px(16.0)),
                blur_radius: px(40.0),
                spread_radius: px(-8.0),
                inset: false,
            },
            gpui::BoxShadow {
                color: hsla(modal_rgba(0x000000, shadow_alpha * 0.5)),
                offset: point(px(0.0), px(4.0)),
                blur_radius: px(12.0),
                spread_radius: px(-4.0),
                inset: false,
            },
        ])
}

/// `DialogFooter`: the buttons right-aligned with 8px between them.
pub(crate) fn dialog_footer(children: Vec<AnyElement>) -> AnyElement {
    h_flex()
        .w_full()
        .justify_end()
        .items_center()
        .gap(px(8.0))
        .children(children)
        .into_any_element()
}

/// The dialog, drawn above the whole Settings window. `focus` is tracked on the panel so Escape
/// reaches it; `on_dismiss` runs for Escape and for a click outside the panel.
pub(crate) fn settings_dialog<V: 'static>(
    p: &SettingsPalette,
    spec: SettingsDialogSpec,
    body: Vec<AnyElement>,
    footer: Option<AnyElement>,
    focus: Option<&FocusHandle>,
    on_dismiss: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    let on_dismiss = Rc::new(on_dismiss);
    let key_dismiss = on_dismiss.clone();
    let key_focus = focus.cloned();
    let enter_cancels = spec.enter_cancels;
    let mouse_dismiss = on_dismiss.clone();
    let title_line = h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            h_flex()
                .min_w_0()
                .items_center()
                .gap(px(4.0))
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(crate::app::window::native_modal_kit::UI_TEXT_TITLE))
                        .line_height(px(18.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(p.foreground))
                        .child(spec.title.clone()),
                )
                .children(spec.about.map(|about| {
                    InfoIcon::new(p, SharedString::from(format!("{}-about", spec.id)), about)
                        .label(spec.title.clone())
                        .below(DIALOG_INFO_WIDTH)
                })),
        )
        .children(spec.header_trailing);
    let header = v_flex()
        .w_full()
        .gap(px(6.0))
        .child(title_line)
        .children(spec.description.map(|description| {
            div()
                .w_full()
                .text_size(px(crate::app::window::native_modal_kit::UI_TEXT_BODY))
                .line_height(px(20.0))
                .text_color(hsla(p.muted))
                .child(description)
        }));
    // The panel holds the frosted artwork (settings_dialog_surface) and a scrolling column for the
    // content, so the artwork stays put while the content scrolls.
    let content = v_flex()
        .id(SharedString::from(format!("{}-scroll", spec.id)))
        .w_full()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p(px(spec.padding))
        .gap(px(spec.gap))
        .child(header)
        .children(body)
        .children(footer);
    let panel = settings_dialog_surface(p, v_flex())
        .id(spec.id.clone())
        .when_some(focus, |this, focus| this.track_focus(focus))
        .occlude()
        .w(px(spec.width))
        .max_w(window.viewport_size().width - px(32.0))
        .max_h(window.viewport_size().height - px(32.0))
        .font_family(MODAL_UI_FONT)
        .text_size(px(14.0))
        .line_height(px(20.0))
        .text_color(hsla(p.foreground))
        .on_key_down(cx.listener(move |page, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" || (enter_cancels && event.keystroke.key == "enter")
            {
                cx.stop_propagation();
                key_dismiss(page, window, cx);
                return;
            }
            // A key typed on the dialog itself stays here instead of reaching the Settings window,
            // which would type it into the search behind the dialog (as dialog_sheet.rs does).
            // A text field inside the dialog holds its own focus, so its keys still reach it.
            if key_focus
                .as_ref()
                .is_some_and(|focus| focus.is_focused(window))
            {
                cx.stop_propagation();
            }
        }))
        .on_mouse_down_out(cx.listener(move |page, _: &MouseDownEvent, window, cx| {
            mouse_dismiss(page, window, cx);
        }))
        .child(content);
    let viewport = window.viewport_size();
    deferred(
        anchored()
            .position_mode(AnchoredPositionMode::Window)
            .position(point(px(0.0), px(0.0)))
            .child(
                div()
                    .id(SharedString::from(format!("{}-backdrop", spec.id)))
                    .w(viewport.width)
                    .h(viewport.height)
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(spec.backdrop, |this| {
                        this.bg(hsla(super::nested_glass::nested_backdrop(
                            window,
                            BACKDROP_ALPHA,
                        )))
                    })
                    .occlude()
                    .child(panel),
            ),
    )
    .with_priority(2)
    .into_any_element()
}
