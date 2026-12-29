//! The rail's fold: the pinned icons that stay tucked away behind the rail's arrow until it is
//! clicked. When it opens and closes by itself, and the arrow, which is its pin while it is open,
//! and the second column it draws. Which icons stay in view is gx-core's (`RAIL_KEPT_SETTINGS_KEY`, with the decision).

use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, deferred, div, px,
};
use gpui_component::{h_flex, v_flex};

use super::model::*;
use super::render::{RAIL_SLOT, rail_drop_slot};
use super::tooltip::RailTooltipExt as _;
use crate::GhostexGpuiApp;
use crate::app::helpers::*;
use crate::app::native_sidebar::appearance::SidebarAppearance;
use crate::app::panel_motion::{PanelFrame, PanelMotion};

/// How long the pointer is off the rail before the opened icons close by themselves.
const RAIL_FOLD_CLOSE_AFTER: Duration = Duration::from_secs(8);
/// How often an open fold checks whether it is still in use.
const RAIL_FOLD_TICK: Duration = Duration::from_millis(250);
/// How long a dragged icon rests on the arrow before the rest opens under it.
const RAIL_FOLD_DRAG_DWELL: Duration = Duration::from_millis(400);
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
    /// The pointer is on the rail, or on the second column beside it.
    pub(super) rail_hovered: bool,
    pub(super) spill_hovered: bool,
    /// Since when nothing has held the fold open.
    idle_since: Option<web_time::Instant>,
    /// Counts openings, so the watch of an earlier one ends.
    watch: u64,
    /// A dragged icon is on the arrow; the count tells its wait from an earlier one.
    drag_waiting: bool,
    drag_wait: u64,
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
    /// `hold_sidebar_rail_reveal_for_menu` in host.rs), or the rail's other icons are, for the few
    /// seconds they stay. Icons pinned open stay for good, so they hold nothing. The panel of what
    /// a Space holds (native_sidebar/flow/space_panel.rs) is where the sidebar would come, and so is
    /// the Updates list (islands/update_sign.rs).
    pub(crate) fn sidebar_rail_holds_reveal(&self) -> bool {
        #[cfg(not(ghostex_web))]
        if self.native_sidebar.flow.space_panel.is_some() || self.flow_update_list_beside_rail() {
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
        self.watch_sidebar_rail_fold(cx);
        cx.notify();
    }

    pub(super) fn close_sidebar_rail_fold(&mut self, cx: &mut Context<Self>) {
        let fold = &mut self.sidebar_rail.fold;
        if !fold.open {
            return;
        }
        fold.open = false;
        let was_pinned = std::mem::take(&mut fold.pinned);
        fold.spill_hovered = false;
        fold.watch += 1;
        if was_pinned {
            self.persist_shell_layout_state();
        }
        // The Account usage switch may leave under the pointer, which then never leaves it.
        self.set_sidebar_rail_usage_hovered(false, cx);
        cx.notify();
    }

    /// Something was picked on the rail or in ⋯: the opened icons are done, unless pinned open.
    pub(super) fn sidebar_rail_picked(&mut self, cx: &mut Context<Self>) {
        if !self.sidebar_rail.fold.pinned {
            self.close_sidebar_rail_fold(cx);
        }
    }

    /// Closes the fold once nothing has held it for `RAIL_FOLD_CLOSE_AFTER`: not the pointer on
    /// it, a drag, or a menu of the rail's.
    fn watch_sidebar_rail_fold(&mut self, cx: &mut Context<Self>) {
        self.sidebar_rail.fold.idle_since = None;
        self.sidebar_rail.fold.watch += 1;
        let watch = self.sidebar_rail.fold.watch;
        cx.spawn(async move |app, cx| {
            loop {
                cx.background_executor().timer(RAIL_FOLD_TICK).await;
                let watching = app.update(cx, |app, cx| {
                    let has_menu = app.sidebar_rail_has_menu();
                    let fold = &mut app.sidebar_rail.fold;
                    if fold.watch != watch {
                        return false;
                    }
                    if fold.rail_hovered || fold.spill_hovered || has_menu || cx.has_active_drag() {
                        fold.idle_since = None;
                        return true;
                    }
                    let since = *fold.idle_since.get_or_insert_with(web_time::Instant::now);
                    if since.elapsed() < RAIL_FOLD_CLOSE_AFTER {
                        return true;
                    }
                    app.close_sidebar_rail_fold(cx);
                    false
                });
                if !watching.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    /// The button's press: opens the icons, then pins them open, then folds them.
    fn press_sidebar_rail_fold(&mut self, cx: &mut Context<Self>) {
        let fold = &mut self.sidebar_rail.fold;
        if !fold.open {
            self.open_sidebar_rail_fold(cx);
        } else if fold.pinned {
            self.close_sidebar_rail_fold(cx);
        } else {
            fold.pinned = true;
            fold.watch += 1;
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
    fn sidebar_rail_dragged_over_arrow(&mut self, over: bool, cx: &mut Context<Self>) {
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
        let arrow = rail_plain_button("ghostex-gpui-sidebar-rail-arrow", appearance)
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
            .on_click(cx.listener(|app, _, _, cx| {
                cx.stop_propagation();
                app.press_sidebar_rail_fold(cx);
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
                    |app, event: &gpui::DragMoveEvent<DraggedRailItem>, _, cx| {
                        let over = event.bounds.contains(&event.event.position);
                        app.sidebar_rail_dragged_over_arrow(over, cx);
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
        cx: &mut Context<Self>,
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
                    .on_hover(cx.listener(|app, hovered: &bool, _, _| {
                        app.sidebar_rail.fold.spill_hovered = *hovered;
                    }))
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
    appearance: &SidebarAppearance,
) -> gpui::Stateful<gpui::Div> {
    let ring = appearance.ring;
    div()
        .id(id)
        .focusable()
        .tab_stop(true)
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
