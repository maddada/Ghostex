use std::{collections::BTreeMap, path::Path};

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionManifest {
    #[serde(rename = "$schema", skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    pub name: String,
    pub title: String,
    pub description: String,
    pub version: String,
    pub author: String,
    pub icon: String,
    pub categories: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preferences: Vec<ExtensionPreference>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permissions: Vec<ExtensionPermission>,
    /// HTTPS origins this extension's custom sidebar page is allowed to reach (Q1862: only
    /// websites it lists; empty means Ghostex's own scoped extension API only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_hosts: Vec<String>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "deserialize_placements"
    )]
    pub placements: Vec<ExtensionPlacement>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_placement: Option<ExtensionPlacement>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<ExtensionServer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<ExtensionKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal: Option<ExtensionTerminal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modal: Option<ExtensionSize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub popup: Option<ExtensionSize>,
    /// `kind: "sidebar"`: its own sidebar mode and/or sections in the Projects list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sidebar: Option<ExtensionSidebarManifest>,
    /// `kind: "sidebar"`: a side panel view drawn from the same panel blocks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub side_panel: Option<ExtensionSidePanelManifest>,
    /// An agent skill the extension ships, offered when it is installed (skills.rs).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skill: Option<ExtensionSkillManifest>,
    /// One short line added to the note ordinary agent sessions get when they start or resume,
    /// while the extension is installed, on and granted `agents.note` (agents/ghostex_note.rs).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_note: Option<String>,
    /// `kind: "script"`: the JavaScript file gxserver runs in QuickJS (script/).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub main: Option<String>,
    /// `kind: "script"`: the chat box actions and the slots above the chat it adds, shown in
    /// Settings and on the install card before any of its code runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contributes: Option<ExtensionContributes>,
    /// Whether the extension is for the project on screen or for the whole app (`ExtensionScope`).
    #[serde(
        default,
        deserialize_with = "lenient_extension_scope",
        skip_serializing_if = "Option::is_none"
    )]
    pub scope: Option<ExtensionScope>,
}

/// Where an extension's launcher lives: `project` ones only in the work area header, `app` ones
/// may also be pinned on the sidebar's rail. Without one, a sidebar extension is `app` and every
/// other kind `project` (the desktop applies the default, so an older gxserver that drops the
/// field gives the same answer).
///
/// CDXC:Extensions 2026-12-10 DECISION:
/// User (Q1181, option A): "Each extension says its scope: an extension marks itself project or app-wide. Project ones (Mobile Emulators, Storybook…) live in the header only; app-wide ones (Tower, btop) can go on the rail. New extensions land in the right place by themselves", and "apply this change to say the scope please to existing extensions also that we have".
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ExtensionScope {
    Project,
    App,
}

/// A scope this gxserver does not know (one a later manifest adds) reads as none, so the
/// extension still installs and takes the default instead of being refused.
fn lenient_extension_scope<'de, D>(deserializer: D) -> Result<Option<ExtensionScope>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

/// What a script extension adds to the chat (`contributes` in its manifest). Its code binds a
/// handler to each id with `addAction` / `addSlot`; an id not declared here is refused.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExtensionContributes {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<ExtensionActionManifest>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slots: Vec<ExtensionSlotManifest>,
}

/// A row of the chat box's extension menu.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExtensionActionManifest {
    pub id: String,
    pub title: String,
    /// A Lucide icon name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// A desktop shortcut such as `mod+e`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Shown only while the draft has text.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_draft: bool,
}

/// An HTML slot above the chat box.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExtensionSlotManifest {
    pub id: String,
    pub title: String,
    /// Points, 24 to 320 (40 when absent); `render` may ask for another height.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

/// The placements, with the retired `chat-bar` read as `popup` (see [`ExtensionPlacement`]) and
/// duplicates that reading makes dropped.
fn deserialize_placements<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<ExtensionPlacement>, D::Error> {
    let placements = Vec::<ExtensionPlacement>::deserialize(deserializer)?;
    let mut unique = Vec::with_capacity(placements.len());
    for placement in placements {
        if !unique.contains(&placement) {
            unique.push(placement);
        }
    }
    Ok(unique)
}

/// The longest `agentNote` an extension may add to an agent's launch note.
pub(crate) const AGENT_NOTE_MAX_CHARS: usize = 400;

/// An agent skill inside the extension's package: a folder holding `SKILL.md` (whose frontmatter
/// `name` is `name`) and its files, covered by the package hash like the rest of the payload.
///
/// CDXC:Extensions 2026-11-14 DECISION:
/// User: "the skill shouldn't be in ghostex settings, it should ask you if you want to install it from the extension when you install the extension". The install card asks; the skill goes to the same agent folders as Ghostex's own skills, uninstalling the extension removes it, an update refreshes it only when the user installed it, and it never replaces a skill the user didn't get from this extension.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExtensionSkillManifest {
    pub name: String,
    pub path: String,
}

