//! The Ghostex note: the few sentences every agent session Ghostex starts is told about Ghostex,
//! and the browser preference it and `ghostex agent-guide` state.

use std::path::Path;

use serde_json::Value;

use crate::paths::GxserverPaths;

/// CDXC:AgentGuide 2026-11-02 DECISION:
/// User (Q1065): inject it the way Marked handovers is injected, "but want it to be very short and point to `ghostex agent-guide`", mention "inline HTML and inline questions and inline charts & graphs in Ghostex", and that Ghostex skills (ghostex-visuals, the embedded browser one…) can be installed for the user when they need them. Agents use it only when asked, so the note says not to bring it up otherwise; everything else lives in `ghostex agent-guide` (ghostex_cli/agent_guide.rs). Issues #262 (an agent supervised helpers by polling instead of finding coordinators) and #263 (an agent opened an outside browser) are why other agents and the browser are named.
///
/// CDXC:AgentGuide 2026-11-06 DECISION:
/// User: "i hate saying 'inline html' and 'inline q' and inline graphs. can we have different name for those?", then "Let's say ghostex page / gx page, ghostex form / gx form, ghostex visuals / gx visuals", everywhere. The note names the three by those words, so "give me a gx page" or "ask me in a gx form" reaches `ghostex agent-guide`. Supersedes the 2026-11-02 "inline HTML and inline questions and inline charts & graphs" wording.
/// CDXC:AgentGuide 2026-11-19 DECISION:
/// User picked "Live page" (Q4207, Q4208) for what the 2026-11-06 decision named Ghostex page / gx page, superseding that part of it. The note says Live pages and keeps the old words beside it, so "give me a gx page" or "inline HTML" still reaches `ghostex agent-guide`.
/// CDXC:AgentSkills 2026-11-20 DECISION:
/// User (Q4262 "B"): Ghostex's own skills are retired for CLI help, superseding the "Ghostex skills … can be installed for the user" part of Q1065 above: the note no longer offers skills to install, and `ghostex agent-guide` names the guide to read for each job.
/// SEE-ALSO: server/src/agents/marked_handovers.rs (the launch channel it shares), skills/ghostex/SKILL.md (the one Ghostex skill, which sends agents without a launch flag to the same guide), server/src/ghostex_cli/agent_guide.rs.
pub const GHOSTEX_NOTE: &str = "You are running inside Ghostex. Ghostex can show Live pages (HTML; also called gx page or inline HTML), Ghostex forms (gx form: questions) and Ghostex visuals (gx visuals: charts, graphs) in this chat, open pages you build in its own browser, run other agents and coordinators, and explain or change its own settings. When the user asks for one of these, or about Ghostex, run `ghostex agent-guide` first; otherwise don't bring it up.";

/// The paragraph after the Ghostex note that has agents keep a to-do for each step only the user
/// can do (server/src/session_needs_you/).
///
/// CDXC:AgentGuide 2026-11-16 DECISION:
/// User (Q60 "always"): agents add a Needs you to-do without being asked whenever a step only the
/// user can do blocks their work, matching "always, in this kind of case, put a needs you work
/// item for me so I can do it". One short paragraph in the note every session's prompt carries,
/// and the same in `ghostex agent-guide`; it is not behind a setting.
pub const NEEDS_YOU_NOTE: &str = "Never ask the user to run or paste a Ghostex command you can run yourself (setup, sign-in, connect, `ghostex settings open`): run it yourself and ask only for the step that needs their hands (Touch ID or fingerprint, approving a prompt, signing in in the browser, scanning a QR, a check by eye); never approve permission, Keychain, pairing or sign-in prompts or type passwords/2FA. When a step can only be done by the user, add it with `ghostex needs-you add \"<what to do>\" [--command \"…\"]` and also list it under Needs you in your reply. Keep pictures, explained choices and extra text together with the question on one Live page. Never send a separate question card linking to it. For a short decision, pass each choice as `--answer \"<label>\"` and the one you recommend as `--recommended \"<label>\"`, so they get buttons (keep labels short; `--answer-detail \"<label>=<short description>\"` explains one behind an \"i\" on its button); never type the choices into --detail (``` blocks there are only for text the user pastes or posts somewhere else). They read the card without this chat: start the title with its subject and ask one plain question that stands alone, don't repeat it in --detail, and leave out ticket numbers and words only you know. Their answer arrives as \"Q<n>: Done\" (or the answer they picked). If you see it done yourself, run `ghostex needs-you done Q<n>`.";

