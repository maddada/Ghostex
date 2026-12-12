//! The app's small UI scale: three corner sizes, one hover wash and one focus ring, shared by the
//! places people look at first (the sidebar, tabs, Settings, menus and the chat).
//!
//! CDXC:DesignSystem 2026-12-08 DECISION:
//! User picked "A small scale, applied to the ten most visible places" on the UI consistency
//! decision page: three corner sizes (6 px for tabs, rows, menu items and small buttons; 10 px for
//! menus, popovers, cards and dialogs; 18 px for the chat box and chat bubbles only), the same
//! light hover wash on every clickable row, and one focus ring. Glows stay only on drop targets.
//! Less-seen screens keep their own numbers until they move to this scale.
//! SEE-ALSO: apps/mobile/app/src/theme/palette.ts (`GhostexUiScale`, the phone's copy of the scale).
use gpui::{BoxShadow, Rgba, point, px};

/// Tabs, rows, menu items and small buttons.
pub(crate) const UI_RADIUS_SMALL: f32 = 6.0;
/// Menus, popovers, cards and dialogs.
pub(crate) const UI_RADIUS_PANEL: f32 = 10.0;
/// The chat box and chat bubbles only.
pub(crate) const UI_RADIUS_CHAT: f32 = 18.0;

/// How strong the hover wash is: the foreground at this alpha. A filled control (a button, a
/// raised field) adds it to its rest fill instead, so its hover is one wash brighter.
///
/// CDXC:DesignSystem 2026-12-09 DECISION:
/// User picked every group but "Spacing and row heights" on the "UI consistency, what's left" page
/// ("Do all of it"): menus, header buttons, tabs, the sidebar, Quick Access, the Board and dialog
/// buttons hover with this one wash; tooltips, popovers, Board lanes and the less-seen screens move
/// to the 6 and 10 px corners; dialogs use the three text sizes below; every focusable button
/// shows `ui_focus_ring` (fields no longer do: the 2026-12-11 decision on [`ui_focus_ring`]). Row
/// heights and spacing stay as they are.
pub(crate) const UI_HOVER_WASH_ALPHA: f32 = 0.04;
/// A dialog's title.
pub(crate) const UI_TEXT_TITLE: f32 = 15.0;
/// A dialog's body copy and a setting's title.
pub(crate) const UI_TEXT_BODY: f32 = 13.0;
/// Small copy: a setting's subtitle, a field's label. The floor, like every text size.
pub(crate) const UI_TEXT_SMALL: f32 = UI_TEXT_MIN;
/// The smallest text the app draws, at 100% zoom: the size of the words in the pills above the chat
/// box (native_chat/pills_strip.rs, chat_pills.rs). A zoomed area multiplies it by its zoom like
/// any other size; nothing goes under it.
///
/// CDXC:DesignSystem 2026-12-12 DECISION:
/// User: "font is super tiny please make it bigger! ... we should have minimum size for font in this app which is the font of text in the pills of the chat box pills bar. any smaller is too tiny man". No text in the desktop app or the GPUI web build is smaller than the chat box pills' 13px (times the area's zoom): tooltips, badges, the sidebar, Inbox, menus, Settings, the Board, chat metadata and every other surface. A badge grows to hold its number instead. `cargo xtask typecheck` fails on a literal text size under it (tooling/xtask/src/min_text_size.rs).
/// SEE-ALSO: apps/mobile/app/src/theme/palette.ts (`GhostexUiScale.textMin`, the phone's floor, its chat box pills' size).
pub(crate) const UI_TEXT_MIN: f32 = 13.0;
/// The exceptions to [`UI_TEXT_MIN`] the user asked for, each back at its size from before the
/// floor: the account number or initials drawn over an agent's logo (the chat's model pill, the
/// usage meters, the drop feedback), the usage meters' two percentages and the hotkey letters
/// beside the model menu's Reasoning, Context and Fast icons ([`UI_TEXT_MARK`], 11px); the number
/// in a count bubble ([`UI_TEXT_COUNT`], 11px, and the Inbox bell's badge,
/// [`UI_TEXT_BELL_COUNT`], 9px); and the times in the chat and the Inbox ([`UI_TEXT_TIME`], 12px).
///
/// CDXC:DesignSystem 2026-12-12 DECISION:
/// User, two hours after the 13px floor, with screenshots of the usage meters, the model menu's R / C / F letters and the "70" over the model pill's logo: "please reduce size of font here ... they should be smaller by 2px pls these are too big actually". Then, with screenshots of a message's "08:02" and the Inbox's times: "the font for num of notificataions bubble is too big pls reduce size like it used to be. same for the sizes of times in these spots". Only these go under the floor; everything else keeps it.
// text-floor: the user's exception (the DECISION above)
pub(crate) const UI_TEXT_MARK: f32 = UI_TEXT_MIN - 2.0;
/// The number in a count bubble (`count_badge`): see [`UI_TEXT_MARK`] for the user's decision.
// text-floor: the user's exception (the DECISION on UI_TEXT_MARK)
pub(crate) const UI_TEXT_COUNT: f32 = UI_TEXT_MIN - 2.0;
/// The number on the Inbox bell's badge, in its 14px bubble: see [`UI_TEXT_MARK`].
// text-floor: the user's exception (the DECISION on UI_TEXT_MARK)
pub(crate) const UI_TEXT_BELL_COUNT: f32 = UI_TEXT_MIN - 4.0;
/// A time in the chat transcript (under a message, on a card's row) or in the Inbox: see
/// [`UI_TEXT_MARK`]. A Compact footer's time is half a pixel smaller.
// text-floor: the user's exception (the DECISION on UI_TEXT_MARK)
pub(crate) const UI_TEXT_TIME: f32 = UI_TEXT_MIN - 1.0;
/// How wide the focus ring is, outside the element's border.
pub(crate) const UI_FOCUS_RING_WIDTH: f32 = 3.0;
/// How strong the focus ring is: the ring colour at this alpha.
pub(crate) const UI_FOCUS_RING_ALPHA: f32 = 0.2;

