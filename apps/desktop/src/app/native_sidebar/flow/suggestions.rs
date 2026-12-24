//! What the New lane box offers to bring along.

use crate::GhostexGpuiApp;
use crate::app::gx_store::flow_agent::FlowLaneFinds;

/// The box never gets longer than this many rows.
const MOST: usize = 6;

impl GhostexGpuiApp {
    /// What fits a lane called `name`, best first: what its words find, there at once, then what
    /// Flow finds on top of them.
    ///
    /// CDXC:Islands 2026-12-23 DECISION: User (Q14): "we just need a specific agent that's specialized at keeping everything organized automatically / with a ui like what you show in A / Call this agent Flow actually".
    pub(super) fn flow_lane_offers(&self, name: &str) -> FlowLaneFinds {
        self.gx_store_flow_lane_finds(name, MOST)
    }
}
