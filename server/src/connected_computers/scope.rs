//! What another computer's agents may ask of this gxserver, and what this computer's relay
//! forwards: the endpoints the advertised verbs (`ghostex sessions`, `agents types/list/create/send/
//! close/reload`, `read-session-chat`, `read-text`, `send-message`/`send-text`/`send-key`,
//! `interrupt-session-chat`, `answer-session-chat-prompt`, `coordinator start-thread --computer`,
//! `coordinator promote --computer`, `link add|remove --session <thread on that computer>`,
//! the session sleep/wake/close actions, `project status`, `rename-project`) and the report
//! checker for threads on another computer call, and nothing else.

/// CDXC:RemoteMachines 2026-11-03 WHY:
/// A token another computer holds once opened every `RemoteAllowed` endpoint (about 200: extensions, git pushes, project deletion, automations, secrets, settings), and the relay forwarded any path, so A could reach B's local-only controls and relay on to C. Both now go through this one list, taken from the CLI verbs' own calls (grep `call_gxserver_rpc` in ghostex_cli/agents, sessions, wait, session_chat_rpc, actions/dispatch.rs and coordinator/threads.rs, plus server/coordinator_remote_runtime.rs). A new verb that should work across computers adds its endpoints here; `scope_tests` keeps every entry a `RemoteAllowed` endpoint.
/// SEE-ALSO: server/src/server/route_http/dispatch.rs (the gate), relay.rs (the forward), peer_listener.rs (the way back), server/src/voice_agent/computers.rs (Voice mode on another computer uses these same endpoints).
pub(crate) const PEER_ALLOWED_ENDPOINTS: &[&str] = &[
    // Reads: the session list, projects, agent types, the presentation the report checker reads.
    "/api/health/server",
    super::probe::ENDPOINT,
    // CDXC:FreeComputers 2026-12-23 DECISION: User (the page "Knowing which computers are free for agents"): your own connected computers with Agent access on may read whether this computer is in use, since when, and how much room it has; nothing says why, and nothing can be changed. A pair from before this refuses it and shows as "update to see this".
    crate::free_computers::READ_ENDPOINT,
    // Only the relative ranking and low/out flags of submitted models, never the account roster.
    crate::coordinators::agent_room::THREAD_ROOM_ENDPOINT,
    // Which expiring limit resets this computer asked the user about, by a hash, and the answer, so
    // an account saved on several computers gets one question (accounts/reset_asks/peers.rs).
    crate::accounts::reset_asks::READ_ENDPOINT,
    "/api/listProjects",
    "/api/listRecentProjects",
    "/api/listSessions",
    // The rows a session selector names by an id (`ghostex_cli` resolves one session with it).
    "/api/findSessions",
    "/api/readPresentationSnapshot",
    "/api/readSidebarHud",
    // `ghostex agents send --main-coordinator --computer <name>` finds that computer's main
    // coordinator of a project here (coordinators/main_coordinator.rs); ids, titles and goals.
    "/api/listCoordinators",
    // `ghostex coordinator resolve <coordinator there>` asks first which of its threads are
    // running, since closing it stops them (GitHub #1554); ids, titles and states.
    "/api/readCoordinatorRunningThreads",
    "/api/readSessionChat",
    "/api/readSessionChatQueue",
    "/api/readSessionText",
    "/api/readSessionTerminalTail",
    // Starting, stopping and reloading sessions.
    "/api/createSession",
    "/api/createAgentSession",
    "/api/createWorktreeSession",
    "/api/startSessionProvider",
    "/api/killSession",
    "/api/closeSessions",
    "/api/sleepSession",
    "/api/wakeSession",
    "/api/reloadSessionAgent",
    // Messages, answers and keys.
    "/api/sendSessionChatMessage",
    // What `agents send --with-next` holds there: `agents held` and `agents unhold`.
    "/api/heldWithNext",
    // Per-session standing role line (`agents role set|show|clear` and `agents create --role`).
    // Relay enforces remote-thread ownership for agent sessions (thread_scope.rs), and the
    // receiving gxserver refuses coordinator, Chief, and GBot API chat mutations from peers.
    "/api/sessionStandingRole",
    "/api/queueSessionChatPrompt",
    "/api/updateSessionChatQueuedPrompt",
    "/api/answerSessionChatPrompt",
    "/api/interruptSessionChat",
    "/api/sendSessionText",
    "/api/sendSessionMessage",
    "/api/sendSessionEnter",
    "/api/watchAgentMessageDelivery",
    "/api/checkAgentSessionWrite",
    // CDXC:Coordinators 2026-11-07 FIX: `ghostex coordinator promote <ref> --computer <name>`
    // (Discord: "why orchestrator cannot be promoted to a session in a remote machine from the
    // desktop app?"). The other computer records the coordinator, installs its own bundled
    // orchestrator skill and sends the playbook message: no more than `sendSessionChatMessage`
    // above already lets an agent do, plus the role.
    "/api/promoteCoordinator",
    "/api/readCoordinatorsV2Notice",
    "/api/dismissCoordinatorsV2Notice",
    "/api/openCoordinatorsV2NumbersPage",
    "/api/convertCoordinatorToV2",
    "/api/importCoordinatorWork",
    // GitHub #1604: stable role addresses, verified resumable handoffs, explicit title-only
    // remote session rename (authorized via relay headers/thread scope), and safe cleanup preview
    // (cleanupGrants stays strictly local-only so remote peers never mint owner grants).
    "/api/roleAddresses",
    "/api/roleHandoff",
    "/api/renameRemoteSession",
    "/api/cleanup",
    // `ghostex agent-hooks status|install|uninstall --computer <name>`: Ghostex's own session
    // resume hooks on that computer, which a headless one has no other way to get (issue #431,
    // CDXC:AgentHooks 2026-11-07 FIX in agent_hooks/peer_start.rs).
    "/api/readAgentHookStatus",
    "/api/installAgentHooks",
    "/api/uninstallAgentHooks",
    // CDXC:SessionLinks 2026-11-08 FIX: `ghostex link add|remove --session <thread on that
    // computer>` (issue #497: a coordinator links every thread to its PR). Only the relay on the
    // coordinator's own computer knows whose thread a session is, so it limits these two to the
    // coordinator's own threads (thread_scope.rs); the other link verbs stay off.
    "/api/addSessionLink",
    "/api/removeSessionLink",
    // CDXC:Coordinators 2026-12-01 FIX: GitHub #965, a coordinator's threads on another computer.
    // `ghostex coordinator rename <thread there>`: the relay passes it on only from the thread's
    // own coordinator (thread_scope.rs), and the receiving gxserver renames only a session that a
    // coordinator on the calling computer started there, named by the session's own
    // `remoteCoordinatorThreadOf` (coordinators/rename.rs `peer_may_rename`), never by itself.
    "/api/renameCoordinatorThread",
    // CDXC:Coordinators 2026-12-05 FIX: Q504, a coordinator answers its thread on another computer.
    // That coordinator's gxserver reads the thread's card and wait here; this computer answers only
    // for a session a coordinator on the calling computer started (coordinators/remote_relay.rs).
    "/api/readRemoteThreadWait",
    // That computer's gxserver reads and closes its own subworkers here (agents/subworker_links/
    // remote.rs). Never relayed.
    "/api/subworkerSessions",
    // Reads and closes a finished worker here of a coordinator there (server/
    // finished_worker_runtime.rs). Never relayed.
    "/api/finishedWorkers",
    // Repoints `remoteCoordinatorThreadOf` on a session here when its coordinator computer moves
    // the remote thread link to another coordinator on that same computer. Never relayed.
    "/api/repointRemoteCoordinatorThread",
    // `ghostex coordinator note` from a thread there, sent by that computer's gxserver for the
    // thread itself (server/coordinator_remote_note.rs) and taken here only for a thread a
    // coordinator here started on that very computer. Never relayed (relay.rs `relay_forwards`).
    "/api/sendCoordinatorThreadNote",
    // `ghostex chief send --computer <name>` reads that computer's Chief here (`status`); the
    // handler refuses a peer anything but `status` and `guide` (chief/endpoint.rs).
    "/api/chief",
    // A GBot's chat there reading its brief and keeping its memory here (gbots/computer/home.rs).
    // Only gxserver itself sends it: the relay never forwards it (relay.rs `relay_forwards`).
    "/api/gbotsRemote",
    // The main computer for connectors serving this computer's agents' connector calls
    // (connectors/main_computer/). Only gxserver itself sends it: the relay never forwards it.
    "/api/connectorsRemote",
    // An app outside Ghostex that the user let in on the other computer and gave projects here
    // (outside_apps/visits.rs). Only gxserver itself sends it: the relay never forwards it.
    crate::outside_apps::OUTSIDE_APP_CALL_ENDPOINT,
    // The computer that made a Claude account's one-year token giving it to this one, taking it back
    // and sending that account's usage (accounts/long_token/). Only gxserver itself sends it: the
    // relay never forwards it.
    crate::accounts::long_token::ENDPOINT,
    // The main computer for Media Gen serving keys, defaults, generations, and the unified gallery
    // (media/main_computer/). Only gxserver itself sends it: the relay never forwards it.
    "/api/mediaRemote",
    // Settings sync: one exchange trades both computers' synced settings (server/src/settings_sync/).
    "/api/settingsSyncExchange",
    // CDXC:ProjectStatus 2026-11-15: `ghostex project status` reads a project's checkout there
    // (`checkout: true`: uncommitted files, commits not on origin, submodules, worktrees, stashes)
    // so a coordinator sees work left on another computer before a release. Reads only, of the
    // project's own folder with fixed git calls; the caller names a project id and nothing else
    // that reaches a command line (project_git_state/checkout.rs).
    "/api/readProjectGitState",
    // `ghostex rename-project --computer <name>`: a project's display name there. The caller names
    // the project (id, folder or current name) and the new name, nothing that reaches a command
    // line; the folder and everything kept under the project id stay (route_http/projects.rs).
    "/api/renameProject",
    // `ghostex project-icon --computer <name>`: that project's icon, and a look in its folder for a
    // logo. The caller names a project and one of the known icons, or sends a small picture.
    "/api/setProjectIcon",
    "/api/findProjectIcon",
    // CDXC:Coordinators 2026-11-29: a coordinator here shows its thread's Live page there in its
    // own chat (the report checker reads the page by id) and `ghostex show --computer <name>
    // <path>` publishes a page file there (visual_pages/forward.rs). Reads only: a stored page, or
    // an absolute `.html` file prepared as `ghostex show` does.
    "/api/readVisualPage",
    // The picture on that page's card, for a chat shown over the link (visual_pages/thumbnail.rs).
    // A read by the page's unguessable id; storing one stays with that computer's own app.
    "/api/readVisualPageThumbnail",
    // CDXC:Extensions 2026-12-04 DECISION:
    // User decision Q453 ("Keep --computer, add the owner check"): a linked computer may switch CLIProxyAPI and GBots here through --computer, only when relayed from its owner. `ghostex extensions builtin <id> [on|off] --computer <name>`: anyone the relay lets through reads the switches; a `set` changes one only when the relay vouches it came from the user there and the owner's app connected that computer here (`app_connected` in registry.rs, `may_switch_with` in machine_extensions.rs). A server link from `ghostex computers add` is refused: its card only asked to link the two computers' agents.
    crate::machine_extensions::MACHINE_EXTENSIONS_ENDPOINT,
    // `ghostex accounts hub setup --computer <name>`: sets up or takes over a CLIProxyAPI hub
    // there, under the same owner check as the switches above (accounts/hub/setup/).
    crate::accounts::hub::setup::ENDPOINT,
    // CDXC:RemoteScreen 2026-12-14: `ghostex screen enable|disable --computer <name>` flips Remote
    // screen here under the same owner check as the built-in extension switches above
    // (remote_screen/switch.rs); anyone the relay lets through only reads it.
    crate::remote_screen::REMOTE_SCREEN_SWITCH_ENDPOINT,
    // CDXC:Storage 2026-12-16: the Storage page shows each of the user's computers, through its
    // relay (storage_extension/http.rs). Reads and scans are open; a removal, a real cleanup or a
    // scanner install from here needs the owner's signed approval (`storageFromAnotherComputer`).
    ghostex_gx_protocol::storage_component::STORAGE_STATE_ENDPOINT,
    ghostex_gx_protocol::storage_component::STORAGE_SCAN_ENDPOINT,
    ghostex_gx_protocol::storage_component::STORAGE_GHOSTEX_SPACE_ENDPOINT,
    ghostex_gx_protocol::storage_component::STORAGE_REMOVE_ENDPOINT,
    ghostex_gx_protocol::storage_component::STORAGE_CLEAN_UP_ENDPOINT,
];