/// CDXC:Extensions 2026-11-14 DECISION:
/// Sidebar extensions (Q23, user: native blocks plus a web block, option C): an extension sends a JSON panel document and Ghostex draws it with its own rows, menus and tooltips; a `web` block for what blocks can't draw comes later. Q24: a sidebar extension gets its own sidebar mode (a top-row button that swaps the whole list, like Bots); sections inside the Projects list are optional in the manifest. User: "I want to be able to use the same thing for the side panel views please (use the extensions api to get stuff from agent etc)", so `sidePanel` draws the same blocks from the same API, one document for the computer or one per session.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExtensionSidebarManifest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<ExtensionSidebarModeManifest>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<ExtensionSidebarSectionManifest>,
    /// The first panel document, a JSON file in the payload. An empty panel without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel: Option<String>,
    /// Full-height custom sidebar HTML page (an `.html` file in the payload). Replaces the
    /// sidebar below its top row with a transparent windowless web page (CDXC:Extensions 2026-12-30).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExtensionSidebarModeManifest {
    pub title: String,
    /// An SVG in the payload; the extension's icon when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExtensionSidebarSectionManifest {
    /// The id of a block in the sidebar panel document.
    pub block: String,
    #[serde(rename = "where")]
    pub place: ghostex_gx_protocol::extension_panel::SidebarSectionPlace,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExtensionSidePanelManifest {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// `global` (one document) when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<ghostex_gx_protocol::extension_panel::SidePanelScope>,
    /// The first document (and, for `scope: session`, the one a session starts from).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel: Option<String>,
}

/// CDXC:Extensions 2026-12-09 DECISION:
/// User (#1335): retire the `chat-bar` placement and remove its code; script extensions add to the chat instead (CDXC:Extensions 2026-12-09 in packages/gx-protocol/src/chat_extension.rs). A manifest or a saved state that still says `chat-bar` reads as `popup`, so an extension installed before keeps loading.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExtensionPlacement {
    View,
    #[serde(alias = "chat-bar")]
    Popup,
    Modal,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ExtensionPermission {
    Exec,
    Cli,
    Ssh,
    Network,
    Clipboard,
    /// CDXC:Extensions 2026-11-14 DECISION:
    /// Q26 (user picked new scoped permissions over reusing `cli`): `cli` runs the whole CLI, including closing sessions and typing into agents, which is too much for a sidebar that only shows your projects. These four reach only `/api/ext/v1` (ext_api.rs) and the panel actions clients run (`PanelAction::required_permission` in gx-protocol), and the install card lists each one.
    #[serde(rename = "projects.read")]
    ProjectsRead,
    #[serde(rename = "sessions.read")]
    SessionsRead,
    /// Read Spaces (names, icons, colors, and project membership) and switch the active Space.
    #[serde(rename = "spaces.read")]
    SpacesRead,
    /// Read Inbox counts (never approval payloads or secret requests) and open the Inbox view.
    #[serde(rename = "inbox.read")]
    InboxRead,
    #[serde(rename = "sessions.open")]
    SessionsOpen,
    /// Pin, rename, and park chats via `/api/ext/v1/sessions/{pin,rename,park}`. Never allows
    /// closing, deleting, changing permission levels, or approving (CDXC:Extensions 2026-12-30).
    #[serde(rename = "sessions.manage")]
    SessionsManage,
    /// Read provider usage meter summaries via `/api/ext/v1/usage` (CDXC:Extensions 2026-12-30).
    #[serde(rename = "usage.read")]
    UsageRead,
    #[serde(rename = "agents.start")]
    AgentsStart,
    /// An agent may send the extension messages about its own thread (`/api/ext/v1/agentMessage`).
    ///
    /// CDXC:Extensions 2026-11-14 WHY:
    /// The coordinator's Thread brief brief: only an extension's own process changes its panel (the Q28 default), so an agent keeps its brief by talking to the extension, never by writing the panel. These two permissions are the smallest doors for that, each one the user grants at install: an agent reaches only the extension it names and only about its own session (gxserver attaches the session from the agent's token), and an extension sends a thread one short message only right after the user tapped that thread's panel.
    #[serde(rename = "agents.message")]
    AgentsMessage,
    /// After a tap on a thread's panel, the extension may send that thread one short message
    /// (`/api/ext/v1/sessionMessage`).
    #[serde(rename = "sessions.message")]
    SessionsMessage,
    /// One explicit click on a displayed coordinator message, scoped to the named project.
    #[serde(rename = "coordinators.message")]
    CoordinatorsMessage,
    /// Its manifest's `agentNote` joins the note ordinary agent sessions get at start and resume.
    ///
    /// CDXC:Extensions 2026-11-16 DECISION:
    /// User (Q3431, Thread brief): sessions start their brief "automatic, but only when the Thread brief extension is installed and enabled. With it off or uninstalled, nothing happens and no session is touched." An extension's line rides the launch note Ghostex already rewrites at every start and resume (agents/marked_handovers.rs `with_launch_notes`), which coordinators and threads never take, so it reaches ordinary sessions only and stops at the next start once the extension is off, uninstalled or this permission removed. The user grants it on the install card like every other permission.
    #[serde(rename = "agents.note")]
    AgentsNote,
    /// Its server may open or focus its own view in a project's side panel
    /// (`/api/ext/v1/openView`, extensions/open_view.rs), the way an agent's open goes.
    #[serde(rename = "views.open")]
    ViewsOpen,
    /// A script extension gets the chat box's draft with each click on its actions and slots.
    #[serde(rename = "composer.read")]
    ComposerRead,
    /// A script extension may replace or insert text in the draft of the chat it was clicked in.
    #[serde(rename = "composer.write")]
    ComposerWrite,
    /// A script extension may ask the user's Quick tasks model for one answer (`ctx.ai.quick`).
    #[serde(rename = "ai.quick")]
    AiQuick,
    /// A script extension may read a session's title and last reply and hear when a turn ends.
    #[serde(rename = "chat.read")]
    ChatRead,
}

