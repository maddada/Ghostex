//! The rail's fold: the pinned icons that stay tucked away behind the rail's arrow until it is
//! clicked. When it opens and closes by itself, and the arrow, which is its pin while it is open,
//! and the second column it draws. Which icons stay in view is gx-core's (`RAIL_KEPT_SETTINGS_KEY`, with the decision).

use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FocusHandle, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Task, Window, deferred, div,
    px,
};
use gpui_component::{ElementExt as _, h_flex, v_flex};

use super::model::*;
use super::render::{RAIL_SLOT, rail_drop_slot};
use super::tooltip::RailTooltipExt as _;
use crate::GhostexGpuiApp;
use crate::app::helpers::*;
use crate::app::native_sidebar::appearance::SidebarAppearance;
use crate::app::panel_motion::{PanelFrame, PanelMotion};

/// How long after the last thing that held them the opened icons close: enough for a slip over the
/// rail's edge, and for the way to its second column or to a menu.
const RAIL_FOLD_GRACE: Duration = Duration::from_millis(200);
/// How long a dragged icon rests on the arrow before the rest opens under it.
const RAIL_FOLD_DRAG_DWELL: Duration = Duration::from_millis(400);
/// The arrow's name among the rail's focus handles.
const RAIL_ARROW: &str = "arrow";
/// Around the icons of the second column.
const RAIL_SPILL_PAD: f32 = 4.0;

/// The fold's state in this window.
#[derive(Default)]
pub(crate) struct RailFold {
    pub(super) open: bool,
    /// They stay open until the button is pressed again, after a restart too (`sidebarRailPinnedOpen`
    /// in the window's saved layout).
    pub(super) pinned: bool,
    motion: PanelMotion,
    /// The rail is hovered, for the hidden sidebar's reveal (host.rs).
    pub(super) rail_hovered: bool,
    /// The pointer is on the rail or on the second column beside it.
    pub(super) pointer_on: bool,
    /// Where the second column is drawn, while it is.
    pub(super) spill_frame: RailBounds,
    /// The panel or card opened last from one of the rail's icons, until it is closed.
    #[cfg(not(ghostex_web))]
    pub(super) card: Option<super::host::RailCard>,
    /// The rail button that had the keyboard before the pointer opened the icons: left there, it
    /// holds nothing.
    focus_before: Option<FocusHandle>,
    /// The wait before the opened icons close, while nothing holds them.
    leaving: Option<Task<()>>,
    /// A dragged icon is on the arrow; the count tells its wait from an earlier one.
    drag_waiting: bool,
    drag_wait: u64,
}

/// What can hold the opened icons.
#[derive(Clone, Copy, Default)]
struct RailFoldHolds {
    /// A menu of the rail's: any right-click menu, ⋯ and what opens from its rows, Remote screen.
    menu: bool,
    /// A panel of ⋯'s, or the Theme editor beside its button.
    card: bool,
    drag: bool,
    window_active: bool,
    pointer: bool,
    /// The keyboard is on a button of the rail.
    focus: bool,
}

impl RailFoldHolds {
    /// What belongs to the rail holds in any case (some of it is a window of its own, which takes
    /// the main window's focus), the pointer and the keyboard only in the window in use.
    fn any(self) -> bool {
        self.menu || self.card || self.drag || (self.window_active && (self.pointer || self.focus))
    }
}

#[test]
fn rail_fold_is_held_by_what_belongs_to_it_and_by_use_of_its_window() {
    let none = RailFoldHolds::default();
    let active = RailFoldHolds {
        window_active: true,
        ..none
    };
    assert!(!none.any() && !active.any());
    for used in [
        RailFoldHolds {
            pointer: true,
            ..none
        },
        RailFoldHolds {
            focus: true,
            ..none
        },
    ] {
        assert!(!used.any());
        assert!(
            RailFoldHolds {
                window_active: true,
                ..used
            }
            .any()
        );
    }
    for own in [
        RailFoldHolds { menu: true, ..none },
        RailFoldHolds { card: true, ..none },
        RailFoldHolds { drag: true, ..none },
    ] {
        assert!(own.any());
    }
}

impl RailFold {
    /// As the window's saved layout left it.
    #[cfg(not(ghostex_web))]
    pub(super) fn restored(pinned: bool) -> Self {
        Self {
            open: pinned,
            pinned,
            ..Self::default()
        }
    }

