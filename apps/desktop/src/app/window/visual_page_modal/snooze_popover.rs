//! Custom… in the page window's Snooze lengths: the app's picker (window/snooze_picker.rs) where the
//! lengths were, in the menu's glass. The menu's host windows never take the keyboard and nothing
//! drawn in the page window can sit above its page, so the picker has a small window of its own.
//! Back puts the menu and its lengths back; a click away only closes the picker.
use super::more_menu::{OpenMoreMenu, menu_ink};
use super::more_menu_panel::{MENU_RADIUS, frame};
use super::{GpuiVisualPageModalWindow, VisualPageModalCommand};
use crate::app::native_chat::child_window::{content_bounds, window_native_view};
use crate::app::window::popup_dismissal::{dismiss_on_focus_loss, observe_main_window_press};
use crate::app::window::popup_frame;
use crate::app::window::snooze_picker::{
    SNOOZE_PICKER_HEIGHT, SNOOZE_PICKER_WIDTH, SnoozePicker, SnoozePickerAnswer, SnoozePickerLook,
};
use ghostex_gx_chat_core::extras::page_menu::PageAction;
use ghostex_gx_protocol::snooze::SnoozeFor;
use gpui::{
    AppContext as _, Bounds, Context, Entity, IntoElement, ParentElement as _, Pixels, Render,
    Styled as _, Subscription, WeakEntity, Window, WindowBounds, WindowOptions, point, px, size,
};
use gpui_component::Root;
use std::rc::Rc;

/// The panel's inset and hairline around the picker, both sides.
const PANEL_INSET: f32 = 14.0;

struct SnoozePopover {
    page: WeakEntity<GpuiVisualPageModalWindow>,
    picker: Entity<SnoozePicker>,
    light: bool,
    was_active: bool,
    _subscriptions: Vec<Subscription>,
}

impl SnoozePopover {
    /// A click away: the picker goes, the page stays.
    fn dismiss(&mut self, cx: &mut Context<Self>) {
        let page = self.page.clone();
        cx.defer(move |cx| {
            let _ = page.update(cx, |page, cx| page.close_window_over(cx));
        });
    }
}

impl Render for SnoozePopover {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        frame("visual-page-snooze-picker", menu_ink(self.light)).child(self.picker.clone())
    }
}

impl GpuiVisualPageModalWindow {
    /// Opens the picker where `lengths` is, its right edge kept beside the menu.
    pub(super) fn open_snooze_popover(&mut self, lengths: Bounds<Pixels>, cx: &mut Context<Self>) {
        let Some(menu) = self.more_menu else {
            return;
        };
        self.close_more_menu(cx);
        let page = cx.entity();
        let light = self.glass.light;
        cx.defer(move |cx| open(page, menu, lengths, light, cx));
    }

    pub(super) fn close_snooze_popover(&mut self, cx: &mut Context<Self>) {
        if let Some(popover) = self.snooze_popover.take() {
            cx.defer(move |cx| {
                let _ = popover.update(cx, |_, window, _| window.remove_window());
            });
        }
    }

    /// Whether a small window that takes the keyboard is open over this page: the picker, or the
    /// Share link popover (window/share_link_popover.rs).
    pub(super) fn has_window_over(&self, cx: &gpui::App) -> bool {
        self.snooze_popover.is_some()
            || crate::app::window::share_link_popover::share_link_popover_is_open(cx)
    }

    /// Closes that window, if there is one, and says whether there was. Escape and a press beside
    /// it close it alone, never this page under it.
    pub(super) fn close_window_over(&mut self, cx: &mut Context<Self>) -> bool {
        if self.snooze_popover.is_none() {
            return crate::app::window::share_link_popover::close_share_link_popover(cx);
        }
        crate::app::window::menu_press::note_menu_closed(super::more_menu::MORE_BUTTON);
        self.close_snooze_popover(cx);
        true
    }

