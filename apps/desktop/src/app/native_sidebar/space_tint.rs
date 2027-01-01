//! Which colour this window's chrome takes from the selected Space (CDXC:Spaces 2026-12-07
//! DECISION in app/helpers/space_tint.rs).

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    /// Stores this window's tint before anything paints; each window's root render calls it.
    pub(crate) fn sync_space_tint(&self) {
        crate::app::helpers::set_space_tint(self.native_sidebar_space_tint());
    }

    /// The selected Space's colour, or `None` while the switch or Spaces is off, in the Bots mode,
    /// and in Home, the star (Active projects), Other or a grey Space.
    fn native_sidebar_space_tint(&self) -> Option<u32> {
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        if !ghostex_settings_catalog::spaces::tint_enabled(settings.object()) {
            return None;
        }
        let snapshot = self.native_sidebar.snapshot.as_ref()?;
        if !snapshot.spaces_enabled || (snapshot.bots_enabled && snapshot.bots_mode) {
            return None;
        }
        let space = snapshot.spaces.iter().find(|space| {
            space.selected
                && space.id != "other"
                && space.id != ghostex_gx_core::HOME_SPACE_ID
                && space.id != ghostex_gx_core::ACTIVE_SPACE_ID
        })?;
        crate::app::helpers::space_tint_color(&space.color)
    }
}
