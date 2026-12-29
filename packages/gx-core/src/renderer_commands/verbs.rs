//! What a renderer command asks for, validated. The host performs it.
//!
//! CDXC:CefRuntime 2026-09-25 WHY:
//! gxserver sends the CLI's renderer commands to the first socket that registered for them. That
//! was the QuickJS app runtime's socket, which answered 11 of the 25 actions gxserver allows and
//! failed the rest with "Unsupported renderer command." The runtime was removed, so the
//! desktop's own gx-client socket registers instead and this file is the validation the runtime
//! did. The verbs whose feature no longer exists in the app were taken out of gxserver's forward
//! list (`RENDERER_COMMAND_ACTIONS`) in the same change: `setVisibleCount` and `setViewMode` (the
//! GPUI app has no visible-session count or grid view mode), `saveAgent` (the renderer-era
//! agent-button writer), `sendMessage` to an agent id (a session selector goes to
//! `/api/sendSessionMessage` directly), and `assertSidebarCard` / `waitFor` (card assertions of the
//! React sidebar deleted on 2026-09-24). The CLI answers those verbs with a retired error; here they
//! answer "Unsupported renderer command." if an older daemon still sends them.
//! SEE-ALSO: server/src/server/app_state.rs (`RENDERER_COMMAND_ACTIONS`),
//! apps/desktop/src/app/gx_store/renderer_commands/, packages/gx-client/src/worker.rs.

use serde_json::{Map, Value};

use super::errors::RendererCommandError;
use super::project_step::ProjectStepDirection;
use super::targets::{
    known_project_id, local_project_at_path, local_project_named, resolve_renderer_group_project,
    resolve_renderer_session, RendererSession,
};
use crate::core::Core;
use crate::keys::MachineId;
use crate::sidebar_view::text::{js_trim, utf16_len, utf16_prefix};
use crate::workspace_groups::{SessionGroupOp, SessionGroupRequest};

/// The pop-ups `ghostex debug show-modal <name>` opens on the app's window, named like their
/// `native-modal-demo` previews (apps/desktop/src/bin/native_modal_demo.rs).
///
/// CDXC:AppModal 2026-11-20 DECISION:
/// User, after the 11.12.0 smoke run: "To see Meet the rail again I quit the app, edited the
/// settings file and moved the marker aside, twice"; a `ghostex debug show-modal <name>` opens
/// a one-time pop-up on the real window for checks and screenshots without touching its
/// once-only marker or any setting. Only pop-ups whose preview acts on nothing are listed: the
/// others' buttons pair devices, install updates or write settings for real. Meet the rail itself
/// was removed on 2026-11-28 (user: "take it out no need anymore").
/// SEE-ALSO: apps/desktop/src/app/native_mode_intro.rs (`open_native_mode_intro_preview`),
/// server/src/ghostex_cli/debug.rs.
pub const DEBUG_SHOW_MODALS: [&str; 4] = [
    "native-mode-intro",
    "coordinators-v2-intro",
    "ghostex-way",
    "flow-hello",
];

/// The pages of the app `ghostex open-page <page>` may open, by the word the command takes, with
/// what the user calls each. Settings and the docs have their own commands.
pub const APP_PAGES: [(&str, &str); 15] = [
    ("usage", "Usage"),
    ("notifications", "Notifications"),
    ("inbox", "the Inbox"),
    ("control-panel", "the Control panel"),
    ("agents-hub", "Agents Hub"),
    ("automations", "All Automations"),
    ("storage", "Storage"),
    ("media", "Media Gen"),
    ("achievements", "Achievements"),
    ("live-pages", "the Live pages"),
    ("devices", "Devices"),
    ("theme", "Theme"),
    ("commands", "Commands"),
    ("gbots", "GBots"),
    ("ask-ghostex", "Ask Ghostex AI"),
];

/// Whether `ghostex open-page <page>` offers `page` in this version.
pub fn app_page_ready(page: &str) -> bool {
    page != "automations" || crate::sidebar_rail::rail_item_ready("allAutomations")
}

const RENAME_TITLE_MAX_UTF16: usize = 120;
const OPEN_BROWSER_URL_MAX_UTF16: usize = 16 * 1024;
const SETTINGS_SEARCH_MAX_UTF16: usize = 200;
pub const SETTINGS_PATCH_MAX_KEYS: usize = 50;
/// Far above the ~100 hotkey ids; bounds what one `ghostex settings hotkeys` save can carry.
const SETTINGS_PATCH_MAX_HOTKEYS: usize = 512;
/// Bounds per-agent override maps (`agentSessionMode`, `preferredAgentInterfaceOverrides`).
const SETTINGS_PATCH_MAX_AGENT_OVERRIDES: usize = 256;
/// The longest list setting a patch carries (`unifiedProjectOrder`, `sidebarSessionTagListItems`).
const SETTINGS_PATCH_MAX_LIST_ITEMS: usize = 1024;
/// Maximum number of saved looks in `savedThemes` (`ghostex theme save` and Appearance sync).
const SETTINGS_PATCH_MAX_SAVED_THEMES: usize = 256;

