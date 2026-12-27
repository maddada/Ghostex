//! Which Settings pages the rail lists: the ones that matter now. A page about something optional
//! that is not turned on or set up is left out; it stays one search, one link or one row of
//! Settings > Extensions (tabs/extensions/more_pages.rs) away, and shows in the rail while it is
//! open.
//!
//! CDXC:Settings 2026-12-27 DECISION:
//! User: "i wanna simplify ghostex a lot", and picked "Fewer Settings pages: 59 pages exist. A page for something you haven't turned on shows only after you turn it on", under "Nothing is deleted: the rest is one click or a search away." So the rail leaves out the page of a built-in extension that is off and of an optional feature that was never set up here ([`SettingsStore::page_in_use`] names each and what brings it back), a page with a setting the user changed always shows, and the pages everybody uses are never left out. A search finds every page as before, a link opens a page that isn't listed (one whose extension is off says so with a Turn on button, off_page.rs), and Settings > Extensions lists what is left out. This supersedes CDXC:Settings 2026-10-29 in rail.rs (Q745, "Never hide pages; only rows inside pages"), which was about Show Advanced, and Grok Bot's page staying listed before it is connected (2026-11-19 in packages/settings-catalog/src/data/official_extensions.rs).
//! SEE-ALSO: server/src/settings_pages_in_use.rs (what is set up on this computer).
use super::catalog::settings_catalog;
use super::model::SettingsTabId;
use super::store::{SettingsStore, store_gxserver_rpc};
use ghostex_settings_catalog::Platform;
use ghostex_settings_catalog::built_in_extensions as built_in;
use gpui::{App, Entity};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::time::Duration;

/// The host payload kind [`refresh_pages_in_use`] keeps gxserver's answer under.
pub(crate) const PAGES_IN_USE_PAYLOAD: &str = "settingsPagesInUse";

/// The optional pages whose setup gxserver knows.
const SET_UP_PAGES: &[SettingsTabId] = &[
    SettingsTabId::Autopilot,
    SettingsTabId::ComputerUse,
    SettingsTabId::Dictation,
    SettingsTabId::GrokBot,
    SettingsTabId::MediaGen,
    SettingsTabId::Secrets,
    SettingsTabId::Sharing,
    SettingsTabId::Storage,
    SettingsTabId::Sync,
    SettingsTabId::VoiceAgent,
];

thread_local! {
    /// gxserver's last answer in this app run, so the next Settings window opens with its rail
    /// complete instead of filling it in a moment later.
    static LAST_ANSWER: RefCell<Option<Value>> = const { RefCell::new(None) };
}