impl ExtensionPermission {
    /// The wire name (`projects.read`, `exec`, …).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exec => "exec",
            Self::Cli => "cli",
            Self::Ssh => "ssh",
            Self::Network => "network",
            Self::Clipboard => "clipboard",
            Self::ProjectsRead => "projects.read",
            Self::SessionsRead => "sessions.read",
            Self::SpacesRead => "spaces.read",
            Self::InboxRead => "inbox.read",
            Self::SessionsOpen => "sessions.open",
            Self::SessionsManage => "sessions.manage",
            Self::UsageRead => "usage.read",
            Self::AgentsStart => "agents.start",
            Self::AgentsMessage => "agents.message",
            Self::SessionsMessage => "sessions.message",
            Self::CoordinatorsMessage => "coordinators.message",
            Self::AgentsNote => "agents.note",
            Self::ViewsOpen => "views.open",
            Self::ComposerRead => "composer.read",
            Self::ComposerWrite => "composer.write",
            Self::AiQuick => "ai.quick",
            Self::ChatRead => "chat.read",
        }
    }

    pub fn from_wire(value: &str) -> Option<Self> {
        serde_json::from_value(Value::String(value.to_string())).ok()
    }
}

/// What the user agreed to in the install consent: the version and the capabilities it listed.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExtensionInstallApproval {
    pub version: String,
    #[serde(default)]
    pub permissions: Vec<ExtensionPermission>,
    #[serde(default)]
    pub allowed_hosts: Vec<String>,
    #[serde(default)]
    pub background_process: bool,
    #[serde(default)]
    pub remote_url: Option<String>,
    /// The user also asked for the agent skill the extension ships (`skill` in its manifest).
    #[serde(default)]
    pub skill: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExtensionKind {
    TerminalPane,
    Sidebar,
    /// JavaScript gxserver runs in QuickJS that adds actions to the chat box and HTML slots above
    /// the chat (script/).
    Script,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionServer {
    #[serde(rename = "static", skip_serializing_if = "Option::is_none")]
    pub static_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readiness: Option<ExtensionReadiness>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub install: BTreeMap<String, ExtensionPlatformInstall>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionReadiness {
    pub http_get: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_seconds: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionPlatformInstall {
    pub url: String,
    pub sha256: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionTerminal {
    pub command: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionPreference {
    pub name: String,
    pub title: String,
    pub description: String,
    #[serde(rename = "type")]
    pub preference_type: ExtensionPreferenceType,
    #[serde(default)]
    pub required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub data: Vec<ExtensionPreferenceOption>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ExtensionPreferenceType {
    Textfield,
    Password,
    Checkbox,
    Dropdown,
    File,
    Directory,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ExtensionPreferenceOption {
    pub title: String,
    pub value: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct ExtensionSize {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionStoreEntry {
    pub enabled: bool,
    pub pinned: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placement: Option<ExtensionPlacement>,
    pub terminal_placement: ExtensionTerminalPlacement,
    #[serde(default)]
    pub preferences: BTreeMap<String, Value>,
    #[serde(default)]
    pub storage: BTreeMap<String, Value>,
    pub version: String,
    #[serde(default)]
    pub granted_permissions: Vec<ExtensionPermission>,
    /// HTTPS origins the user approved from `manifest.allowed_hosts` (Q1862).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub granted_hosts: Vec<String>,
    /// A sidebar extension's own sidebar mode is turned off in Settings > Extensions.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sidebar_mode_hidden: bool,
    /// A sidebar extension's sections in the Projects list are turned off in Settings > Extensions.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sidebar_sections_hidden: bool,
    /// The name of the agent skill this extension installed for the user (skills.rs), so an
    /// update refreshes it and an uninstall removes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill_installed: Option<String>,
    /// Why Ghostex switched a script extension off (its code kept failing); cleared when the user
    /// turns it back on. Settings shows it on the extension's card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled_reason: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ExtensionTerminalPlacement {
    SplitRight,
    Tab,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionStatePatch {
    pub enabled: Option<bool>,
    pub pinned: Option<bool>,
    pub placement: Option<ExtensionPlacement>,
    pub terminal_placement: Option<ExtensionTerminalPlacement>,
    pub preferences: Option<BTreeMap<String, Value>>,
    pub storage: Option<BTreeMap<String, Value>>,
    pub granted_permissions: Option<Vec<ExtensionPermission>>,
    pub sidebar_mode_hidden: Option<bool>,
    pub sidebar_sections_hidden: Option<bool>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledExtension {
    pub id: String,
    pub manifest: ExtensionManifest,
    pub state: ExtensionStoreEntry,
    pub runtime: ExtensionRuntimeStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge: Option<ExtensionBadge>,
    /// After an install: what happened to the agent skill it ships (skills.rs `skill_report`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skill_install: Option<Value>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ExtensionRuntimeState {
    Stopped,
    Starting,
    Ready,
    Failed,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionRuntimeStatus {
    pub state: ExtensionRuntimeState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl ExtensionRuntimeStatus {
    pub(crate) fn stopped() -> Self {
        Self {
            state: ExtensionRuntimeState::Stopped,
            url: None,
            pid: None,
            error: None,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionBadge {
    pub lines: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionLaunchContext {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub project_path: String,
    #[serde(default)]
    pub project_name: String,
    #[serde(default)]
    pub worktree: bool,
    #[serde(default)]
    pub worktree_branch: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionCatalog {
    pub schema_version: u64,
    pub published_at: String,
    pub extensions: Vec<ExtensionCatalogEntry>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ExtensionCatalogEntry {
    #[serde(flatten)]
    pub manifest: ExtensionManifest,
    pub readme: String,
    pub changelog: String,
    #[serde(default)]
    pub screenshots: Vec<String>,
    pub zip: String,
    pub sha256: String,
    /// The extension's folder in its source repository (`https://github.com/…/extensions/<id>`),
    /// which Settings > Extensions links from its card (catalog.rs fills it for the official
    /// repository's catalogs built before the field existed). Older Ghostex ignores it.
    #[serde(rename = "sourceUrl", default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    /// Its place among the extensions Settings > Extensions > Staff picks shows first (1 is first),
    /// from the extensions repo's `tooling/store-featured.json`. Older Ghostex ignores it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub featured: Option<u32>,
    /// Marked New on its Store cards (`tooling/store-featured.json`). Older Ghostex ignores it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub new: bool,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ExtensionCatalogSource {
    Remote,
    Cache,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionCatalogSnapshot {
    pub catalog: ExtensionCatalog,
    pub source: ExtensionCatalogSource,
    pub url: String,
}

#[derive(Debug)]
pub struct ExtensionError {
    pub code: &'static str,
    pub message: String,
}

impl ExtensionError {
    pub fn bad_request(message: impl Into<String>) -> Self {
        Self {
            code: "badRequest",
            message: message.into(),
        }
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self {
            code: "notFound",
            message: message.into(),
        }
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self {
            code: "internalError",
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ExtensionError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ExtensionError {}

pub type ExtensionResult<T> = Result<T, ExtensionError>;

impl ExtensionManifest {
    pub fn validate(
        &self,
        payload_dir: Option<&Path>,
        expected_id: Option<&str>,
    ) -> ExtensionResult<()> {
        if !valid_extension_id(&self.name) {
            return Err(ExtensionError::bad_request(format!(
                "Extension name {:?} must be a kebab-case id.",
                self.name
            )));
        }
        if expected_id.is_some_and(|expected| expected != self.name) {
            return Err(ExtensionError::bad_request(format!(
                "Manifest name {:?} does not match extension id {:?}.",
                self.name,
                expected_id.unwrap_or_default()
            )));
        }
        for (field, value) in [
            ("title", self.title.as_str()),
            ("description", self.description.as_str()),
            ("author", self.author.as_str()),
        ] {
            if value.trim().is_empty() {
                return Err(ExtensionError::bad_request(format!(
                    "Extension {} must not be empty.",
                    field
                )));
            }
        }
        if !valid_semver(&self.version) {
            return Err(ExtensionError::bad_request(format!(
                "Extension version {:?} is not valid semantic versioning.",
                self.version
            )));
        }
        if self.categories.is_empty() || self.categories.iter().any(|value| value.trim().is_empty())
        {
            return Err(ExtensionError::bad_request(
                "Extension categories must contain at least one non-empty value.",
            ));
        }
        validate_relative_path(&self.icon, "icon")?;
        if !self.icon.to_ascii_lowercase().ends_with(".svg") {
            return Err(ExtensionError::bad_request(
                "Extension icon must reference an SVG file.",
            ));
        }
        self.validate_shape()?;
        self.validate_preferences()?;
        self.validate_allowed_hosts()?;
        if let Some(payload_dir) = payload_dir {
            let icon_path = payload_dir.join(&self.icon);
            if !icon_path.is_file() {
                return Err(ExtensionError::bad_request(format!(
                    "Extension icon does not exist: {}",
                    icon_path.display()
                )));
            }
            if let Some(static_dir) = self
                .server
                .as_ref()
                .and_then(|server| server.static_dir.as_ref())
            {
                let static_path = payload_dir.join(static_dir);
                if !static_path.is_dir() {
                    return Err(ExtensionError::bad_request(format!(
                        "Extension static directory does not exist: {}",
                        static_path.display()
                    )));
                }
            }
            if self.kind == Some(ExtensionKind::Sidebar) {
                self.validate_sidebar_payload(payload_dir)?;
            }
            if self.kind == Some(ExtensionKind::Script) {
                super::script::validate_script_payload(self, payload_dir)?;
            }
            if let Some(skill) = &self.skill {
                super::skills::validate_skill_payload(payload_dir, skill)?;
            }
        }
        if let Some(skill) = &self.skill {
            super::skills::validate_skill_manifest(skill)?;
        }
        self.validate_agent_note()
    }

    /// An `agentNote` is one short line and comes with the `agents.note` permission it needs.
    fn validate_agent_note(&self) -> ExtensionResult<()> {
        let Some(note) = &self.agent_note else {
            return Ok(());
        };
        let length = note.chars().count();
        if note.trim().is_empty() || length > AGENT_NOTE_MAX_CHARS || note.contains('\n') {
            return Err(ExtensionError::bad_request(format!(
                "agentNote is one line of 1 to {AGENT_NOTE_MAX_CHARS} characters."
            )));
        }
        if !self.permissions.contains(&ExtensionPermission::AgentsNote) {
            return Err(ExtensionError::bad_request(
                "agentNote needs the agents.note permission.",
            ));
        }
        Ok(())
    }

    fn validate_shape(&self) -> ExtensionResult<()> {
        if self.kind != Some(ExtensionKind::Sidebar)
            && (self.sidebar.is_some() || self.side_panel.is_some())
        {
            return Err(ExtensionError::bad_request(
                "Only a kind \"sidebar\" extension can declare sidebar or sidePanel.",
            ));
        }
        if self.kind != Some(ExtensionKind::Script)
            && (self.main.is_some() || self.contributes.is_some())
        {
            return Err(ExtensionError::bad_request(
                "Only a kind \"script\" extension can declare main or contributes.",
            ));
        }
        match self.kind {
            Some(ExtensionKind::Sidebar) => self.validate_sidebar_shape()?,
            Some(ExtensionKind::Script) => super::script::validate_script_shape(self)?,
            Some(ExtensionKind::TerminalPane) => {
                if self.terminal.is_none()
                    || self.server.is_some()
                    || !self.placements.is_empty()
                    || self.default_placement.is_some()
                {
                    return Err(ExtensionError::bad_request(
                        "A terminal-pane extension requires terminal and cannot declare web placements or server.",
                    ));
                }
                let terminal = self.terminal.as_ref().expect("checked terminal");
                if terminal.command.trim().is_empty() {
                    return Err(ExtensionError::bad_request(
                        "A terminal-pane extension requires a non-empty command.",
                    ));
                }
            }
            None => {
                if self.terminal.is_some() || self.placements.is_empty() {
                    return Err(ExtensionError::bad_request(
                        "A web extension requires at least one placement and cannot declare terminal.",
                    ));
                }
                let Some(default_placement) = self.default_placement else {
                    return Err(ExtensionError::bad_request(
                        "A web extension requires defaultPlacement.",
                    ));
                };
                if !self.placements.contains(&default_placement) {
                    return Err(ExtensionError::bad_request(
                        "defaultPlacement must occur in placements.",
                    ));
                }
                let Some(server) = &self.server else {
                    return Err(ExtensionError::bad_request(
                        "A web extension requires server.",
                    ));
                };
                validate_server(server)?;
            }
        }
        let unique_placements = self
            .placements
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>();
        if unique_placements.len() != self.placements.len() {
            return Err(ExtensionError::bad_request(
                "Extension placements must be unique.",
            ));
        }
        let unique_permissions = self
            .permissions
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>();
        if unique_permissions.len() != self.permissions.len() {
            return Err(ExtensionError::bad_request(
                "Extension permissions must be unique.",
            ));
        }
        if let Some(modal) = self.modal {
            if modal.width == 0 || modal.width > 1400 || modal.height == 0 || modal.height > 900 {
                return Err(ExtensionError::bad_request(
                    "Modal size must be within 1400x900.",
                ));
            }
        }
        if let Some(popup) = self.popup {
            if popup.width == 0 || popup.width > 420 || popup.height == 0 || popup.height > 640 {
                return Err(ExtensionError::bad_request(
                    "Popup size must be within 420x640.",
                ));
            }
        }
        Ok(())
    }

    /// `kind: "sidebar"`: a mode, sections or a side panel (or none of them: it then draws nothing), an optional command or static server
    /// (for outside data and, later, web blocks), and no web placements or terminal.
    fn validate_sidebar_shape(&self) -> ExtensionResult<()> {
        if self.terminal.is_some()
            || !self.placements.is_empty()
            || self.default_placement.is_some()
            || self.modal.is_some()
            || self.popup.is_some()
        {
            return Err(ExtensionError::bad_request(
                "A sidebar extension cannot declare placements, defaultPlacement, terminal, modal or popup.",
            ));
        }
        let sidebar_shows = self
            .sidebar
            .as_ref()
            .is_some_and(|sidebar| sidebar.mode.is_some() || !sidebar.sections.is_empty());
        if self.sidebar.is_some() && !sidebar_shows {
            return Err(ExtensionError::bad_request(
                "sidebar needs a mode, sections, or both.",
            ));
        }
        // CDXC:Extensions 2026-11-19 DECISION:
        // User, on the Work items extension's sidebar button (it was Briefs): "remove briefs from the left side sidebar doesn't make sense to have that button/ui there". The extension has nothing else to draw (its Work panel and header button are Ghostex's own), so a sidebar extension may declare neither a sidebar nor a sidePanel, as long as it brings a skill or an agentNote: it then draws nothing and only brings those. A manifest with none of the four is still refused. Gxservers before this one refuse such a manifest, so an extension that draws nothing is published only in catalog-v3.json (catalog.rs).
        if !sidebar_shows
            && self.side_panel.is_none()
            && self.skill.is_none()
            && self.agent_note.is_none()
        {
            return Err(ExtensionError::bad_request(
                "A sidebar extension needs sidebar (a mode or sections), sidePanel, a skill or an agentNote.",
            ));
        }
        if let Some(sidebar) = &self.sidebar {
            if let Some(mode) = &sidebar.mode {
                if mode.title.trim().is_empty() {
                    return Err(ExtensionError::bad_request(
                        "sidebar.mode.title must not be empty.",
                    ));
                }
                if let Some(icon) = &mode.icon {
                    validate_svg_path(icon, "sidebar.mode.icon")?;
                }
            }
            let mut blocks = std::collections::BTreeSet::new();
            for section in &sidebar.sections {
                if section.block.trim().is_empty() || !blocks.insert(section.block.as_str()) {
                    return Err(ExtensionError::bad_request(
                        "sidebar.sections must name different, non-empty blocks.",
                    ));
                }
            }
            if let Some(panel) = &sidebar.panel {
                validate_json_path(panel, "sidebar.panel")?;
            }
            if let Some(page) = &sidebar.page {
                if sidebar.mode.is_none() {
                    return Err(ExtensionError::bad_request(
                        "sidebar.page requires sidebar.mode.",
                    ));
                }
                let lower = page.to_ascii_lowercase();
                if !(lower.ends_with(".html") || lower.ends_with(".htm")) {
                    return Err(ExtensionError::bad_request(
                        "sidebar.page must reference an .html file in the extension.",
                    ));
                }
                validate_relative_path(page, "sidebar.page")?;
            }
        }
        if let Some(side_panel) = &self.side_panel {
            if side_panel.title.trim().is_empty() {
                return Err(ExtensionError::bad_request(
                    "sidePanel.title must not be empty.",
                ));
            }
            if let Some(icon) = &side_panel.icon {
                validate_svg_path(icon, "sidePanel.icon")?;
            }
            if let Some(panel) = &side_panel.panel {
                validate_json_path(panel, "sidePanel.panel")?;
            }
        }
        if let Some(server) = &self.server {
            if server.url.is_some() {
                return Err(ExtensionError::bad_request(
                    "A sidebar extension's server is a command or a static folder, not a url.",
                ));
            }
            validate_server(server)?;
        }
        Ok(())
    }

    /// Checks the panel files a sidebar extension ships against the panel schema, and that its
    /// sections name blocks of its sidebar document.
    fn validate_sidebar_payload(&self, payload_dir: &Path) -> ExtensionResult<()> {
        if let Some(sidebar) = &self.sidebar {
            if let Some(icon) = sidebar.mode.as_ref().and_then(|mode| mode.icon.as_ref()) {
                require_payload_file(payload_dir, icon, "sidebar.mode.icon")?;
            }
            if let Some(page) = &sidebar.page {
                require_payload_file(payload_dir, page, "sidebar.page")?;
            }
            if let Some(panel) = &sidebar.panel {
                let document = super::read_panel_file(payload_dir, panel, "sidebar.panel", self)?;
                for section in &sidebar.sections {
                    if !document
                        .blocks
                        .iter()
                        .any(|block| block.id == section.block)
                    {
                        return Err(ExtensionError::bad_request(format!(
                            "sidebar.sections names block {:?}, which {panel} doesn't have.",
                            section.block
                        )));
                    }
                }
            }
        }
        if let Some(side_panel) = &self.side_panel {
            if let Some(icon) = &side_panel.icon {
                require_payload_file(payload_dir, icon, "sidePanel.icon")?;
            }
            if let Some(panel) = &side_panel.panel {
                super::read_panel_file(payload_dir, panel, "sidePanel.panel", self)?;
            }
        }
        Ok(())
    }

    fn validate_preferences(&self) -> ExtensionResult<()> {
        let mut names = std::collections::BTreeSet::new();
        for preference in &self.preferences {
            if !valid_preference_name(&preference.name) || !names.insert(&preference.name) {
                return Err(ExtensionError::bad_request(format!(
                    "Invalid or duplicate preference name: {}",
                    preference.name
                )));
            }
            if preference.title.trim().is_empty() || preference.description.trim().is_empty() {
                return Err(ExtensionError::bad_request(format!(
                    "Preference {} requires title and description.",
                    preference.name
                )));
            }
            if preference.default.as_ref().is_some_and(|value| {
                !value.is_string() && !value.is_boolean() && !value.is_number()
            }) {
                return Err(ExtensionError::bad_request(format!(
                    "Preference {} has an unsupported default value.",
                    preference.name
                )));
            }
            if preference.preference_type == ExtensionPreferenceType::Dropdown
                && preference.data.is_empty()
            {
                return Err(ExtensionError::bad_request(format!(
                    "Dropdown preference {} requires data options.",
                    preference.name
                )));
            }
        }
        Ok(())
    }

    /// Validates `allowedHosts` (Q1862: at most 16 distinct canonical `https://<host>[:<port>]`
    /// origins, no wildcards, no paths/queries/fragments/credentials).
    fn validate_allowed_hosts(&self) -> ExtensionResult<()> {
        const MAX_ALLOWED_HOSTS: usize = 16;
        if self.allowed_hosts.len() > MAX_ALLOWED_HOSTS {
            return Err(ExtensionError::bad_request(format!(
                "allowedHosts may list at most {MAX_ALLOWED_HOSTS} websites."
            )));
        }
        let mut seen = std::collections::BTreeSet::new();
        for host in &self.allowed_hosts {
            if !is_valid_allowed_host(host) || !seen.insert(host.as_str()) {
                return Err(ExtensionError::bad_request(format!(
                    "Invalid or duplicate allowedHosts entry {host:?}: use an exact https:// origin with no path or wildcard."
                )));
            }
        }
        Ok(())
    }
}

/// Whether `origin` is a canonical `https://<host>[:<port>]` origin safe for CSP and CEF
/// allow-lists (no path, query, fragment, userinfo, whitespace, semicolons, or wildcards).
pub(crate) fn is_valid_allowed_host(origin: &str) -> bool {
    if origin.is_empty()
        || origin.len() > 256
        || origin.bytes().any(|b| {
            b.is_ascii_control()
                || b.is_ascii_whitespace()
                || matches!(b, b';' | b'*' | b'\'' | b'"' | b'\\')
        })
    {
        return false;
    }
    let Ok(parsed) = url::Url::parse(origin) else {
        return false;
    };
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || parsed.path() != "/"
    {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    if host.is_empty() || host.contains('*') {
        return false;
    }
    let canonical = match parsed.port() {
        Some(port) => format!("https://{host}:{port}"),
        None => format!("https://{host}"),
    };
    origin == canonical
}

/// One of a static folder, a command server or a remote URL, with the fields that kind allows.
fn validate_server(server: &ExtensionServer) -> ExtensionResult<()> {
    match (&server.static_dir, &server.command, &server.url) {
        (Some(static_dir), None, None) => {
            validate_relative_path(static_dir, "server.static")?;
            if server.readiness.is_some() || server.cwd.is_some() || !server.install.is_empty() {
                return Err(ExtensionError::bad_request(
                    "A static server cannot declare command-server fields.",
                ));
            }
        }
        (None, None, Some(url)) => {
            validate_remote_server_url(url)?;
            if server.readiness.is_some() || server.cwd.is_some() || !server.install.is_empty() {
                return Err(ExtensionError::bad_request(
                    "A URL server cannot declare command-server fields.",
                ));
            }
        }
        (None, Some(command), None) if !command.trim().is_empty() => {
            let readiness = server.readiness.as_ref().ok_or_else(|| {
                ExtensionError::bad_request("A command server requires readiness.httpGet.")
            })?;
            if !readiness.http_get.starts_with('/') {
                return Err(ExtensionError::bad_request(
                    "readiness.httpGet must start with '/'.",
                ));
            }
            for install in server.install.values() {
                validate_sha256(&install.sha256)?;
                url::Url::parse(&install.url).map_err(|_| {
                    ExtensionError::bad_request(format!(
                        "Invalid command-server install URL: {}",
                        install.url
                    ))
                })?;
            }
        }
        _ => {
            return Err(ExtensionError::bad_request(
                "server must declare exactly one of static, command, or url.",
            ));
        }
    }
    Ok(())
}

pub fn validate_extension_id(id: &str) -> ExtensionResult<()> {
    if valid_extension_id(id) {
        Ok(())
    } else {
        Err(ExtensionError::bad_request(format!(
            "Invalid extension id: {id:?}."
        )))
    }
}

pub fn validate_sha256(value: &str) -> ExtensionResult<()> {
    if value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(ExtensionError::bad_request(
            "Expected SHA-256 must contain exactly 64 hexadecimal characters.",
        ))
    }
}

fn valid_extension_id(value: &str) -> bool {
    !value.is_empty()
        && value.split('-').all(|segment| {
            !segment.is_empty()
                && segment
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        })
}

fn valid_preference_name(value: &str) -> bool {
    let mut bytes = value.bytes();
    bytes.next().is_some_and(|byte| byte.is_ascii_alphabetic())
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn valid_semver(value: &str) -> bool {
    let (without_build, build) = value
        .split_once('+')
        .map(|(version, build)| (version, Some(build)))
        .unwrap_or((value, None));
    if build.is_some_and(|build| !valid_semver_identifiers(build, false)) {
        return false;
    }
    let (core, prerelease) = without_build
        .split_once('-')
        .map(|(core, prerelease)| (core, Some(prerelease)))
        .unwrap_or((without_build, None));
    if prerelease.is_some_and(|prerelease| !valid_semver_identifiers(prerelease, true)) {
        return false;
    }
    let parts = core.split('.').collect::<Vec<_>>();
    parts.len() == 3
        && parts.iter().all(|part| {
            !part.is_empty()
                && part.bytes().all(|byte| byte.is_ascii_digit())
                && (part == &"0" || !part.starts_with('0'))
        })
}

fn valid_semver_identifiers(value: &str, reject_numeric_leading_zero: bool) -> bool {
    !value.is_empty()
        && value.split('.').all(|identifier| {
            !identifier.is_empty()
                && identifier
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                && (!reject_numeric_leading_zero
                    || !identifier.bytes().all(|byte| byte.is_ascii_digit())
                    || identifier == "0"
                    || !identifier.starts_with('0'))
        })
}

/*
A `server.url` extension hosts a web page gxserver never starts, serves, or
verifies, so the manifest URL is the whole trust boundary: it must be absolute,
carry no embedded credentials, and be transport-encrypted. Plain HTTP is
accepted only for loopback hosts, where there is no network to intercept.
*/
fn validate_remote_server_url(value: &str) -> ExtensionResult<()> {
    let url = url::Url::parse(value).map_err(|_| {
        ExtensionError::bad_request(format!(
            "Extension server.url must be an absolute URL: {value}"
        ))
    })?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(ExtensionError::bad_request(
            "Extension server.url must not embed credentials.",
        ));
    }
    let host_is_loopback = match url.host() {
        Some(url::Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        None => {
            return Err(ExtensionError::bad_request(
                "Extension server.url must name a host.",
            ))
        }
    };
    if url.scheme() == "https" || (url.scheme() == "http" && host_is_loopback) {
        Ok(())
    } else {
        Err(ExtensionError::bad_request(
            "Extension server.url must use https, except for loopback hosts.",
        ))
    }
}

fn validate_svg_path(value: &str, field: &str) -> ExtensionResult<()> {
    validate_relative_path(value, field)?;
    if value.to_ascii_lowercase().ends_with(".svg") {
        Ok(())
    } else {
        Err(ExtensionError::bad_request(format!(
            "Extension {field} must reference an SVG file."
        )))
    }
}

fn validate_json_path(value: &str, field: &str) -> ExtensionResult<()> {
    validate_relative_path(value, field)?;
    if value.to_ascii_lowercase().ends_with(".json") {
        Ok(())
    } else {
        Err(ExtensionError::bad_request(format!(
            "Extension {field} must reference a JSON file."
        )))
    }
}

fn require_payload_file(payload_dir: &Path, relative: &str, field: &str) -> ExtensionResult<()> {
    if payload_dir.join(relative).is_file() {
        Ok(())
    } else {
        Err(ExtensionError::bad_request(format!(
            "Extension {field} does not exist: {relative}"
        )))
    }
}

pub(crate) fn validate_relative_path(value: &str, field: &str) -> ExtensionResult<()> {
    let path = Path::new(value);
    if value.trim().is_empty()
        || path.is_absolute()
        || path.components().any(|component| {
            matches!(
                component,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
    {
        return Err(ExtensionError::bad_request(format!(
            "Extension {field} must stay inside the extension folder."
        )));
    }
    Ok(())
}

#[cfg(test)]
mod sidebar_shape_tests {
    use super::ExtensionManifest;
    use serde_json::json;

    fn manifest(extra: serde_json::Value) -> ExtensionManifest {
        let mut value = json!({
            "name": "work-items",
            "title": "Work items",
            "description": "Work items for any session.",
            "version": "0.4.0",
            "author": "Ghostex",
            "icon": "icon.svg",
            "categories": ["Productivity"],
            "kind": "sidebar",
        });
        value
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(value).unwrap()
    }

    /// The Work items extension draws nothing in the sidebar (user, 2026-11-19: no Briefs
    /// button), so a sidebar extension with neither a sidebar nor a sidePanel is valid while it
    /// brings a skill or an agentNote.
    #[test]
    fn a_sidebar_extension_may_draw_nothing_when_it_brings_a_skill_or_a_note() {
        manifest(json!({ "skill": { "name": "work-items", "path": "skill" } }))
            .validate(None, None)
            .unwrap();
        manifest(json!({ "permissions": ["agents.note"], "agentNote": "Keep work items." }))
            .validate(None, None)
            .unwrap();
    }

    #[test]
    fn a_sidebar_extension_with_nothing_at_all_is_refused() {
        let error = manifest(json!({})).validate(None, None).unwrap_err();
        assert!(error.to_string().contains("a skill or an agentNote"));
    }

    #[test]
    fn an_empty_sidebar_block_is_still_refused() {
        let error = manifest(json!({ "sidebar": {} }))
            .validate(None, None)
            .unwrap_err();
        assert!(error.to_string().contains("sidebar needs a mode"));
    }
}
