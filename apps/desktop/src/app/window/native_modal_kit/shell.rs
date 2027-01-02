use super::*;
use gpui::IntoElement as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Bounds, Context, Div, FocusHandle, InteractiveElement as _, KeyDownEvent,
    ParentElement as _, Pixels, Render, Stateful, StatefulInteractiveElement as _, Styled as _,
    Window, div, px, size,
};
use gpui_component::v_flex;
use std::cell::Cell;
use std::rc::Rc;

/// Sizes the child window to the dialog's own layout.
///
/// The window opens at a per-modal first-frame estimate. The first prepaint
/// knows the real header and body heights, so the window is resized to fit
/// them exactly; later prepaints only grow it (a validation or failure line
/// appearing) and never shrink it, so a shorter follow-up state keeps the frame
/// the opening layout established, like the React fit-height pass did.
///
/// CDXC:AppModal 2026-10-25 WHY:
/// User: "cant' scroll in this pls fx this case and all similar ones" (an orchestrator's Memory with many notes ran off the bottom of its window). A fitted window grew to its whole content with no limit, so a long dialog went past the screen, and the content column could never be shorter than its content, so a fixed frame's own scrolling list never got a height to scroll in. Now a fitted window stops at the display's visible bottom (as `ModalScrollFit` does), a fixed frame's column may shrink so a body's own list scrolls, and whenever the content still does not fit, the whole content becomes one scroll area (`scrolls`). A dialog that fits is laid out exactly as before.
pub(crate) struct ModalFit {
    requested: Rc<Cell<Option<f32>>>,
    /// A fixed-frame modal (the editors that fill their window) never resizes.
    fixed: bool,
    /// The content is taller than the window can be: it is drawn inside one scroll area.
    scrolls: Rc<Cell<bool>>,
    /// The number of blocks changes, so the gaps between them are counted (`any_blocks`).
    any_blocks: bool,
}

impl ModalFit {
    pub(crate) fn new() -> Self {
        Self {
            requested: Rc::new(Cell::new(None)),
            fixed: false,
            scrolls: Rc::new(Cell::new(false)),
            any_blocks: false,
        }
    }

    /// For a dialog that isn't always a header and one body: the fixed extra height counts the gaps
    /// of exactly those two, so one block left a hole and three lost the bottom padding.
    pub(crate) fn any_blocks() -> Self {
        Self {
            any_blocks: true,
            ..Self::new()
        }
    }

    /// For modals whose React twin is pinned to `100vh`: the window keeps the
    /// size it opened at and the body stretches to fill it.
    pub(crate) fn fixed() -> Self {
        Self {
            requested: Rc::new(Cell::new(None)),
            fixed: true,
            scrolls: Rc::new(Cell::new(false)),
            any_blocks: false,
        }
    }

    /// [`Self::fixed`] for a page of more than a header and one block: with only those gaps counted
    /// it would start to scroll too late, its last block already on the buttons.
    pub(crate) fn fixed_any_blocks() -> Self {
        Self {
            any_blocks: true,
            ..Self::fixed()
        }
    }

    pub(crate) fn is_fixed(&self) -> bool {
        self.fixed
    }

    /// Whether the content no longer fits and scrolls as a whole.
    pub(crate) fn scrolls(&self) -> bool {
        self.scrolls.get()
    }

    /// Fits the window to its content again on the next paint, shrinking it too: for a dialog
    /// whose fields come and go (a row that only one mode shows).
    pub(crate) fn refit(&self) {
        self.requested.set(None);
    }

    /// [`Self::refit`] for a paint listener, which can't borrow the dialog.
    pub(crate) fn refitter(&self) -> impl Fn() + 'static {
        let requested = self.requested.clone();
        move || requested.set(None)
    }

    /// A prepaint listener for the column that holds the header and body.
    pub(crate) fn listener(
        &self,
        extra_height: f32,
    ) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static {
        let requested = self.requested.clone();
        let fixed = self.fixed;
        let scrolls = self.scrolls.clone();
        let any_blocks = self.any_blocks;
        move |bounds, window, cx| {
            if bounds.is_empty() {
                return;
            }
            let content: f32 = bounds
                .iter()
                .map(|bounds| f32::from(bounds.size.height))
                .sum();
            let more_gaps = if any_blocks {
                (bounds.len() as f32 - 2.0) * MODAL_SECTION_GAP
            } else {
                0.0
            };
            let mut needed = (content + extra_height + more_gaps).round();
            let current = f32::from(window.viewport_size().height).round();
            let limit = modal_height_limit(window, cx);
            let room = if fixed {
                current
            } else {
                limit.unwrap_or(f32::MAX)
            };
            let overflows = needed > room + 1.0;
            if scrolls.get() != overflows {
                scrolls.set(overflows);
                window.refresh();
            }
            if fixed {
                return;
            }
            if let Some(limit) = limit {
                needed = needed.min(limit);
            }
            let first = requested.get().is_none();
            if !first && needed <= current {
                return;
            }
            if (needed - current).abs() < 1.0 || requested.get() == Some(needed) {
                if first {
                    requested.set(Some(needed));
                }
                return;
            }
            requested.set(Some(needed));
            let handle = window.window_handle();
            let width = window.viewport_size().width;
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_root, window, _cx| {
                    window.resize(size(width, px(needed)));
                });
            });
        }
    }
}