/// Where an ordinary session's reports go: the chat, unless the user asks for a page.
///
/// CDXC:AgentGuide 2026-12-22 DECISION:
/// User (Q2283, GitHub #2080): "Chat for everyone unless they ask for a page", no setting, and "please if the user says "live page" we still share using live pages for that request ok?". Short status cards (`needs-you status`) also "Only when asked" (Q2301). Questions and steps only the user can do still go to the Inbox unasked (`NEEDS_YOU_NOTE`). Supersedes, for ordinary sessions, the 2026-11-26 decision ("people DONT read messages. Any report like this MUST go in an inline page and go to pings / needs you for people to read it. Please put this for every user and for your own."), which still holds for coordinators ([`COORDINATOR_REPORTS_NOTE`]).
/// CDXC:AgentGuide 2026-12-22 WHY:
/// A session promoted to coordinator while it runs keeps this text until it restarts, so it says a coordinator's guide decides.
/// CDXC:SessionChat 2026-12-12 DECISION:
/// User (Live pages Q1412 "A + C"): the start note carries one line, "videos in Live pages are WebM, not MP4", so an agent records or converts to WebM before `ghostex show` has to convert it; it sits with the note's sentences on Live pages.
/// SEE-ALSO: server/src/ghostex_cli/agent_guide.rs (the same rule in `ghostex agent-guide`).
pub const CHAT_REPORTS_NOTE: &str = "Answer in this chat, reports and findings included, however long they are. Start with the outcome and keep it easy to scan. For reports, make a Live page only when the user, their instructions or a Boost asks for one. A request that says Live page, gx page or inline HTML always gets one, for that request only: publish it with `ghostex show` (`ghostex agent-guide` says how). Send a short status card (`ghostex needs-you status`) only when asked, too. If you become a coordinator, its guide decides where reports go instead. Prefer WebM (VP9, Opus sound) for Live pages. Use a separate video file or a direct HTTPS link.";

/// Where a coordinator's reports go: a Live page or a status in the Inbox, as its playbook says
/// (coordinators/playbook.md, playbook_v1.md "When a report arrives"). A page that asks nothing
/// waits under Statuses until read (CDXC:Coordinators 2026-12-06 in
/// packages/gx-chat-core/src/extras/inbox_statuses.rs).
pub const COORDINATOR_REPORTS_NOTE: &str = "Put a long report (results, findings, research, test outcomes, a comparison) in a Live page published with `ghostex show` (`ghostex agent-guide` says how), never in your reply: the user does not read long messages, and a page that asks nothing waits under Review in their Inbox until they approve it (give it a question when something is theirs to decide, such as \"Merge it?\" with the choice \"Merge it\", and it waits among their asks, marked Merge?). Prefer WebM (VP9, Opus sound) for Live pages. Use a separate video file or a direct HTTPS link. A short status without pictures needs no page: send it with `ghostex needs-you status \"<outcome>\" --detail \"<markdown>\"`, which waits under Finished like a to-do with a Seen button (add `--review \"<what to check>\"` when they should look at something). Your reply just says it is there.";

