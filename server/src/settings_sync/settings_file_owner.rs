//! A WSL gxserver whose settings file now comes from another Windows app
//! (packages/settings-catalog/src/windows_app.rs, which has the reason).

use ghostex_gx_core::settings_sync::{
    category_setting_values, setting_of_sync_key, PRIMARY_CATEGORY, SYNC_CATEGORIES,
};
use ghostex_settings_catalog::windows_app::{WindowsAppProfile, PROFILE_KEY};
use serde_json::Value;

use super::engine::Engine;
use crate::domain::DomainStateError;

/// How many rounds hand the app what is synced. More than one, as an app can close or be busy; not
/// for good, as it could refuse a value.
const GREETINGS: u8 = 5;

impl Engine<'_> {
    pub(super) fn windows_app_profile(&self) -> Option<WindowsAppProfile> {
        WindowsAppProfile::from_value(self.settings()?.get(PROFILE_KEY)?)
    }

    /// Before anything reads what changed: in another app's settings file only what its user chose
    /// is a change. A default, or what its first start saved, seeds as a new computer's does, and
    /// what is synced comes back to the app. So do the Sync switches, which gxserver sets itself.
    /// Where this computer follows a main one, not even a choice goes out: whatever a computer had
    /// before it follows is replaced and kept for Go back (follow_main.rs).
    pub(super) fn meet_settings_file(&mut self) {
        let Some(app) = self.windows_app_profile() else {
            return;
        };
        let last = self.store.settings_file_from.replace(app.id);
        if last == self.store.settings_file_from || last.is_none() && app.used_wsl_before {
            return;
        }
        if !self.store.met_a_computer() {
            // Nobody else has these values: the app's file starts sync over, as a new computer's,
            // so what an app long gone had in WSL never comes up again.
            self.store.entries.retain(|key, _| {
                setting_of_sync_key(key).is_none() && key != super::unsend_start::STARTED_KEY
            });
            for baseline in self.store.value_baselines.values_mut() {
                baseline.retain(|key, _| setting_of_sync_key(key).is_none());
            }
            return;
        }
        let following: Vec<&str> = SYNC_CATEGORIES
            .iter()
            .map(|category| category.prefix)
            .filter(|prefix| {
                self.primary().is_some()
                    && !self.is_primary()
                    && self.enabled(&format!("{prefix}/"))
            })
            .collect();
        let mut baselines = std::mem::take(&mut self.store.value_baselines);
        for (prefix, baseline) in &mut baselines {
            let (_, defaults) = category_setting_values(prefix, self.settings());
            baseline.retain(|key, _| {
                let Some(setting) = setting_of_sync_key(key) else {
                    return true;
                };
                let saved = self.settings().and_then(|settings| settings.get(setting));
                prefix != PRIMARY_CATEGORY
                    && !following.contains(&prefix.as_str())
                    && !defaults.contains(key)
                    && (saved.is_none() || saved != app.started_with.get(setting))
                    && !self.unsend_only_started_so(key)
            });
        }
        self.store.value_baselines = baselines;
        self.start_settings_copy_over(&following);
        self.store.settings_file_greetings = GREETINGS;
    }

    /// Takes in what changed here, and hands the app that [`Self::meet_settings_file`] met what is
    /// synced, once it is open. No exchange does that while no other computer has news.
    pub(super) fn export_and_greet_app(&mut self) -> Result<(), DomainStateError> {
        if self.store.settings_file_greetings == 0 || !self.state.event_hub.has_open_app() {
            return self.export();
        }
        self.import()?;
        let agrees = (self.settings_patch.keys()).all(|key| self.retry_keys.contains(key));
        self.store.settings_file_greetings = if agrees {
            0
        } else {
            self.store.settings_file_greetings - 1
        };
        Ok(())
    }
}

/// Whether the app's first start turned Spaces off, not its user.
pub(super) fn spaces_started_off(app: &WindowsAppProfile) -> bool {
    app.started_with
        .get(ghostex_settings_catalog::spaces::SWITCH_KEY)
        == Some(&Value::Bool(false))
}