/// gpui can resize a window but not move it, and the resize keeps the top edge, so the tallest a
/// fitted window may grow is the room below its top.
pub(crate) fn modal_height_limit(window: &Window, cx: &App) -> Option<f32> {
    let visible = window.display(cx)?.visible_bounds();
    let visible_bottom = f32::from(visible.origin.y + visible.size.height);
    let top = f32::from(window.bounds().origin.y);
    let limit = (visible_bottom - top - MODAL_SCROLL_FIT_SCREEN_MARGIN).round();
    (limit > 0.0).then_some(limit)
}

/// The header and body column of [`modal_shell`] and [`modal_shell_inset`]. While the content
/// fits it is the plain column it always was (a fixed frame's may also shrink, so a body's own
/// list scrolls); once it does not, it sits in one scroll area at its natural height
/// (`ModalFit::scrolls`), which is also what the fit measures then.
fn fitted_content(
    id: &'static str,
    fit: &ModalFit,
    listener: impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static,
    content: Vec<AnyElement>,
) -> AnyElement {
    let column = v_flex()
        .w_full()
        .gap(px(MODAL_SECTION_GAP))
        .on_children_prepainted(listener)
        .children(content);
    if fit.scrolls() {
        return div()
            .id((id, 0usize))
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .child(column)
            .into_any_element();
    }
    column
        .flex_1()
        .when(fit.fixed, |column| column.min_h_0())
        .into_any_element()
}

/// The dialog frame: the window surface, the platform UI font, 24px padding,
/// header and body 20px apart, the footer pinned to the bottom, keyboard focus
/// on the frame so Escape and Enter reach the modal's key handler.
pub(crate) fn modal_shell<V: Render>(
    p: &ModalPalette,
    id: &'static str,
    focus_handle: &FocusHandle,
    fit: &ModalFit,
    on_key_down: impl Fn(&mut V, &KeyDownEvent, &mut Window, &mut Context<V>) + 'static,
    content: Vec<AnyElement>,
    footer: AnyElement,
    overlay: Option<AnyElement>,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    div()
        .id(id)
        .size_full()
        .overflow_hidden()
        .bg(hsla(p.surface))
        .font_family(MODAL_UI_FONT)
        .text_size(px(14.0))
        .line_height(px(20.0))
        .text_color(hsla(p.foreground))
        .track_focus(focus_handle)
        .on_key_down(cx.listener(on_key_down))
        .child(
            v_flex()
                .size_full()
                .p(px(MODAL_WINDOW_PADDING))
                .gap(px(MODAL_SECTION_GAP))
                .child(fitted_content(
                    id,
                    fit,
                    fit.listener(MODAL_FIT_EXTRA_HEIGHT),
                    content,
                ))
                .child(footer),
        )
        .children(overlay)
}

/// [`modal_shell`] with a caller-chosen window inset for the React dialogs that
/// own their own edge padding in the child window (Add Worktree: 17px). The fit
/// pass adds `padding * 2` plus the two 20px gaps and the 32px footer row.
pub(crate) fn modal_shell_inset<V: Render>(
    p: &ModalPalette,
    id: &'static str,
    focus_handle: &FocusHandle,
    fit: &ModalFit,
    padding: f32,
    on_key_down: impl Fn(&mut V, &KeyDownEvent, &mut Window, &mut Context<V>) + 'static,
    content: Vec<AnyElement>,
    footer: AnyElement,
    overlay: Option<AnyElement>,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    let extra_height = padding * 2.0 + MODAL_SECTION_GAP * 2.0 + MODAL_FOOTER_BUTTON_HEIGHT;
    div()
        .id(id)
        .size_full()
        .overflow_hidden()
        .bg(hsla(p.surface))
        .font_family(MODAL_UI_FONT)
        .text_size(px(14.0))
        .line_height(px(20.0))
        .text_color(hsla(p.foreground))
        .track_focus(focus_handle)
        .on_key_down(cx.listener(on_key_down))
        .child(
            v_flex()
                .size_full()
                .p(px(padding))
                .gap(px(MODAL_SECTION_GAP))
                .child(fitted_content(id, fit, fit.listener(extra_height), content))
                .child(footer),
        )
        .children(overlay)
}

