//! The rail buttons' tooltips: drawn beside the button in the main window, or in the floating
//! sidebar's window while that covers the place beside the rail.
//!
//! CDXC:Sidebar 2026-12-22 WHY:
//! The hover sidebar floats in a pop-up window of its own (floating_reveal/window.rs) and comes out before a tooltip is due, so a tooltip drawn in the main window came up underneath it (GitHub #2076). While that panel is out, the rail hands its tooltip to the panel's own tooltip overlay, at the button's place in the panel's coordinates. The panel's window never sees the pointer on the rail, so its overlay cannot run the show delay (it checks the pointer) and the rail keeps the time itself. When the floating panel is drawn inside the main window instead, the tooltip's `deferred` priority puts it on top and this can go, along with `hold_sidebar_rail_reveal_for_menu` (host.rs). The web build already draws its panel that way, so it keeps the plain managed tooltip.

use gpui::{AnyView, App, Context, StatefulInteractiveElement, Window};
use gpui_component::ElementExt;
use gpui_component::tooltip::ManagedTooltipPlacement;

use crate::GhostexGpuiApp;

#[cfg(ghostex_web)]
pub(super) trait RailTooltipExt: StatefulInteractiveElement + ElementExt + Sized {
    /// The button's tooltip, to its right.
    fn rail_tooltip(
        self,
        build: impl Fn(&mut Window, &mut App) -> AnyView + 'static,
        _cx: &mut Context<GhostexGpuiApp>,
    ) -> Self {
        use gpui_component::tooltip::ManagedTooltipExt as _;
        self.managed_tooltip_with_placement(ManagedTooltipPlacement::Right, build)
    }
}

#[cfg(ghostex_web)]
impl<E: StatefulInteractiveElement + ElementExt> RailTooltipExt for E {}

#[cfg(not(ghostex_web))]
pub(super) use desktop::RailTooltipExt;
#[cfg(not(ghostex_web))]
pub(crate) use desktop::RailTooltipState;

#[cfg(not(ghostex_web))]
mod desktop {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use gpui::{AnyWindowHandle, Bounds, MouseButton, Pixels, Task};
    use gpui_component::Root;
    use gpui_component::tooltip::TooltipDefaults;

    use super::*;

    type BuildTooltip = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;

    /// The tooltip of the rail button under the pointer.
    struct HoveredTooltip {
        /// The button, in the main window.
        bounds: Bounds<Pixels>,
        build: BuildTooltip,
        /// When it shows.
        due: Instant,
    }

    #[derive(Default)]
    pub(crate) struct RailTooltipState {
        hovered: Option<HoveredTooltip>,
        /// A rail tooltip was up until just now, so the next button's shows without the delay.
        warm_until: Option<Instant>,
        /// The pending move into the window that shows it.
        placing: Option<Task<()>>,
    }

