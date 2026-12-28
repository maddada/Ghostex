//! A WSL gxserver whose settings file now comes from another Windows app
//! (packages/settings-catalog/src/windows_app.rs, which has the reason).

use ghostex_gx_core::settings_sync::setting_of_sync_key;
use ghostex_settings_catalog::spaces::SWITCH_KEY;
use ghostex_settings_catalog::windows_app::{WindowsAppProfile, PROFILE_KEY};
use serde_json::Value;

use super::engine::Engine;
use crate::domain::DomainStateError;

impl Engine<'_> {
    pub(super) fn windows_app_profile(&self) -> Option<WindowsAppProfile> {
        WindowsAppProfile::parse(self.settings()?.get(PROFILE_KEY)?.as_str()?)
    }

    /// Before anything reads what changed: what a new app starts with is no change made here. Its
    /// values seed as a new computer's do, and what is synced comes back to it. Of an app in use for
    /// longer that holds only for Spaces and Unsend, where it still has them off from its start.
    pub(super) fn meet_settings_file(&mut self) {
        let Some(app) = self.windows_app_profile() else {
            return;
        };
        if self.store.settings_file_from.as_ref() == Some(&app.id) {
            return;
        }
        let spaces_off = app.spaces_started_off
            && self
                .settings()
                .and_then(|settings| settings.get(SWITCH_KEY))
                == Some(&Value::Bool(false));
        let mut waits = self.store.settings_file_waits;
        let mut baselines = std::mem::take(&mut self.store.value_baselines);
        for baseline in baselines.values_mut() {
            baseline.retain(|key, _| {
                let Some(setting) = setting_of_sync_key(key) else {
                    return true;
                };
                let no_choice = app.new
                    || (spaces_off && setting == SWITCH_KEY)
                    || self.unsend_only_started_so(key);
                waits |= no_choice;
                !no_choice
            });
        }
        self.store.value_baselines = baselines;
        self.store.settings_file_waits = waits;
        self.store.settings_file_from = Some(app.id);
    }

    /// Takes in what changed here, and hands the app that [`Self::meet_settings_file`] met what is
    /// synced, once it is open. No exchange does that while no other computer has news.
    pub(super) fn export_and_greet_app(&mut self) -> Result<(), DomainStateError> {
        if self.store.settings_file_waits && self.state.event_hub.has_open_app() {
            self.store.settings_file_waits = false;
            return self.import();
        }
        self.export()
    }
}