/// What `/api/appUpdate*` asks this computer's app updater (server/src/app_update/).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppUpdateOp {
    /// Report the updater's state.
    Status,
    /// Look for an update now.
    Check,
    /// Download and install the update without asking, then restart.
    Install,
}

pub use ghostex_gx_protocol::freefall::FreefallCommandOp;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenPathsMode {
    Open,
    Edit,
}

/// One `ghostex open` / `edit` target: an absolute path, and for a file the `file:line:column`
/// position the CLI parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenPathTarget {
    pub path: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

/// One validated renderer command.
#[derive(Clone, Debug, PartialEq)]
pub enum RendererVerb {
    /// `focusSession` (`ghostex focus`, `focus-session`).
    FocusSession(RendererSession),
    /// `renameCommand`: type the agent's own rename command (`/rename`, `/name` for Pi, `/title`
    /// for Hermes Agent) with a real Enter.
    RenameCommand {
        session: RendererSession,
        title: String,
        /// `rename`, `name` or `title`.
        command: &'static str,
    },
    /// `runCommand` and `clickButton` with `kind: command`: a project Action by id.
    RunCommand {
        command_id: String,
    },
    ReadResourcesSnapshot,
    /// `openRemoteScreen` (`ghostex screen open`): a computer's screen in a window of its own.
    /// `machine_id` names a connected computer (none: this one); `viewer_url` is a viewer address
    /// gxserver already handed out (a test copy viewing a forwarded gxserver), opened as it is.
    OpenRemoteScreen {
        machine_id: Option<String>,
        viewer_url: Option<String>,
    },
    /// `openDocs` (`ghostex docs open`, and Ghostex AI answering a question asked in the Docs
    /// window): the Docs window at a page (`route`, none for the start page) and a heading's
    /// anchor on it (`section`).
    OpenDocs {
        route: Option<String>,
        section: Option<String>,
    },
    /// `openPage` (`ghostex open-page`, and its toast's Open): one of [`APP_PAGES`]. The Control
    /// panel is one coordinator's, named by its project and session.
    OpenPage {
        page: &'static str,
        coordinator: Option<(String, String)>,
    },
    /// `reconnectComputer`, sent only by gxserver's own `/api/agentControls`: connect again to the
    /// saved computer with this name or server id.
    ReconnectComputer {
        computer: String,
    },
    /// `readFocusedSession`: the session the window shows focused, and every one on screen (the
    /// voice agent's "this session", server/src/voice_agent/screen.rs).
    ReadFocusedSession,
    /// `ghostex settings set` / `reset`, and the values settings sync brings.
    UpdateSettingsPatch {
        patch: Map<String, Value>,
        keys: Vec<String>,
        /// `true` when gxserver's settings sync sent it (`"source": "settingsSync"`).
        ///
        /// CDXC:ScreenshotMode 2026-12-17 WHY: the app treats every other patch as a change by hand,
        /// which clears Broadcast mode's auto-on marker (apps/desktop/src/app/screenshot_mode.rs).
        /// A synced patch carries the marker another device meant, so the app must know it came
        /// from sync; without it an open app wiped the phone's `phoneCapture:<id>` and the end of
        /// the recording never turned Broadcast mode off. Only this one source is passed on.
        synced: bool,
    },
    /// `addRemoteMachine`: gxserver paired this computer with another through Easy Connect for
    /// Connect both ways (server/src/remote_access/connect_back.rs); the app adds that computer
    /// to its saved computers, or updates the one with the same address.
    AddRemoteMachine {
        name: String,
        easy_connect_address: String,
        ssh_user: String,
        ssh_port: u16,
        /// The id of the pairing key that computer asked with.
        asking_key: Option<String>,
    },
    /// `ghostex settings open`.
    OpenSettings {
        tab: String,
        search_query: Option<String>,
        /// True when gxserver verified the caller is not an agent session (the user's own CLI
        /// command or voice), so desktop brings Ghostex forward instead of holding Settings.
        user_initiated: bool,
    },
    /// `openBrowser` / `openBrowserPane`.
    OpenBrowser {
        project_id: Option<String>,
        reuse: &'static str,
        url: String,
        /// The agent session that ran `ghostex browser open`, whose page this becomes
        /// (`listBrowserPages`).
        agent_session: Option<String>,
        /// `ghostex browser open --background`: load the page in a tab of its project without
        /// showing it, focusing it or announcing it (#762).
        background: bool,
        /// gxserver marked an agent's open for the default browser: "Agents open pages in" is My
        /// default browser and agents may open pages without asking (#762, Q5027).
        default_browser: bool,
    },
    /// `listBrowserPages`: one project's Browser pages, for the browser tools of an agent in it
    /// (`ghostex browser mcp`).
    ListBrowserPages {
        project_id: String,
        agent_session: Option<String>,
    },
    /// `restartSession` and `fullReloadSession`, which are the same Full Reload.
    ReloadSession {
        session: RendererSession,
        message_type: &'static str,
    },
    ToggleCloseAfterDone(RendererSession),
    /// `switchProject` and `focusGroup`: activate a project the way the menu bar does.
    ActivateProject {
        project_id: String,
    },
    /// `moveProject`: one step up or down in this computer's sidebar order.
    MoveProject {
        project_id: String,
        direction: ProjectStepDirection,
    },
    ToggleSidebarCollapsed,
    /// `openPaths` (`ghostex open`, `ghostex edit`, `ghostex <path>`).
    OpenPaths {
        mode: OpenPathsMode,
        targets: Vec<OpenPathTarget>,
    },
    /// `appUpdate`, sent only by gxserver's own `/api/appUpdate*` endpoints, never the CLI's
    /// renderer-command door.
    AppUpdate(AppUpdateOp),
    /// `freefallCommand`, sent only by gxserver's own `/api/freefallCommand` endpoint, never the
    /// CLI's renderer-command door.
    FreefallCommand(FreefallCommandOp),
    /// `sessionGroups`: the `ghostex` session group verbs (`workspace_groups/verb_edits.rs`).
    SessionGroups(SessionGroupRequest),
    /// `showDebugModal` (`ghostex debug show-modal <name>`): one of [`DEBUG_SHOW_MODALS`] as a
    /// preview that writes nothing.
    ShowDebugModal {
        name: String,
    },
    /// `openExtensionView`: an installed extension's view in a project's side panel. gxserver
    /// sends it after checking who asked (server/src/extensions/open_view.rs), and the switch
    /// toast's Open sends it again with `mode: show`.
    OpenExtensionView {
        extension_id: String,
        project_id: String,
        session_id: Option<String>,
        mode: ExtensionViewOpenMode,
        /// Bring the project on screen when it is not (the user asked, or clicked Open).
        switch_project: bool,
    },
}