/// Space kept between a scrolling modal's bottom edge and the display's
/// visible bottom edge (above the Dock or taskbar) when the window grows.
pub(crate) const MODAL_SCROLL_FIT_SCREEN_MARGIN: f32 = 16.0;

/// A large panel modal's opening size: its base frame 10% wider and taller
/// (CDXC:AppModal 2026-10-01 in app/model/app_modal_kind.rs).
pub(crate) fn large_panel_modal_size(width: f32, height: f32) -> (f32, f32) {
    ((width * 1.1).round(), (height * 1.1).round())
}

/// The Settings dialog's opening size: the large panel size 20% wider and taller again
/// (CDXC:Settings 2026-10-14 in app/model/app_modal_kind.rs). Search by Prompt, the Agents Hub,
/// Commit Changes and File Diff share the 10% step only and do not use this.
pub(crate) fn settings_dialog_modal_size(width: f32, height: f32) -> (f32, f32) {
    let (width, height) = large_panel_modal_size(width, height);
    ((width * 1.2).round(), (height * 1.2).round())
}

/// What [`settings_dialog_modal_size`] makes 900 x 640, the window of Gx Air's simple settings.
pub(crate) fn simple_settings_base_size() -> (f32, f32) {
    let (width, height) = settings_dialog_modal_size(1000.0, 1000.0);
    (900.0 * 1000.0 / width, 640.0 * 1000.0 / height)
}

/// The window fit for a modal whose body scrolls (Remote Setup): the window is
/// sized once, on open, to the header plus the body's own content and never
/// past the display's visible bottom. Anything taller later (the Android
/// popover, an error line) scrolls inside the body, as in the React twin.
pub(crate) struct ModalScrollFit {
    requested: Rc<Cell<Option<f32>>>,
    content_height: Rc<Cell<f32>>,
}

impl ModalScrollFit {
    pub(crate) fn new() -> Self {
        Self {
            requested: Rc::new(Cell::new(None)),
            content_height: Rc::new(Cell::new(0.0)),
        }
    }

    /// A prepaint listener for the scroll container, whose only child is the body column.
    fn content_listener(&self) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static {
        let content_height = self.content_height.clone();
        move |bounds, _window, _cx| {
            content_height.set(
                bounds
                    .iter()
                    .map(|bounds| f32::from(bounds.size.height))
                    .sum(),
            );
        }
    }

    /// A prepaint listener for the column holding the header and the scroll container.
    fn listener(
        &self,
        extra_height: f32,
    ) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static {
        let requested = self.requested.clone();
        let content_height = self.content_height.clone();
        move |bounds, window, cx| {
            let Some(header) = bounds.first() else {
                return;
            };
            let content = f32::from(header.size.height) + content_height.get();
            let mut needed = (content + extra_height).round();
            // gpui can resize a window but not move it, and the resize keeps
            // the top edge, so the cap is the room below the window's top.
            if let Some(display) = window.display(cx) {
                let visible = display.visible_bounds();
                let visible_bottom = f32::from(visible.origin.y + visible.size.height);
                let top = f32::from(window.bounds().origin.y);
                let limit = (visible_bottom - top - MODAL_SCROLL_FIT_SCREEN_MARGIN).round();
                if limit > 0.0 {
                    needed = needed.min(limit);
                }
            }
            let current = f32::from(window.viewport_size().height).round();
            // CDXC:AppModal 2026-09-16 DECISION:
            // User: a scrolling modal must not grow when a section expands (Remote Setup's "How to install"); it keeps the height it opened with and the body scrolls instead.
            if requested.get().is_some() {
                return;
            }
            requested.set(Some(needed));
            if (needed - current).abs() < 1.0 {
                return;
            }
            let handle = window.window_handle();
            let width = window.viewport_size().width;
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_root, window, _cx| {
                    window.resize(size(width, px(needed)));
                });
            });
        }
    }
}

