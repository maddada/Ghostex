//! The pill strip along the chat box's top edge (composer.rs): a faintly tinted band inside the box,
//! with a hairline under it and the box's top corners, holding the chat's pills on the right: the
//! armed timers, the ? (a question waits), Resources, Workers, Links, Tasks, Subagents and
//! Background, after the History pill (sent_history.rs), which alone is enough to show the strip
//! once the chat has a message the user sent. The ↓ jump-to-bottom is never here (scroll_bottom.rs
//! `render_jump_down`). Pills that don't
//! fit scroll sideways, each fading out before an edge that hides more reaches it (`pill_opacities`). With no pill there is no strip; it grows
//! in and shrinks away with the chat box's own ease. Each pill opens its menu above the box, lined up
//! with the pill.
//!
//! A Ghostex page put aside shows here as a pill of its own, first among the panel pills
//! (minimized_pages.rs), and is enough to show the strip.
//!
//! The strip's left holds the view status chip ("Summary view" or "Detailed view"), pinned there
//! while the pills scroll (gx-chat-core extras/chat_pills.rs `view_chips` has the user's words).
//! Before it, while a draft saved elsewhere is offered, the Saved draft pill (saved_draft_pill.rs),
//! which alone is enough to show the strip, also on a chat with no rows yet.
//!
//! CDXC:SessionChat 2026-12-26 DECISION:
//! User, of the "⌥↵ to compact then send (saves tokens)" pill an idle Codex chat showed here, over the Boost pill's edge: "please don't show this pill for compaction, it' shuouldn't be shown here fam". The strip carries no shortcut hints; Send's menu names Compact & Send's key (send_popup.rs). Supersedes the 2026-11-14 hint.
//!
//! No pill covers or cuts another: in a band too narrow for what never folds, the pinned chips
//! drop their labels, then Boost, then the where pill keeps its icons alone, then the
//! chips step aside (`plan_band`).
//!
//! First of all, at the strip's left end, the where pill of a running session (where_pill.rs),
//! which alone is enough to show the strip once the chat has rows. It counts in the fit
//! (`plan_strip_with_where`), with the Remote screen button right after it (remote_screen_pill.rs).
//!
//! CDXC:SessionChat 2026-10-29 SEE-ALSO:
//! The user's words (option E) are on packages/gx-chat-core/src/extras/chat_pills.rs. The phone draws the same strip in apps/mobile/app/src/chat/native/cards/PillsStrip.tsx.

use super::{appearance::ChatAppearance, state::NativeChatView};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Animation, AnimationExt as _, AnyElement, Bounds, Context, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, StatefulInteractiveElement as _, Styled as _, canvas,
    div, point, px, svg,
};
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};
use web_time::Instant;

/// A view chip's icon, the one its View menu row shows (actions.rs `view_modes_row`).
fn view_chip_icon(id: &str) -> &'static str {
    match id {
        "summary" => "titlebar/list-check.svg",
        // Quiet View's chip (gx-chat-core `transcript/quiet_view.rs` `view_chip`).
        "quiet" => "titlebar/eye-off.svg",
        "full" => "titlebar/eye.svg",
        _ => "titlebar/list-details.svg",
    }
}

/// The strip's height (unscaled): a pill's 25px with 5px above and below, and its 1px hairline.
const STRIP_HEIGHT: f32 = 25.0 + 2.0 * 5.0;
/// The strip's side padding (unscaled), inside the chat box's border: the gap between the box's
/// edge and its first and last pill. The Inbox bar above the box (work_cards/
/// `work_dock_header`) keeps its content this far in from its own border too, so its Inbox label
/// and the pills under it share one edge.
pub(super) const STRIP_PAD_X: f32 = 10.0;

/// The width of the fade at an edge that hides pills (unscaled).
pub(super) const PILLS_FADE: f32 = 24.0;

/// The band's tint over the box's fill; the open Inbox card's header bar takes it too
/// (`work_dock_header` in work_cards/header.rs).
pub(super) const STRIP_TINT: f32 = 0.035;

/// The ramp over a sideways scroller's edge that hides more: `edge`'s colour at the edge, clear
/// `width` in. The read-picture strips fade the same way (read_pictures.rs).
pub(super) fn edge_fade(toward_left: bool, edge: gpui::Hsla, width: f32) -> gpui::Div {
    let ramp = div().absolute().top_0().bottom_0().w(px(width));
    let ramp = if toward_left {
        ramp.left_0()
    } else {
        ramp.right_0()
    };
    ramp.bg(gpui::linear_gradient(
        90.0,
        gpui::linear_color_stop(if toward_left { edge } else { edge.opacity(0.0) }, 0.0),
        gpui::linear_color_stop(if toward_left { edge.opacity(0.0) } else { edge }, 1.0),
    ))
}

/// What the strip measured and is animating.
#[derive(Default)]
pub(super) struct PillsStripCells {
    /// The strip's border box at its last paint, inside the chat box the pills' menus open above.
    bounds: Rc<Cell<Bounds<Pixels>>>,
    /// Each pill's border box at the last paint, in row order.
    pill_bounds: Rc<RefCell<Vec<Bounds<Pixels>>>>,
    /// What each drawn pill is, in row order (`pill_bounds`'s kinds).
    items: Rc<RefCell<Vec<StripItem>>>,
    /// Every panel pill in row order with its label's width (unscaled), the hidden ones too.
    order: Rc<RefCell<Vec<(String, f32)>>>,
    /// Each panel pill's width (unscaled) with its label and without, as last drawn each way.
    widths: Rc<RefCell<HashMap<String, (Option<f32>, Option<f32>)>>>,
    /// A hidden page's pill's widths (unscaled) at its three tiers, known before it is drawn
    /// (minimized_pages.rs).
    presets: Rc<RefCell<HashMap<String, (f32, f32, f32)>>>,
    /// Room (unscaled) kept at the row's end for a page pill's floating x when that pill is last.
    end_room: Rc<Cell<f32>>,
    /// Which pills drop their label and how many of the last ones wait in the "+N" pill.
    plan: Rc<RefCell<StripPlan>>,
    /// The where pill's width at each of its tiers (unscaled), known before it is drawn.
    where_widths: Rc<Cell<Option<[f32; 4]>>>,
    /// What the Remote screen button after the where pill takes, its gap included (unscaled); 0
    /// without one (remote_screen_pill.rs).
    remote_screen_room: Rc<Cell<f32>>,
    /// What the labels dropped at `SQUEEZE_CHIPS` and `SQUEEZE_BOOST` take (unscaled), drawn or not.
    labels: Cell<[f32; 2]>,
    /// The widths (unscaled) of the groups pinned at the left beside the where pill: the draft
    /// toggle pills, the Saved draft pill and the chips.
    pinned: [Rc<Cell<f32>>; 3],
    /// What the chips' labels take of `labels[0]`, and the chips' width without them as last drawn
    /// (unscaled), which `SQUEEZE_OFFERS` frees.
    offer_labels: Cell<f32>,
    offers_bare: Rc<Cell<f32>>,
    /// The "+N" pill's width at its last paint (unscaled).
    overflow_width: Rc<Cell<Option<f32>>>,
    /// The pills in the "+N" pill's list, as the core described them.
    pub(super) hidden: RefCell<Vec<Value>>,
    /// Whether the strip showed at the last render, and the last change: when it was first drawn,
    /// which way, and a counter naming its animation.
    shown: Cell<bool>,
    change: Cell<Option<(Option<Instant>, bool, u64)>>,
    /// The change whose end already has a redraw booked.
    settle_booked: Cell<Option<u64>>,
}

