//! The spring every collapsible panel slides on (panel_motion.rs), on its own so a surface outside
//! the app's panels can slide the same way: the chat's docked Session details column, which the
//! web build draws too.

use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;

use ghostex_islands_core::spring::{GEOM, Params, Spring};
use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, IntoElement, ParentElement as _, Styled as _, div, px};

/// CDXC:Workarea 2026-12-24 DECISION:
/// User: "right now when i collapse it there's a break in the animation near the end before it settles. i love the animations of the actual chat islands but we're not doing great for sidebar itself", "we can even apply this change some how to classic mode too", then "all four": the sidebar, the side panel, the Agents Panel and the bottom panel move on the islands' own spring (`GEOM` in packages/islands-core), in Classic and in Flow, instead of an ease-out tween. Normal is that spring as it is; Slow and Fast stretch it by what they stretched the tween (320 and 120 to 200), for the islands as well (`Scene::pace`), so nothing that moves together moves apart. A toggle on the way turns around with the speed it has.
///
/// CDXC:Workarea 2026-09-24 DECISION:
/// User: "add animations for collapsing and expanding the right/left/bottom sidebars and panels", with reveal and hide "always consistently" the same, then: the Agents Panel animates too, the right side panel is "anchored to the right most side of the window", the bottom command pane's terminal must not show "squeezed then expanding" (it stays hidden and fades in near the end of the opening), and "do same thing for side panel please": the view panel's frame also slides open empty and its view (a native view, the view picker, a sleeping card) fades in near the end, while a web page, which cannot fade with GPUI, fades in right after the slide settles. Then, of the view picker's cards: "i want them to fade in / out when expanding/collapsing this and no jumpiness please", so the picker also stays in a closing panel and fades out over the first half of the slide, and opening content fades in over the last half (it was the last 30%). The system "reduce animations" setting is respected, and there are settings for "none slow normal fast". (Which curve and how long: the decision of 2026-12-24 below.) Off, or macOS Reduce Motion, snaps. After "when we're animating open/close for the sidebar it's flickering because we're hiding then showing the cef right? because if i just move the cef's drag handle there's no issue", a web page the slide only pushes resizes live like a divider drag and is never hidden; only the view panel's own slide hides its page.
///
/// CDXC:Workarea 2026-09-23 WHY:
/// The panel's content keeps the larger of its two sizes for the whole slide and the animating frame clips it, so the panel slides rather than reflowing. Terminals whose bounds move during the slide hold their grid until it settles (`set_grid_resize_held`), and a terminal inside the opening panel (whose bounds never move) resizes once on its second frame. Web pages follow the divider drag instead: a page the slide only pushes (the sidebar, the Agents Panel or the command pane moving beside the view panel) is moved and resized live every frame, because hiding it for the slide and fading it back made the page blink, and dragging the divider already resizes Chromium every frame without trouble, which disproved the per-frame cost worry. Only while the view panel itself slides is its page, which would poke outside the panel's clip, made transparent until the slide settles (`CefBrowser::set_motion_hidden`), because GPUI cannot clip an AppKit child view.
///
/// How long the slide takes by name, in milliseconds; 0 is Off. The spring's own time comes from
/// `panel_motion_pace`. Set from `panelAnimationSpeed` whenever settings load.
static PANEL_MOTION_DURATION_MS: AtomicU16 = AtomicU16::new(200);

/// Reads `panelAnimationSpeed` ("off", "slow", "normal", "fast"); anything else is Normal.
pub(crate) fn refresh_panel_motion_speed(object: &serde_json::Map<String, serde_json::Value>) {
    let millis = match object
        .get("panelAnimationSpeed")
        .and_then(serde_json::Value::as_str)
    {
        Some("off") => 0,
        Some("slow") => 320,
        Some("fast") => 120,
        _ => 200,
    };
    PANEL_MOTION_DURATION_MS.store(millis, Ordering::Relaxed);
}