impl SettingsStore {
    /// The built-in extension that owns page `tab` and is off here, if that is why the page has
    /// nothing to show.
    pub(crate) fn page_turned_off(&self, tab: SettingsTabId) -> Option<&'static str> {
        if self.built_in_extension_allows_page(tab) {
            return None;
        }
        built_in::feature_owning_page(tab.id())
            .filter(|id| built_in::available_on(id, Platform::current()))
    }

    /// The page exists here at all: not on this kind of computer, without the built-in browser or
    /// without the Collab component it does not.
    pub(crate) fn page_exists_here(&self, tab: SettingsTabId) -> bool {
        built_in::page_available_on(tab.id(), Platform::current())
            && match tab {
                SettingsTabId::Collab => self.collab_installed(),
                // Browser profiles are the built-in browser's (CDXC:CefRuntime 2026-12-08 in
                // tabs/general/web_runtime.rs).
                SettingsTabId::BrowserProfiles => {
                    !super::tabs::general::web_runtime::built_in_browser_removed()
                }
                SettingsTabId::MacPermissions => {
                    super::tabs::mac_permissions::mac_permissions_listed(self)
                }
                _ => true,
            }
    }

    /// Whether the rail lists page `tab` (a search then keeps the ones it matches).
    pub(crate) fn page_listed(&self, tab: SettingsTabId) -> bool {
        if !self.page_exists_here(tab) {
            return false;
        }
        if tab == self.active_tab() {
            return true;
        }
        self.built_in_extension_allows_page(tab) && (self.is_searching() || self.page_in_use(tab))
    }

    /// The pages the rail leaves out although nothing turned them off: Settings > Extensions lists
    /// them. A page of an extension that is off has that extension's card there already.
    pub(crate) fn pages_not_in_use(&self) -> Vec<SettingsTabId> {
        SettingsTabId::RAIL_ORDER
            .into_iter()
            .filter(|tab| {
                self.page_exists_here(*tab)
                    && self.built_in_extension_allows_page(*tab)
                    && !self.page_in_use(*tab)
            })
            .collect()
    }

    /// Whether what page `tab` is about is turned on or set up here; every page about something
    /// everybody has is.
    fn page_in_use(&self, tab: SettingsTabId) -> bool {
        let in_use = match tab {
            // Broadcast mode or Hide account emails is on.
            SettingsTabId::BroadcastMode => {
                self.bool("screenshotMode") || self.bool("hideAccountEmails")
            }
            // Show debug UI controls is on.
            SettingsTabId::Debugging => self.bool("debuggingMode"),
            // Seeing this computer's screen from other devices is on.
            SettingsTabId::DevicesScreen => self.bool("remoteScreenEnabled"),
            // A voice key is saved, Hex or Superwhisper is installed, or Hey Ghostex is on.
            SettingsTabId::Dictation => self.set_up_here(tab) || self.bool("heyGhostexEnabled"),
            // The Browser has a second profile, or its first has a name or an icon.
            SettingsTabId::BrowserProfiles => self.has_browser_profiles(),
            tab if SET_UP_PAGES.contains(&tab) => self.set_up_here(tab),
            _ => return true,
        };
        in_use || self.page_has_changed_setting(tab)
    }

    /// gxserver's word on page `tab` (server/src/settings_pages_in_use.rs). Until it answers the
    /// page is left out; a gxserver that can't say (an older one, a failed read) leaves out none.
    fn set_up_here(&self, tab: SettingsTabId) -> bool {
        // The user may just have set it up on the page they are leaving: it stays until the read
        // that follows answers.
        if self.optional_page_left() == Some(tab) {
            return true;
        }
        let set_up = |answer: &Value| {
            answer["pages"]
                .get(tab.id())
                .and_then(Value::as_bool)
                .unwrap_or(true)
        };
        match self.host_payload(PAGES_IN_USE_PAYLOAD) {
            Some(answer) => set_up(answer),
            None => LAST_ANSWER.with(|last| last.borrow().as_ref().is_some_and(set_up)),
        }
    }

    fn has_browser_profiles(&self) -> bool {
        self.host_payload("browserProfiles")
            .and_then(|payload| payload["profiles"].as_array())
            .is_some_and(|profiles| {
                profiles.len() > 1
                    || profiles
                        .iter()
                        .any(|profile| !profile["name"].is_null() || !profile["icon"].is_null())
            })
    }

    fn page_has_changed_setting(&self, tab: SettingsTabId) -> bool {
        settings_catalog().extra_tab(tab.id()).is_some_and(|page| {
            page.sections
                .iter()
                .flat_map(|section| section.settings.iter())
                .any(|row| self.is_modified(&row.key))
        })
    }
}

/// Whether gxserver decides if the rail lists `tab`.
pub(crate) fn asks_gxserver(tab: SettingsTabId) -> bool {
    SET_UP_PAGES.contains(&tab)
}

/// Asks this computer's gxserver what is set up here, when Settings opens and when a page that
/// sets something up is left, and the app for the Browser's profiles.
pub(crate) fn refresh_pages_in_use(store: &Entity<SettingsStore>, cx: &mut App) {
    super::store::post_store_message(
        store,
        json!({ "type": "browserProfiles", "op": "read" }),
        cx,
    );
    if !store.read(cx).request().gxserver_rpc_available {
        return;
    }
    let weak = store.downgrade();
    store_gxserver_rpc(
        store,
        "/api/readSettingsPagesInUse",
        json!({}),
        Duration::from_secs(10),
        move |result, cx| {
            // A failed read keeps the last answer; without one it answers for no page, which lists
            // them all.
            let mut answer = result
                .ok()
                .filter(|answer| answer["pages"].is_object())
                .or_else(|| LAST_ANSWER.with(|last| last.borrow().clone()))
                .unwrap_or_else(|| json!({ "pages": {} }));
            LAST_ANSWER.with(|last| *last.borrow_mut() = Some(answer.clone()));
            answer["type"] = json!(PAGES_IN_USE_PAYLOAD);
            let _ = weak.update(cx, |store, cx| store.receive_host_payload(answer, cx));
        },
        cx,
    );
}