    pub(in crate::app::sidebar_rail) trait RailTooltipExt:
        StatefulInteractiveElement + ElementExt + Sized
    {
        /// The button's tooltip, to its right.
        fn rail_tooltip(
            self,
            build: impl Fn(&mut Window, &mut App) -> AnyView + 'static,
            cx: &mut Context<GhostexGpuiApp>,
        ) -> Self {
            let build: BuildTooltip = Rc::new(build);
            let bounds: Rc<Cell<Bounds<Pixels>>> = Rc::default();
            let painted = bounds.clone();
            self.on_prepaint(move |bounds, _, _| painted.set(bounds))
                .on_hover(cx.listener(move |app, hovered: &bool, window, cx| {
                    if *hovered {
                        app.enter_sidebar_rail_tooltip(bounds.get(), build.clone(), window, cx);
                    } else {
                        app.leave_sidebar_rail_tooltip(bounds.get(), window, cx);
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, window, cx| {
                        app.drop_sidebar_rail_tooltip(cx);
                        Root::hide_tooltip(window, cx);
                    }),
                )
        }
    }

    impl<E: StatefulInteractiveElement + ElementExt> RailTooltipExt for E {}

    fn show(
        bounds: Bounds<Pixels>,
        build: BuildTooltip,
        delay: Option<Duration>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(overlay) = Root::tooltip_overlay(window, cx) else {
            return;
        };
        let request = gpui_base::TooltipRequest::new(bounds, move |window, cx| build(window, cx))
            .managed_placement(ManagedTooltipPlacement::Right);
        let request = match delay {
            Some(delay) => request.with_show_delay(delay),
            None => request,
        };
        overlay.update(cx, |overlay, cx| overlay.request_show(request, window, cx));
    }

    fn leave(bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        if let Some(overlay) = Root::tooltip_overlay(window, cx) {
            overlay.update(cx, |overlay, cx| {
                overlay.request_hide_for(bounds, false, window, cx);
            });
        }
    }

    impl GhostexGpuiApp {
        /// The floating panel's window and `bounds` in its coordinates, while the panel sits
        /// beside the rail and reaches up to the button. A button above it (the panel hangs under
        /// the header on Windows and Linux) has nothing covering its tooltip. The untyped handle:
        /// updating through `WindowHandle<Root>` leases the Root that `Root::tooltip_overlay` reads.
        fn sidebar_rail_tooltip_panel(
            &self,
            bounds: Bounds<Pixels>,
        ) -> Option<(AnyWindowHandle, Bounds<Pixels>)> {
            let panel = self.floating_reveal.panel.as_ref()?;
            // A rail in the panel shows its tooltips there itself.
            if !self.sidebar_layout_collapsed() || panel.content.rail {
                return None;
            }
            let origin =
                self.floating_reveal_frame(panel.width).origin - self.main_window_bounds.origin;
            (bounds.bottom() > origin.y).then(|| {
                (
                    panel.window.into(),
                    Bounds::new(bounds.origin - origin, bounds.size),
                )
            })
        }

        fn enter_sidebar_rail_tooltip(
            &mut self,
            bounds: Bounds<Pixels>,
            build: BuildTooltip,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) {
            let now = Instant::now();
            let state = &mut self.sidebar_rail.tooltip;
            let warm = state.warm_until.take().is_some_and(|until| now < until);
            let due = if warm {
                now
            } else {
                now + TooltipDefaults::global(cx).show_delay()
            };
            state.placing = None;
            state.hovered = Some(HoveredTooltip {
                bounds,
                build: build.clone(),
                due,
            });
            if self.sidebar_rail_tooltip_panel(bounds).is_some() {
                self.place_sidebar_rail_tooltip(cx);
            } else {
                show(bounds, build, None, window, cx);
            }
        }

        fn leave_sidebar_rail_tooltip(
            &mut self,
            bounds: Bounds<Pixels>,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) {
            leave(bounds, window, cx);
            if let Some((panel, bounds)) = self.sidebar_rail_tooltip_panel(bounds) {
                let _ = panel.update(cx, |_, window, cx| leave(bounds, window, cx));
            }
            let state = &mut self.sidebar_rail.tooltip;
            // The next button's enter can come before this one's leave.
            if state
                .hovered
                .as_ref()
                .is_some_and(|hovered| hovered.bounds != bounds)
            {
                return;
            }
            state.placing = None;
            let now = Instant::now();
            if state
                .hovered
                .take()
                .is_some_and(|hovered| hovered.due <= now)
            {
                state.warm_until = Some(now + TooltipDefaults::global(cx).grace_period());
            }
        }

        /// A press on a rail button, or a menu opening from one, ends its tooltip until the
        /// pointer comes back to it.
        pub(in crate::app::sidebar_rail) fn drop_sidebar_rail_tooltip(
            &mut self,
            cx: &mut Context<Self>,
        ) {
            let state = &mut self.sidebar_rail.tooltip;
            state.placing = None;
            state.warm_until = None;
            if let Some(hovered) = state.hovered.take()
                && let Some((panel, _)) = self.sidebar_rail_tooltip_panel(hovered.bounds)
            {
                let _ = panel.update(cx, |_, window, cx| Root::hide_tooltip(window, cx));
            }
        }

        /// The floating panel came out: the tooltip of the button under the pointer moves into it,
        /// once the panel has slid open and is wide enough to hold it.
        pub(crate) fn sidebar_rail_tooltip_panel_opened(&mut self, cx: &mut Context<Self>) {
            if self.floating_rail_out() {
                self.sidebar_rail.tooltip = RailTooltipState::default();
                return;
            }
            let open = Instant::now()
                + crate::app::floating_reveal::model::floating_reveal_slide_duration(
                    cx.reduce_motion(),
                );
            if let Some(hovered) = self.sidebar_rail.tooltip.hovered.as_mut() {
                hovered.due = hovered.due.max(open);
                self.place_sidebar_rail_tooltip(cx);
            }
        }

        /// Shows the tooltip of the rail button under the pointer, when it is due, in the window
        /// that is on top beside the rail then. Called again whenever the panel comes or goes.
        pub(crate) fn place_sidebar_rail_tooltip(&mut self, cx: &mut Context<Self>) {
            let Some((bounds, build, due)) = self
                .sidebar_rail
                .tooltip
                .hovered
                .as_ref()
                .map(|hovered| (hovered.bounds, hovered.build.clone(), hovered.due))
            else {
                return;
            };
            self.sidebar_rail.tooltip.placing = Some(cx.spawn(async move |app, cx| {
                // Read on its own, so neither window is updated from inside the app's own update.
                let windows = |app: &Self| {
                    Some((
                        app.main_window_handle?,
                        app.sidebar_rail_tooltip_panel(bounds),
                    ))
                };
                // The main window's own copy would come up under the panel.
                if let Ok(Some((main, Some(_)))) = app.read_with(cx, |app, _| windows(app)) {
                    let _ = main.update(cx, |_, window, cx| Root::hide_tooltip(window, cx));
                }
                cx.background_executor()
                    .timer(due.saturating_duration_since(Instant::now()))
                    .await;
                let Ok(Some((main, panel))) = app.read_with(cx, |app, _| windows(app)) else {
                    return;
                };
                let _ = main.update(cx, |_, window, cx| {
                    // A button removed under the pointer never reports its leave.
                    if window.tooltips_suppressed() || !bounds.contains(&window.mouse_position()) {
                        return;
                    }
                    match panel {
                        Some((panel, bounds)) => {
                            let _ = panel.update(cx, |_, window, cx| {
                                show(bounds, build, Some(Duration::ZERO), window, cx)
                            });
                        }
                        None => show(bounds, build, Some(Duration::ZERO), window, cx),
                    }
                });
            }));
        }
    }
}