pub(crate) fn panel_motion_duration() -> Duration {
    Duration::from_millis(u64::from(PANEL_MOTION_DURATION_MS.load(Ordering::Relaxed)))
}

/// How much faster than Normal everything that moves with the panels runs, by the Panel animations
/// setting. Off has no motion to run.
pub(crate) fn panel_motion_pace() -> f32 {
    match PANEL_MOTION_DURATION_MS.load(Ordering::Relaxed) {
        0 => 1.0,
        millis => 200.0 / f32::from(millis),
    }
}

/// The panels' spring: the islands', at the pace of the setting.
pub(crate) fn panel_spring() -> Params {
    Params {
        response: GEOM.response / panel_motion_pace(),
        ..GEOM
    }
}

/// CSS `ease-out`.
#[cfg(any(ghostex_web, not(target_os = "macos")))]
const PANEL_MOTION_EASING: [f32; 4] = [0.0, 0.0, 0.58, 1.0];

/// `progress` (0 to 1) of a drawer that slides by the clock (the Docs drawer off macOS and the web
/// page's floating sidebar, whose animations GPUI runs).
#[cfg(any(ghostex_web, not(target_os = "macos")))]
pub(crate) fn panel_motion_eased(progress: f32) -> f32 {
    bezier(progress.clamp(0.0, 1.0), PANEL_MOTION_EASING)
}

/// The share of the way over which the panel's content fades: the half further open, both opening
/// and closing.
const PANEL_CONTENT_FADE_SHARE: f32 = 0.5;

/// How long a web page takes to fade back in once a slide has settled: the same span the panel's
/// GPUI content fades over at the end of an opening, run after it because the page cannot show
/// until it no longer pokes outside the sliding frame.
pub(crate) fn panel_content_fade_duration() -> Duration {
    panel_motion_duration().mul_f32(PANEL_CONTENT_FADE_SHARE)
}

/// CSS `cubic-bezier(x1, y1, x2, y2)` at `progress`: solve x(u) = progress, then read y(u).
#[cfg(any(ghostex_web, not(target_os = "macos")))]
fn bezier(progress: f32, [x1, y1, x2, y2]: [f32; 4]) -> f32 {
    let sample = |t: f32, a: f32, b: f32| {
        3.0 * (1.0 - t).powi(2) * t * a + 3.0 * (1.0 - t) * t * t * b + t.powi(3)
    };
    let (mut low, mut high) = (0.0_f32, 1.0_f32);
    for _ in 0..20 {
        let mid = (low + high) / 2.0;
        if sample(mid, x1, x2) < progress {
            low = mid;
        } else {
            high = mid;
        }
    }
    sample((low + high) / 2.0, y1, y2)
}

/// The sidebar on its way, while nothing else beside the chats slides.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SidebarSlide {
    pub(crate) opening: bool,
    /// How much of the whole way it has gone, 0 to 1.
    pub(crate) done: f32,
}

/// Each window has a sidebar of its own.
static SIDEBAR_SLIDES: std::sync::Mutex<Vec<(gpui::WindowId, SidebarSlide)>> =
    std::sync::Mutex::new(Vec::new());

pub(crate) fn sidebar_slide(window: &gpui::Window) -> Option<SidebarSlide> {
    let window = window.window_handle().window_id();
    let slides = SIDEBAR_SLIDES.lock().unwrap();
    slides
        .iter()
        .find(|(id, _)| *id == window)
        .map(|(_, slide)| *slide)
}

#[cfg(not(ghostex_web))]
pub(crate) fn set_sidebar_slide(window: &gpui::Window, slide: Option<SidebarSlide>) {
    let window = window.window_handle().window_id();
    let mut slides = SIDEBAR_SLIDES.lock().unwrap();
    slides.retain(|(id, _)| *id != window);
    slides.extend(slide.map(|slide| (window, slide)));
}

