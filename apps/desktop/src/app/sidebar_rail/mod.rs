//! The rail: a 40pt column of pinnable icons at the window's left edge, left of the sidebar, that
//! stays when the sidebar hides. The rules (items, default pins, pin and
//! move) are gx-core's `sidebar_rail`; this draws it and runs its icons. Per-concern files; this
//! barrel stays thin. The web build compiles the same files and supplies its own `host`.
//!
//! SEE-ALSO: packages/gx-core/src/sidebar_rail.rs (the decision), render/root.rs (where the column
//! sits), native_sidebar/navigation.rs, native_sidebar/selectors.rs and native_sidebar/usage.rs (what
//! the sidebar leaves to the rail), claude_web/place.rs (`TakeoverPage`).

#[cfg(not(ghostex_web))]
mod closed;
mod fold;
#[cfg(not(ghostex_web))]
mod host;
mod menu;
mod model;
mod off;
mod pinned_open;
mod render;
mod tooltip;

#[cfg(not(ghostex_web))]
pub(crate) use host::RailCard;
#[cfg(not(ghostex_web))]
pub(crate) use menu::sidebar_rail_layout_now;
pub(crate) use model::*;
pub(crate) use off::rail_item_off;
#[cfg(not(ghostex_web))]
use pinned_open::draw_in_reveal;
pub(crate) use pinned_open::sidebar_rail_kept_open;
use pinned_open::{drag_region_unless_in_reveal, drawn_in_reveal};
#[cfg(not(ghostex_web))]
pub(crate) use render::window_lights_tab;