/// [`modal_shell`] for a dialog whose body is a scroll container: the header
/// stays put, `body` scrolls inside the remaining height, and the optional
/// footer keeps its row. Sized by a [`ModalScrollFit`]. `body_id` names the
/// scroll container.
pub(crate) fn modal_shell_scrolling<V: Render>(
    p: &ModalPalette,
    id: &'static str,
    body_id: &'static str,
    focus_handle: &FocusHandle,
    fit: &ModalScrollFit,
    on_key_down: impl Fn(&mut V, &KeyDownEvent, &mut Window, &mut Context<V>) + 'static,
    header: AnyElement,
    body: AnyElement,
    footer: Option<AnyElement>,
    overlay: Option<AnyElement>,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    let extra_height = MODAL_WINDOW_PADDING * 2.0
        + MODAL_SECTION_GAP
        + if footer.is_some() {
            MODAL_SECTION_GAP + MODAL_FOOTER_BUTTON_HEIGHT
        } else {
            0.0
        };
    div()
        .id(id)
        .relative()
        .size_full()
        .overflow_hidden()
        .bg(hsla(p.surface))
        .font_family(MODAL_UI_FONT)
        .text_size(px(14.0))
        .line_height(px(20.0))
        .text_color(hsla(p.foreground))
        .track_focus(focus_handle)
        .on_key_down(cx.listener(on_key_down))
        .child(
            v_flex()
                .size_full()
                .p(px(MODAL_WINDOW_PADDING))
                .gap(px(MODAL_SECTION_GAP))
                .child(
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .gap(px(MODAL_SECTION_GAP))
                        .on_children_prepainted(fit.listener(extra_height))
                        .child(header)
                        .child(
                            div()
                                .on_children_prepainted(fit.content_listener())
                                .id(body_id)
                                .flex_1()
                                .min_h_0()
                                .w_full()
                                .overflow_y_scroll()
                                .child(body),
                        ),
                )
                .children(footer),
        )
        .children(overlay)
}

// ---------------------------------------------------------------------------
// Added with the Agents Hub modal: the 40px raised tab rail with shortcut
// hints, the bordered segmented control, skinned text inputs and the shadcn
// `Button` variants with caller-chosen colors.
// ---------------------------------------------------------------------------

/// The corner close button's diameter; it is centred on the modal's top-right corner.
pub(crate) const MODAL_CORNER_CLOSE_SIZE: f32 = 24.0;
/// How far down from the window's top edge, across its full width, the pointer reveals the corner
/// close button.
pub(crate) const MODAL_CORNER_CLOSE_REVEAL_HEIGHT: f32 = 80.0;

/// The round X centred on an app modal's top-right corner (window/modal_window_frame.rs draws it
/// in a window of its own), also used by dialogs nested inside a modal's window so their X looks
/// the same. Hidden but kept in place until `reveal` shows it; the caller sizes and places it.
pub(crate) fn modal_corner_close_button<V: 'static>(
    p: &ModalPalette,
    id: impl Into<gpui::ElementId>,
    reveal: ModalCornerCloseReveal,
    on_press: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    let rest = modal_corner_close_fill(p);
    let hover = if p.glass {
        css_mix(p.foreground, super::scale::UI_HOVER_WASH_ALPHA, rest)
    } else {
        css_mix(
            p.foreground,
            0.08 + super::scale::UI_HOVER_WASH_ALPHA,
            p.solid_surface,
        )
    };
    let close = div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label("Close")
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(hsla(p.hairline))
        .bg(hsla(rest))
        .cursor_pointer()
        .on_press(cx, on_press)
        .child(modal_icon(MODAL_CORNER_CLOSE_ICON, 14.0, p.foreground));
    match reveal {
        ModalCornerCloseReveal::Shown => close.hover(move |style| style.bg(hsla(hover))),
        ModalCornerCloseReveal::Hidden => close.opacity(0.0),
    }
}

/// The corner X's fill at rest.
///
/// CDXC:Theming 2026-11-20: under glass the X is the dialog's theme colour lifted (`lifted_menu_fill`, nearly opaque since half of it sits outside the card), not a dark disc of the theme chrome. Glass off, unchanged.
pub(crate) fn modal_corner_close_fill(p: &ModalPalette) -> gpui::Rgba {
    if p.glass {
        p.lifted_menu_fill()
    } else {
        css_mix(p.foreground, 0.08, p.solid_surface)
    }
}

/// When [`modal_corner_close_button`] shows.
pub(crate) enum ModalCornerCloseReveal {
    Shown,
    Hidden,
}