/// Where a coordinator's thread reports: its brief (coordinators/brief.rs `thread_brief`) says.
/// Only a thread whose agent takes the note from its SessionStart hook reads this (activity.rs);
/// the others' saved command carries the Marked handovers note alone.
pub const THREAD_REPORTS_NOTE: &str = "Your brief says where your reports go and when to make a Live page. Prefer WebM (VP9, Opus sound) for Live pages. Use a separate video file or a direct HTTPS link.";

/// Who a launch note is for, which decides where it sends reports and whether it carries the lines
/// installed extensions add (ordinary sessions only, Q3430).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoteRole {
    Chat,
    Coordinator,
    Thread,
}

impl NoteRole {
    /// The role of a launch that is a `coordinator`'s or an ordinary session's.
    pub(crate) fn of_launch(coordinator: bool) -> Self {
        if coordinator {
            Self::Coordinator
        } else {
            Self::Chat
        }
    }

    fn reports_note(self) -> &'static str {
        match self {
            Self::Chat => CHAT_REPORTS_NOTE,
            Self::Coordinator => COORDINATOR_REPORTS_NOTE,
            Self::Thread => THREAD_REPORTS_NOTE,
        }
    }
}

/// The paragraph after the Needs you one that has agents ask for a secret through Ghostex.
///
/// CDXC:AgentSkills 2026-11-17 DECISION:
/// User (Q1 "C"): `ghostex-secrets` no longer loads on its own (`disable-model-invocation: true`,
/// `allow_implicit_invocation: false`), so no session outside Ghostex reaches for it. A session
/// Ghostex starts learns the verb here instead; threads, which take no note, from their brief
/// (coordinators/brief.rs `thread_brief`).
pub const SECRETS_NOTE: &str = "When a task needs a secret only the user has (a password, a sudo password, an API key or token), run `ghostex secret request --label <what> --reason <why>`: the user types it on a private card and you get a private file holding it. Never ask for it in chat.";
pub const PRIVATE_LINK_NOTE: &str = "A lock link to secret-requests is a private file. Read it only inside the command that needs it. Never print, copy, log or repeat its contents or put the value in arguments.";

/// The paragraph after the Secrets one that has agents start lasting processes where the user sees
/// them.
///
/// CDXC:AgentGuide 2026-11-29 DECISION:
/// Coordinator follow-up to a background command that stayed listed for hours after it ended (a Grok Bot app relaunch): "lasting processes (dev servers, watchers, app relaunches, anything meant to keep running after the turn) go in a Quick terminal with `ghostex terminal -- <cmd>` so the user can see and stop them; short commands stay in the agent's own background tool". One line in the note every session's prompt carries.
///
/// CDXC:AgentGuide 2026-12-30 DECISION:
/// User (Q3675): only agents on Skip permissions may start a command in a terminal; for the others "they can run in background like they do now but pls we need to adjust instructions so tehyre right". So this line goes only to a chat that may ([`super::own_terminal`]), and [`BACKGROUND_PROCESSES_NOTE`] to the rest. A running chat keeps the note it started with, so this one also says what to do when its level was lowered since.
pub const LASTING_PROCESSES_NOTE: &str = "Start anything meant to keep running after your turn (a dev server, a watcher, an app you relaunch) in a Quick terminal with `ghostex terminal --title <name> -- <command>`, so the user can see and stop it; keep short commands in your own background tool. If Ghostex refuses the terminal, use your own background tool for it too.";

/// The sentence after it that has an ordinary chat leave a long command with Ghostex
/// (kept_commands/). A coordinator's worker isn't told: it stays loaded while it waits
/// (coordinators/live.rs `thread_owes_work`), so its brief names the plain `ghostex wait`.
pub const WAKE_ME_NOTE: &str = "When a command takes minutes and you only wait for its end (a build, tests, a pipeline), run `ghostex wait --for 2h --wake-me \"<reason>\" -- <command>` and end your turn: a message brings you its result.";

