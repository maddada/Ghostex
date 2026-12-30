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
use gpui::{App, Context, Entity};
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

/// Names page `tab` for `SettingsStore::remember_rows`: 1 when the last answer had it in the rail,
/// 0 when not. So the rail is complete from the first frame after a start too, before gxserver
/// answers.
pub(super) fn rail_list(tab: SettingsTabId) -> String {
    format!("rail/{}", tab.id())
}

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
                // While nobody has said yet, only for whoever asked for it or had it the last time.
                SettingsTabId::Collab => {
                    self.collab_installed()
                        || (!self.collab_known()
                            && (tab == self.active_tab() || self.was_in_rail(tab) == Some(true)))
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
            tab if SET_UP_PAGES.contains(&tab) => self.set_up_here(tab),
            _ => return true,
        };
        in_use || self.page_has_changed_setting(tab)
    }

    /// Whether the last answer about page `tab` had it in the rail, also one before this start.
    fn was_in_rail(&self, tab: SettingsTabId) -> Option<bool> {
        self.known_rows(&rail_list(tab)).map(|rows| rows > 0)
    }

    /// gxserver's word on page `tab` (server/src/settings_pages_in_use.rs). Until it answers, and
    /// when it can't say (an older one, a failed read), the last answer about the page holds.
    /// Without any the page is left out until then, and stays when it can't say.
    pub(super) fn set_up_here(&self, tab: SettingsTabId) -> bool {
        // The user may just have set it up on the page they are leaving: it stays until the read
        // that follows answers.
        if self.optional_page_left() == Some(tab) {
            return true;
        }
        let before = || self.was_in_rail(tab);
        let set_up = |answer: &Value| {
            let said = answer["pages"].get(tab.id()).and_then(Value::as_bool);
            said.or_else(before).unwrap_or(true)
        };
        match self.host_payload(PAGES_IN_USE_PAYLOAD) {
            Some(answer) => set_up(answer),
            None => LAST_ANSWER
                .with(|last| last.borrow().as_ref().map(set_up))
                .or_else(before)
                .unwrap_or(false),
        }
    }

    /// Keeps what gxserver said of each page for the next start.
    fn remember_pages_in_use(&mut self, answer: &Value, cx: &mut Context<Self>) {
        for tab in SET_UP_PAGES {
            if let Some(in_use) = answer["pages"].get(tab.id()).and_then(Value::as_bool) {
                self.remember_rows(&rail_list(*tab), usize::from(in_use), cx);
            }
        }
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

/// Keeps an answer the app asked for before Settings was opened, unless a window read one since.
pub(crate) fn keep_pages_in_use(answer: Value) {
    if answer["pages"].is_object() {
        LAST_ANSWER.with(|last| _ = last.borrow_mut().get_or_insert(answer));
    }
}

/// Asks this computer's gxserver what is set up here, when Settings opens and when a page that
/// sets something up is left.
pub(crate) fn refresh_pages_in_use(store: &Entity<SettingsStore>, cx: &mut App) {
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
            // A failed read keeps the last answer; without one it says nothing of any page.
            let mut answer = result
                .ok()
                .filter(|answer| answer["pages"].is_object())
                .or_else(|| LAST_ANSWER.with(|last| last.borrow().clone()))
                .unwrap_or_else(|| json!({ "pages": {} }));
            LAST_ANSWER.with(|last| *last.borrow_mut() = Some(answer.clone()));
            answer["type"] = json!(PAGES_IN_USE_PAYLOAD);
            let _ = weak.update(cx, |store, cx| {
                store.remember_pages_in_use(&answer, cx);
                store.receive_host_payload(answer, cx);
            });
        },
        cx,
    );
}

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod tests {
    use super::super::super::native_modal_kit::ModalPalette;
    use super::super::fields::forget_answers;
    use super::super::model::{SettingsModalCommand, SettingsModalHost, SettingsOpenRequest};
    use super::super::palette::SettingsPalette;
    use super::super::restore::OpenFormMemory;
    use super::super::store::{COLLAB_COMPONENT_PAYLOAD, forget_remembered_rows};
    use super::*;
    use gpui::{AppContext as _, TestAppContext};
    use std::rc::Rc;

    /// Settings as it opens after a start of the app, with `memory` as saved before.
    fn opened(
        memory: Value,
        host: SettingsModalHost,
        cx: &mut TestAppContext,
    ) -> Entity<SettingsStore> {
        forget_answers();
        forget_remembered_rows();
        LAST_ANSWER.with(|last| *last.borrow_mut() = None);
        cx.new(|_| {
            SettingsStore::new(
                host,
                SettingsPalette::resolve(&ModalPalette::resolve(false, None)),
                SettingsOpenRequest {
                    gxserver_rpc_available: true,
                    ..Default::default()
                },
                json!({ "hud": { "settings": { "settingsModalNavigation": memory } } }),
                OpenFormMemory::default(),
            )
        })
    }

    fn listed(store: &Entity<SettingsStore>, tab: SettingsTabId, cx: &TestAppContext) -> bool {
        store.read_with(cx, |store, _| store.page_listed(tab))
    }

    fn saved(store: &Entity<SettingsStore>, cx: &mut TestAppContext) -> Value {
        store.update(cx, |store, cx| {
            store.persist_navigation(cx);
            store.value("settingsModalNavigation")
        })
    }

    /// Whether the rail has Share Links before and after gxserver's `answer`, and what is saved.
    fn visit(
        memory: Value,
        answer: Result<Value, String>,
        cx: &mut TestAppContext,
    ) -> (bool, bool, Value) {
        let asked = Rc::new(RefCell::new(None));
        let seen = asked.clone();
        let host: SettingsModalHost = Rc::new(move |command, _| {
            if let SettingsModalCommand::GxserverRpc { reply, .. } = command {
                *seen.borrow_mut() = Some(reply);
            }
        });
        let store = opened(memory, host, cx);
        let before = listed(&store, SettingsTabId::Sharing, cx);
        cx.update(|cx| refresh_pages_in_use(&store, cx));
        let reply = asked.borrow_mut().take().expect("gxserver is asked");
        cx.update(|cx| reply(answer, cx));
        let after = listed(&store, SettingsTabId::Sharing, cx);
        (before, after, saved(&store, cx))
    }

    #[gpui::test]
    fn the_rail_begins_as_the_last_answer_before_the_start_left_it(cx: &mut TestAppContext) {
        let says = |in_use: bool| Ok(json!({ "pages": { "sharing": in_use } }));
        let (before, after, memory) = visit(json!({}), says(true), cx);
        assert_eq!((before, after), (false, true));
        assert_eq!(memory["listRows"]["rail/sharing"], 1);

        // The app's next start: it is there before any answer, and the answer takes it out.
        let (before, after, memory) = visit(memory, says(false), cx);
        assert_eq!((before, after), (true, false));
        assert_eq!(memory["listRows"]["rail/sharing"], 0);
        let (before, after, _) = visit(memory, says(false), cx);
        assert_eq!((before, after), (false, false));
    }

    #[gpui::test]
    fn a_failed_read_changes_nothing_in_the_rail(cx: &mut TestAppContext) {
        let failed = || Err("no answer".to_string());
        for in_use in [true, false] {
            let kept = json!({ "listRows": { "rail/sharing": usize::from(in_use) } });
            let (before, after, memory) = visit(kept.clone(), failed(), cx);
            assert_eq!((before, after), (in_use, in_use));
            assert_eq!(memory["listRows"], kept["listRows"]);
        }
        // Nothing was ever said: no page is hidden for good, and nothing is kept.
        let (before, after, memory) = visit(json!({}), failed(), cx);
        assert_eq!((before, after), (false, true));
        assert!(memory["listRows"]["rail/sharing"].is_null());
    }

    #[gpui::test]
    fn shared_chats_is_in_the_rail_from_the_first_frame(cx: &mut TestAppContext) {
        let quiet = || -> SettingsModalHost { Rc::new(|_, _| {}) };
        let says = |store: &Entity<SettingsStore>, installed: bool, cx: &mut TestAppContext| {
            let answer = json!({ "type": COLLAB_COMPONENT_PAYLOAD, "installed": installed });
            store.update(cx, |store, cx| store.receive_host_payload(answer, cx));
        };
        let store = opened(json!({}), quiet(), cx);
        assert!(!listed(&store, SettingsTabId::Collab, cx));
        says(&store, true, cx);
        let memory = saved(&store, cx);

        let store = opened(memory, quiet(), cx);
        assert!(listed(&store, SettingsTabId::Collab, cx));
        says(&store, false, cx);
        assert!(!listed(&store, SettingsTabId::Collab, cx));
        assert_eq!(saved(&store, cx)["listRows"]["rail/collab"], 0);
    }
}