/// How `openExtensionView` opens the view (server/src/extensions/open_view.rs `OpenViewMode`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtensionViewOpenMode {
    /// Open or focus it on screen.
    Show,
    /// Add its tab to the project without showing or focusing it.
    Background,
    /// Answer `alreadyShowing` when it is in front of the project, `needsAsk` otherwise.
    Ask,
}

fn string<'a>(payload: &'a Value, key: &str) -> Option<&'a str> {
    payload.get(key)?.as_str()
}

/// `readGpuiRecordString(payload, key)?.trim()` as a non-empty value.
fn trimmed(payload: &Value, key: &str) -> Option<String> {
    let value = js_trim(string(payload, key)?);
    (!value.is_empty()).then(|| value.to_string())
}

/// `gpuiWorkspaceTerminalTitleCommandForAgent`.
///
/// CDXC:Sessions 2026-07-28:
/// Pi names its session with `/name <title>` and Hermes Agent uses `/title <title>` instead of
/// `/rename <title>`, so the payload carries a fixed command selector resolved from the session's
/// own agent identity. Rust still owns turning that selector into the actual terminal input.
fn title_command_for_agent(agent: &str) -> &'static str {
    match js_trim(agent).to_lowercase().as_str() {
        "pi" | "π" => "name",
        "hermes" | "hermes agent" | "hermes-agent" => "title",
        _ => "rename",
    }
}

/// `normalizeGpuiRendererCommandRenameTitle`.
fn rename_title(payload: &Value) -> Option<String> {
    let raw = string(payload, "title")?;
    if raw
        .chars()
        .any(|character| matches!(character, '\u{0000}'..='\u{001f}' | '\u{007f}'..='\u{009f}'))
    {
        return None;
    }
    let title = js_trim(raw);
    (!title.is_empty() && utf16_len(title) <= RENAME_TITLE_MAX_UTF16).then(|| title.to_string())
}

