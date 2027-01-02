//! What Ghostex Flow keeps between frames about its part of the sidebar.

use super::space_holds::{AddedFor, OpenHolds};

#[derive(Default)]
pub(crate) struct FlowListState {
    pub(super) space_holds: Option<OpenHolds>,
    pub(super) connecting: Option<AddedFor>,
    pub(super) adding: Option<AddedFor>,
}