/// One frame of a panel: how much of it is on screen, and how big its content is laid out.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct PanelFrame {
    /// The panel's width or height on screen this frame.
    pub(crate) extent: f32,
    /// The size the content is laid out at: the panel's size open, so it never reflows.
    pub(crate) content_extent: f32,
    pub(crate) animating: bool,
    /// Whether it is on its way open.
    pub(crate) opening: bool,
    /// How far open it is, 0 to 1.
    pub(crate) opened: f32,
    /// How far the panel still has to go: what everything beside it is yet to give (above 0) or to
    /// get (below 0).
    pub(crate) remaining: f32,
}

impl PanelFrame {
    fn settled(extent: f32) -> Self {
        Self {
            extent,
            content_extent: extent,
            animating: false,
            opening: false,
            opened: 1.0,
            remaining: 0.0,
        }
    }

    /// The opacity of an opening panel's content: hidden for the first half of the slide and faded
    /// in over the rest, so it is never seen being revealed at a size it is about to leave.
    pub(crate) fn opening_content_opacity(self) -> f32 {
        if !self.animating || !self.opening {
            return 1.0;
        }
        self.content_opacity()
    }

    /// By how far open it is alone, so a slide that turns around goes on from what is on screen.
    fn content_opacity(self) -> f32 {
        ((self.opened - (1.0 - PANEL_CONTENT_FADE_SHARE)) / PANEL_CONTENT_FADE_SHARE)
            .clamp(0.0, 1.0)
    }

    /// The opacity of a closing panel's content that is still drawn (the view picker): faded out
    /// over the first half of the slide, so the frame finishes shutting empty.
    pub(crate) fn closing_content_opacity(self) -> f32 {
        if !self.animating || self.opening {
            return 1.0;
        }
        self.content_opacity()
    }
}

/// The motion of one panel. `sample` is called once per frame with the panel's state; a change of
/// open state sends the spring on its way from whatever is on screen.
#[derive(Debug, Default)]
pub(crate) struct PanelMotion {
    open: Option<bool>,
    /// The panel's size when it was last open, so a close starts from it.
    open_extent: f32,
    /// The size it collapses to (0 for most panels; the command strip's height for the bottom dock,
    /// the narrow column for the sidebar).
    closed_extent: f32,
    spring: Option<Spring>,
    /// When the spring was last stepped; nothing on the frame it was sent on its way from rest.
    sampled: Option<web_time::Instant>,
    /// The way it was last carried along (`carry`).
    carried: Option<Carried>,
    frame: PanelFrame,
}

/// A panel going along with what it is docked in.
#[derive(Clone, Copy, Debug)]
struct Carried {
    nth: u32,
    from: f32,
    target: f32,
    /// How far along the way was when the panel joined it.
    since: f32,
}

/// The first step is a frame long however long that frame took: laying the content out for its new
/// size is not part of the way.
const FIRST_STEP: f32 = 1.0 / 60.0;

/// The time the next frame of a slide shows, in seconds: `shown` is the last frame's and `real` the
/// clock's.
///
/// CDXC:Workarea 2026-12-27 WHY:
/// A frame is on screen for whole refreshes of the display, but the moment it is drawn at wanders by a few milliseconds, and a slide that steps by that moment moves unevenly at an even frame rate. So it steps by the refreshes that passed, however many a frame took, and only leans toward the real time. Always stepping by one refresh, as Flow did, fell behind and leapt whenever frames took two.
#[cfg(not(ghostex_web))]
pub(crate) fn even_time(shown: f64, real: f64, refresh: f64) -> f64 {
    let refreshes = ((real - shown) / refresh).round().max(1.0);
    let next = shown + refreshes * refresh;
    if next - real > refresh * 1.5 {
        // Frames come faster than the display says it refreshes.
        return real.max(shown);
    }
    (next + (real - next) * 0.1).max(shown)
}

impl PanelMotion {
    pub(crate) fn frame(&self) -> PanelFrame {
        self.frame
    }