/// What a drawn pill is: a fixed one (timers, ?, ↓, Links) always shows; a panel pill can drop its
/// label or go into the "+N" pill (`plan_strip`).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum StripItem {
    Fixed,
    Panel {
        id: String,
        collapsed: bool,
        /// The label's width (unscaled), which dropping it frees.
        label: f32,
    },
    /// A hidden page's pill (minimized_pages.rs), at a width known before it is drawn.
    Page,
    Overflow,
}

/// How the row fits: the panel pills that drop their label, the page pills that drop their count
/// too, and how many of the last panel pills wait in the "+N" pill.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct StripPlan {
    collapsed: HashSet<String>,
    tiny: HashSet<String>,
    hidden: usize,
    /// How much of the where pill shows (where_pill.rs).
    where_tier: super::where_pill::WhereTier,
    /// Whether the Remote screen button gives up its place (`remote_screen_fits`).
    remote_screen_dropped: bool,
    /// Which labels that otherwise always show are dropped, 0 to `SQUEEZE_OFFERS` (`plan_band`).
    squeeze: usize,
}

/// The squeezes of a band too narrow for what never folds, each on top of the one before: the
/// pinned chips drop their labels, Boost drops its own, the where pill keeps its icons alone,
/// the chips go.
pub(super) const SQUEEZE_CHIPS: usize = 1;
pub(super) const SQUEEZE_BOOST: usize = 2;
const SQUEEZE_WHERE: usize = 3;
/// Last, the chips that only offer or state something (v2, Switch to Native, the view) step aside.
const SQUEEZE_OFFERS: usize = 4;
/// The spare room (unscaled) a squeeze is undone at, so a label measured a little off never flips
/// the band back and forth.
const SQUEEZE_SLACK: f32 = 12.0;

/// The gap between two pills (unscaled), and the "+N" pill's width before it has been drawn once.
pub(super) const PILL_GAP: f32 = 6.0;
const OVERFLOW_ESTIMATE: f32 = 56.0;

/// What a panel pill measures with its label (`full`) and without (`icon`): the other from the one
/// drawn when only that is known (the label, its 5px gap and the 1px of padding a label-less pill
/// takes less on each side).
fn pill_widths(full: Option<f32>, icon: Option<f32>, label: f32) -> Option<(f32, f32)> {
    let freed = if label > 0.0 { label + 7.0 } else { 0.0 };
    match (full, icon) {
        (Some(full), Some(icon)) => Some((full, icon)),
        (Some(full), None) => Some((full, (full - freed).max(0.0))),
        (None, Some(icon)) => Some((icon + freed, icon)),
        (None, None) => None,
    }
}

/// How the row of pills fits `avail`: how many of the last panel pills go into the "+N" pill and how
/// many of the last ones left drop their label, as few as can be, labels before pills. `fixed` are
/// the widths of the pills that always show and `pills` the panel pills' (with label, without).
pub(super) fn plan_strip(
    avail: f32,
    fixed: &[f32],
    pills: &[(f32, f32)],
    overflow: f32,
    gap: f32,
) -> (usize, usize) {
    let tiers: Vec<(f32, f32, f32)> = pills
        .iter()
        .map(|(full, icon)| (*full, *icon, *icon))
        .collect();
    let (hidden, collapsed, _) = plan_strip_tiers(avail, fixed, &tiers, overflow, gap);
    (hidden, collapsed)
}

/// `plan_strip` for pills with a third, narrowest width (a hidden page's pill, minimized_pages.rs:
/// full, icon and count, icon and dot; a panel pill's last two are the same). The last pills shown
/// take their narrowest width only once every pill shown has dropped its label, and before any
/// goes into the "+N" pill: `(hidden, collapsed, tiny)`, `tiny` of the last `collapsed`.
pub(super) fn plan_strip_tiers(
    avail: f32,
    fixed: &[f32],
    pills: &[(f32, f32, f32)],
    overflow: f32,
    gap: f32,
) -> (usize, usize, usize) {
    let n = pills.len();
    for hidden in 0..=n {
        let visible = n - hidden;
        for collapsed in 0..=visible {
            let tiny_most = if collapsed == visible { visible } else { 0 };
            for tiny in 0..=tiny_most {
                let mut total: f32 = fixed.iter().sum();
                let mut count = fixed.len();
                for (index, (full, icon, least)) in pills[..visible].iter().enumerate() {
                    total += if index >= visible - tiny {
                        *least
                    } else if index >= visible - collapsed {
                        *icon
                    } else {
                        *full
                    };
                    count += 1;
                }
                if hidden > 0 {
                    total += overflow;
                    count += 1;
                }
                total += gap * count.saturating_sub(1) as f32;
                if total <= avail + 0.5 {
                    return (hidden, collapsed, tiny);
                }
            }
        }
    }
    (n, 0, 0)
}

/// The gap between the strip band's parts (unscaled): the where pill, the chips and the pills.
const BAND_GAP: f32 = 8.0;

/// How wide the row is for a plan from `plan_strip_tiers`.
fn plan_total(
    fixed: &[f32],
    pills: &[(f32, f32, f32)],
    (hidden, collapsed, tiny): (usize, usize, usize),
    overflow: f32,
    gap: f32,
) -> f32 {
    let visible = pills.len() - hidden.min(pills.len());
    let mut total: f32 = fixed.iter().sum();
    let mut count = fixed.len();
    for (index, (full, icon, least)) in pills[..visible].iter().enumerate() {
        total += if index + tiny >= visible {
            *least
        } else if index + collapsed >= visible {
            *icon
        } else {
            *full
        };
        count += 1;
    }
    if hidden > 0 {
        total += overflow;
        count += 1;
    }
    total + gap * count.saturating_sub(1) as f32
}