/// The hover wash every clickable row shows: the foreground at 4%, a light veil on a dark surface
/// and a dark one on a light surface, so the row's size and border never change.
pub(crate) fn ui_hover_wash(foreground: Rgba) -> Rgba {
    super::rgba_of(foreground, UI_HOVER_WASH_ALPHA)
}

/// The focus ring drawn around a focused button or row: 3 px of the ring colour at 20%, outside
/// the element. Pair it with a border in the ring colour.
///
/// CDXC:DesignSystem 2026-12-11 DECISION:
/// User, on the Send Bug / Feedback pop-up's focused GitHub username field: "I don't want this blueish glow at all. make all of them have similar effect [to the] search bar in settings pls instead". Text fields, text areas and the field-shaped controls (selects, number fields, filter boxes) in every modal, dialog, Settings page and the Board never wear this ring: focused, they show only their 1px border in the palette's muted text colour, the Settings search box's look (CDXC:DesignSystem 2026-12-09 on `render_search` in settings_modal/shell.rs), with no glow, no tint and no theme Focus ring colour. Supersedes the 2026-12-09 rule that every field shows this ring; buttons and rows keep it.
pub(crate) fn ui_focus_ring(ring: Rgba) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: super::rgba_of(ring, UI_FOCUS_RING_ALPHA).into(),
        offset: point(px(0.0), px(0.0)),
        blur_radius: px(0.0),
        spread_radius: px(UI_FOCUS_RING_WIDTH),
        inset: false,
    }]
}

/// [`ui_focus_ring`] drawn just inside the edge, for a control whose fill is see-through (a
/// neutral button, a switch row with no fill): an outer ring is a solid shape under the whole box,
/// so it would show through such a fill as a tint instead of reading as a ring.
pub(crate) fn ui_focus_ring_inset(ring: Rgba) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: super::rgba_of(ring, UI_FOCUS_RING_ALPHA).into(),
        offset: point(px(0.0), px(0.0)),
        blur_radius: px(0.0),
        spread_radius: px(UI_FOCUS_RING_WIDTH),
        inset: true,
    }]
}