/// [`LASTING_PROCESSES_NOTE`] for a chat that may not start a command in a terminal.
pub const BACKGROUND_PROCESSES_NOTE: &str = "Start anything meant to keep running after your turn (a dev server, a watcher, an app you relaunch) with your own background tool, and tell the user in your reply that it keeps running. Don't try a Ghostex terminal for it: in this chat Ghostex refuses a terminal that starts with a command.";

/// The paragraph after the Secrets one that has agents link what they mention and keep the images
/// they show in Ghostex's image folder, named by its real path.
///
/// CDXC:AgentGuide 2026-11-21 DECISION:
/// User (Q4347, Q4348 "launch note"): these two rules move out of the user's own global instructions into the note every session gets, so every agent in Ghostex follows them. Ghostex writes the image folder's real path (`<data dir>/i`, which follows `GHOSTEX_HOME` and `XDG_DATA_HOME`), the folder storage_cleanup/images.rs keeps for 60 days.
fn links_note(images_dir: &Path) -> String {
    format!(
        "In your replies, link what you made or mention so the user can click it: a file by its absolute path ([label](</abs/path>)), a PR, issue, commit or run as a Markdown link with the full URL, never a bare #123, short SHA or plain path. Before you show an image you made, copy it to {}/ with a descriptive name and link that copy, never one in /tmp or a cache. Ghostex keeps a copy of finished files you link (reports, tables, pictures, films) in the user's Agents folder, so leave them where they are.",
        images_dir.display()
    )
}

const NOTE_SETTING_KEY: &str = "agentGhostexNote";
pub(crate) const PREVIEW_BROWSER_SETTING_KEY: &str = "agentPreviewBrowser";

/// Where the user wants agents to open a page they built (`agentPreviewBrowser`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewBrowser {
    Ask,
    Ghostex,
    System,
}

impl PreviewBrowser {
    pub(crate) fn from_setting(value: Option<&str>) -> Self {
        match value {
            Some("internal-browser") => Self::Ghostex,
            Some("system-default-browser") => Self::System,
            _ => Self::Ask,
        }
    }

    /// The sentence the note adds once the user has picked; nothing while agents still ask.
    pub(crate) fn note_sentence(self) -> Option<&'static str> {
        match self {
            Self::Ask => None,
            Self::Ghostex => Some("The user wants pages you build opened in the Ghostex browser."),
            Self::System => Some("The user wants pages you build opened in their default browser."),
        }
    }
}

/// Whether Tell agents about Ghostex is on (on unless the user turned it off), read fresh from the
/// shared settings file so a change reaches the next launch or resume without a gxserver restart.
pub(crate) fn ghostex_note_enabled(paths: &GxserverPaths) -> bool {
    // Unit tests assert exact commands, which must not depend on the user's settings.
    if cfg!(test) {
        return false;
    }
    crate::shared_settings_file::read_shared_settings(paths)
        .and_then(|settings| settings.get(NOTE_SETTING_KEY).and_then(Value::as_bool))
        .unwrap_or(true)
}

/// Whether "Check delete commands with the supervisor" is on, read fresh like
/// [`ghostex_note_enabled`]: a terminal's command never passes that check, so no chat gets one.
fn delete_check_on(paths: &GxserverPaths) -> bool {
    crate::shared_settings_file::read_shared_settings(paths)
        .as_ref()
        .and_then(Value::as_object)
        .is_some_and(ghostex_settings_catalog::permission_level::delete_check_on)
}

/// The user's Agents open pages in choice, read fresh like [`ghostex_note_enabled`].
pub fn agent_preview_browser(paths: &GxserverPaths) -> PreviewBrowser {
    if cfg!(test) {
        return PreviewBrowser::Ask;
    }
    let settings = crate::shared_settings_file::read_shared_settings(paths);
    PreviewBrowser::from_setting(
        settings
            .as_ref()
            .and_then(|settings| settings.get(PREVIEW_BROWSER_SETTING_KEY))
            .and_then(Value::as_str),
    )
}

