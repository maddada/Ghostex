//! Settings > Browser > Browser Profiles on the app's side: the profile list it shows (`browserProfiles`),
//! renaming, picking an icon and deleting a profile, and the Profile menu's Modify… row that opens
//! the page (CDXC:Browser 2026-12-06 DECISION at `BrowserProfileModel`).
//!
//! A window's profile list is part of its own saved layout, while a generated profile's browser
//! data (`profile-N`) is shared by every window, so a rename, an icon and a delete reach every open
//! window that lists the profile.
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/browser_profiles.rs (the page),
//! apps/desktop/src/cef/shell/browser.rs (`clear_memory_browser_profile`).
use crate::app::core::*;
use crate::app::custom_links::{CUSTOM_LINK_OWN_PROFILE, custom_link_page_profile};
use crate::app::model::browser_profiles::*;
use crate::app::model::browser_tabs::types::*;
use crate::app::workspace_windows::other_workspace_window_apps;
use crate::cef;
use serde_json::{Value, json};

/// The Settings page id (`SettingsTabId::BrowserProfiles`).
/// Browser's last group, which this id opens the page at (`OLD_SETTINGS_PAGES` in the settings catalog).
const SETTINGS_PAGE: &str = "browserProfiles";

impl GhostexGpuiApp {
    /// Modify… in a Browser Profile menu.
    pub(crate) fn open_browser_profiles_settings(&mut self, cx: &mut gpui::Context<Self>) {
        self.open_gpui_settings_tab_from_new_thread_picker(SETTINGS_PAGE, cx);
    }

    /// A `browserProfiles` message from Settings: `op` is `read`, `rename` (`profileId`, `name`),
    /// `setIcon` (`profileId`, `icon`, empty for the number) or `delete` (`profileId`). Every op
    /// answers with the list as it is now.
    pub(crate) fn handle_browser_profiles_command(
        &mut self,
        command: &serde_json::Map<String, Value>,
        cx: &mut gpui::Context<Self>,
    ) {
        let profile = command
            .get("profileId")
            .and_then(Value::as_u64)
            .map(BrowserProfileId)
            .filter(|profile| self.browser_profiles.contains_profile(*profile));
        let text = |key: &str| command.get(key).and_then(Value::as_str).unwrap_or_default();
        match (command.get("op").and_then(Value::as_str), profile) {
            (Some("rename"), Some(profile)) => {
                let name = text("name").to_string();
                self.for_each_window_listing(profile, cx, move |app, cx| {
                    if app.browser_profiles.rename(profile, &name) {
                        app.persist_shell_layout_state();
                        cx.notify();
                    }
                });
            }
            (Some("setIcon"), Some(profile)) => {
                let icon = Some(text("icon").to_string()).filter(|icon| !icon.is_empty());
                self.for_each_window_listing(profile, cx, move |app, cx| {
                    if app.browser_profiles.set_icon(profile, icon.as_deref()) {
                        app.persist_shell_layout_state();
                        cx.notify();
                    }
                });
            }
            (Some("delete"), Some(profile)) => self.delete_browser_profile(profile, cx),
            _ => {}
        }
        self.send_browser_profiles_to_settings(cx);
    }

    /// Runs `apply` on this window and every other open window whose list has `profile`.
    fn for_each_window_listing(
        &mut self,
        profile: BrowserProfileId,
        cx: &mut gpui::Context<Self>,
        apply: impl Fn(&mut GhostexGpuiApp, &mut gpui::Context<GhostexGpuiApp>) + 'static,
    ) {
        apply(self, cx);
        for app in other_workspace_window_apps(cx.entity_id()) {
            app.update(cx, |app, cx| {
                if app.browser_profiles.contains_profile(profile) {
                    apply(app, cx);
                }
            });
        }
    }

