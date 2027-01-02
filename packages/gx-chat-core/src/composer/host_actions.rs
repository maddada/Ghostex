//! The composer menu's host actions: things only the app shell can do.
//!
//! Port of `packages/shared/session-chat-presentation/actions.ts`. `hotkey` is the Ghostex hotkey
//! setting's id, not a resolved chord: the renderer looks the chord up itself, which is why the
//! document can be built without a hotkey catalog.

use ghostex_gx_protocol::Tri;

use crate::document::HostAction;

/// One offered action, in menu order.
struct Definition {
    id: &'static str,
    label: &'static str,
    hotkey: Option<&'static str>,
}

/// CDXC:SessionChat 2026-09-27 DECISION:
/// User: remove Split Right from the chat's More actions menu (and from the sidebar session menu), superseding the 2026-09-05 request that added it below Close After Done. Option+Shift+D still splits the focused session right.
/// The renderers list the session rows in this order.
const DEFINITIONS: &[Definition] = &[
    Definition {
        id: "rename",
        label: "Rename",
        hotkey: Some("renameActiveSession"),
    },
    Definition {
        id: "sleep",
        label: "Sleep",
        hotkey: Some("sleepFocusedSession"),
    },
    Definition {
        id: "delayedActions",
        label: "Delayed Send",
        hotkey: Some("delayedSend"),
    },
    Definition {
        id: "closeAfterDone",
        label: "Close After Done",
        hotkey: Some("closeAfterDone"),
    },
    Definition {
        id: "fork",
        label: "Fork",
        hotkey: Some("forkSession"),
    },
    Definition {
        id: "fullReload",
        label: "Full Reload",
        hotkey: Some("reloadSession"),
    },
    Definition {
        id: "switchAccount",
        label: "Switch Account",
        hotkey: None,
    },
    Definition {
        id: "promptEditor",
        label: "Prompt Editor",
        hotkey: Some("promptEditor"),
    },
    Definition {
        id: "stashPrompt",
        label: "Stash Prompt",
        hotkey: Some("stashPrompt"),
    },
    Definition {
        id: "stashedPrompts",
        label: "Saved prompts",
        hotkey: Some("stashedPrompts"),
    },
    Definition {
        id: "attachPath",
        label: "Attach a file or folder",
        hotkey: Some("attachFileOrFolder"),
    },
    Definition {
        id: "exportTranscript",
        label: "Export",
        hotkey: Some("exportTranscript"),
    },
    // CDXC:CoordinatorControl 2027-01-02: a coordinator's chat offers its Control panel in the More
    // actions menu, as its sidebar menu does; only coordinators get it (composer/document.rs). The
    // playbook it showed here before (2026-11-09) is a page of it. SEE-ALSO: the user's words in
    // apps/desktop/src/app/window/coordinator_control.rs.
    Definition {
        id: "controlPanel",
        label: "Control Panel…",
        hotkey: None,
    },
];

/// Actions the composer's own toolbar already offers, so the menu does not repeat them, and the
/// ones the More actions menu dropped (below).
///
/// CDXC:SessionChat 2026-11-12 DECISION:
/// User, shortening the chat's More actions menu on the phone and the computer (layout A of the
/// "phone chat menu cleanup" page, then Q2725 "Which rows should go?"): Close After Done and
/// Export leave the menu. Both stay where else they are (the sidebar's and the sessions list's
/// session menu, and their hotkeys), so they are still `DEFINITIONS` for `is_host_action`.
/// Called just Export since 2026-12-23 (Q2393: "just call it export and put it bit hidden in the
/// menus"); another agent is the model picker's (`menus/chat_switch.rs`).
const COMPOSER_MENU_EXCLUDED: &[&str] = &[
    "attachPath",
    "promptEditor",
    "stashPrompt",
    "stashedPrompts",
    "closeAfterDone",
    "exportTranscript",
];

/// Actions that act on the agent rather than on the session row. The More actions menus (desktop
/// `actions.rs`, the phone's `menus.ts`) put every host action under their Agent submenu, these first.
const AGENT_ACTIONS: &[&str] = &["fork", "fullReload", "rename", "sleep", "switchAccount"];

/// The rows the document's `hostActions` carries.
pub fn composer_host_actions() -> Vec<HostAction> {
    DEFINITIONS
        .iter()
        .filter(|definition| !COMPOSER_MENU_EXCLUDED.contains(&definition.id))
        .map(|definition| HostAction {
            id: definition.id.to_string(),
            label: definition.label.to_string(),
            hotkey: match definition.hotkey {
                Some(hotkey) => Tri::Value(hotkey.to_string()),
                None => Tri::Absent,
            },
            group: if AGENT_ACTIONS.contains(&definition.id) {
                "agent".to_string()
            } else {
                "session".to_string()
            },
            extra: Default::default(),
        })
        .collect()
}

/// CDXC:SessionFork 2026-10-17 WHY:
/// Fork Session is offered only for the agents gxserver can fork (`build_agent_fork_plan` in server/src/agents/fork.rs, the sidebar's `supports_fork` in packages/gx-core/src/sidebar_menu/capabilities.rs). OMP has no fork flag, only its own in-session `/fork`, so the chat offered Fork and gxserver refused it. A session whose agent is not known yet keeps the row.
pub fn session_supports_fork(state: &crate::state::ChatState) -> bool {
    crate::composer::side_chat::agent_family(state).is_none_or(|agent| match agent.as_str() {
        "codex" | "claude" | "pi" | "empryo" | "copilot" | "grok" | "muse" => true,
        // OpenCode and Antigravity fork only through their Native hosts (CDXC:SessionFork in
        // gx-core's sidebar_menu/capabilities.rs).
        "opencode" | "antigravity" => state.session.is_native(),
        _ => false,
    })
}

/// Whether an action id is one the app shell offers at all.
pub fn is_host_action(id: &str) -> bool {
    DEFINITIONS.iter().any(|definition| definition.id == id)
}