/// `plan_strip_tiers` with the where pill at the strip's left counted in: `room` is what the where
/// pill and the pills share (the where pill's `BAND_GAP` included). The panel pills drop their
/// labels first, then the where pill shrinks a tier at a time (`where_widths`, widest first), and
/// only at its narrowest do pills go into the "+N" pill.
///
/// CDXC:SessionChat 2026-11-17 DECISION:
/// The user asked for the where pill (Q3785, the left end of the strip) with the strip's label dropping kept working "with the pill counted in it". In the picked mockup the pills dropped their labels while the where pill stayed whole, so labels go first.
pub(super) fn plan_strip_with_where(
    room: f32,
    where_widths: Option<[f32; 4]>,
    fixed: &[f32],
    pills: &[(f32, f32, f32)],
    overflow: f32,
    gap: f32,
) -> (super::where_pill::WhereTier, (usize, usize, usize)) {
    use super::where_pill::WhereTier;
    let Some(widths) = where_widths else {
        return (
            WhereTier::Full,
            plan_strip_tiers(room, fixed, pills, overflow, gap),
        );
    };
    let mut last = (WhereTier::Icon, (pills.len(), 0, 0));
    for tier in [WhereTier::Full, WhereTier::Short, WhereTier::Icon] {
        let avail = room - widths[tier.index()] - BAND_GAP;
        let plan = plan_strip_tiers(avail, fixed, pills, overflow, gap);
        last = (tier, plan);
        if plan.0 == 0 && plan_total(fixed, pills, plan, overflow, gap) <= avail + 0.5 {
            return last;
        }
    }
    last
}

/// How the whole band fits (`plan_band`).
struct BandFit {
    where_tier: super::where_pill::WhereTier,
    pills: (usize, usize, usize),
    remote_screen_dropped: bool,
    squeeze: usize,
}

/// `plan_strip_with_where` at the least squeeze that cuts nothing. `room` is what the where pill, the
/// Remote screen button and the pills share as drawn at the squeeze `drawn`; `labels` is what
/// `SQUEEZE_CHIPS` and `SQUEEZE_BOOST` free, `offers` what `SQUEEZE_OFFERS` does.
#[allow(clippy::too_many_arguments)]
fn plan_band(
    room: f32,
    drawn: usize,
    labels: [f32; 2],
    offers: f32,
    where_widths: Option<[f32; 4]>,
    button: f32,
    fixed: &[f32],
    pills: &[(f32, f32, f32)],
    overflow: f32,
) -> BandFit {
    use super::where_pill::WhereTier;
    let freed = |squeeze: usize| {
        labels.iter().take(squeeze).sum::<f32>()
            + if squeeze >= SQUEEZE_OFFERS {
                offers
            } else {
                0.0
            }
    };
    let mut squeeze = 0;
    loop {
        let slack = if squeeze < drawn { SQUEEZE_SLACK } else { 0.0 };
        // `fixed` is measured as drawn, so a label dropped or back since then counts as room.
        let room = room + freed(squeeze) - freed(drawn) - slack;
        let remote_screen_dropped = button > 0.0
            && !remote_screen_fits(room, where_widths, button, fixed, pills, overflow, PILL_GAP);
        let shared = if remote_screen_dropped {
            room
        } else {
            room - button
        };
        let (where_tier, plan) = match where_widths {
            Some(widths) if squeeze >= SQUEEZE_WHERE => (
                WhereTier::Glyphs,
                plan_strip_tiers(
                    shared - widths[WhereTier::Glyphs.index()] - BAND_GAP,
                    fixed,
                    pills,
                    overflow,
                    PILL_GAP,
                ),
            ),
            _ => plan_strip_with_where(shared, where_widths, fixed, pills, overflow, PILL_GAP),
        };
        let where_room = where_widths.map_or(0.0, |widths| widths[where_tier.index()] + BAND_GAP);
        let fits = where_room + plan_total(fixed, pills, plan, overflow, PILL_GAP) <= shared + 0.5;
        if fits || squeeze == SQUEEZE_OFFERS {
            return BandFit {
                where_tier,
                pills: plan,
                remote_screen_dropped,
                squeeze,
            };
        }
        squeeze += 1;
    }
}

/// Whether the Remote screen button, `button` wide with its gap, fits beside the where pill at its
/// narrowest and the pills that never fold, with every panel pill in the "+N" pill. Without that
/// room it would push the strip's last pills out of a narrow pane.
fn remote_screen_fits(
    room: f32,
    where_widths: Option<[f32; 4]>,
    button: f32,
    fixed: &[f32],
    pills: &[(f32, f32, f32)],
    overflow: f32,
    gap: f32,
) -> bool {
    let narrowest = where_widths.map_or(0.0, |widths| {
        widths[super::where_pill::WhereTier::Icon.index()] + BAND_GAP
    });
    let avail = room - narrowest - button;
    let plan = plan_strip_tiers(avail, fixed, pills, overflow, gap);
    plan_total(fixed, pills, plan, overflow, gap) <= avail + 0.5
}

impl PillsStripCells {
    /// The chat box the strip sits in: the strip's border box one border width out.
    pub(super) fn chat_box(&self) -> Bounds<Pixels> {
        let strip = self.bounds.get();
        Bounds::new(
            point(strip.left() - px(1.0), strip.top() - px(1.0)),
            gpui::size(strip.size.width + px(2.0), strip.size.height + px(1.0)),
        )
    }

    /// What the menu of the pill painted at `pill` opens against: the pill's left and right edges
    /// at the chat box's top edge, and the box to stay inside (`MenuSide::Pill`).
    ///
    /// CDXC:SessionChat 2026-10-29 DECISION:
    /// User, of the strip's menus: "please make the menus always appear above the composer not below ... but it shouldn't be above the bar above the composer anymore, should be above the composer itself instead", and then "wtf this menu is opening so far from the trigger button's position". Every menu the strip opens (Resources, Workers, Tasks, Subagents, Background and Links) opens upward from the chat box's top edge with its 4px gap, over the working bar rather than above it, never below. Across, it lines up with its own pill: its right edge on the pill's (the pills sit at the strip's right), its left edge on the pill's for a pill in the box's left half, switching sides or shifting to stay inside the box (`strip_menu_left`, the sidebar's button-menu rule). Supersedes the same day's "aligned to the box's left edge" and the 2026-10-18 menus 4px above the working card.
    pub(super) fn menu_anchor(
        &self,
        pill: Bounds<Pixels>,
    ) -> (Bounds<Pixels>, super::option_menu::MenuSide) {
        let chat_box = self.chat_box();
        let anchor = Bounds::new(
            point(pill.left(), chat_box.top()),
            gpui::size(pill.size.width, px(1.0)),
        );
        (anchor, super::option_menu::MenuSide::Pill(chat_box))
    }
}