    /// Stops where it goes, for a layout change the panel should not animate (a dock moving to
    /// the other side, a maximised view).
    pub(crate) fn reset(&mut self) {
        self.spring = None;
        self.open = None;
        self.sampled = None;
        self.carried = None;
        self.frame = PanelFrame::default();
    }

    pub(crate) fn sample(
        &mut self,
        open: bool,
        open_extent: f32,
        closed_extent: f32,
        reduce_motion: bool,
        now: web_time::Instant,
    ) -> PanelFrame {
        let turned = self.aim(open, open_extent, closed_extent);
        let target = self.target(open);
        let still = reduce_motion || panel_motion_duration().is_zero();
        let mut spring = self
            .spring
            .take()
            .filter(|_| !still)
            .unwrap_or_else(|| Spring::new(self.frame.extent, panel_spring()));
        let moved = !spring.settled();
        if still || self.open.is_none() {
            spring.snap(target);
        } else if turned {
            spring.params = panel_spring();
            spring.to(target);
        } else if spring.target != target {
            // Its size changed with it open, or on the way: it goes along.
            spring.follow(target);
        }
        if !turned && !spring.settled() {
            spring.step(match self.sampled {
                Some(last) => now.saturating_duration_since(last).as_secs_f32(),
                None => FIRST_STEP,
            });
        }
        self.sampled = (!turned || moved).then_some(now);
        self.finish(open, spring)
    }

    /// Its frame while the pane it is docked in goes to another width, `done` of the way (0 to 1): it
    /// goes along from the width it has on screen to the one it has there, and comes or goes where
    /// the pane gets or loses the room for it. `nth` tells one way of the pane from the next.
    pub(crate) fn carry(
        &mut self,
        nth: u32,
        done: f32,
        open: bool,
        open_extent: f32,
    ) -> PanelFrame {
        let target = if open { open_extent } else { 0.0 };
        let drawn = self.open.is_some();
        let same = |way: &Carried| way.nth == nth && (way.target - target).abs() < 0.5;
        let way = self
            .carried
            .filter(|way| drawn && same(way))
            .unwrap_or(Carried {
                nth,
                from: if drawn { self.frame.extent } else { target },
                target,
                since: done,
            });
        self.aim(open, open_extent, 0.0);
        self.carried = Some(way);
        self.open = Some(open);
        self.spring = Some(Spring::new(target, panel_spring()));
        self.sampled = None;
        if (way.from - target).abs() < 0.5 {
            self.frame = PanelFrame::settled(target);
            return self.frame;
        }
        let along = ((done - way.since) / (1.0 - way.since).max(0.01)).clamp(0.0, 1.0);
        let extent = way.from + (target - way.from) * along;
        // One that only gets wider or narrower is open all the way.
        let comes_or_goes = way.from <= 0.0 || !open;
        self.frame = PanelFrame {
            extent,
            content_extent: self.open_extent,
            animating: true,
            opening: open,
            opened: if comes_or_goes {
                (extent / self.open_extent.max(1.0)).clamp(0.0, 1.0)
            } else {
                1.0
            },
            remaining: target - extent,
        };
        self.frame
    }

    /// Moves it on to `now` before `sample`, so a panel that turns around keeps going in that frame
    /// instead of standing still for it.
    #[cfg(not(ghostex_web))]
    pub(crate) fn catch_up(&mut self, now: web_time::Instant) {
        if let (Some(spring), Some(last)) = (&mut self.spring, self.sampled) {
            spring.step(now.saturating_duration_since(last).as_secs_f32());
            self.sampled = Some(now);
        }
    }

    /// The same for a panel whose spring somebody else runs, together with what moves beside it
    /// (Ghostex Flow's strip, `Scene::side`).
    #[cfg(not(ghostex_web))]
    pub(crate) fn follow(
        &mut self,
        open: bool,
        open_extent: f32,
        closed_extent: f32,
        spring: Spring,
    ) -> PanelFrame {
        self.aim(open, open_extent, closed_extent);
        self.finish(open, spring)
    }