/// Validates a renderer command and resolves what it names against the store.
pub fn plan_renderer_command(
    core: &Core,
    action: &str,
    payload: &Value,
) -> Result<RendererVerb, RendererCommandError> {
    match action {
        "focusSession" => resolve_renderer_session(core, payload, false)
            .map(RendererVerb::FocusSession)
            .ok_or(RendererCommandError::NoMatchingSession),
        "renameCommand" => {
            let session = resolve_renderer_session(core, payload, false)
                .ok_or(RendererCommandError::NoMatchingSession)?;
            let title = rename_title(payload).ok_or(RendererCommandError::InvalidTitle)?;
            let agent = core
                .presentation()
                .loaded(&MachineId::Local)
                .and_then(|loaded| {
                    loaded.server_session(&session.key.project_id, &session.key.session_id)
                })
                .and_then(|row| row.agent_id.clone().or_else(|| row.agent_name.clone()))
                .unwrap_or_default();
            Ok(RendererVerb::RenameCommand {
                session,
                title,
                command: title_command_for_agent(&agent),
            })
        }
        "runCommand" => run_command(payload, "commandId"),
        "clickButton" => {
            if string(payload, "kind").map(js_trim) != Some("command") {
                return Err(RendererCommandError::Unsupported);
            }
            run_command(payload, "id")
        }
        "readResourcesSnapshot" => Ok(RendererVerb::ReadResourcesSnapshot),
        "openRemoteScreen" => {
            let viewer_url = trimmed(payload, "viewerUrl");
            // Only a loopback viewer address of gxserver's own proxy: the window shows nothing else.
            if viewer_url.as_deref().is_some_and(|url| {
                !(url.starts_with("http://127.0.0.1:") && url.contains("/api/remoteScreen/"))
            }) {
                return Err(RendererCommandError::Failed);
            }
            Ok(RendererVerb::OpenRemoteScreen {
                machine_id: trimmed(payload, "machineId"),
                viewer_url,
            })
        }
        "openDocs" => {
            // Only a page path and an anchor: the window builds the ghostex.dev address from them.
            let plain = |text: &str, extra: char| {
                text.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == extra)
            };
            let route = trimmed(payload, "route").map(|route| route.trim_matches('/').to_string());
            let section = trimmed(payload, "section")
                .map(|section| section.trim_start_matches('#').to_string());
            if route.as_deref().is_some_and(|route| !plain(route, '/'))
                || section
                    .as_deref()
                    .is_some_and(|section| !plain(section, '-'))
            {
                return Err(RendererCommandError::Failed);
            }
            Ok(RendererVerb::OpenDocs { route, section })
        }
        "openPage" => {
            let wanted = trimmed(payload, "page").ok_or(RendererCommandError::Failed)?;
            let (page, _) = APP_PAGES
                .iter()
                .find(|(id, _)| *id == wanted)
                .ok_or(RendererCommandError::Failed)?;
            let coordinator = trimmed(payload, "projectId").zip(trimmed(payload, "sessionId"));
            if *page == "control-panel" && coordinator.is_none() {
                return Err(RendererCommandError::Failed);
            }
            Ok(RendererVerb::OpenPage { page, coordinator })
        }
        "reconnectComputer" => trimmed(payload, "computer")
            .map(|computer| RendererVerb::ReconnectComputer { computer })
            .ok_or(RendererCommandError::Failed),
        "readFocusedSession" => Ok(RendererVerb::ReadFocusedSession),
        "updateSettingsPatch" => settings_patch(payload),
        "addRemoteMachine" => {
            let name = trimmed(payload, "name");
            let address = trimmed(payload, "easyConnectAddress");
            let user = trimmed(payload, "sshUser");
            let port = payload
                .get("sshPort")
                .and_then(Value::as_u64)
                .and_then(|port| u16::try_from(port).ok())
                .filter(|port| *port > 0)
                .unwrap_or(22);
            match (name, address, user) {
                (Some(name), Some(easy_connect_address), Some(ssh_user)) => {
                    Ok(RendererVerb::AddRemoteMachine {
                        name,
                        easy_connect_address,
                        ssh_user,
                        ssh_port: port,
                        asking_key: trimmed(payload, "askingKey"),
                    })
                }
                _ => Err(RendererCommandError::Unsupported),
            }
        }
        "openSettings" => {
            let tab = trimmed(payload, "tab").unwrap_or_else(|| "settings".to_string());
            if ghostex_settings_catalog::settings_page(&tab).is_none() {
                return Err(RendererCommandError::InvalidSettingsTab);
            }
            let search_query = string(payload, "searchQuery")
                .map(|query| utf16_prefix(js_trim(query), SETTINGS_SEARCH_MAX_UTF16).to_string())
                .filter(|query| !query.is_empty());
            let user_initiated = payload.get("userInitiated") == Some(&Value::Bool(true));
            Ok(RendererVerb::OpenSettings {
                tab,
                search_query,
                user_initiated,
            })
        }
        "openBrowser" | "openBrowserPane" => open_browser(core, payload),
        "listBrowserPages" => Ok(RendererVerb::ListBrowserPages {
            project_id: named_browser_project(core, payload)?
                .ok_or(RendererCommandError::NoMatchingProject)?,
            agent_session: trimmed(payload, "agentSessionId"),
        }),
        "restartSession" | "fullReloadSession" => {
            let session = resolve_renderer_session(core, payload, true)
                .ok_or(RendererCommandError::NoMatchingSession)?;
            Ok(RendererVerb::ReloadSession {
                session,
                message_type: if action == "restartSession" {
                    "restartSession"
                } else {
                    "fullReloadSession"
                },
            })
        }
        "toggleCloseAfterDone" => resolve_renderer_session(core, payload, true)
            .map(RendererVerb::ToggleCloseAfterDone)
            .ok_or(RendererCommandError::NoMatchingSession),
        "switchProject" => {
            let project_id = if let Some(project_id) = trimmed(payload, "projectId") {
                known_project_id(core, &project_id)
            } else if let Some(path) = trimmed(payload, "path") {
                local_project_at_path(core, &path)
            } else {
                trimmed(payload, "name").and_then(|name| local_project_named(core, &name))
            };
            project_id
                .map(|project_id| RendererVerb::ActivateProject { project_id })
                .ok_or(RendererCommandError::NoMatchingProject)
        }
        "focusGroup" => trimmed(payload, "groupId")
            .and_then(|group_id| resolve_renderer_group_project(&group_id))
            .and_then(|project_id| known_project_id(core, &project_id))
            .map(|project_id| RendererVerb::ActivateProject { project_id })
            .ok_or(RendererCommandError::NoMatchingProject),
        "moveProject" => {
            let direction = match trimmed(payload, "direction").map(|value| value.to_lowercase()) {
                Some(value) if value == "up" => ProjectStepDirection::Up,
                Some(value) if value == "down" => ProjectStepDirection::Down,
                _ => return Err(RendererCommandError::InvalidDirection),
            };
            let project_id = trimmed(payload, "projectId")
                .filter(|project_id| {
                    core.presentation()
                        .machine(&MachineId::Local)
                        .is_some_and(|machine| machine.domain_project(project_id).is_some())
                })
                .ok_or(RendererCommandError::NoMatchingProject)?;
            Ok(RendererVerb::MoveProject {
                project_id,
                direction,
            })
        }
        "toggleSidebarCollapsed" => Ok(RendererVerb::ToggleSidebarCollapsed),
        "openPaths" => open_paths(payload),
        "appUpdate" => match trimmed(payload, "op").as_deref() {
            Some("status") => Ok(RendererVerb::AppUpdate(AppUpdateOp::Status)),
            Some("check") => Ok(RendererVerb::AppUpdate(AppUpdateOp::Check)),
            Some("install") => Ok(RendererVerb::AppUpdate(AppUpdateOp::Install)),
            _ => Err(RendererCommandError::Unsupported),
        },
        "freefallCommand" => freefall_command(payload),
        "sessionGroups" => session_groups(core, payload).map(RendererVerb::SessionGroups),
        "showDebugModal" => trimmed(payload, "name")
            .filter(|name| DEBUG_SHOW_MODALS.contains(&name.as_str()))
            .map(|name| RendererVerb::ShowDebugModal { name })
            .ok_or(RendererCommandError::UnknownDebugModal),
        "openExtensionView" => {
            let extension_id =
                trimmed(payload, "extensionId").ok_or(RendererCommandError::Failed)?;
            let project_id = trimmed(payload, "projectId")
                .and_then(|project_id| known_project_id(core, &project_id))
                .ok_or(RendererCommandError::NoMatchingProject)?;
            let mode = match string(payload, "mode") {
                Some("background") => ExtensionViewOpenMode::Background,
                Some("ask") => ExtensionViewOpenMode::Ask,
                _ => ExtensionViewOpenMode::Show,
            };
            Ok(RendererVerb::OpenExtensionView {
                extension_id,
                project_id,
                session_id: trimmed(payload, "sessionId"),
                mode,
                switch_project: payload.get("switchProject").and_then(Value::as_bool) == Some(true),
            })
        }
        _ => Err(RendererCommandError::Unsupported),
    }
}

