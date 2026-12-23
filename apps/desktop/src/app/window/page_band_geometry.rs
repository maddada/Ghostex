//! The page window's and the dock ask panel's top bands and their round controls, in points. Plain constants with no `crate::*`,
//! so `native_modal_demo` can include this file for its `page-window-band` preview.

/// The dock ask panel's band over its content, which holds its floating controls.
pub(crate) const TOP_BAND_HEIGHT: f32 = 36.0;
/// The page window's band over the page's top edge, which holds the floating controls and, across
/// from them, the page's send bar (visual_page_modal/send_bar.rs), and moves the window
/// (CDXC:SessionChat 2026-11-04 DECISION in visual_page_modal.rs). The controls' inset above and
/// below them.
pub(crate) const PAGE_BAND_HEIGHT: f32 = 42.0;
/// The floating controls' diameter, and how far they sit from the window's top edge and from its
/// side edge, the same both ways.
///
/// CDXC:SessionChat 2026-11-11 DECISION:
/// User, of the page window's round buttons sitting closer to the top edge than to the right edge: "make them have padding from top same as from right". The controls hang from the band's top at `CONTROL_INSET` and keep that inset from the side they sit on (the left with the close button first when Close buttons on the right is off, CDXC:AppModal 2026-11-10 in window/round_close_button.rs). They used to be centred in the 36pt band, 5pt from the top and 10pt from the side.
pub(crate) const CONTROL_SIZE: f32 = 26.0;
pub(crate) const CONTROL_INSET: f32 = 8.0;
