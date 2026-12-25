//! What Ghostex Flow keeps between frames about its part of the sidebar.

use super::space_panel::{AddedFor, SpacePanel};

#[derive(Default)]
pub(crate) struct FlowListState {
    pub(crate) space_panel: Option<SpacePanel>,
    pub(super) connecting: Option<AddedFor>,
    pub(super) adding: Option<AddedFor>,
}