/// A group verb, with its project and session checked against this computer's rows: a session
/// is moved only within the project the daemon lists it in.
fn session_groups(
    core: &Core,
    payload: &Value,
) -> Result<SessionGroupRequest, RendererCommandError> {
    let project_id = trimmed(payload, "projectId");
    if let Some(project_id) = &project_id {
        let known = core
            .presentation()
            .machine(&MachineId::Local)
            .is_some_and(|machine| machine.domain_project(project_id).is_some());
        if !known {
            return Err(RendererCommandError::NoMatchingProject);
        }
    }
    let group_id = trimmed(payload, "groupId");
    let required_group = || {
        group_id
            .clone()
            .ok_or(RendererCommandError::NoMatchingSessionGroup)
    };
    let op = match trimmed(payload, "op").as_deref() {
        Some("list") => SessionGroupOp::List,
        Some("check") => SessionGroupOp::Check {
            group_id: required_group()?,
        },
        Some("create") => SessionGroupOp::Create {
            title: match payload.get("title") {
                None | Some(Value::Null) => None,
                Some(_) => Some(rename_title(payload).ok_or(RendererCommandError::InvalidTitle)?),
            },
        },
        Some("rename") => SessionGroupOp::Rename {
            group_id: required_group()?,
            title: rename_title(payload).ok_or(RendererCommandError::InvalidTitle)?,
        },
        Some("delete") => SessionGroupOp::Delete {
            group_id: required_group()?,
        },
        Some("move") => {
            let session_id =
                trimmed(payload, "sessionId").ok_or(RendererCommandError::NoMatchingSession)?;
            let listed = project_id.as_deref().is_some_and(|project_id| {
                core.presentation()
                    .loaded(&MachineId::Local)
                    .and_then(|loaded| loaded.server_session(project_id, &session_id))
                    .is_some()
            });
            if !listed {
                return Err(RendererCommandError::NoMatchingSession);
            }
            SessionGroupOp::Move {
                session_id,
                group_id,
            }
        }
        _ => return Err(RendererCommandError::Unsupported),
    };
    if project_id.is_none() && op != SessionGroupOp::List {
        return Err(RendererCommandError::NoMatchingProject);
    }
    Ok(SessionGroupRequest { project_id, op })
}

fn run_command(payload: &Value, key: &str) -> Result<RendererVerb, RendererCommandError> {
    trimmed(payload, key)
        .map(|command_id| RendererVerb::RunCommand { command_id })
        .ok_or(RendererCommandError::Unsupported)
}