const MODAL_CORNER_CLOSE_FADE_IN: std::time::Duration = std::time::Duration::from_millis(140);
const MODAL_CORNER_CLOSE_FADE_OUT: std::time::Duration = std::time::Duration::from_millis(180);

/// The corner X fading in when the pointer comes near the top and out when it leaves, from
/// wherever the last fade had got to, so a quick back and forth never jumps.
///
/// CDXC:Onboarding 2026-12-12 DECISION:
/// User, on How Ghostex works: "i also want it to animate nicely please". The X fades in (140ms, ease-out) and out (180ms, ease-in-out) instead of popping, on every app modal so the one X looks the same everywhere. It takes clicks from the first frame of its fade. Reduce Motion shows and hides it at once.
#[derive(Clone, Copy, Default)]
pub(crate) struct ModalCornerCloseFade {
    shown: bool,
    /// The opacity the current fade started from.
    from: f32,
    /// When the current fade started; `None` when it was set at once.
    since: Option<web_time::Instant>,
}

impl ModalCornerCloseFade {
    pub(crate) fn set(&mut self, shown: bool, reduce_motion: bool) {
        if shown == self.shown {
            return;
        }
        let now = web_time::Instant::now();
        self.from = self.opacity_at(now);
        self.shown = shown;
        self.since = (!reduce_motion).then_some(now);
    }

    fn progress(&self, now: web_time::Instant) -> Option<f32> {
        let since = self.since?;
        let duration = if self.shown {
            MODAL_CORNER_CLOSE_FADE_IN
        } else {
            MODAL_CORNER_CLOSE_FADE_OUT
        };
        let t = now.saturating_duration_since(since).as_secs_f32() / duration.as_secs_f32();
        (t < 1.0).then_some(t)
    }

    fn opacity_at(&self, now: web_time::Instant) -> f32 {
        let target = if self.shown { 1.0 } else { 0.0 };
        let Some(t) = self.progress(now) else {
            return target;
        };
        let eased = if self.shown {
            gpui::ease_out_quint()(t)
        } else {
            gpui::ease_in_out(t)
        };
        self.from + (target - self.from) * eased
    }

    /// The X's opacity for this frame, asking for the next one while it fades.
    pub(crate) fn opacity(&self, window: &mut Window) -> f32 {
        let now = web_time::Instant::now();
        if self.progress(now).is_some() {
            window.request_animation_frame();
        }
        self.opacity_at(now)
    }

    /// The reveal to draw the X with: shown while any of it is visible, so it fades out drawn.
    pub(crate) fn reveal(opacity: f32) -> ModalCornerCloseReveal {
        if opacity > 0.0 {
            ModalCornerCloseReveal::Shown
        } else {
            ModalCornerCloseReveal::Hidden
        }
    }
}

const MODAL_CORNER_CLOSE_ICON: &str = "modals/kit/x.svg";

/// A dialog that draws inside the main window (window/in_window_modal.rs): it never resizes or
/// removes the window it is in.
#[cfg_attr(ghostex_web, allow(dead_code))]
pub(crate) trait InWindowModal: ModalCornerClose {
    /// Called each time the dialog draws, with the most it may take. Returns its width, and its
    /// height unless it is as high as its content.
    fn take_room(&mut self, room: gpui::Size<Pixels>) -> (Pixels, Option<Pixels>);
}

/// The hover-only close button a native app modal's window frame draws in its top-right corner
/// (window/modal_window_frame.rs).
pub(crate) trait ModalCornerClose: Render {
    /// Opt in per view, because a compact dialog and a full editor can share a modal kind.
    const RESIZE_MIN: Option<(f32, f32)> = None;
    /// Closes the modal the way its Escape key does.
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>);

    /// Most dialogs treat an allowed click outside the same as an explicit close.
    fn close_on_click_away(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_from_corner(window, cx);
    }

    /// False while the modal must stay open (first-run onboarding before a project exists) or when
    /// it draws its own close button in that corner.
    fn shows_corner_close(&self, _cx: &App) -> bool {
        true
    }

    /// True when the X shows without the pointer in the top band: an extension modal's page is a
    /// CEF view that takes every pointer move, so the band never sees one (window/modal_host.rs).
    fn always_shows_corner_close(&self, _cx: &App) -> bool {
        false
    }

    /// True while a click away must leave the modal open (an unsaved form, a hotkey being
    /// recorded). Read only by the modals that close on click-away
    /// (`popup_dismissal::close_app_modal_on_click_away`).
    fn keeps_open_on_click_away(&self, _window: &Window, _cx: &App) -> bool {
        false
    }
}