    /// This frame's slide, from 0 (closed) to 1 (open).
    pub(super) fn sample(&mut self, reduce_motion: bool) -> PanelFrame {
        self.motion
            .sample(self.open, 1.0, 0.0, reduce_motion, web_time::Instant::now())
    }
}

impl GhostexGpuiApp {
    /// The hidden sidebar must not float out now: a menu of the rail's is open (its reasons are on
    /// `hold_sidebar_rail_reveal_for_menu` in host.rs), or the rail's other icons are, for as long
    /// as they stay. Icons pinned open stay for good, so they hold nothing. The panel of what
    /// a Space holds (native_sidebar/flow/space_panel.rs) is where the sidebar would come.
    pub(crate) fn sidebar_rail_holds_reveal(&self) -> bool {
        #[cfg(not(ghostex_web))]
        if self.native_sidebar.flow.space_panel.is_some() {
            return true;
        }
        (self.sidebar_rail.fold.open && !self.sidebar_rail.fold.pinned)
            || self.sidebar_rail_has_menu()
    }

    fn sidebar_rail_has_menu(&self) -> bool {
        self.native_sidebar
            .menu
            .as_ref()
            .is_some_and(|menu| menu.rail)
    }

    fn open_sidebar_rail_fold(&mut self, cx: &mut Context<Self>) {
        if self.sidebar_rail.fold.open {
            return;
        }
        self.sidebar_rail.fold.open = true;
        #[cfg(not(ghostex_web))]
        self.hold_sidebar_rail_reveal_for_menu(cx);
        #[cfg(ghostex_web)]
        self.web_close_floating_reveal(cx);
        cx.notify();
    }

    pub(super) fn close_sidebar_rail_fold(&mut self, cx: &mut Context<Self>) {
        let fold = &mut self.sidebar_rail.fold;
        if !fold.open {
            return;
        }
        fold.open = false;
        let was_pinned = std::mem::take(&mut fold.pinned);
        fold.leaving = None;
        if was_pinned {
            self.persist_shell_layout_state();
        }
        // The Account usage switch may leave under the pointer, which then never leaves it.
        self.set_sidebar_rail_usage_hovered(false, cx);
        cx.notify();
    }

    /// Whether something keeps the opened icons out now.
    fn sidebar_rail_fold_held(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        #[cfg(not(ghostex_web))]
        let card = self.sidebar_rail_card_open();
        #[cfg(ghostex_web)]
        let card = false;
        let focus = self
            .sidebar_rail
            .focused(window)
            .is_some_and(|focus| self.sidebar_rail.fold.focus_before != Some(focus));
        RailFoldHolds {
            menu: self.sidebar_rail_has_menu(),
            card,
            drag: cx.has_active_drag(),
            #[cfg(not(ghostex_web))]
            window_active: window.is_window_active() || self.floating_rail_out(),
            #[cfg(ghostex_web)]
            window_active: window.is_window_active(),
            pointer: self.sidebar_rail.fold.pointer_on,
            focus,
        }
        .any()
    }

    /// Called with every draw of the window and as the pointer comes and goes: all that can hold
    /// the opened icons redraws the window when it ends. They close `RAIL_FOLD_GRACE` after the
    /// last of it did, unless something holds them again by then.
    ///
    /// CDXC:Sidebar 2026-12-30 DECISION:
    /// User: "for the stuff here in the rail please keep them expanded as long as i keep hovering on the rail and collapse them right after i stop interacting with the rail or with stuff related to the rail like the context menus or the 3 dots menu there (or if menus about stuff that's below that expand is open we keep it expanded basically) / i hate that rail remains expanded for very long needlessly". So a pick closes nothing while the pointer stays on the rail. Supersedes the close after a pick and the 8 seconds of 2026-12-22 (gx-core `RAIL_KEPT_SETTINGS_KEY`).
    pub(super) fn settle_sidebar_rail_fold(&mut self, window: &Window, cx: &mut Context<Self>) {
        let RailFold { open, pinned, .. } = self.sidebar_rail.fold;
        if !open || pinned || self.sidebar_rail_fold_held(window, cx) {
            self.sidebar_rail.fold.leaving = None;
            return;
        }
        if self.sidebar_rail.fold.leaving.is_some() {
            return;
        }
        self.sidebar_rail.fold.leaving = Some(cx.spawn_in(window, async move |app, cx| {
            cx.background_executor().timer(RAIL_FOLD_GRACE).await;
            let _ = cx.update(|window, cx| {
                app.update(cx, |app, cx| {
                    app.sidebar_rail.fold.leaving = None;
                    if !app.sidebar_rail.fold.pinned && !app.sidebar_rail_fold_held(window, cx) {
                        app.close_sidebar_rail_fold(cx);
                    }
                })
            });
        }));
    }