/// `applyRendererSettingsPatch`'s checks: 1 to 50 keys, each a boolean, string or finite number.
/// CDXC:Hotkeys 2026-09-25 WHY:
/// `hotkeys` is the one structured value allowed: `ghostex settings hotkeys` sends the complete
/// action id -> keys map the Hotkeys page saves, so it may only be an object of strings.
/// SEE-ALSO: server/src/ghostex_cli/settings_hotkeys.rs.
fn settings_patch(payload: &Value) -> Result<RendererVerb, RendererCommandError> {
    let patch = payload
        .get("patch")
        .and_then(Value::as_object)
        .ok_or(RendererCommandError::InvalidSettingsPatch)?;
    if patch.is_empty() || patch.len() > SETTINGS_PATCH_MAX_KEYS {
        return Err(RendererCommandError::InvalidSettingsPatch);
    }
    if !patch
        .iter()
        .all(|(key, value)| settings_patch_value_allowed(key, value))
    {
        return Err(RendererCommandError::InvalidSettingsPatch);
    }
    Ok(RendererVerb::UpdateSettingsPatch {
        keys: patch.keys().cloned().collect(),
        patch: patch.clone(),
        synced: payload.get("source").and_then(Value::as_str) == Some("settingsSync"),
    })
}

/// A value `updateSettingsPatch` takes for `key`: a boolean, string or finite number, the
/// `hotkeys` / `themeRoles` / per-agent override maps, `savedThemes`, or one of the sidebar's
/// two lists. Settings sync carries only these (gx-core settings_sync/settings_keys.rs).
pub fn settings_patch_value_allowed(key: &str, value: &Value) -> bool {
    match value {
        // The Claude and Codex sign-ins choice, saved whole by the phone and carried by sync: `{}`
        // before a choice, else `{choice, computer, at}`; the outside-chats switch only a
        // boolean. Nothing else, so no malformed value reads as "no choice", which allows reading
        // (CDXC:AgentDataAccess 2026-11-29 in server/src/agent_data_access.rs).
        _ if key == "agentSignIns" => {
            matches!(value, Value::Object(choice) if sign_ins_choice_allowed(choice))
        }
        _ if key == "readChatsOutsideGhostex" => value.is_boolean(),
        // Saved looks (`ghostex theme save` and Appearance sync): `[{ id, name, savedAt, settings }]`.
        _ if key == "savedThemes" => matches!(
            value,
            Value::Array(themes)
                if themes.len() <= SETTINGS_PATCH_MAX_SAVED_THEMES
                    && themes.iter().all(saved_theme_entry_allowed)
        ),
        Value::Bool(_) | Value::String(_) => true,
        Value::Number(number) => number.as_f64().is_some_and(f64::is_finite),
        Value::Object(hotkeys) if key == "hotkeys" => {
            hotkeys.len() <= SETTINGS_PATCH_MAX_HOTKEYS && hotkeys.values().all(Value::is_string)
        }
        Value::Object(modes) if key == "agentSessionMode" => {
            modes.len() <= SETTINGS_PATCH_MAX_AGENT_OVERRIDES
                && modes.iter().all(|(family, mode)| {
                    !family.trim().is_empty()
                        && matches!(mode.as_str(), Some("agent-cli" | "non-cli"))
                })
        }
        Value::Object(efforts) if key == "agentDefaultEfforts" => {
            efforts.len() <= SETTINGS_PATCH_MAX_AGENT_OVERRIDES
                && efforts.iter().all(|(family, effort)| {
                    !family.trim().is_empty()
                        && effort
                            .as_str()
                            .is_some_and(|value| !value.trim().is_empty() && value.len() <= 64)
                })
        }
        Value::Object(models) if key == "agentDefaultModels" => {
            models.len() <= SETTINGS_PATCH_MAX_AGENT_OVERRIDES
                && models.iter().all(|(family, model)| {
                    !family.trim().is_empty()
                        && model
                            .as_str()
                            .is_some_and(|value| !value.trim().is_empty() && value.len() <= 200)
                })
        }
        Value::Object(overrides) if key == "preferredAgentInterfaceOverrides" => {
            overrides.len() <= SETTINGS_PATCH_MAX_AGENT_OVERRIDES
                && overrides.iter().all(|(agent_id, view)| {
                    !agent_id.trim().is_empty()
                        && matches!(view.as_str(), Some("terminal" | "chat"))
                })
        }
        // The theme roles `ghostex theme set` saves whole (settings-catalog theme_roles.rs).
        Value::Object(_) if key == ghostex_settings_catalog::theme_roles::THEME_ROLES_SETTING => {
            ghostex_settings_catalog::theme_roles::theme_roles_value_allowed(value)
        }
        // CDXC:SettingsSync 2026-11-12 WHY: Sidebar organization carries the sidebar's two list
        // settings (gx-core settings_sync/settings_keys.rs), so they are the lists a patch takes.
        Value::Array(order) if key == "unifiedProjectOrder" => {
            order.len() <= SETTINGS_PATCH_MAX_LIST_ITEMS && order.iter().all(Value::is_string)
        }
        Value::Array(items) if key == "sidebarSessionTagListItems" => {
            items.len() <= SETTINGS_PATCH_MAX_LIST_ITEMS && items.iter().all(Value::is_object)
        }
        _ => false,
    }
}