    /// Whether `open` is news to it: it opens or closes with this frame.
    #[cfg(not(ghostex_web))]
    pub(crate) fn turns(&self, open: bool) -> bool {
        self.open.is_some_and(|before| before != open)
    }

    /// Notes the panel's sizes. Returns whether it opens or closes with this frame.
    fn aim(&mut self, open: bool, open_extent: f32, closed_extent: f32) -> bool {
        if open {
            self.open_extent = open_extent;
        }
        self.closed_extent = closed_extent;
        self.open.is_some_and(|before| before != open)
    }

    fn target(&self, open: bool) -> f32 {
        match open {
            true => self.open_extent,
            false => self.closed_extent,
        }
    }

    fn finish(&mut self, open: bool, spring: Spring) -> PanelFrame {
        self.open = Some(open);
        self.spring = Some(spring);
        let target = self.target(open);
        self.frame = if spring.settled() {
            PanelFrame::settled(target)
        } else {
            let way = (self.open_extent - self.closed_extent).max(1.0);
            PanelFrame {
                extent: spring.value.max(0.0),
                content_extent: self.open_extent.max(self.closed_extent),
                animating: true,
                opening: open,
                opened: ((spring.value - self.closed_extent) / way).clamp(0.0, 1.0),
                remaining: target - spring.value,
            }
        };
        self.frame
    }
}

/// Clips `content`, laid out at the frame's content size, to the frame's size along the x axis.
/// `anchor_trailing` keeps the content's right edge in place (a panel on the right).
pub(crate) fn clip_panel_horizontally(
    frame: PanelFrame,
    anchor_trailing: bool,
    content: AnyElement,
) -> gpui::Div {
    let inner = div()
        .absolute()
        .top_0()
        .h_full()
        .w(px(frame.content_extent))
        .flex()
        .child(content);
    div()
        .relative()
        .flex_none()
        .h_full()
        .w(px(frame.extent.max(0.0)))
        .overflow_hidden()
        .child(if anchor_trailing {
            inner.right_0()
        } else {
            inner.left_0()
        })
}

/// Clips `content`, laid out at the frame's content size, to the frame's size along the y axis,
/// its top edge in place.
pub(crate) fn clip_panel_vertically(frame: PanelFrame, content: AnyElement) -> gpui::Div {
    div()
        .relative()
        .flex_none()
        .w_full()
        .h(px(frame.extent.max(0.0)))
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .w_full()
                .h(px(frame.content_extent))
                .flex()
                .flex_col()
                .child(content),
        )
}

/// A closing panel whose content is already gone: its frame, in the colour it was, sliding shut.
/// `rail_last` puts its rail on the far side (a panel on the left, whose rail faces right).
pub(crate) fn closing_panel_ghost(
    frame: PanelFrame,
    vertical: bool,
    rail_last: bool,
    rail: gpui::Hsla,
    rail_thickness: f32,
    fill: gpui::Hsla,
) -> AnyElement {
    let extent = frame.extent.max(0.0);
    if vertical {
        gpui_component::v_flex()
            .flex_none()
            .w_full()
            .h(px(extent))
            .overflow_hidden()
            .child(div().flex_none().w_full().h(px(rail_thickness)).bg(rail))
            .child(div().flex_1().w_full().bg(fill))
            .into_any_element()
    } else {
        let rail = div().flex_none().h_full().w(px(rail_thickness)).bg(rail);
        let body = div().flex_1().h_full().bg(fill);
        gpui_component::h_flex()
            .flex_none()
            .h_full()
            .w(px(extent))
            .overflow_hidden()
            .items_stretch()
            .map(|this| {
                if rail_last {
                    this.child(body).child(rail)
                } else {
                    this.child(rail).child(body)
                }
            })
            .into_any_element()
    }
}
