//! The composer's merged model pill opens this picker: agent tabs, a model search, starred rows,
//! and one line with the effort slider and the buttons that flip a setting or open its list.

mod bottom_line;
mod flyout;
mod footer;
mod keys;
mod mode_row;
mod render;
mod state;
mod style;

pub(super) use flyout::flyout_height;
pub(super) use state::{ModelMenuState, menu_height};
pub(super) use style::{CARD_RADIUS, FLYOUT_WIDTH};

/// How much of the preferred card height the scrolling list can give up.
pub(super) const LIST_SHRINK: f32 = style::LIST_HEIGHT - style::MIN_LIST_HEIGHT;