/// One saved look in `savedThemes`: `{ id, name, savedAt, settings }`, matching
/// `apps/desktop/src/app/window/settings_modal/tabs/theme/user_themes.rs` and
/// `server/src/theme/endpoint.rs`.
fn saved_theme_entry_allowed(entry: &Value) -> bool {
    let Some(object) = entry.as_object() else {
        return false;
    };
    if !object
        .keys()
        .all(|field| matches!(field.as_str(), "id" | "name" | "savedAt" | "settings"))
    {
        return false;
    }
    let Some(id) = object.get("id").and_then(Value::as_str) else {
        return false;
    };
    if id.trim().is_empty() || id.len() > 200 {
        return false;
    }
    if object
        .get("name")
        .is_some_and(|value| value.as_str().is_none_or(|name| name.len() > 200))
    {
        return false;
    }
    if object
        .get("savedAt")
        .is_some_and(|value| value.as_str().is_none_or(|ts| ts.len() > 100))
    {
        return false;
    }
    let Some(settings) = object.get("settings").and_then(Value::as_object) else {
        return false;
    };
    if settings.len() > 200 {
        return false;
    }
    settings.iter().all(|(key, value)| match value {
        Value::Bool(_) | Value::String(_) => true,
        Value::Number(number) => number.as_f64().is_some_and(f64::is_finite),
        Value::Object(_) if key == ghostex_settings_catalog::theme_roles::THEME_ROLES_SETTING => {
            ghostex_settings_catalog::theme_roles::theme_roles_value_allowed(value)
        }
        _ => false,
    })
}

/// `agentSignIns`: empty, or `choice` (`allow` / `deny`) with an optional short `computer` and
/// `at`, nothing else.
fn sign_ins_choice_allowed(choice: &serde_json::Map<String, Value>) -> bool {
    if choice.is_empty() {
        return true;
    }
    let short = |value: &Value| value.as_str().is_some_and(|text| text.len() <= 200);
    matches!(
        choice.get("choice").and_then(Value::as_str),
        Some("allow" | "deny")
    ) && choice.iter().all(|(field, value)| match field.as_str() {
        "choice" => true,
        "computer" | "at" => short(value),
        _ => false,
    })
}

/// `openEmbeddedBrowserFromRendererCommand`: the address, the reuse rule and the project the
/// selectors name. A selector that names nothing is refused rather than opened in the active
/// project.
fn open_browser(core: &Core, payload: &Value) -> Result<RendererVerb, RendererCommandError> {
    let url = string(payload, "url").map(js_trim).unwrap_or_default();
    if utf16_len(url) > OPEN_BROWSER_URL_MAX_UTF16 {
        return Err(RendererCommandError::Failed);
    }
    let reuse = match string(payload, "reuse")
        .map(|value| js_trim(value).to_lowercase())
        .as_deref()
    {
        Some("exact") => "exact",
        Some("none") => "none",
        _ => "similar",
    };
    let project_id = named_browser_project(core, payload)?;
    Ok(RendererVerb::OpenBrowser {
        project_id,
        reuse,
        url: url.to_string(),
        agent_session: trimmed(payload, "agentSessionId"),
        background: payload.get("background").and_then(Value::as_bool) == Some(true),
        default_browser: payload.get("defaultBrowser").and_then(Value::as_bool) == Some(true),
    })
}

/// The project a browser command names by `groupId`, `projectId` or `projectPath`; `None` when it
/// names none, an error when it names one this computer does not know.
fn named_browser_project(
    core: &Core,
    payload: &Value,
) -> Result<Option<String>, RendererCommandError> {
    let group_id = trimmed(payload, "groupId");
    let requested_project_id = trimmed(payload, "projectId");
    let project_path = trimmed(payload, "projectPath");
    let project_id = if let Some(group_id) = &group_id {
        resolve_renderer_group_project(group_id)
            .and_then(|project_id| known_project_id(core, &project_id))
    } else if let Some(project_id) = &requested_project_id {
        known_project_id(core, project_id)
    } else {
        project_path
            .as_deref()
            .and_then(|path| local_project_at_path(core, path))
    };
    let named = group_id.is_some() || requested_project_id.is_some() || project_path.is_some();
    if named && project_id.is_none() {
        return Err(RendererCommandError::NoMatchingProject);
    }
    Ok(project_id)
}

