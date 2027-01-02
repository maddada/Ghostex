//! What the Quick Access model reads: the sidebar's groups and sessions, the HUD, and the few host
//! facts the TypeScript controller read from the zustand store or client storage.

use std::collections::BTreeMap;

use ghostex_gx_protocol::CustomSessionTagsState;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::text::HotkeyPlatform;

/// One session row, with the fields `SidebarSessionItem` carries that Quick Access reads.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QuickAccessSession {
    /// The sidebar id: `combined-session:…`, `remote:…:session:…` or `gpui-browser:…`.
    pub session_id: String,
    pub last_interaction_at: Option<String>,
    pub alias: String,
    /// The daemon's own `displayTitle`, before the heading rules.
    pub display_title: Option<String>,
    pub primary_title: Option<String>,
    pub terminal_title: Option<String>,
    pub detail: Option<String>,
    pub session_number: Option<String>,
    pub session_tag: Option<String>,
    pub is_favorite: bool,
    pub favicon_data_url: Option<String>,
    pub agent_icon: Option<String>,
    /// A coordinator, which shows the coordinator icon instead of its agent's logo, as in the
    /// sidebar (Ask Ghostex AI, which has a mark of its own there, is not one here).
    pub is_coordinator: bool,
    pub session_kind: Option<String>,
    pub lifecycle_state: Option<String>,
    pub agent_session_id: Option<String>,
    pub session_routing_id: Option<String>,
}

/// One sidebar group, in the order the store holds them (`groupOrder`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QuickAccessStoreGroup {
    pub group_id: String,
    pub title: String,
    /// `projectContext.editor.projectId`.
    pub editor_project_id: Option<String>,
    /// Its project's folder, which tells two projects of one name apart.
    pub project_path: Option<String>,
    /// `remoteMachineContext.machineId`, for a group of a remote machine.
    pub remote_machine_id: Option<String>,
    /// `remoteMachineContext.projectId`.
    pub remote_project_id: Option<String>,
    /// `sessionIdsByGroup[groupId]` resolved through `sessionsById`, in store order.
    pub sessions: Vec<QuickAccessSession>,
}

/// `SidebarCommandRunFeedbackState`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QuickAccessRunState {
    pub status: String,
    pub active_run_ids: Vec<String>,
}

/// One "Open In" target the user can see: every visible built-in and custom target except Finder.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QuickAccessOpenTarget {
    pub id: String,
    pub label: String,
    /// A custom target, which the Commands tab searches with different words.
    pub custom: bool,
}

/// One enabled extension Quick Access can open with one click: a terminal pane, a view or a modal.
/// Chat-bar panels and titlebar popups need a place on screen to open from, so they are not listed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QuickAccessExtension {
    pub id: String,
    pub title: String,
    pub description: String,
    /// `terminal`, `view` or `modal`: how the extension opens, for the search words.
    pub kind: String,
}

/// A connected computer with Remote screen turned on: Quick Access offers "Open screen: <name>".
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QuickAccessRemoteScreen {
    pub machine_id: String,
    pub name: String,
}

/// A connected computer the search asks.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QuickAccessMachine {
    pub id: String,
    pub name: String,
    pub online: bool,
}

/// One thing in the Inbox.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QuickAccessInboxItem {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub icon: String,
    /// Epoch ms.
    pub at: i64,
    /// An agent stopped for it.
    pub waiting: bool,
    /// The Live page it shows, if it is one.
    pub page_id: String,
    pub snoozed: bool,
}

/// One Space of the sidebar's row.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QuickAccessSpace {
    pub id: String,
    pub name: String,
    pub color: String,
    /// The logo the user uploaded for it, as a data URL.
    pub logo: Option<String>,
}

