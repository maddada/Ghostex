// C1 wave-3 re-cluster: the BrowserProfileId/BrowserProfileModel browser-profile types and their shell-state persistence, moved verbatim out of the
// types1.rs..types6.rs chunk split (docs/2026-08-22/repo-restructure/SPLITS.md
// C1) into this descriptively named module per its FOLLOW-UPS.md note (pure
// move, no logic changes).

use crate::app::consts::*;
use crate::app::model::json_helpers::*;
use crate::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct BrowserProfileId(pub(crate) u64);

impl BrowserProfileId {
    pub(crate) fn default_profile() -> Self {
        Self(BROWSER_PROFILE_DEFAULT_ID)
    }

    pub(crate) fn display_label(self) -> String {
        format!("Profile {}", self.0)
    }

    pub(crate) fn display_number(self) -> Option<u64> {
        (self != Self::default_profile()).then_some(self.0)
    }

    pub(crate) fn cef_profile_string(self) -> String {
        if self == Self::default_profile() {
            BROWSER_PROFILE_DEFAULT_CEF_ID.to_string()
        } else {
            format!("profile-{}", self.0)
        }
    }
}

/// The longest name a Browser profile keeps (longer names are cut).
pub(crate) const BROWSER_PROFILE_NAME_MAX_CHARS: usize = 40;

/// CDXC:Browser 2026-12-06 DECISION:
/// User (#1261): "Show a button at the bottom of the profile list that says \"Modify...\", and when you click on that, it opens the settings page that allows you to modify. This settings page needs to be next to the browser-related pages, like files and links. We can have one there called \"Browser Profiles\", and then you can edit there the name of the profile. Let's say you can delete it, and you can put a different icon for it too, okay?" A profile keeps the name and the icon (one of the command icons, `SPACE_EDITOR_ICONS`) picked on Settings > Browser > Browser Profiles; with none it reads "Profile N" and shows its number. Delete is offered for every profile but Default, asks first naming the projects and the Links page still using it, moves their pages to Default and clears the profile's cookies, sign-ins and history. Supersedes the 2026-06-23 rule that profiles have generated names only.
/// SEE-ALSO: apps/desktop/src/app/browser_profile_settings.rs (the Settings messages and Delete), apps/desktop/src/app/window/settings_modal/tabs/browser_profiles.rs (the page).
pub(crate) struct BrowserProfileModel {
    pub(crate) profiles: Vec<BrowserProfileId>,
    pub(crate) active_profile: BrowserProfileId,
    pub(crate) next_profile_id: u64,
    /// Names picked on Settings > Browser > Browser Profiles; a profile without one reads "Profile N".
    pub(crate) names: HashMap<BrowserProfileId, String>,
    /// Icon ids (command icon ids) picked there; a profile without one shows its number.
    pub(crate) icons: HashMap<BrowserProfileId, String>,
}

impl BrowserProfileModel {
    pub(crate) fn shell_default() -> Self {
        Self {
            profiles: vec![BrowserProfileId::default_profile()],
            active_profile: BrowserProfileId::default_profile(),
            next_profile_id: BROWSER_PROFILE_FIRST_GENERATED_ID,
            names: HashMap::new(),
            icons: HashMap::new(),
        }
    }

    pub(crate) fn contains_profile(&self, profile_id: BrowserProfileId) -> bool {
        self.profiles.contains(&profile_id)
    }

    pub(crate) fn active_profile_id(&self) -> BrowserProfileId {
        if self.contains_profile(self.active_profile) {
            self.active_profile
        } else {
            BrowserProfileId::default_profile()
        }
    }

    pub(crate) fn profile_ids(&self) -> impl Iterator<Item = BrowserProfileId> + '_ {
        self.profiles.iter().copied()
    }

    pub(crate) fn select_profile(&mut self, profile_id: BrowserProfileId) -> bool {
        if !self.contains_profile(profile_id) || self.active_profile_id() == profile_id {
            return false;
        }

        self.active_profile = profile_id;
        true
    }

    pub(crate) fn create_generated_profile(&mut self) -> Option<BrowserProfileId> {
        if self.profiles.len() >= BROWSER_PROFILE_MAX_PROFILES {
            return None;
        }

        let mut next_id = self.next_profile_id.max(BROWSER_PROFILE_FIRST_GENERATED_ID);
        while self.contains_profile(BrowserProfileId(next_id)) {
            if next_id == u64::MAX {
                return None;
            }
            next_id = next_id.saturating_add(1);
        }

        let profile_id = BrowserProfileId(next_id);
        self.profiles.push(profile_id);
        self.active_profile = profile_id;
        self.next_profile_id = next_id.saturating_add(1);
        Some(profile_id)
    }

    /// The profile's name: the one picked in Settings, else "Profile N".
    pub(crate) fn label(&self, profile_id: BrowserProfileId) -> String {
        self.names
            .get(&profile_id)
            .cloned()
            .unwrap_or_else(|| profile_id.display_label())
    }

    /// The picked icon's glyph, `None` while the profile shows its number.
    pub(crate) fn icon_glyph(&self, profile_id: BrowserProfileId) -> Option<&'static str> {
        use crate::app::window::settings_modal::fields::icon_picker::{
            command_icon_glyph, is_command_icon,
        };
        self.icons
            .get(&profile_id)
            .filter(|icon| is_command_icon(icon))
            .map(|icon| command_icon_glyph(icon))
    }

    /// Names the profile; an empty name goes back to "Profile N". Whether anything changed.
    pub(crate) fn rename(&mut self, profile_id: BrowserProfileId, name: &str) -> bool {
        if !self.contains_profile(profile_id) {
            return false;
        }
        let name = clean_browser_profile_name(name);
        if name.is_empty() {
            self.names.remove(&profile_id).is_some()
        } else {
            self.names.insert(profile_id, name.clone()) != Some(name)
        }
    }

    /// Gives the profile a command icon, or with `None` (or an unknown id) its number back.
    pub(crate) fn set_icon(&mut self, profile_id: BrowserProfileId, icon: Option<&str>) -> bool {
        use crate::app::window::settings_modal::fields::icon_picker::is_command_icon;
        if !self.contains_profile(profile_id) {
            return false;
        }
        match icon.filter(|icon| is_command_icon(icon)) {
            Some(icon) => self.icons.insert(profile_id, icon.to_string()).as_deref() != Some(icon),
            None => self.icons.remove(&profile_id).is_some(),
        }
    }

    /// Takes a profile out of the list with its name and icon; Default stays. Its pages and its
    /// saved data are the caller's (`delete_browser_profile`).
    pub(crate) fn remove_profile(&mut self, profile_id: BrowserProfileId) -> bool {
        if profile_id == BrowserProfileId::default_profile() || !self.contains_profile(profile_id) {
            return false;
        }
        self.profiles.retain(|id| *id != profile_id);
        self.names.remove(&profile_id);
        self.icons.remove(&profile_id);
        if self.active_profile == profile_id {
            self.active_profile = BrowserProfileId::default_profile();
        }
        true
    }
}