/// The note with the browser sentence the user's choice adds, then the Needs you paragraph (which
/// ends with where `role` puts its reports), Secrets, lasting processes and links.
pub(crate) fn ghostex_note_text(
    browser: PreviewBrowser,
    images_dir: &Path,
    role: NoteRole,
    own_terminals: bool,
) -> String {
    let lasting = match (own_terminals, role) {
        // Windows can't keep a command yet.
        (true, NoteRole::Chat) if cfg!(unix) => format!("{LASTING_PROCESSES_NOTE} {WAKE_ME_NOTE}"),
        (true, _) => LASTING_PROCESSES_NOTE.to_string(),
        (false, _) => BACKGROUND_PROCESSES_NOTE.to_string(),
    };
    let links = links_note(images_dir);
    let reports = role.reports_note();
    match browser.note_sentence() {
        Some(sentence) => {
            format!("{GHOSTEX_NOTE} {sentence}\n\n{NEEDS_YOU_NOTE} {reports}\n\n{SECRETS_NOTE} {PRIVATE_LINK_NOTE}\n\n{lasting}\n\n{links}")
        }
        None => format!("{GHOSTEX_NOTE}\n\n{NEEDS_YOU_NOTE} {reports}\n\n{SECRETS_NOTE} {PRIVATE_LINK_NOTE}\n\n{lasting}\n\n{links}"),
    }
}

/// What a session's launch adds to its agent's prompt: the Ghostex note while it is on, then the
/// Marked handovers note while that is Every session, as one text, since Claude keeps only its last
/// `--append-system-prompt-file` and Codex reads one `developer_instructions`.
pub(crate) fn launch_note_text(
    ghostex_note: Option<&str>,
    marked_handovers: bool,
) -> Option<String> {
    let parts = [
        ghostex_note,
        marked_handovers.then_some(super::MARKED_HANDOVERS_NOTE),
    ];
    let text = parts.into_iter().flatten().collect::<Vec<_>>().join("\n\n");
    (!text.is_empty()).then_some(text)
}

/// [`launch_note_text`] for the current settings, followed, for an ordinary session, by the line of each
/// installed extension that may add one (extensions/agent_notes.rs) and, while Grok Bot is
/// connected, by the line that tells agents about `ghostex grokbot notify` (grokbot/mod.rs),
/// which coordinators get too.
pub(crate) fn current_launch_note_text(
    paths: &GxserverPaths,
    role: NoteRole,
    skips_permissions: bool,
) -> Option<String> {
    current_launch_note_text_for_workspace(paths, role, skips_permissions, None)
}

/// [`current_launch_note_text`] with optional per-workspace instructions appended.
pub(crate) fn current_launch_note_text_for_workspace(
    paths: &GxserverPaths,
    role: NoteRole,
    skips_permissions: bool,
    workspace_instructions: Option<&str>,
) -> Option<String> {
    note_text_with_workspace(
        paths,
        super::marked_handovers_enabled(paths),
        role,
        skips_permissions,
        workspace_instructions,
    )
}

/// [`current_launch_note_text`] with the Marked handovers note decided by the caller: the text a
/// SessionStart hook hands an agent whose launch cannot carry it (activity.rs
/// `session_start_note_context`), where a thread always marks its handovers and a coordinator
/// follows its own setting.
#[allow(dead_code)]
pub(crate) fn note_text_with(
    paths: &GxserverPaths,
    marked_handovers: bool,
    role: NoteRole,
    skips_permissions: bool,
) -> Option<String> {
    note_text_with_workspace(paths, marked_handovers, role, skips_permissions, None)
}