/// `ghostex open` / `edit`: the resolved target paths. `wait` has no answer in this app.
fn open_paths(payload: &Value) -> Result<RendererVerb, RendererCommandError> {
    if payload.get("wait").and_then(Value::as_bool) == Some(true) {
        return Err(RendererCommandError::WaitUnsupported);
    }
    let mode = match string(payload, "mode") {
        Some("edit") => OpenPathsMode::Edit,
        _ => OpenPathsMode::Open,
    };
    let position = |target: &Value, key: &str| {
        target
            .get(key)
            .and_then(Value::as_u64)
            .filter(|value| *value > 0)
            .and_then(|value| u32::try_from(value).ok())
    };
    let targets: Vec<OpenPathTarget> = payload
        .get("targets")
        .and_then(Value::as_array)
        .map(|targets| {
            targets
                .iter()
                .filter_map(|target| {
                    let path = js_trim(target.get("path")?.as_str()?);
                    (!path.is_empty()).then(|| OpenPathTarget {
                        path: path.to_string(),
                        line: position(target, "line"),
                        column: position(target, "column"),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    if targets.is_empty() {
        return Err(RendererCommandError::NoPaths);
    }
    Ok(RendererVerb::OpenPaths { mode, targets })
}

fn freefall_command(payload: &Value) -> Result<RendererVerb, RendererCommandError> {
    let obj = payload
        .as_object()
        .ok_or(RendererCommandError::Unsupported)?;
    FreefallCommandOp::parse_params(obj, "op", None)
        .map(RendererVerb::FreefallCommand)
        .map_err(|_| RendererCommandError::Unsupported)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn browser_open_carries_the_agent_session_that_ran_it() {
        let verb = plan_renderer_command(
            &Core::new(),
            "openBrowserPane",
            &json!({ "url": "https://example.com", "agentSessionId": " S1:P1:G1 " }),
        );
        assert!(matches!(
            verb,
            Ok(RendererVerb::OpenBrowser { agent_session: Some(ref session), project_id: None, .. })
                if session == "S1:P1:G1"
        ));
    }

    #[test]
    fn open_extension_view_carries_optional_session_id() {
        let mut core = Core::new();
        core.handle(
            crate::Event::DomainProjectsRead {
                machine: MachineId::Local,
                projects: vec![json!({
                    "projectId": "P1",
                    "title": "Demo",
                    "path": "/tmp/demo"
                })],
            },
            0,
        );

        let with_session = plan_renderer_command(
            &core,
            "openExtensionView",
            &json!({
                "extensionId": "mobile-pane-plugin",
                "projectId": "P1",
                "sessionId": " S1 ",
                "mode": "show"
            }),
        );
        assert_eq!(
            with_session,
            Ok(RendererVerb::OpenExtensionView {
                extension_id: "mobile-pane-plugin".to_string(),
                project_id: "P1".to_string(),
                session_id: Some("S1".to_string()),
                mode: ExtensionViewOpenMode::Show,
                switch_project: false,
            })
        );

        let without_session = plan_renderer_command(
            &core,
            "openExtensionView",
            &json!({
                "extensionId": "mobile-pane-plugin",
                "projectId": "P1",
                "sessionId": "   ",
                "mode": "background"
            }),
        );
        assert_eq!(
            without_session,
            Ok(RendererVerb::OpenExtensionView {
                extension_id: "mobile-pane-plugin".to_string(),
                project_id: "P1".to_string(),
                session_id: None,
                mode: ExtensionViewOpenMode::Background,
                switch_project: false,
            })
        );
    }

    #[test]
    fn listing_browser_pages_needs_a_project_this_computer_knows() {
        // An agent outside any project gets a refusal, never the pages of the project on screen.
        assert_eq!(
            plan_renderer_command(&Core::new(), "listBrowserPages", &json!({})).err(),
            Some(RendererCommandError::NoMatchingProject)
        );
        assert_eq!(
            plan_renderer_command(
                &Core::new(),
                "listBrowserPages",
                &json!({ "projectPath": "/not/a/project" })
            )
            .err(),
            Some(RendererCommandError::NoMatchingProject)
        );
    }

    #[test]
    fn settings_patch_accepts_saved_themes_and_rejects_malformed_entries() {
        let valid = json!({
            "patch": {
                "savedThemes": [
                    {
                        "id": "theme-1735300000000",
                        "name": "Midnight Lake",
                        "savedAt": "2026-12-27T12:00:00Z",
                        "settings": {
                            "sidebarTheme": "dark-2",
                            "darkThemePreset": "ocean",
                            "windowArtDim": 25,
                            "windowArtMonochrome": false,
                            "themeRoles": {
                                "dark": { "accent": "#7dd3fc" }
                            }
                        }
                    }
                ]
            },
            "source": "cli:theme"
        });
        assert!(matches!(
            plan_renderer_command(&Core::new(), "updateSettingsPatch", &valid),
            Ok(RendererVerb::UpdateSettingsPatch { .. })
        ));
        assert!(settings_patch_value_allowed("savedThemes", &json!([])));

        for invalid in [
            json!("not-an-array"),
            json!([{"name": "Missing id", "settings": {}}]),
            json!([{"id": "   ", "name": "Blank id", "settings": {}}]),
            json!([{"id": "t1", "name": "Missing settings"}]),
            json!([{"id": "t1", "name": "Extra", "settings": {}, "unexpected": true}]),
            json!([{"id": "t1", "name": "Nested array", "settings": {"savedThemes": []}}]),
            json!([{"id": "t1", "name": "Bad role", "settings": {"themeRoles": {"invalid": {}}}}]),
        ] {
            assert!(
                !settings_patch_value_allowed("savedThemes", &invalid),
                "should reject malformed savedThemes: {invalid}"
            );
        }
    }
}