/// The left edge of a `width`-wide strip menu for the pill at `pill` inside the chat box `within`:
/// right-aligned with a pill in the box's right half, left-aligned with one in its left half, and
/// kept inside the box (`PillsStripCells::menu_anchor` has the user's words).
pub(super) fn strip_menu_left(
    pill: Bounds<Pixels>,
    within: Bounds<Pixels>,
    width: Pixels,
) -> Pixels {
    crate::app::native_sidebar::menus::menu_left_at_button(
        pill,
        pill.center().x > within.center().x,
        within.left(),
        within.right(),
        width,
    )
}

/// What the new-chat Coordinator pill's tooltip says, on or off (the phone's PillsStrip.tsx says the
/// same on a long press).
///
/// CDXC:Coordinators 2026-12-26 DECISION:
/// User, of the line "Coordinator · you talk to it, it hands the work to threads" with its (i) under the pills: "please remove this line, make hovering over the coordinator pill say what it does instead". Turning the pill on adds nothing to the chat box and moves nothing. Supersedes the 2026-12-08 line (Coordinator start card options, Q2 "A"); the first line Ghostex sends for the user still isn't shown. The phone's explanation is a long press on the pill.
const DRAFT_COORDINATOR_SAYS: &str = "You talk to one agent, it hands the work to threads.\nNeeds a very good model, e.g. Opus 5.6 at high or xhigh.";

/// The Coordinator pill with its tooltip, which keyboard focus opens too (GPUI opens a tooltip only
/// for the pointer).
#[derive(gpui::IntoElement)]
struct DraftCoordinatorPill(gpui::Stateful<gpui::Div>);

impl gpui::RenderOnce for DraftCoordinatorPill {
    fn render(self, window: &mut gpui::Window, cx: &mut gpui::App) -> impl gpui::IntoElement {
        let focus = window
            .use_keyed_state("draft-coordinator-pill-focus", cx, |window, cx| {
                let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                cx.on_focus_in(&focus, window, |_, _, cx| cx.notify())
                    .detach();
                cx.on_focus_out(&focus, window, |_, _, _, cx| cx.notify())
                    .detach();
                focus
            })
            .read(cx)
            .clone();
        let says = |window: &mut gpui::Window, cx: &mut gpui::App| {
            crate::app::screenshot_mode::tooltip(DRAFT_COORDINATOR_SAYS).build(window, cx)
        };
        let shown = focus.is_focused(window) && window.last_input_was_keyboard();
        let tip = shown.then(|| {
            div().absolute().top_0().left_0().size_0().child(
                gpui::deferred(
                    gpui::anchored()
                        .anchor(gpui::Anchor::BottomLeft)
                        .snap_to_window_with_margin(px(4.0))
                        .child(says(window, cx)),
                )
                .with_priority(1),
            )
        });
        self.0
            .relative()
            .track_focus(&focus)
            // A click leaves the focus where it was, in the message box.
            .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                window.prevent_default();
            })
            .tooltip(says)
            .children(tip)
    }
}

impl NativeChatView {
    /// What a pill's menu opens against: the chat box (`PillsStripCells::menu_anchor`), or in Gx Air
    /// the pill's own row, under which it opens (session_details/air.rs).
    pub(super) fn pill_menu_anchor(
        &self,
        pill: Bounds<Pixels>,
    ) -> (Bounds<Pixels>, super::option_menu::MenuSide) {
        if self.in_gx_air {
            return (pill, super::option_menu::MenuSide::Right);
        }
        self.pills_strip.menu_anchor(pill)
    }

    /// The panel pills the core lists for the strip, less the Work pill and the red Blocked pill:
    /// on the computer the dock's header has their counts and the button that opens the list
    /// (work_cards/dock.rs `render_work_dock` has the user's words). The phone keeps both pills.
    pub(super) fn strip_pill_ids(&self) -> Vec<&str> {
        self.snapshot["workingCard"]["pills"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|id| {
                *id != super::coordinator_board::BOARD_MENU
                    && *id != ghostex_gx_chat_core::extras::coordinator_board::BLOCKED_PILL
            })
            .collect()
    }

    /// The panel pills, the ? and the armed timers that call for the strip; the ↓ only joins them.
    /// A panel pill the row has no room for drops its label, or goes into the "+N" pill
    /// (`StripPlan`).
    fn strip_pills(
        &self,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Vec<(StripItem, AnyElement)> {
        // The Low effort warning sits right after History instead (`coordinator_quality_pill`).
        let ids: Vec<&str> = self
            .strip_pill_ids()
            .into_iter()
            .filter(|id| *id != super::chat_pills::QUALITY_PILL)
            .collect();
        // A hidden page's pill comes first among them, so it is the last to shrink or go into
        // the "+N" pill (minimized_pages.rs).
        let mut presets = HashMap::new();
        let pages = self.minimized_pages.iter().map(|page| {
            presets.insert(page.pill_id(), self.page_pill_widths(page, p, cx));
            page.overflow_row()
        });
        enum PanelPill<'a> {
            Page(Value),
            Snapshot(&'a Value),
        }
        impl PanelPill<'_> {
            fn value(&self) -> &Value {
                match self {
                    Self::Page(value) => value,
                    Self::Snapshot(value) => value,
                }
            }
        }
        let mut panel: Vec<PanelPill<'_>> = pages.map(PanelPill::Page).collect();
        if let Some(chat_pills) = self.snapshot["chatPills"].as_array() {
            for id in &ids {
                if let Some(pill) = chat_pills.iter().find(|pill| pill["id"] == *id) {
                    panel.push(PanelPill::Snapshot(pill));
                }
            }
        }
        // CDXC:CoordinatorControl 2026-12-12 DECISION: Q30 F puts Control panel
        // immediately before Boost. It keeps its place when Boost is off, and uses
        // the strip's normal icon and +N tiers as the box narrows.
        let control = self.control_panel_pill();
        if let Some(pill) = &control {
            panel.push(PanelPill::Snapshot(pill));
        }
        *self.pills_strip.presets.borrow_mut() = presets;
        let plan = self.pills_strip.plan.borrow().clone();
        let hidden = plan.hidden.min(panel.len());
        let visible = panel.len() - hidden;
        let labels: Vec<f32> = panel
            .iter()
            .map(|pill| {
                let pill = pill.value();
                if self
                    .minimized_page(&super::transcript::text(pill, "id"))
                    .is_some()
                {
                    0.0
                } else {
                    self.pill_label_width(&super::transcript::text(pill, "label"), p, cx)
                }
            })
            .collect();
        *self.pills_strip.order.borrow_mut() = panel
            .iter()
            .zip(&labels)
            .map(|(pill, label)| (super::transcript::text(pill.value(), "id"), *label))
            .collect();
        {
            let mut hidden_slot = self.pills_strip.hidden.borrow_mut();
            hidden_slot.clear();
            if hidden > 0 {
                hidden_slot.extend(panel[visible..].iter().map(|pill| pill.value().clone()));
            }
        }
        let mut pills: Vec<(StripItem, AnyElement)> = self
            .armed_action_items(p, cx)
            .into_iter()
            .chain(self.previous_question_icon_pill(p, cx))
            .map(|pill| (StripItem::Fixed, pill))
            .collect();
        for (pill, label) in panel[..visible].iter().zip(&labels) {
            let pill = pill.value();
            let id = super::transcript::text(pill, "id");
            let collapsed = plan.collapsed.contains(&id);
            if let Some(page) = self.minimized_page(&id) {
                let tier = if plan.tiny.contains(&id) {
                    super::minimized_pages::PageTier::Icon
                } else if collapsed {
                    super::minimized_pages::PageTier::Count
                } else {
                    super::minimized_pages::PageTier::Full
                };
                pills.push((StripItem::Page, self.minimized_page_pill(page, tier, p, cx)));
                continue;
            }
            pills.push((
                StripItem::Panel {
                    id,
                    collapsed,
                    label: *label,
                },
                self.chat_pill(pill, collapsed, p, cx),
            ));
        }
        if hidden > 0 {
            pills.push((StripItem::Overflow, self.strip_overflow_pill(hidden, p, cx)));
        }
        // The Boost pill after the panel pills, never folded away (boosts.rs).
        if let Some(boost) = self.boost_strip_pill(p, cx) {
            pills.push((StripItem::Fixed, boost));
        }
        // The Links pill is the last one (links_pill.rs has the user's words).
        if let Some(links) = &self.links_pill {
            pills.push((StripItem::Fixed, self.links_pill_element(links, p, cx)));
        }
        pills
    }