    /// Follows the pointer onto and off the rail and its second column.
    ///
    /// CDXC:Sidebar 2026-12-30 WHY:
    /// By its place, not with `on_hover`: that also ends while the pointer rests there, at a key press, over a button that occludes the rail (Toggle sidebar on Windows) and under a menu.
    pub(super) fn render_sidebar_rail_pointer_watch(&self, cx: &mut Context<Self>) -> AnyElement {
        let rail = self.sidebar_rail.frame.clone();
        let spill = self.sidebar_rail.fold.spill_frame.clone();
        let app = cx.weak_entity();
        let note = std::rc::Rc::new(
            move |at: Option<gpui::Point<gpui::Pixels>>,
                  window: &mut Window,
                  cx: &mut gpui::App| {
                let on = at.is_some_and(|at| {
                    // The rail's column runs on over its frame, to the window's top.
                    rail.get().is_some_and(|rail| {
                        (rail.left()..rail.right()).contains(&at.x)
                            && (px(0.0)..rail.bottom()).contains(&at.y)
                    }) || spill.get().is_some_and(|spill| spill.contains(&at))
                });
                let _ = app.update(cx, |app, cx| {
                    if app.sidebar_rail.fold.pointer_on != on {
                        app.sidebar_rail.fold.pointer_on = on;
                        app.settle_sidebar_rail_fold(window, cx);
                    }
                });
            },
        );
        gpui::canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let down = note.clone();
                let left = note.clone();
                window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, window, cx| {
                    if phase == gpui::DispatchPhase::Capture {
                        note(Some(event.position), window, cx);
                    }
                });
                window.on_mouse_event(move |event: &gpui::MouseDownEvent, phase, window, cx| {
                    if phase == gpui::DispatchPhase::Capture {
                        down(Some(event.position), window, cx);
                    }
                });
                window.on_mouse_event(move |event: &gpui::MouseExitEvent, phase, window, cx| {
                    if phase == gpui::DispatchPhase::Capture {
                        // Windows also reports a leave onto the window's own drag band, which the
                        // rail's top is.
                        let at = cfg!(target_os = "windows").then_some(event.position);
                        left(at, window, cx);
                    }
                });
            },
        )
        .absolute()
        .size_0()
        .into_any_element()
    }

    /// The button's press: opens the icons, then pins them open, then folds them.
    fn press_sidebar_rail_fold(
        &mut self,
        event: &gpui::ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.sidebar_rail.fold.open {
            self.sidebar_rail.fold.focus_before = None;
            if matches!(event, gpui::ClickEvent::Keyboard(_)) {
                // A screen reader presses it without the keyboard on it.
                self.sidebar_rail
                    .focus_handle(RAIL_ARROW, cx)
                    .focus(window, cx);
            } else {
                self.sidebar_rail.fold.focus_before = self.sidebar_rail.focused(window);
            }
            self.open_sidebar_rail_fold(cx);
            return;
        }
        let fold = &mut self.sidebar_rail.fold;
        if fold.pinned {
            self.close_sidebar_rail_fold(cx);
        } else {
            fold.pinned = true;
            self.persist_shell_layout_state();
            cx.notify();
        }
    }

    /// The dragged icon was dropped, so a wait it left on the arrow opens nothing.
    pub(super) fn end_sidebar_rail_drag_wait(&mut self) {
        self.sidebar_rail.fold.drag_waiting = false;
        self.sidebar_rail.fold.drag_wait += 1;
    }

    /// A dragged icon moved while the arrow shows: resting on it opens the rest.
    fn sidebar_rail_dragged_over_arrow(
        &mut self,
        over: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let fold = &mut self.sidebar_rail.fold;
        if fold.drag_waiting == over {
            return;
        }
        fold.drag_waiting = over;
        fold.drag_wait += 1;
        if !over || fold.open {
            return;
        }
        let wait = fold.drag_wait;
        self.sidebar_rail.fold.focus_before = self.sidebar_rail.focused(window);
        cx.spawn(async move |app, cx| {
            cx.background_executor().timer(RAIL_FOLD_DRAG_DWELL).await;
            let _ = app.update(cx, |app, cx| {
                if app.sidebar_rail.fold.drag_wait != wait {
                    return;
                }
                app.sidebar_rail.fold.drag_waiting = false;
                if cx.has_active_drag() {
                    app.open_sidebar_rail_fold(cx);
                }
            });
        })
        .detach();
    }

    /// The button between the icons that stay and the tucked away ones: `hidden` of them, `dot`
    /// while one of those needs the user. The arrow while they are tucked away, the pin while they
    /// are open. A rail pin dropped on it goes last among the ones that stay.
    ///
    /// CDXC:Sidebar 2026-12-27 DECISION:
    /// User: "pls for the rail, let's make the "Show X more" turn into pin when it's clicked on again when they are expanded / and remove the pin button pls". One button in one place: the first click opens the icons, the second pins them open, the next folds them, and its tooltip names what the next click does. It is no menu, so a second click does not close it. Supersedes the 2026-12-22 pin at the end of the opened icons.
    pub(super) fn render_sidebar_rail_arrow(
        &self,
        hidden: usize,
        dot: bool,
        slide: PanelFrame,
        drop_target: RailDropTarget,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let RailFold { open, pinned, .. } = self.sidebar_rail.fold;
        let label = if pinned {
            ghostex_i18n::tr("Show fewer").to_string()
        } else if open {
            ghostex_i18n::tr("Keep open").to_string()
        } else if hidden == 0 {
            ghostex_i18n::tr("Show more").to_string()
        } else {
            ghostex_i18n::tr_args("Show {count} more", &[("count", &hidden.to_string())])
        };
        let selected = appearance.selected;
        let hover = if pinned { selected } else { appearance.hover };
        let tooltip = label.clone();
        // The arrow fades into the pin, and back, as the icons slide.
        let opened = slide.extent.clamp(0.0, 1.0);
        let icon = |path: &'static str, opacity: f32| {
            (opacity > 0.0).then(|| {
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(opacity)
                    .child(titlebar_svg_icon(path, RAIL_ICON, appearance.chrome_icon))
            })
        };
        let arrow = rail_plain_button(
            "ghostex-gpui-sidebar-rail-arrow",
            &self.sidebar_rail.focus_handle(RAIL_ARROW, cx),
            appearance,
        )
        .role(gpui::Role::Button)
        .aria_label(label)
        .aria_expanded(open)
        .when(pinned, |button| button.bg(selected))
        .hover(move |button| button.bg(hover))
        .children(icon("titlebar/chevron-down.svg", 1.0 - opened))
        .children(icon(
            if pinned {
                "titlebar/pin-filled.svg"
            } else {
                "titlebar/pin-outline.svg"
            },
            opened,
        ))
        .when(dot && !open, |button| button.child(rail_attention_dot()))
        .on_click(cx.listener(|app, event, window, cx| {
            cx.stop_propagation();
            app.press_sidebar_rail_fold(event, window, cx);
        }))
        // Escape folds what is only open for a while; pinned, the press does.
        .on_key_down(cx.listener(|app, event: &gpui::KeyDownEvent, _, cx| {
            let fold = &app.sidebar_rail.fold;
            if event.keystroke.key == "escape" && fold.open && !fold.pinned {
                cx.stop_propagation();
                app.close_sidebar_rail_fold(cx);
            }
        }))
        .on_mouse_down(gpui::MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .when(!cfg!(ghostex_web), |button| {
            button.on_drag_move(cx.listener(
                |app, event: &gpui::DragMoveEvent<DraggedRailItem>, window, cx| {
                    let over = event.bounds.contains(&event.event.position);
                    app.sidebar_rail_dragged_over_arrow(over, window, cx);
                },
            ))
        })
        .rail_tooltip(
            move |window, cx| {
                crate::app::native_sidebar::link_chips::sidebar_style_tooltip(
                    tooltip.clone(),
                    window,
                    cx,
                )
            },
            cx,
        )
        .into_any_element();
        rail_drop_slot(arrow, Some(drop_target), cx)
    }

    /// The opened icons a short window has no room for in the rail, in columns beside it, level
    /// with the first opened icon (`top`) where they fit. Drawn over the sidebar or the work area,
    /// so no icon that stays has to move.
    pub(super) fn render_sidebar_rail_spill(
        &self,
        entries: Vec<RailEntry>,
        frame: PanelFrame,
        top: f32,
        rail_height: f32,
        window: &Window,
    ) -> Option<AnyElement> {
        if entries.is_empty() {
            return None;
        }
        let room = (rail_height - 2.0 * (RAIL_GAP + RAIL_SPILL_PAD)).max(RAIL_SLOT);
        let mut columns: Vec<(f32, Vec<AnyElement>)> = vec![(0.0, Vec::new())];
        for entry in entries {
            if columns
                .last()
                .is_some_and(|(height, _)| *height + entry.height > room)
            {
                columns.push((0.0, Vec::new()));
            }
            if let Some((height, buttons)) = columns.last_mut() {
                *height += entry.height;
                buttons.push(entry.button);
            }
        }
        let height = columns
            .iter()
            .map(|(height, _)| *height)
            .fold(0.0, f32::max)
            + 2.0 * RAIL_SPILL_PAD;
        let top = (top - RAIL_SPILL_PAD)
            .min(rail_height - height - RAIL_GAP)
            .max(RAIL_GAP);
        let radius = px(RAIL_BUTTON_RADIUS + RAIL_SPILL_PAD);
        let spill_frame = self.sidebar_rail.fold.spill_frame.clone();
        let fill = titlebar_popup_menu_background();
        let backdrop = floating_glass_active(window)
            .then(|| {
                floating_glass_backdrop(
                    gpui::Corners::all(radius),
                    fill,
                    chrome_uses_light_appearance(),
                )
            })
            .flatten();
        let columns = columns
            .into_iter()
            .map(|(_, buttons)| v_flex().children(buttons));
        Some(
            deferred(
                div()
                    .id("ghostex-gpui-sidebar-rail-spill")
                    .absolute()
                    .left(px(RAIL_WIDTH + 3.0))
                    .top(px(top))
                    .occlude()
                    .rounded(radius)
                    .shadow_lg()
                    .opacity(frame.extent)
                    .when(backdrop.is_none(), |spill| spill.bg(fill))
                    .children(backdrop)
                    .child(crate::app::element::page_cover())
                    .on_prepaint(move |rect, _, _| spill_frame.set(Some(rect)))
                    .child(
                        h_flex()
                            .items_start()
                            .gap(px(RAIL_GAP))
                            .p(px(RAIL_SPILL_PAD))
                            .children(columns),
                    ),
            )
            // Under the rail's menus.
            .with_priority(15)
            .into_any_element(),
        )
    }
}

