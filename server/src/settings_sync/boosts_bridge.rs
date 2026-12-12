//! The Boosts category (`boosts`): the user's own Boosts, their order and the prompts they edited
//! of Ghostex's, kept in `<state>/boosts.json` (server/src/boosts.rs), one key each so two
//! computers' Boosts add up instead of one list replacing the other.
//!
//! Keys: `boosts/custom/<id>` (`{label, icon, prompt}`), `boosts/customOrder` (the ids in order)
//! and `boosts/prompt/<id>` (an edited prompt). The on/off switch and Triage's picks stay each
//! computer's own.
//!
//! SEE-ALSO: server/src/boosts.rs (CDXC:Boosts 2026-12-12, why Boosts sync and their ids are random).

use std::collections::BTreeMap;

use serde_json::Value;

use crate::domain::DomainStateError;

use super::engine::Engine;

/// The Boosts category's key prefix.
pub(super) const BOOSTS_CATEGORY: &str = "boosts";

fn io_error(error: std::io::Error) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: format!("Ghostex could not save the Boosts: {error}"),
    }
}

impl Engine<'_> {
    /// This computer's Boosts, by synced key. A Boost with an id numbered on this computer gets a
    /// random one first, so it never shares a key with another computer's.
    pub(super) fn boost_values(&self) -> Result<BTreeMap<String, Value>, DomainStateError> {
        crate::boosts::give_custom_ids_unique(&self.state.paths).map_err(io_error)?;
        Ok(crate::boosts::synced_values(&self.state.paths))
    }

    /// Makes this computer's Boosts say what `wanted` (key, value or `None`, origin) says.
    pub(super) fn write_boosts(
        &self,
        wanted: &[(String, Option<Value>, String)],
    ) -> Result<(), DomainStateError> {
        crate::boosts::write_synced(&self.state.paths, wanted).map_err(io_error)
    }
}