/// [`note_text_with`] with optional per-workspace instructions appended at the end so every
/// session in that workspace (launch-flag agents and SessionStart-hook agents alike) receives them
/// even when Ghostex note and Marked handovers are off. `skips_permissions`: the session runs on
/// Skip permissions (own_terminal.rs), which decides how it is told to run a dev server.
pub(crate) fn note_text_with_workspace(
    paths: &GxserverPaths,
    marked_handovers: bool,
    role: NoteRole,
    skips_permissions: bool,
    workspace_instructions: Option<&str>,
) -> Option<String> {
    let note = ghostex_note_enabled(paths).then(|| {
        ghostex_note_text(
            agent_preview_browser(paths),
            &paths.app_data_dir.join("i"),
            role,
            skips_permissions && !delete_check_on(paths),
        )
    });
    let text = launch_note_text(note.as_deref(), marked_handovers);
    let mut notes = if cfg!(test) {
        Vec::new()
    } else {
        let mut notes = if role == NoteRole::Chat {
            crate::extensions::agent_notes::installed_agent_notes(paths)
        } else {
            Vec::new()
        };
        notes.extend(crate::grokbot::agent_note(paths));
        notes.extend(crate::ghostex_apps::agent_note(paths));
        notes
    };
    if let Some(workspace_note) = workspace_instructions
        .map(str::trim)
        .filter(|note| !note.is_empty())
    {
        notes.push(workspace_note.to_string());
    }
    with_extension_notes(text, &notes)
}

/// `text` with each extension's line after it, as one text.
fn with_extension_notes(text: Option<String>, notes: &[String]) -> Option<String> {
    let parts = text
        .into_iter()
        .chain(notes.iter().cloned())
        .collect::<Vec<_>>();
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const IMAGES: &str = "/data/ghostex/i";

    #[test]
    fn note_and_marked_handovers_join_into_one_text() {
        let note = ghostex_note_text(PreviewBrowser::Ask, Path::new(IMAGES), NoteRole::Chat, true);
        assert_eq!(launch_note_text(None, false), None);
        assert_eq!(
            launch_note_text(Some(&note), false).as_deref(),
            Some(note.as_str())
        );
        assert_eq!(
            launch_note_text(None, true).as_deref(),
            Some(super::super::MARKED_HANDOVERS_NOTE)
        );
        let both = launch_note_text(Some(&note), true).unwrap();
        assert!(both.starts_with(GHOSTEX_NOTE));
        assert!(both.ends_with(super::super::MARKED_HANDOVERS_NOTE));
    }

    #[test]
    fn a_picked_browser_is_stated_and_ask_adds_nothing() {
        assert_eq!(PreviewBrowser::from_setting(None), PreviewBrowser::Ask);
        assert_eq!(
            PreviewBrowser::from_setting(Some("ask")),
            PreviewBrowser::Ask
        );
        assert_eq!(
            ghostex_note_text(PreviewBrowser::Ask, Path::new(IMAGES), NoteRole::Chat, true),
            format!(
                "{GHOSTEX_NOTE}\n\n{NEEDS_YOU_NOTE} {CHAT_REPORTS_NOTE}\n\n{SECRETS_NOTE} {PRIVATE_LINK_NOTE}\n\n{LASTING_PROCESSES_NOTE}{}\n\n{}",
                if cfg!(unix) { format!(" {WAKE_ME_NOTE}") } else { String::new() },
                links_note(Path::new(IMAGES))
            )
        );
        assert!(ghostex_note_text(
            PreviewBrowser::from_setting(Some("internal-browser")),
            Path::new(IMAGES),
            NoteRole::Chat,
            true
        )
        .contains("opened in the Ghostex browser.\n\n"));
        assert!(ghostex_note_text(
            PreviewBrowser::from_setting(Some("system-default-browser")),
            Path::new(IMAGES),
            NoteRole::Chat,
            true
        )
        .contains("opened in their default browser.\n\n"));
    }

    #[test]
    fn the_note_stays_short() {
        // About 105 tokens (characters / 4); the guide carries everything else.
        assert!(GHOSTEX_NOTE.len() < 480, "{}", GHOSTEX_NOTE.len());
    }
}
