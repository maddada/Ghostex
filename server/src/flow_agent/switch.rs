//! Whether Flow works by itself on this computer.

use crate::server::AppState;

/// Never: nothing files chats into lanes or suggests merges of them.
///
/// CDXC:Islands 2026-12-25 WHY:
/// The user went back to one strip per project (Q135, `FlowDocument::for_strips` in gx-core), so no window shows the lanes this filed chats into, and it would go on moving chats where nobody sees it. Its switch in Settings > Background model went with it. The rest of the agent goes with the code of the lanes.
pub(super) fn organizes(_state: &AppState) -> bool {
    false
}