/// Everything the model reads that the host owns, read at the moment the model asks.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QuickAccessData {
    /// The sidebar HUD as the store holds it (`settings`, `commands`, `activeProjectId`,
    /// `activeProjectSpaceRefs`).
    pub hud: Value,
    pub groups: Vec<QuickAccessStoreGroup>,
    pub command_run_states: BTreeMap<String, QuickAccessRunState>,
    /// This computer's custom session tags (`store.customSessionTags`).
    pub local_custom_tags: Option<CustomSessionTagsState>,
    /// Every remote machine's, in the store's order.
    pub remote_custom_tags: Vec<CustomSessionTagsState>,
    pub open_targets: Vec<QuickAccessOpenTarget>,
    /// The enabled extensions the active project shows, in title order.
    pub extensions: Vec<QuickAccessExtension>,
    /// The connected computers whose screen can be opened, by name.
    pub remote_screens: Vec<QuickAccessRemoteScreen>,
    pub platform: HotkeyPlatformWire,
    /// Hotkeys (by action id) whose key does nothing on this host: their Commands rows show none
    /// (the browser, apps/gpui-web/src/app/web_host/hotkeys.rs).
    pub dead_hotkeys: std::collections::BTreeSet<String>,
    /// The host is the desktop app, which can check for updates, restart and quit.
    pub app_lifecycle: bool,
    /// The window shows Classic on a system that has Ghostex Flow.
    pub flow_offered: bool,
    /// The focused session is a Native chat, which offers no Sleep or Wake
    /// (CDXC:SessionSleep 2026-11-27 in sidebar_menu/capabilities.rs).
    pub focused_session_is_native_chat: bool,
    /// How many items the focused chat's Session Inbox lists: the Commands tab's Questions and
    /// pages group says so and sits at the top while it is above zero (commands.rs).
    pub waiting_questions: u32,
    /// The user uninstalled the desktop's built-in browser (Chromium), so the rows that open the
    /// Browser or Code view are not offered (commands.rs `hidden_workarea_command_ids`).
    pub built_in_browser_missing: bool,
    /// The connected computers, in the sidebar's order.
    pub machines: Vec<QuickAccessMachine>,
    /// The computers that can bring a deleted chat back, `""` for this one.
    pub deletes_chats: std::collections::BTreeSet<String>,
    pub inbox: Vec<QuickAccessInboxItem>,
    pub spaces: Vec<QuickAccessSpace>,
}

/// [`HotkeyPlatform`] as the replay files spell it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HotkeyPlatformWire {
    #[default]
    Mac,
    Windows,
    Linux,
}

impl From<HotkeyPlatformWire> for HotkeyPlatform {
    fn from(value: HotkeyPlatformWire) -> Self {
        match value {
            HotkeyPlatformWire::Mac => HotkeyPlatform::Mac,
            HotkeyPlatformWire::Windows => HotkeyPlatform::Windows,
            HotkeyPlatformWire::Linux => HotkeyPlatform::Linux,
        }
    }
}

impl QuickAccessData {
    pub(crate) fn settings(&self) -> &Value {
        &self.hud["settings"]
    }

    pub(crate) fn platform(&self) -> HotkeyPlatform {
        self.platform.into()
    }

    /// A connected computer's name; empty for this one.
    pub(crate) fn machine_name(&self, machine_id: &str) -> &str {
        self.machines
            .iter()
            .find(|machine| machine.id == machine_id)
            .map_or("", |machine| &machine.name)
    }

    /// `sessionsById[sessionId]`.
    pub(crate) fn session(&self, session_id: &str) -> Option<&QuickAccessSession> {
        self.groups
            .iter()
            .flat_map(|group| group.sessions.iter())
            .find(|session| session.session_id == session_id)
    }
}

/// A local draft the Recovered view lists (`RecoveredSessionChatDraft`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QuickAccessRecoveredDraft {
    pub session_key: String,
    pub recovery_id: Option<String>,
    pub project_id: Option<String>,
    pub session_id: Option<String>,
    pub text: String,
    pub updated_at: i64,
}

/// The sidebar's hidden projects and collections (`ghostex.sidebar.hidden-items.v1`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QuickAccessHiddenItems {
    pub collection_keys: Vec<String>,
    pub group_ids: Vec<String>,
}

/// One local project collection (`readSidebarProjectCollections().collections`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QuickAccessCollection {
    pub collection_id: String,
    pub project_ids: Vec<String>,
}

/// The client storage the TypeScript controller read and wrote in place, synchronously. The host
/// implements it over the same keys; the model never touches storage itself.
pub trait QuickAccessStorage {
    fn hidden_items(&mut self) -> QuickAccessHiddenItems;
    fn project_collections(&mut self) -> Vec<QuickAccessCollection>;
    /// `listRecoveredSessionChatDrafts()`.
    fn recovered_drafts(&mut self) -> Vec<QuickAccessRecoveredDraft>;
    /// `listSentSessionChatMessages()`: stashed-prompt shaped records, newest first.
    fn sent_messages(&mut self) -> Vec<Value>;
    fn delete_sent_message(&mut self, prompt_id: &str);
    fn dismiss_draft_recovery(&mut self, recovery_id: &str);
    fn delete_stored_draft(&mut self, session_key: &str);
    /// `importDraftRecovery(message.recoveryDrafts ?? [])`.
    fn import_draft_recovery(&mut self, recovery_drafts: &Value);
    /// `reconcileSessionChatDraftsFromServer(message.drafts ?? [])`.
    fn reconcile_drafts_from_server(&mut self, drafts: &Value);
    /// `recordDeliveredSessionChatDrafts(message.deliveredDrafts ?? [])`.
    fn record_delivered_drafts(&mut self, delivered_drafts: &Value);
}