/// A typed profile name: one line, trimmed, at most `BROWSER_PROFILE_NAME_MAX_CHARS` characters.
pub(crate) fn clean_browser_profile_name(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(BROWSER_PROFILE_NAME_MAX_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

pub(crate) fn browser_profile_model_to_shell_state_json(
    model: &BrowserProfileModel,
) -> serde_json::Value {
    /*
    CDXC:Browser 2026-12-06 WHY:
    Browser profile shell state keeps the numeric profile ids, the active and next ids, and the name and icon id picked for each (CDXC:Browser 2026-12-06 DECISION at `BrowserProfileModel`). Never filesystem paths, CEF cache folders, cookies, credentials, history, URLs or page titles. `names` and `icons` are new keys an older Ghostex ignores, so going back keeps the profiles with their generated names.
    */
    let by_id = |map: &HashMap<BrowserProfileId, String>| {
        model
            .profile_ids()
            .filter_map(|profile_id| {
                map.get(&profile_id)
                    .map(|value| (profile_id.0.to_string(), serde_json::json!(value)))
            })
            .collect::<serde_json::Map<_, _>>()
    };
    serde_json::json!({
        "profiles": model
            .profile_ids()
            .map(|profile_id| serde_json::json!(profile_id.0))
            .collect::<Vec<_>>(),
        "activeProfileId": model.active_profile_id().0,
        "nextProfileId": model.next_profile_id.max(BROWSER_PROFILE_FIRST_GENERATED_ID),
        "names": by_id(&model.names),
        "icons": by_id(&model.icons),
    })
}

pub(crate) fn browser_profile_model_from_shell_state(
    value: &serde_json::Value,
) -> Option<BrowserProfileModel> {
    let object = value.as_object()?;
    let mut profiles = json_array_field(object, "profiles")?
        .iter()
        .map(json_u64_value)
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .filter(|profile_id| *profile_id >= BROWSER_PROFILE_DEFAULT_ID)
        .map(BrowserProfileId)
        .collect::<Vec<_>>();

    if !profiles.contains(&BrowserProfileId::default_profile()) {
        profiles.push(BrowserProfileId::default_profile());
    }
    profiles.sort_by_key(|profile_id| {
        if *profile_id == BrowserProfileId::default_profile() {
            0
        } else {
            profile_id.0
        }
    });
    profiles.dedup();
    if profiles.is_empty()
        || profiles.len() > BROWSER_PROFILE_MAX_PROFILES
        || has_duplicate_u64(
            &profiles
                .iter()
                .map(|profile_id| profile_id.0)
                .collect::<Vec<_>>(),
        )
    {
        return None;
    }

    let active_profile = json_u64_field(object, "activeProfileId")
        .map(BrowserProfileId)
        .filter(|profile_id| profiles.contains(profile_id))
        .unwrap_or_else(BrowserProfileId::default_profile);
    let max_profile_id = profiles
        .iter()
        .map(|profile_id| profile_id.0)
        .max()
        .unwrap_or(BROWSER_PROFILE_DEFAULT_ID);
    let next_profile_id = json_u64_field(object, "nextProfileId")
        .unwrap_or(BROWSER_PROFILE_FIRST_GENERATED_ID)
        .max(BROWSER_PROFILE_FIRST_GENERATED_ID)
        .max(max_profile_id.saturating_add(1));

    let by_id = |key: &str, clean: fn(&str) -> String| {
        object
            .get(key)
            .and_then(serde_json::Value::as_object)
            .map(|map| {
                map.iter()
                    .filter_map(|(id, value)| {
                        let profile_id = BrowserProfileId(id.parse().ok()?);
                        let value = clean(value.as_str()?);
                        (profiles.contains(&profile_id) && !value.is_empty())
                            .then_some((profile_id, value))
                    })
                    .collect::<HashMap<_, _>>()
            })
            .unwrap_or_default()
    };
    let names = by_id("names", clean_browser_profile_name);
    let icons = by_id("icons", |icon| icon.trim().to_string());

    Some(BrowserProfileModel {
        profiles,
        active_profile,
        next_profile_id,
        names,
        icons,
    })
}