/// A rail button without a pin of its own. Tab reaches it, since the icons it handles are out of
/// reach until it is pressed; a click leaves the focus where it was, such as in the chat box.
fn rail_plain_button(
    id: &'static str,
    focus: &FocusHandle,
    appearance: &SidebarAppearance,
) -> gpui::Stateful<gpui::Div> {
    let ring = appearance.ring;
    div()
        .id(id)
        .track_focus(focus)
        .focus_visible(move |button| {
            button.shadow(crate::app::native_sidebar::focus_order::sidebar_focus_ring(
                ring, 1., true,
            ))
        })
        .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
            window.prevent_default();
        })
        .relative()
        .flex_shrink_0()
        .size(px(RAIL_BUTTON))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(RAIL_BUTTON_RADIUS))
        .cursor_default()
}

/// The small dot on a button with something that needs the user.
pub(super) fn rail_attention_dot() -> AnyElement {
    div()
        .absolute()
        .right(px(4.0))
        .bottom(px(4.0))
        .size(px(7.0))
        .rounded_full()
        .bg(gpui::rgb(
            crate::app::native_sidebar::status::APPROVAL_COLOR,
        ))
        .into_any_element()
}

/// Content of `height` clipped to `extent` (0 to 1) of it. The end that stays in place is its top,
/// or its bottom with `from_bottom`.
pub(super) fn rail_fold_clip(
    children: Vec<AnyElement>,
    height: f32,
    extent: f32,
    from_bottom: bool,
) -> AnyElement {
    let inner = v_flex()
        .absolute()
        .left_0()
        .w_full()
        .h(px(height))
        .items_center()
        .children(children);
    div()
        .relative()
        .flex_shrink_0()
        .w_full()
        .h(px(height * extent.clamp(0.0, 1.0)))
        .overflow_hidden()
        .child(if from_bottom {
            inner.bottom_0()
        } else {
            inner.top_0()
        })
        .into_any_element()
}