    /// How wide `label` is in a pill (unscaled), which dropping it frees.
    fn pill_label_width(&self, label: &str, p: &ChatAppearance, cx: &gpui::App) -> f32 {
        super::fonts::label_width(label, &p.font, gpui::FontWeight::NORMAL, 13.0 * p.scale, cx)
            / p.scale
    }

    /// The view status chip at the strip's left: a click goes back to Normal view, and it shows an X
    /// while hovered in the place of its icon (gx-chat-core extras/chat_pills.rs `view_chips` has the user's words).
    fn view_chips(&self, p: &ChatAppearance, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = p.scale;
        let Some(chips) = self.snapshot["viewChips"]
            .as_array()
            .filter(|chips| !chips.is_empty())
        else {
            return Vec::new();
        };
        chips
            .iter()
            .map(|chip| {
                let id = chip["id"].as_str().unwrap_or_default().to_string();
                let group = format!("chat-view-chip-{id}");
                let command = chip["command"].clone();
                let label = chip["label"].as_str().unwrap_or_default().to_string();
                let shown_label =
                    self.band_label(SQUEEZE_CHIPS, &label, gpui::FontWeight::NORMAL, 13.0, p, cx);
                div()
                    .id(gpui::ElementId::Name(group.clone().into()))
                    .group(group.clone())
                    .role(gpui::Role::Button)
                    .aria_label(chip["ariaLabel"].as_str().unwrap_or_default().to_string())
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .gap(px(5.0 * s))
                    .px(px(8.0 * s))
                    .py(px(2.0 * s))
                    .rounded_full()
                    // A pill's height (its border included), quieter: a faint fill, no outline.
                    .border(px(s))
                    .border_color(gpui::transparent_black())
                    .bg(p.foreground.opacity(0.04))
                    .text_size(px(13.0 * s))
                    .line_height(px(19.0 * s))
                    .whitespace_nowrap()
                    .text_color(p.card_muted.opacity(0.85))
                    .chat_cursor_pointer()
                    .hover(|style| style.bg(p.foreground.opacity(0.07)))
                    .child(
                        // The view's own icon, which the X replaces in the same spot and size
                        // while the chip is hovered, so no room is kept for the X.
                        div()
                            .relative()
                            .size(px(14.0 * s))
                            .flex_shrink_0()
                            .child(
                                svg()
                                    .path(view_chip_icon(&id))
                                    .absolute()
                                    .inset_0()
                                    .size(px(14.0 * s))
                                    .text_color(p.card_muted.opacity(0.85))
                                    .group_hover(group.clone(), |style| style.opacity(0.0)),
                            )
                            .child(
                                svg()
                                    .path("titlebar/x.svg")
                                    .absolute()
                                    .inset_0()
                                    .size(px(14.0 * s))
                                    .text_color(p.foreground)
                                    .opacity(0.0)
                                    .group_hover(group, |style| style.opacity(0.75)),
                            ),
                    )
                    .when(shown_label.is_none(), |chip| {
                        chip.tooltip(move |window, cx| {
                            crate::app::screenshot_mode::tooltip(label.clone()).build(window, cx)
                        })
                    })
                    .children(shown_label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.invoke(command.clone(), cx);
                    }))
                    .into_any_element()
            })
            .collect()
    }

    /// The new-chat "No project" and "Coordinator" toggle pills at the strip's left end, matching
    /// the existing strip pills in height, typography and neutral style.
    ///
    /// CDXC:NewSession 2026-11-24 DECISION:
    /// User picked Q4833 A (left side of the composer's top bar, where the project/branch pill
    /// sits once a chat starts) and Q4834 C (neutral fill plus check mark when on, no accent
    /// colours). The phone draws the same pills in `apps/mobile/app/src/chat/native/cards/PillsStrip.tsx`.
    fn draft_toggle_pills(&self, p: &ChatAppearance, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if !self.draft_toggle_pills_shown() {
            return Vec::new();
        }
        let s = p.scale;
        let no_project = self.draft_is_no_project(cx);
        let coordinator = self.draft_coordinator_mode;
        // Leaves room for the coordinator controls and overflow in a split pane, whether or not
        // Coordinator is on, so turning it on moves nothing.
        let compact_project = f32::from(self.pills_strip.chat_box().size.width) < 420.0 * s;
        let make_pill = |id: &'static str,
                         label: &'static str,
                         icon_off: &'static str,
                         active: bool,
                         label_for_readers: &'static str| {
            let shown_label = (!compact_project || id != "chat-draft-no-project")
                .then(|| {
                    self.band_label(SQUEEZE_CHIPS, label, gpui::FontWeight::NORMAL, 13.0, p, cx)
                })
                .flatten();
            let compact = shown_label.is_none();
            let icon = if active && !compact {
                "titlebar/check.svg"
            } else {
                icon_off
            };
            let ink = if active { p.foreground } else { p.card_muted };
            div()
                .id(id)
                .role(gpui::Role::Button)
                .aria_label(label_for_readers)
                .aria_selected(active)
                .flex()
                .items_center()
                .flex_shrink_0()
                .gap(px(5.0 * s))
                .h(px(super::chat_pills::PILL_HEIGHT * s))
                .px(px(8.0 * s))
                .py(px(2.0 * s))
                .rounded_full()
                .border(px(s))
                .border_color(if active {
                    p.foreground.opacity(0.28)
                } else {
                    p.foreground.opacity(0.1)
                })
                // No bolder text when on: it is wider, and the pills beside it would move.
                .when(active, |pill| pill.bg(p.foreground.opacity(0.10)))
                .text_size(px(13.0 * s))
                .line_height(px(19.0 * s))
                .whitespace_nowrap()
                .text_color(ink)
                .chat_cursor_pointer()
                .hover(move |style| {
                    style.bg(p.foreground.opacity(if active { 0.14 } else { 0.06 }))
                })
                .child(
                    svg()
                        .path(icon)
                        .size(px(14.0 * s))
                        .flex_shrink_0()
                        .text_color(ink),
                )
                .children(shown_label)
        };
        let no_project_says = if no_project {
            "No project is on. Click to pick a project"
        } else {
            "No project: start this chat without a project"
        };
        let mut pills = vec![
            make_pill(
                "chat-draft-no-project",
                ghostex_gx_core::NO_PROJECT_NAME,
                // No project's own icon (its sidebar header), now that the pill aims there and not at Main Hub.
                "titlebar/message.svg",
                no_project,
                no_project_says,
            )
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(no_project_says).build(window, cx)
            })
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_draft_no_project(cx);
            }))
            .into_any_element(),
            DraftCoordinatorPill(
                make_pill(
                    "chat-draft-coordinator",
                    "Coordinator",
                    ghostex_gx_core::protocol::coordinator_icon::COORDINATOR_ICON_PATH,
                    coordinator,
                    "Coordinator",
                )
                .aria_description(DRAFT_COORDINATOR_SAYS)
                // Enter and Space press it while the keyboard is on it (`presses_control`).
                .key_context(super::unsend::KEY_CONTEXT)
                .focus_visible(|style| style.border_color(p.ring))
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_draft_coordinator(cx);
                })),
            )
            .into_any_element(),
        ];
        if self.config.in_flow {
            // The project choice, the first of the two.
            pills.remove(0);
        }
        pills
    }

    /// Whether the strip shows: a draft is offered, draft toggle pills are up, a page is hidden,
    /// Boosts are on (so the Boost pill is reachable on a new chat too), or the transcript has
    /// rows and another pill, timer or view chip calls for it.
    pub(super) fn pills_strip_shown(&self) -> bool {
        if self.saved_draft_offered()
            || self.draft_toggle_pills_shown()
            || !self.minimized_pages.is_empty()
            || self.control_panel_target().is_some()
            || self.boost_pill_shown()
            || self.native_switch_chip_shown()
            || self.coordinator_v2_chip_shown()
        {
            return true;
        }
        let armed = self
            .armed_actions
            .as_array()
            .is_some_and(|actions| !actions.is_empty());
        let chips = self.snapshot["viewChips"]
            .as_array()
            .is_some_and(|chips| !chips.is_empty());
        self.list.item_count() > 0
            && (armed
                || self.where_pill().is_some()
                || self.remote_screen_computer().is_some()
                || chips
                || self.links_pill.is_some()
                || self.snapshot["sentHistory"]["enabled"] == true
                || !self.strip_pill_ids().is_empty()
                || self.open_question_pill_text().is_some())
    }

    /// Whether the strip is up with the where pill naming the project: a tier that keeps the
    /// project (`WhereTier::Icon` drops it) and a project to name.
    pub(super) fn where_pill_project_in_strip(&self) -> bool {
        // Only Classic's work area header asks: Flow has none.
        !self.config.in_flow
            && self.pills_strip_shown()
            && !matches!(
                self.pills_strip.plan.borrow().where_tier,
                super::where_pill::WhereTier::Icon | super::where_pill::WhereTier::Glyphs
            )
            && self.where_pill().is_some_and(|pill| {
                pill["project"]
                    .as_str()
                    .is_some_and(|project| !project.trim().is_empty())
            })
    }

    /// The strip for the top of the chat box, or `None` once it has shrunk away.
    pub(super) fn render_pills_strip(
        &mut self,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let s = p.scale;
        let shown = self.pills_strip_shown();
        let cells = &self.pills_strip;
        if cells.shown.replace(shown) != shown {
            let generation = cells
                .change
                .get()
                .map_or(0, |(_, _, generation)| generation + 1);
            cells.change.set(Some((None, shown, generation)));
        }
        let duration = Duration::from_millis(super::composer_animation::METRICS.duration_ms as u64);
        let reduced = crate::app::helpers::gpui_macos_reduce_motion_enabled();
        // The ease starts on the first frame that draws the change.
        let mut change = cells.change.get();
        if let Some((None, showing, generation)) = change {
            change = Some((Some(Instant::now()), showing, generation));
            cells.change.set(change);
        }
        let animating = change
            .filter(|_| !reduced)
            .filter(|(at, _, _)| at.is_some_and(|at| at.elapsed() < duration));
        if let Some((_, _, generation)) = animating
            && cells.settle_booked.replace(Some(generation)) != Some(generation)
        {
            // Draw once more when the ease ends, so a strip that shrank away drops out.
            cx.spawn(async move |chat, cx| {
                cx.background_executor().timer(duration).await;
                let _ = chat.update(cx, |chat, cx| chat.notify_composer(cx));
            })
            .detach();
        }
        if !shown && animating.is_none() {
            return None;
        }
        self.pills_strip.labels.set([0.0; 2]);
        let (draft_pills, where_pill, saved_draft, chips, pills) = if shown {
            let draft_pills = self.draft_toggle_pills(p, cx);
            let saved_draft = self.saved_draft_pill_element(p, cx);
            let others = self.pills_strip.labels.get()[0];
            let mut chips: Vec<AnyElement> = self.coordinator_v2_chip(p, cx).into_iter().collect();
            chips.extend(self.native_switch_chip(p, cx));
            chips.extend(self.view_chips(p, cx));
            self.pills_strip
                .offer_labels
                .set(self.pills_strip.labels.get()[0] - others);
            if chips.is_empty() {
                self.pills_strip.offers_bare.set(0.0);
            } else if self.pills_strip.plan.borrow().squeeze >= SQUEEZE_OFFERS {
                chips.clear();
            }
            self.pills_strip
                .where_widths
                .set(self.where_pill_widths(p, cx));
            self.pills_strip
                .remote_screen_room
                .set(self.remote_screen_pill_room());
            let (tier, remote_screen_dropped) = {
                let plan = self.pills_strip.plan.borrow();
                (plan.where_tier, plan.remote_screen_dropped)
            };
            let remote_screen = (!remote_screen_dropped)
                .then(|| self.remote_screen_pill(p, cx))
                .flatten();
            let where_pill = self.where_pill_element(tier, p, cx);
            (
                draft_pills,
                (where_pill.is_some() || remote_screen.is_some()).then(|| {
                    div()
                        .flex()
                        .items_center()
                        .flex_shrink_0()
                        .gap(px(PILL_GAP * s))
                        .children(where_pill)
                        .children(remote_screen)
                }),
                saved_draft,
                chips,
                self.strip_pills(p, cx),
            )
        } else {
            (Vec::new(), None, None, Vec::new(), Vec::new())
        };
        // History (sent_history.rs) first, the leftmost pill that always shows, then a coordinator's
        // Low effort warning (chat_pills.rs `coordinator_quality_pill`). The ↓ is never in
        // the strip: it floats over the transcript right above the dock or the box (scroll_bottom.rs
        // `render_jump_down`), so it coming and going moves no pill.
        let scrolling: Vec<(StripItem, AnyElement)> = shown
            .then(|| {
                self.sent_history_pill(p, cx)
                    .into_iter()
                    .chain(self.coordinator_quality_pill(p, cx))
            })
            .into_iter()
            .flatten()
            .map(|pill| (StripItem::Fixed, pill))
            .chain(pills)
            .collect();
        // A page pill's floating x overhangs its corner; at the row's end the row keeps room for it,
        // which the fit counts (`pills_strip_fit`).
        let end_room = match scrolling.last() {
            Some((StripItem::Page, _))
                if !crate::app::window::round_close_button::close_buttons_on_left() =>
            {
                super::minimized_pages::X_OUTSET
            }
            _ => 0.0,
        };
        self.pills_strip.end_room.set(end_room);
        let row = div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .gap(px(6.0 * s))
            .pr(px(end_room * s))
            .children(self.measured_strip_pills(scrolling, s));
        let tint = p.foreground.opacity(STRIP_TINT);
        let measured = self.pills_strip.bounds.clone();
        let strip = div()
            .id("chat-pills-strip")
            .role(gpui::Role::Toolbar)
            .aria_label("Chat pills")
            .relative()
            .w_full()
            .flex_shrink_0()
            .overflow_hidden()
            // The box's own top corners, inside its 1px border.
            .rounded_t(px((super::composer_rows::COMPOSER_RADIUS - 1.0) * s))
            .bg(tint)
            .flex()
            .flex_col()
            .child(
                div()
                    .relative()
                    .h(px(STRIP_HEIGHT * s))
                    .flex_shrink_0()
                    .px(px(STRIP_PAD_X * s))
                    .flex()
                    .items_center()
                    .gap(px(BAND_GAP * s))
                    // The draft toggle pills, the where pill, the Saved draft pill and the chips
                    // stay pinned left; the pills fit in what is left beside them.
                    .children(self.pinned_group(0, draft_pills, s))
                    .children(where_pill)
                    .children(self.pinned_group(1, saved_draft.into_iter().collect(), s))
                    .children(self.pinned_group(2, chips, s))
                    // The pills' room: they sit at the right, whole, never scrolled or faded.
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .justify_end()
                            .child(row),
                    )
                    .child(self.band_fit(p, cx)),
            )
            // The hairline under the band, the box's border colour.
            .child(div().h(px(1.0)).flex_shrink_0().bg(p.composer_border))
            .child(
                canvas(move |bounds, _, _| measured.set(bounds), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            );
        let full = STRIP_HEIGHT * s + 1.0;
        Some(match animating {
            Some((_, showing, generation)) => {
                let easing = super::composer_animation::METRICS.easing;
                strip
                    .with_animation(
                        gpui::ElementId::Name(format!("chat-pills-strip-{generation}").into()),
                        Animation::new(duration).with_easing(move |t: f32| {
                            super::composer_animation::eased(&easing, t)
                        }),
                        move |strip, delta| {
                            let open = if showing { delta } else { 1.0 - delta };
                            strip.h(px(full * open)).opacity(open)
                        },
                    )
                    .into_any_element()
            }
            None => strip.h(px(full)).into_any_element(),
        })
    }

    /// The pills, each measured: its border box for the "+N" and menus, and a panel pill's width for
    /// the fit (`pills_strip_fit`), with its label or without as it was drawn.
    fn measured_strip_pills(&self, pills: Vec<(StripItem, AnyElement)>, s: f32) -> Vec<AnyElement> {
        let measured = self.pills_strip.pill_bounds.clone();
        {
            let mut bounds = measured.borrow_mut();
            bounds.clear();
            bounds.resize(pills.len(), Bounds::default());
        }
        *self.pills_strip.items.borrow_mut() = pills.iter().map(|(item, _)| item.clone()).collect();
        let widths = self.pills_strip.widths.clone();
        let overflow_width = self.pills_strip.overflow_width.clone();
        pills
            .into_iter()
            .enumerate()
            .map(|(index, (item, pill))| {
                let measured = measured.clone();
                let widths = widths.clone();
                let overflow_width = overflow_width.clone();
                div()
                    .relative()
                    .flex()
                    .flex_shrink_0()
                    .child(pill)
                    .child(
                        canvas(
                            move |bounds, _, _| {
                                if let Some(slot) = measured.borrow_mut().get_mut(index) {
                                    *slot = bounds;
                                }
                                let width = f32::from(bounds.size.width) / s;
                                if width <= 0.0 {
                                    return;
                                }
                                match &item {
                                    StripItem::Panel {
                                        id,
                                        collapsed,
                                        label,
                                    } => {
                                        let mut widths = widths.borrow_mut();
                                        let entry = widths.entry(id.clone()).or_default();
                                        if *label <= 0.0 {
                                            *entry = (Some(width), Some(width));
                                        } else if *collapsed {
                                            entry.1 = Some(width);
                                        } else {
                                            entry.0 = Some(width);
                                        }
                                    }
                                    StripItem::Overflow => overflow_width.set(Some(width)),
                                    StripItem::Fixed | StripItem::Page => {}
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .into_any_element()
            })
            .collect()
    }

    /// A pill's label in the band, or `None` once the band is so narrow that it is dropped
    /// (`at`: `SQUEEZE_CHIPS` or `SQUEEZE_BOOST`). Notes the room it takes for the fit.
    pub(super) fn band_label(
        &self,
        at: usize,
        label: &str,
        weight: gpui::FontWeight,
        size: f32,
        p: &ChatAppearance,
        cx: &gpui::App,
    ) -> Option<String> {
        let width = super::fonts::label_width(label, &p.font, weight, size * p.scale, cx) / p.scale;
        let mut labels = self.pills_strip.labels.get();
        // With the 5px gap before it.
        labels[at - 1] += width + 5.0;
        self.pills_strip.labels.set(labels);
        (self.pills_strip.plan.borrow().squeeze < at).then(|| label.to_string())
    }

    /// Measures the drawn band and plans its next draw (`plan_band`): the band's last child, so the
    /// pills before it are measured already.
    ///
    /// CDXC:SessionChat 2026-11-10 DECISION:
    /// User, of the row scrolling sideways behind edge fades (Board and Autopilot faded at its two
    /// edges once the pills grew to 13px): "the pills hiding is still bad, please make this simpler".
    /// Supersedes the 2026-10-28 and 2026-11-08 edge fades and the sideways scroll.
    fn band_fit(&self, p: &ChatAppearance, cx: &mut Context<Self>) -> AnyElement {
        let s = p.scale;
        let cells = &self.pills_strip;
        let pill_bounds = cells.pill_bounds.clone();
        let items = cells.items.clone();
        let order = cells.order.clone();
        let widths = cells.widths.clone();
        let plan = cells.plan.clone();
        let overflow_width = cells.overflow_width.clone();
        let presets = cells.presets.clone();
        let end_room = cells.end_room.get();
        let where_widths = cells.where_widths.get();
        let button = cells.remote_screen_room.get();
        let labels = cells.labels.get();
        let pinned = cells.pinned.clone();
        let offer_labels = cells.offer_labels.get();
        let offers_bare = cells.offers_bare.clone();
        let notify_target = self
            .composer_host
            .as_ref()
            .filter(|_| self.maximized_window.is_none())
            .map(|host| host.entity_id())
            .unwrap_or_else(|| cx.entity_id());
        canvas(
            move |band, _, cx| {
                let drawn = plan.borrow().squeeze;
                let offers = pinned[2].get();
                if offers > 0.0 {
                    let labels = if drawn < SQUEEZE_CHIPS {
                        offer_labels
                    } else {
                        0.0
                    };
                    offers_bare.set(offers - labels + BAND_GAP);
                }
                // What the where pill, the Remote screen button and the pills share.
                let pinned: f32 = pinned
                    .iter()
                    .map(|width| width.get())
                    .filter(|width| *width > 0.0)
                    .map(|width| width + BAND_GAP)
                    .sum();
                let room = f32::from(band.size.width) / s - 2.0 * STRIP_PAD_X - end_room - pinned;
                let fixed: Vec<f32> = items
                    .borrow()
                    .iter()
                    .zip(pill_bounds.borrow().iter())
                    .filter(|(item, _)| **item == StripItem::Fixed)
                    .map(|(_, bounds)| f32::from(bounds.size.width) / s)
                    .collect();
                let order = order.borrow();
                let current = plan.borrow().clone();
                let measured: Option<Vec<(f32, f32, f32)>> = order
                    .iter()
                    .map(|(id, label)| {
                        if let Some(preset) = presets.borrow().get(id) {
                            return Some(*preset);
                        }
                        let (full, icon) = widths.borrow().get(id).copied().unwrap_or_default();
                        pill_widths(full, icon, *label).map(|(full, icon)| (full, icon, icon))
                    })
                    .collect();
                let next = match measured {
                    Some(pills) => {
                        let fit = plan_band(
                            room,
                            current.squeeze,
                            labels,
                            offers_bare.get(),
                            where_widths,
                            button,
                            &fixed,
                            &pills,
                            overflow_width.get().unwrap_or(OVERFLOW_ESTIMATE),
                        );
                        let (hidden, collapsed, tiny) = fit.pills;
                        let visible = order.len() - hidden;
                        let ids = |from: usize| {
                            order[visible - from..visible]
                                .iter()
                                .map(|(id, _)| id.clone())
                                .collect()
                        };
                        StripPlan {
                            collapsed: ids(collapsed),
                            tiny: ids(tiny),
                            hidden,
                            where_tier: fit.where_tier,
                            remote_screen_dropped: fit.remote_screen_dropped,
                            squeeze: fit.squeeze,
                        }
                    }
                    // A pill never drawn has no width yet: show them all once to measure it.
                    None if current.hidden > 0 => StripPlan::default(),
                    None => return,
                };
                if next != current {
                    *plan.borrow_mut() = next;
                    cx.notify(notify_target);
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }

    /// One of the band's pinned groups at its left, measured into `pinned[index]` (0 when empty).
    fn pinned_group(&self, index: usize, pills: Vec<AnyElement>, s: f32) -> Option<gpui::Div> {
        let width = self.pills_strip.pinned[index].clone();
        if pills.is_empty() {
            width.set(0.0);
            return None;
        }
        Some(
            div()
                .relative()
                .flex()
                .items_center()
                .flex_shrink_0()
                .gap(px(PILL_GAP * s))
                .children(pills)
                .child(
                    canvas(
                        move |bounds, _, _| width.set(f32::from(bounds.size.width) / s),
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::strip_menu_left;
    use gpui::{Bounds, Pixels, point, px, size};

    fn rect(left: f32, width: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(left), px(500.0)), size(px(width), px(22.0)))
    }

    /// A chat box from x 100 to 900.
    fn chat_box() -> Bounds<Pixels> {
        Bounds::new(point(px(100.0), px(499.0)), size(px(800.0), px(33.0)))
    }

    #[test]
    fn a_pill_in_the_right_half_puts_the_menu_s_right_edge_on_its_own() {
        // The Tasks pill at 760..840: a 360-wide menu ends at 840, not at the box's left.
        assert_eq!(
            strip_menu_left(rect(760.0, 80.0), chat_box(), px(360.0)),
            px(480.0)
        );
    }

    #[test]
    fn a_pill_in_the_left_half_puts_the_menu_s_left_edge_on_its_own() {
        assert_eq!(
            strip_menu_left(rect(200.0, 80.0), chat_box(), px(440.0)),
            px(200.0)
        );
    }

    #[test]
    fn a_menu_that_would_leave_the_box_shifts_inside_it() {
        // A right-half pill at 480..560: right-aligned, a 470-wide menu would start at 90, left
        // of the box, and left-aligned it would end at 950, past it; it starts at the box's left.
        assert_eq!(
            strip_menu_left(rect(480.0, 80.0), chat_box(), px(470.0)),
            px(100.0)
        );
        // A left-half pill at 300..480 with a 700-wide menu ends at the box's right instead.
        assert_eq!(
            strip_menu_left(rect(300.0, 180.0), chat_box(), px(700.0)),
            px(200.0)
        );
    }

    #[test]
    fn a_menu_wider_than_the_box_starts_at_its_left_edge() {
        assert_eq!(
            strip_menu_left(rect(760.0, 80.0), chat_box(), px(1000.0)),
            px(100.0)
        );
    }
}