pub(crate) fn is_peer_allowed(path: &str) -> bool {
    PEER_ALLOWED_ENDPOINTS.contains(&path)
}

// CDXC:Coordinators 2026-12-21 WHY: The v1 Suggestion reply and v2 Work cards
// share coordinatorBoard with commands and board administration. Keep it off the
// agent list. Only a verified user click may travel with the relay's own mark.
pub(crate) const BOARD_ENDPOINT: &str = "/api/coordinatorBoard";
pub(super) const BOARD_USER_HEADER: &str = "x-ghostex-relayed-board-user";

pub(crate) fn marked_board_request(path: &str, headers: &axum::http::HeaderMap) -> bool {
    path == BOARD_ENDPOINT
        && headers
            .get(BOARD_USER_HEADER)
            .is_some_and(|v| v.as_bytes() == b"1")
}

pub(crate) fn board_action(body: &serde_json::Value) -> bool {
    matches!(
        body.pointer("/params/op")
            .and_then(serde_json::Value::as_str),
        Some(
            "reply"
                | "do"
                | "answer"
                | "cancel"
                | "seen"
                | "restore"
                | "done"
                | "drop"
                | "snooze"
                | "unsnooze"
                | "move"
                | "tag"
                | "beingBuiltDrop"
                // The Inbox's Review section (session_needs_you/review.rs).
                | "approve"
                | "undoApprove"
                | "opened"
                | "nothingToCheck"
                | "check"
        )
    )
}

#[cfg(test)]
mod scope_tests {
    use super::*;
    use crate::protocol::{endpoint_for, ApiPermission, Transport};

    #[test]
    fn every_endpoint_another_computer_may_use_is_a_remote_allowed_http_endpoint() {
        for path in PEER_ALLOWED_ENDPOINTS {
            let endpoint = endpoint_for(path).unwrap_or_else(|| panic!("{path} is no endpoint"));
            assert_eq!(endpoint.transport, Transport::Http, "{path}");
            assert_eq!(endpoint.permission, ApiPermission::RemoteAllowed, "{path}");
            assert!(endpoint.requires_auth, "{path}");
        }
    }
}