    /// The picker's answer: the picked end snoozes the page, Back shows the lengths again.
    fn snooze_popover_answered(
        &mut self,
        end: Option<i64>,
        menu: OpenMoreMenu,
        cx: &mut Context<Self>,
    ) {
        self.close_snooze_popover(cx);
        if let Some(end) = end {
            self.snooze_page(SnoozeFor::Until(end), cx);
            return;
        }
        self.more_menu = Some(OpenMoreMenu {
            open: Some(PageAction::Snooze),
            ..menu
        });
        self.show_more_menu(cx);
        cx.notify();
    }
}

fn open(
    page: Entity<GpuiVisualPageModalWindow>,
    menu: OpenMoreMenu,
    lengths: Bounds<Pixels>,
    light: bool,
    cx: &mut gpui::App,
) {
    let Ok((bounds, parent, owner)) = menu.parent.update(cx, |_, window, cx| {
        let content = content_bounds(window);
        let panel = size(
            px(SNOOZE_PICKER_WIDTH + PANEL_INSET),
            px(SNOOZE_PICKER_HEIGHT + PANEL_INSET),
        );
        let left = (lengths.right() - panel.width).max(px(8.0));
        let origin = content.origin + point(left, lengths.top());
        (
            Bounds::new(origin, panel),
            window_native_view(window),
            popup_frame::PopupOwner::of(window, cx),
        )
    }) else {
        return;
    };
    let display_id = owner.display_for(bounds, cx);
    let glass = crate::app::helpers::window_glass_active();
    let modal = page.downgrade();
    let opened = cx.open_window(
        WindowOptions {
            kind: popup_frame::menu_window_kind(),
            window_decorations: popup_frame::child_window_decorations(),
            #[cfg(target_os = "linux")]
            x11_parent: Some(menu.parent),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            display_id,
            titlebar: None,
            focus: true,
            show: true,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            app_id: crate::gpui_platform_window_app_id(),
            icon: crate::gpui_platform_window_icon(),
            window_background: if glass {
                gpui::WindowBackgroundAppearance::Blurred
            } else {
                gpui::WindowBackgroundAppearance::Transparent
            },
            ..Default::default()
        },
        move |window, cx| {
            popup_frame::round_popup_window(window, px(MENU_RADIUS), glass);
            crate::app::helpers::apply_frosted_menu_blur(window);
            popup_frame::strip_gpui_popup_window_frame(window);
            if let Some(parent) = parent {
                crate::app::window::attach_gpui_app_modal_window_to_main_window(window, parent);
            }
            let ink = menu_ink(light);
            let look = SnoozePickerLook {
                foreground: ink.foreground,
                muted: ink.muted,
                hover: ink.hover,
                border: ink.border,
                light,
                scale: 1.0,
            };
            let answer_page = modal.clone();
            let answer: SnoozePickerAnswer = Rc::new(move |end, _, cx| {
                let _ =
                    answer_page.update(cx, |page, cx| page.snooze_popover_answered(end, menu, cx));
            });
            let view = cx.new(|cx| {
                let picker = cx.new(|cx| SnoozePicker::new(look, answer, window, cx));
                let subscriptions = vec![
                    cx.observe_window_activation(window, |this: &mut SnoozePopover, window, cx| {
                        if window.is_window_active() {
                            this.was_active = true;
                        } else if this.was_active {
                            dismiss_on_focus_loss(this, window, cx, |this, _, cx| this.dismiss(cx));
                        }
                    }),
                    observe_main_window_press(window, cx, |this: &mut SnoozePopover, _, cx| {
                        this.dismiss(cx)
                    }),
                ];
                SnoozePopover {
                    page: modal,
                    picker,
                    light,
                    was_active: window.is_window_active(),
                    _subscriptions: subscriptions,
                }
            });
            cx.new(|cx| {
                Root::new(view, window, cx)
                    .bordered(false)
                    .bg(gpui::transparent_black())
            })
        },
    );
    page.update(cx, |page, cx| match opened {
        Ok(handle) => page.snooze_popover = Some(handle.into()),
        Err(error) => (page.host)(
            VisualPageModalCommand::Notice {
                level: "warning",
                title: "The page was not snoozed".to_string(),
                message: format!("Ghostex couldn't show the time picker. {error}"),
            },
            cx,
        ),
    });
}
