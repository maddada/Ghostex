//! A WSL gxserver whose settings file now comes from another Windows app
//! (packages/settings-catalog/src/windows_app.rs, which has the reason).

use super::engine::Engine;
use ghostex_gx_core::settings_sync::setting_of_sync_key;
use ghostex_settings_catalog::windows_app::{WindowsAppProfile, PROFILE_KEY};

impl Engine<'_> {
    pub(super) fn windows_app_profile(&self) -> Option<WindowsAppProfile> {
        WindowsAppProfile::parse(self.settings()?.get(PROFILE_KEY)?.as_str()?)
    }

    /// Before anything reads what changed: another app's settings file is no change made here. Its
    /// values seed as a new computer's do, and what is synced comes back to it.
    pub(super) fn meet_settings_file(&mut self) {
        let Some(profile) = self.windows_app_profile() else {
            return;
        };
        if self.store.settings_file_from.as_ref() == Some(&profile.id) {
            return;
        }
        if self.store.settings_file_from.is_some() || !profile.used_wsl_before {
            for baseline in self.store.value_baselines.values_mut() {
                baseline.retain(|key, _| setting_of_sync_key(key).is_none());
            }
        }
        self.store.settings_file_from = Some(profile.id);
    }
}