    /// Answers Settings with this window's profiles, each with its name, icon and what still
    /// uses it in any window.
    pub(crate) fn send_browser_profiles_to_settings(&mut self, cx: &mut gpui::Context<Self>) {
        let others = other_workspace_window_apps(cx.entity_id());
        let profiles: Vec<Value> = self
            .browser_profiles
            .profile_ids()
            .map(|profile| {
                let mut used_by = self.browser_profile_users_here(profile);
                for app in &others {
                    used_by.extend(app.read(cx).browser_profile_users_here(profile));
                }
                if custom_link_page_profile() == Some(profile) {
                    used_by.push("Your links".to_string());
                }
                used_by.sort();
                used_by.dedup();
                json!({
                    "id": profile.0,
                    "label": self.browser_profiles.label(profile),
                    "defaultLabel": profile.display_label(),
                    "name": self.browser_profiles.names.get(&profile),
                    "icon": self.browser_profiles.icons.get(&profile),
                    "isDefault": profile == BrowserProfileId::default_profile(),
                    "usedBy": used_by,
                })
            })
            .collect();
        self.dispatch_open_gpui_app_modal_message(
            json!({ "type": "browserProfiles", "profiles": profiles }),
            cx,
        );
    }

    /// The projects of this window whose Browser has a page in `profile`.
    fn browser_profile_users_here(&self, profile: BrowserProfileId) -> Vec<String> {
        let uses = |tabs: &BrowserTabModel| tabs.tabs.iter().any(|tab| tab.profile_id == profile);
        let mut users = Vec::new();
        if uses(&self.browser_tabs) {
            users.push(
                self.browser_tabs_project_id
                    .as_deref()
                    .and_then(|project_id| self.parked_project_title(project_id))
                    .or_else(|| {
                        Some(self.project_name.trim().to_string()).filter(|name| !name.is_empty())
                    })
                    .unwrap_or_else(|| "This window's Browser".to_string()),
            );
        }
        for (project_id, tabs) in &self.parked_browser_tabs_by_project {
            if uses(tabs) {
                users.push(
                    self.parked_project_title(project_id)
                        .unwrap_or_else(|| project_id.clone()),
                );
            }
        }
        users
    }

    /// Delete on Settings > Browser > Browser Profiles, after its confirmation: the profile leaves every
    /// window's list, the pages open in it move to Default (and load again there), Your links
    /// go back to its own profile, and the profile's cookies, sign-ins, history and site
    /// answers are cleared. Default cannot be deleted.
    pub(crate) fn delete_browser_profile(
        &mut self,
        profile: BrowserProfileId,
        cx: &mut gpui::Context<Self>,
    ) {
        if profile == BrowserProfileId::default_profile() {
            return;
        }
        let label = self.browser_profiles.label(profile);
        self.for_each_window_listing(profile, cx, move |app, cx| {
            app.remove_browser_profile_here(profile, cx);
        });
        if custom_link_page_profile() == Some(profile) {
            self.select_custom_link_profile(CUSTOM_LINK_OWN_PROFILE, cx);
        }
        cef::clear_memory_browser_profile(&profile.cef_profile_string());
        cef::clear_remote_browser_profile_jars(profile.0);
        self.dispatch_gpui_workspace_action_toast(
            "success",
            "Profile deleted",
            &format!("{label} and its sign-ins are gone. Its pages now open in Default."),
            cx,
        );
    }

    /// This window's part of a delete: the list, its pages (live and parked projects') and its
    /// site permission answers.
    fn remove_browser_profile_here(
        &mut self,
        profile: BrowserProfileId,
        cx: &mut gpui::Context<Self>,
    ) {
        let default = BrowserProfileId::default_profile();
        self.browser_profiles.remove_profile(profile);
        let live: Vec<BrowserTabId> = self
            .browser_tabs
            .tabs
            .iter()
            .filter(|tab| tab.profile_id == profile)
            .map(|tab| tab.id)
            .collect();
        for tab_id in &live {
            self.browser_tabs.set_tab_profile(*tab_id, default);
            self.remove_browser_surface(*tab_id, cx);
        }
        for (project_id, tabs) in self.parked_browser_tabs_by_project.iter_mut() {
            let moved: Vec<BrowserTabId> = tabs
                .tabs
                .iter()
                .filter(|tab| tab.profile_id == profile)
                .map(|tab| tab.id)
                .collect();
            for tab_id in moved {
                tabs.set_tab_profile(tab_id, default);
                if let Some(surface) = self
                    .parked_browser_runtimes_by_project
                    .get_mut(project_id)
                    .and_then(|runtime| runtime.surfaces.remove(&tab_id))
                {
                    surface.update(cx, |surface, _| surface.set_visible(false));
                }
            }
        }
        self.browser_media_permission_decisions
            .forget_profile(profile);
        if !live.is_empty() {
            self.sync_active_browser_tab_surface(cx);
        }
        self.persist_shell_layout_state();
        cx.notify();
    }
}
