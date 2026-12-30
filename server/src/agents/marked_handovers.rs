//! Marked handovers: the style note that asks agents to mark the sections of their final message.

use std::path::Path;

use ghostex_settings_catalog::MarkedHandovers;

use super::*;
use crate::paths::{get_gxserver_paths, GxserverPaths};

/// CDXC:MarkedHandovers 2026-10-17 DECISION:
/// User: "please allow launching an orchestrator without the reply style so the orchestrator answers normally. but put "Not recommended" and make it an advanced setting". Supersedes the 2026-10-11 "force the marked handovers for coordinators/orchestrator threads and their children": threads always get this note, orchestrators get it unless Orchestrators answer without markers (`orchestratorPlainReplies`, off by default) is on, and every other agent session Ghostex starts gets it only while the Marked handovers setting is on (off by default). The agent otherwise writes as it does today. The note goes into every such session's prompt, so it stays short and plain.
/// CDXC:MarkedHandovers 2026-10-11 WHY:
/// Wording tested in throwaway Claude sessions (Haiku and Sonnet, in this repo and in a plain folder): a plain list of markers was followed in a plain folder but ignored under this repo's long AGENTS.md (the models said they "missed" it). What made it stick: saying it applies on top of CLAUDE.md and AGENTS.md and overrides the no-emoji default, keeping the agent's own headings with the marker in front, naming the sections that always get ❓ and 🧪, and a check before sending. In this repo models still miss a section now and then.
/// CDXC:MarkedHandovers 2026-10-11 DECISION:
/// User: "let's call it 'Kicked off'": 🛫 Kicked off marks work started in this turn (threads an orchestrator just started), kept apart from 🔄 In progress, which is everything still running.
/// CDXC:MarkedHandovers 2026-10-11 DECISION:
/// User: "please never ever do this where the line is right next to the title, always should be bullet below it". A marker's title stands alone on its line and the section's content goes in bullets below it; the note's example shows that shape.
/// CDXC:MarkedHandovers 2026-10-14 DECISION:
/// User: "change our skill/instructions/memory so that we capitalize bullets". Every bullet and sub-bullet starts with a capital letter, even when it continues a lead-in sentence, so no lowercase starts and no list-ending semicolons or "and" chains; the note, the orchestrator playbook (coordinators/role.md) and the thread brief (coordinators/brief.rs) all say it.
/// CDXC:MarkedHandovers 2026-10-24 DECISION:
/// User: "this shouldn't have been \"waiting for you\" it should've been under Needs you ... I didn't know u needed me here". Anything that waits on the user (a check only they can do, a sign-in, a thread kept open until they try something) goes under ❓ Needs you with what to do, never under 🔄 In progress or 🧪 Untested; In progress is only work that carries on without them. The orchestrator playbook (server/src/coordinators/playbook.md) says the same.
/// CDXC:MarkedHandovers 2026-11-05 DECISION:
/// User (Q1232, Q1233): four more sections, 💡 Suggestions, ⏸️ Parked (so In progress lists only running work), 📦 Held for release and 📣 Comms (the user renamed "Posted" to "Comms"); "we should only send the ones that the user needs to see": a section appears only when it has something; and "move Suggestions, Needs you, Blocked and other ones like that that I must pay attention to at the bottom of the messages u send so i don't miss them". Status sections (✅ 🚀 📣 🛫 🔄 📦 🧪) come first and actionable ones (⚠️ 🛑 💡 ❓) last, with ❓ Needs you the very last. ⚠️ Read this sits with the actionable ones because it is something the user must take in before acting, not a report of what happened.
/// CDXC:MarkedHandovers 2026-11-05 DECISION:
/// User: "I REALLY don't care if u keep a thread open please don't share this." The ⏸️ Parked section is gone: whether a thread is kept open is the agent's bookkeeping, not news, so a handover never lists idle or kept-open threads. Older messages that used it still draw it.
/// CDXC:MarkedHandovers 2026-11-13 DECISION:
/// User (Q2963 "A"): Marked handovers is Off, Coordinators only (the default) or Every session, and Coordinators answer without markers is gone (Off is that now). Threads always get this note; coordinators get it unless the setting is Off; every other session gets it only under Every session. Supersedes the 2026-10-17 decision above and the 2026-11-11 one in coordinators/role.rs.
/// CDXC:GBots 2026-12-11 DECISION:
/// User: "we need to make gbots talk to you not using the format we have for handover that we use for coordinators but i want the text to be concise please". GBot chats never take this note (not from Every session, the SessionStart hook or a remote computer's chat) and the drift check doesn't ask them for marked sections; their playbook's "How you reply" asks for short plain text. Coordinators keep the marked format from their guide, so coordinator launches no longer take this note under Every session either.
/// SEE-ALSO: packages/settings-catalog/src/data/defaults.rs (`markedHandovers`), packages/settings-catalog/src/lib.rs (`MarkedHandovers`, `migrate_marked_handovers`), server/src/coordinators/role.rs (the orchestrator's role carries the note), server/src/coordinators/brief.rs (`thread_brief`), server/src/agents/activity.rs (ZCode's SessionStart context).
pub const MARKED_HANDOVERS_NOTE: &str = "Marked handovers: a format rule the user turned on in Ghostex. It applies in every project, on top of any CLAUDE.md or AGENTS.md, and allows these emoji even where you would otherwise avoid them.
In the final message of each turn (the one that hands back to the user), put the matching marker first, before any bold, in front of every section, heading or bold label that is one of these.
Status sections, at the top, in this order:
✅ Done: work you finished or pushed
🚀 Shipped: released or published to users
📣 Comms: replies and comments you sent outside (GitHub, Discord and the like)
🛫 Kicked off: work started this turn that carries on after it (threads or jobs you just started)
🔄 In progress: work running right now that needs nothing from the user (anything waiting on them goes under ❓ instead)
📦 Held for release: help text, patches or replies ready but waiting for a release
🧪 Untested: anything you did not run, test or verify for real, changed or not
Actionable sections, at the bottom, in this order, so they are the last thing the user reads:
⚠️ Read this: risks, caveats, anything important or changed
🛑 Blocked: stuck until something happens
💡 Suggestions: improvements you noticed, one short line each on why
❓ Needs you: a question, a decision, anything waiting on the user (a check or test only they can do, a sign-in, an approval, something kept open until they try it), saying exactly what to do; always last
Use a section only when it has something in it; never write an empty one.
Keep your own headings and wording and only add the marker in front (\"✅ **Done:**\", \"⚠️ **Caveats**\", \"❓ **Open questions**\"). The marker and title always stand alone on their line, and everything under them goes in bullets below, never on the title's line:
✅ **Done:**
- Fixed the login check.
Start every bullet and sub-bullet with a capital letter, even when it continues a lead-in sentence, so each bullet reads as its own sentence or phrase.
A section that asks the user anything always gets ❓, and one about what you did not run, test or verify always gets 🧪. Sections that only explain get no marker.
Before you send that final message, check that every matching section starts with its marker on a line of its own and that the actionable ones come last. Leave the markers out of your other messages.";

const SETTING_KEY: &str = "markedHandovers";

/// The Marked handovers setting (Off, Coordinators only or Every session), read fresh from the
/// shared settings file so a change reaches the next launch, resume or coordinator message without a
/// gxserver restart. An older file's switch reads as the settings catalog migrates it
/// (`MarkedHandovers::from_setting`; CDXC:MarkedHandovers 2026-11-13 in its defaults.rs).
pub(crate) fn marked_handovers_setting(paths: &GxserverPaths) -> MarkedHandovers {
    // Unit tests assert exact commands and guides, which must not depend on the user's settings;
    // Off is what they were written against (no note for sessions, prose for coordinators).
    if cfg!(test) {
        return MarkedHandovers::Off;
    }
    let settings = crate::shared_settings_file::read_shared_settings(paths);
    MarkedHandovers::from_setting(
        settings
            .as_ref()
            .and_then(|settings| settings.get(SETTING_KEY)),
    )
}

/// Whether every agent session Ghostex starts gets the note: Marked handovers is Every session.
pub(crate) fn marked_handovers_enabled(paths: &GxserverPaths) -> bool {
    marked_handovers_setting(paths).every_session()
}

/// Whether a coordinator writes its replies as marked sections: Marked handovers is Coordinators
/// only (the default) or Every session.
///
/// CDXC:MarkedHandovers 2026-11-13 DECISION: User (Q2963 "A"): coordinators mark their replies by
/// default again, as they did before 11.4.0 made them follow the old switch (off by default), which
/// took them away from someone who never changed a setting. Off is the only value that keeps
/// coordinators on prose, and it replaces Coordinators answer without markers
/// (`orchestratorPlainReplies`). Supersedes CDXC:Coordinators 2026-11-11 in coordinators/role.rs,
/// where coordinators followed the switch, and the 2026-10-17 decision above. Threads still mark their reports whatever
/// the setting says.
pub(crate) fn coordinator_marks_replies(paths: &GxserverPaths) -> bool {
    marked_handovers_setting(paths).coordinators()
}

/// CDXC:MarkedHandovers 2026-10-11 WHY:
/// For a session the setting covers, the note is added when the launch or resume command is resolved instead of being saved in the session's base command: the command is resolved again on every start, resume, fork and account switch, so turning the setting on or off reaches each session the next time it starts or resumes, while a running agent keeps the instructions it started with. Orchestrators made before 2026-10-17 carry it in their role (role.rs) unless Marked handovers is Off; newer ones read it from `ghostex orchestrator guide`, which their `ghostex-coordinator` skill sends them to (role.rs `coordinator_guide`), and threads have it saved in their base command at creation (`with_thread_marked_handovers`), so both keep it whatever the setting says. Claude keeps only the last `--append-system-prompt-file` (tested 2026-10-11 on Claude Code 2.1.296) and Codex reads one `developer_instructions`, so a command that already names its own is left alone rather than lose it, except a Codex orchestrator's guide pointer, which the note joins. ZCode has no such flag and gets the note as SessionStart hook context (activity.rs); Empryo ignores hook context and other agents have no channel Ghostex can use, so they do not get the note outside an Empryo orchestrator's profile.
/// CDXC:AgentGuide 2026-11-02 WHY:
/// The Ghostex note (agents/ghostex_note.rs) rides the same flag, joined with this note into one file or value, so neither replaces the other. Pi (`--append-system-prompt`, which takes a file), Droid (`--append-system-prompt-file`), Grok Build (`--rules`) and OMP (`--append-system-prompt`) get the joined text through their own flags, Copilot through `COPILOT_CUSTOM_INSTRUCTIONS_DIRS` (`with_copilot_note`); ZCode, Antigravity, Kiro, CodeBuddy and Qoder get it from their SessionStart hook (activity.rs `SESSION_START_NOTE_AGENTS`); the `ghostex` skill does not stand in for it, since it never loads on its own.
/// SEE-ALSO: server/src/agents/launch_plan.rs (`resolve_agent_launch_command` calls this), server/src/coordinators/role.rs (`coordinator_role_file` and `GUIDE_POINTER_COORDINATOR_INSTRUCTIONS`, the older orchestrators' role flags this combines with), server/src/agents/ghostex_note.rs.
///
/// CDXC:Extensions 2026-11-16 WHY:
/// A coordinator made since 2026-10-17 takes its role from the skill and has no system prompt flag of its own, so it took this note like any session; the lines extensions add (`agentNote`, extensions/agent_notes.rs) are for ordinary sessions only (Q3430), so a `coordinator` launch gets the note without them, from a file of its own so the two never overwrite each other between launches.
/// Identifies a session's workspace when attaching per-workspace agent instructions.
#[derive(Clone, Debug)]
pub(crate) struct WorkspaceNoteContext {
    pub(crate) workspace_id: String,
    pub(crate) workspace_name: String,
}

#[allow(dead_code)]
pub(crate) fn with_launch_notes(
    agent_id: &str,
    icon: Option<&str>,
    command: &str,
    coordinator: bool,
) -> String {
    with_launch_notes_for_workspace(agent_id, icon, command, coordinator, None)
}

pub(crate) fn with_launch_notes_for_workspace(
    agent_id: &str,
    icon: Option<&str>,
    command: &str,
    coordinator: bool,
    workspace: Option<&WorkspaceNoteContext>,
) -> String {
    if command.trim().is_empty() {
        return command.to_string();
    }
    let family = default_agent_session_title_name(agent_id)
        .map(|_| agent_id.to_string())
        .or_else(|| icon.and_then(default_agent_icon_to_id).map(str::to_string))
        .or_else(|| infer_agent_id_from_command_executable(command));
    let Some(family) = family else {
        return command.to_string();
    };
    let paths = get_gxserver_paths(None);
    if family == "claude" {
        let role_file = crate::coordinators::coordinator_role_file(&paths);
        if command.contains(role_file.to_string_lossy().as_ref()) {
            // A Claude orchestrator reads its role file at every start and resume, so it is
            // rewritten here to follow the Marked handovers setting; its note is the role's.
            let _ = crate::coordinators::ensure_coordinator_role_file(&paths);
            return command.to_string();
        }
    }
    if family == "codex" {
        let pointer_arg = crate::coordinators::codex_developer_instructions_arg(
            crate::coordinators::GUIDE_POINTER_COORDINATOR_INSTRUCTIONS,
        );
        // An older Codex coordinator keeps only its guide pointer: the guide it points to ends
        // with the reply format (coordinators/role.rs `coordinator_guide_for`).
        if command.contains(&pointer_arg) {
            return command.to_string();
        }
    }
    // Never place workspace instruction text on a shell command line. Only file-based launch-flag
    // agents carry workspace instructions here (Claude, Droid, Pi, OMP, Copilot CLI). Codex gets
    // workspace instructions via its SessionStart hook (agents/activity.rs), and Grok Build's
    // `--rules` accepts inline text only so it skips workspace instructions.
    let supports_workspace_file = matches!(
        family.as_str(),
        "claude" | "droid" | "pi" | "omp" | "copilot"
    );
    let workspace_instructions = if cfg!(test) || !supports_workspace_file {
        None
    } else {
        workspace.and_then(|ws| {
            crate::workspaces::read_workspace_instructions_note(
                &paths,
                &ws.workspace_id,
                &ws.workspace_name,
            )
        })
    };
    // A coordinator thread's saved command already carries Ghostex's marked-handovers flag; when its
    // workspace also has instructions, combine both into a per-workspace thread note file so
    // threads follow workspace rules without clobbering user-supplied flags.
    if let (Some(ws), Some(ws_note)) = (workspace, workspace_instructions.as_deref()) {
        let safe_id = crate::workspaces::safe_workspace_file_stem(&ws.workspace_id);
        let thread_note_file = paths.root_dir.join("marked-handovers").join("note.md");
        let thread_note_quoted = quote_shell_arg(&thread_note_file.to_string_lossy());
        if matches!(family.as_str(), "claude" | "droid" | "pi" | "omp")
            && command.contains(&thread_note_quoted)
        {
            let combined = format!("{MARKED_HANDOVERS_NOTE}\n\n{ws_note}");
            let combined_path = paths
                .root_dir
                .join("agent-note")
                .join(format!("thread-workspace-{safe_id}.md"));
            if write_note_file(&combined_path, &combined).is_ok() {
                let replacement = quote_shell_arg(&combined_path.to_string_lossy());
                return command.replacen(&thread_note_quoted, &replacement, 1);
            }
        }
    }
    // A coordinator's reply format comes from its guide (coordinators/role.rs
    // `coordinator_guide_for`) and a GBot chat's (also a coordinator launch) from its playbook, so
    // neither takes the Every session note here (CDXC:GBots 2026-12-11).
    let Some(text) = super::note_text_with_workspace(
        &paths,
        !coordinator && super::marked_handovers_enabled(&paths),
        super::NoteRole::of_launch(coordinator),
        super::own_terminal::launch_skips_asking(&family, command),
        workspace_instructions.as_deref(),
    ) else {
        return command.to_string();
    };
    let path = if let (Some(ws), true) = (workspace, workspace_instructions.is_some()) {
        let safe_id = crate::workspaces::safe_workspace_file_stem(&ws.workspace_id);
        let filename = if coordinator {
            format!("coordinator-workspace-{safe_id}.md")
        } else {
            format!("workspace-{safe_id}.md")
        };
        paths
            .root_dir
            .join("agent-note")
            .join(note_file_name(&filename, &text))
    } else if coordinator && text != MARKED_HANDOVERS_NOTE {
        paths
            .root_dir
            .join("agent-note")
            .join(note_file_name("coordinator-note.md", &text))
    } else {
        note_file_path(&paths, &text)
    };
    with_note_at(&family, command, &text, &path)
}

/// Server-side Ghostex launch note / marked-handovers / workspace-instructions prompt for Non-CLI
/// sessions, returning `(prompt_file, codex_inline_developer_instructions)` without scraping any
/// command string. Never places workspace instruction text inline on a shell command line: both
/// Claude and Codex receive workspace instructions via a generated per-workspace note file
/// (`driver_claude` passes `--append-system-prompt-file <path>`; `driver_codex` reads the file
/// in-memory and sends it over JSON-RPC `developerInstructions`), while Antigravity receives
/// workspace instructions via its SessionStart hook (`agents/activity.rs`).
pub(crate) fn acp_launch_note(
    family: &str,
    coordinator: bool,
    thread_marked_handovers: bool,
    level: Option<crate::acp::AcpApprovalLevel>,
    workspace: Option<&WorkspaceNoteContext>,
) -> (Option<String>, Option<String>) {
    if cfg!(test) {
        return (None, None);
    }
    let paths = get_gxserver_paths(None);
    let workspace_instructions = if matches!(family, "claude" | "codex") {
        workspace.and_then(|ws| {
            crate::workspaces::read_workspace_instructions_note(
                &paths,
                &ws.workspace_id,
                &ws.workspace_name,
            )
        })
    } else {
        None
    };
    let text = if thread_marked_handovers {
        match workspace_instructions.as_deref() {
            Some(ws_note) => Some(format!("{MARKED_HANDOVERS_NOTE}\n\n{ws_note}")),
            None => Some(MARKED_HANDOVERS_NOTE.to_string()),
        }
    } else {
        super::note_text_with_workspace(
            &paths,
            !coordinator && super::marked_handovers_enabled(&paths),
            super::NoteRole::of_launch(coordinator),
            level == Some(crate::acp::AcpApprovalLevel::FullAccess),
            workspace_instructions.as_deref(),
        )
    };
    let Some(text) = text else {
        return (None, None);
    };
    let write_workspace_or_note_file = || -> Option<String> {
        let path = if let (Some(ws), true) = (workspace, workspace_instructions.is_some()) {
            let safe_id = crate::workspaces::safe_workspace_file_stem(&ws.workspace_id);
            let filename = if thread_marked_handovers {
                format!("thread-workspace-{safe_id}.md")
            } else if coordinator {
                format!("coordinator-workspace-{safe_id}.md")
            } else {
                format!("workspace-{safe_id}.md")
            };
            paths
                .root_dir
                .join("agent-note")
                .join(note_file_name(&filename, &text))
        } else if coordinator && text != MARKED_HANDOVERS_NOTE {
            paths
                .root_dir
                .join("agent-note")
                .join(note_file_name("coordinator-note.md", &text))
        } else {
            note_file_path(&paths, &text)
        };
        write_note_file(&path, &text)
            .ok()
            .map(|()| path.to_string_lossy().to_string())
    };
    match family {
        "claude" => (write_workspace_or_note_file(), None),
        "codex" if workspace_instructions.is_some() => (write_workspace_or_note_file(), None),
        "codex" => (None, Some(text)),
        _ => (None, None),
    }
}

/// A thread's base command at creation, with the note saved in it, so the thread marks its
/// handovers on every start and resume whatever the setting says.
pub(crate) fn with_thread_marked_handovers(family: &str, command: &str) -> String {
    with_note_text(
        &get_gxserver_paths(None),
        family,
        command,
        MARKED_HANDOVERS_NOTE,
    )
}

/// `command` with `text` behind the system prompt flag of its family, unless it already names a
/// system prompt file or developer instructions (a note's own included).
fn with_note_text(paths: &GxserverPaths, family: &str, command: &str, text: &str) -> String {
    with_note_at(family, command, text, &note_file_path(paths, text))
}

/// [`with_note_text`] with the note written to `path`.
fn with_note_at(family: &str, command: &str, text: &str, path: &std::path::Path) -> String {
    let file_flag = match family {
        "claude" if !command.contains("--append-system-prompt-file") => {
            "--append-system-prompt-file"
        }
        "droid" if !command.contains("--append-system-prompt") => "--append-system-prompt-file",
        // Pi and OMP read a file named by `--append-system-prompt` (both accept a file path).
        "pi" | "omp" if !command.contains("--append-system-prompt") => "--append-system-prompt",
        "codex" if !command.contains("developer_instructions=") => {
            return format!("{} {}", command.trim_end(), codex_note_arg(text));
        }
        // CDXC:AgentGuide 2026-11-21 WHY: Grok Build (1.0.93) has `--rules` which takes text only
        // (a path reached the model as a path, tested live). Only Ghostex's built-in short note
        // uses it; workspace instructions never go on a shell command line.
        "grok" if !command.contains("--rules") => {
            return format!("{} --rules {}", command.trim_end(), quote_shell_arg(text));
        }
        "copilot" if !command.contains(COPILOT_INSTRUCTIONS_DIRS) => {
            return with_copilot_note(command, text, path);
        }
        _ => return command.to_string(),
    };
    match write_note_file(path, text) {
        Ok(()) => format!(
            "{} {file_flag} {}",
            command.trim_end(),
            quote_shell_arg(&path.to_string_lossy())
        ),
        Err(_) => command.to_string(),
    }
}

const COPILOT_INSTRUCTIONS_DIRS: &str = "COPILOT_CUSTOM_INSTRUCTIONS_DIRS";

/// CDXC:AgentGuide 2026-11-21 WHY:
/// Copilot CLI (1.0.107) has no system prompt flag, but it loads every `*.instructions.md` in the folders `COPILOT_CUSTOM_INSTRUCTIONS_DIRS`
/// names (`copilot instruction list` shows them; a plain AGENTS.md or copilot-instructions.md
/// there is not read). So the note is written as `ghostex.instructions.md` (`applyTo: "**"`) in a
/// folder of its own beside `path`, and the launch names that folder in front of any the user's
/// shell already sets. An empty entry left by an unset variable is ignored (tested live).
fn with_copilot_note(command: &str, text: &str, path: &std::path::Path) -> String {
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "note".to_string());
    let dir = path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join(format!("{stem}-copilot"));
    let file = dir.join("ghostex.instructions.md");
    if write_note_file(&file, &format!("---\napplyTo: \"**\"\n---\n\n{text}\n")).is_err() {
        return command.to_string();
    }
    let dir = dir.to_string_lossy();
    if cfg!(windows) {
        let dir = dir.replace('\'', "''");
        format!("$env:{COPILOT_INSTRUCTIONS_DIRS}='{dir},' + $env:{COPILOT_INSTRUCTIONS_DIRS}; {command}")
    } else {
        let dir = dir
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('$', "\\$")
            .replace('`', "\\`");
        format!(
            "env {COPILOT_INSTRUCTIONS_DIRS}=\"{dir}${{{COPILOT_INSTRUCTIONS_DIRS}:+,${COPILOT_INSTRUCTIONS_DIRS}}}\" {command}"
        )
    }
}

/// The Marked handovers note alone keeps its own file, which threads name in their saved commands;
/// any other text (the Ghostex note, alone or with it) has one file that every launch rewrites with
/// the current settings, which every session reads the next time it starts or resumes.
fn note_file_path(paths: &GxserverPaths, text: &str) -> std::path::PathBuf {
    if text == MARKED_HANDOVERS_NOTE {
        paths.root_dir.join("marked-handovers").join("note.md")
    } else {
        paths
            .root_dir
            .join("agent-note")
            .join(note_file_name("note.md", text))
    }
}

/// What the name of a note file starts with when it holds the note of a chat that may not start a
/// command in a terminal ([`super::BACKGROUND_PROCESSES_NOTE`]).
pub(crate) const BACKGROUND_NOTE_PREFIX: &str = "background-";

/// `name`, or its own name for the other of the two lasting-process notes: chats on different
/// permission levels run at the same time, and their agents read these files as they start.
fn note_file_name(name: &str, text: &str) -> String {
    if text.contains(super::BACKGROUND_PROCESSES_NOTE) {
        format!("{BACKGROUND_NOTE_PREFIX}{name}")
    } else {
        name.to_string()
    }
}

/// `-c developer_instructions="…"` with the value as an ASCII-only TOML basic string: Codex parses
/// a `-c` value as TOML (and takes it as a raw string, quotes included, when that fails), and an
/// ASCII command types into every terminal and shell unchanged.
fn codex_note_arg(text: &str) -> String {
    let mut value = String::from("\"");
    for character in text.chars() {
        match character {
            '"' => value.push_str("\\u0022"),
            '\\' => value.push_str("\\\\"),
            '\n' => value.push_str("\\n"),
            ' '..='~' => value.push(character),
            _ if (character as u32) <= 0xFFFF => {
                value.push_str(&format!("\\u{:04X}", character as u32))
            }
            _ => value.push_str(&format!("\\U{:08X}", character as u32)),
        }
    }
    value.push('"');
    format!(
        "-c {}",
        quote_shell_arg(&format!("developer_instructions={value}"))
    )
}

fn write_note_file(path: &Path, content: &str) -> std::io::Result<()> {
    if std::fs::read_to_string(path).ok().as_deref() != Some(content) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, content)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_family_gets_the_note_through_its_own_flag() {
        let temp = tempfile::tempdir().unwrap();
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        let text =
            crate::agents::launch_note_text(Some(crate::agents::GHOSTEX_NOTE), true).unwrap();
        let file = paths.root_dir.join("agent-note").join("note.md");
        let quoted = quote_shell_arg(&file.to_string_lossy());

        assert_eq!(
            with_note_text(&paths, "claude", "claude", &text),
            format!("claude --append-system-prompt-file {quoted}")
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        assert_eq!(
            with_note_text(&paths, "droid", "droid --resume x", &text),
            format!("droid --resume x --append-system-prompt-file {quoted}")
        );
        assert_eq!(
            with_note_text(&paths, "pi", "pi", &text),
            format!("pi --append-system-prompt {quoted}")
        );
        let codex = with_note_text(&paths, "codex", "codex", &text);
        assert!(codex.starts_with("codex -c "));
        assert!(codex.contains("'developer_instructions=\"You are running inside Ghostex."));
        assert_eq!(
            with_note_text(&paths, "opencode", "opencode", &text),
            "opencode"
        );
    }

    #[test]
    fn a_command_with_its_own_system_prompt_keeps_it() {
        let temp = tempfile::tempdir().unwrap();
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        for (family, command) in [
            ("claude", "claude --append-system-prompt-file /x.md"),
            ("droid", "droid --append-system-prompt hi"),
            ("pi", "pi --append-system-prompt hi"),
            ("codex", "codex -c 'developer_instructions=\"hi\"'"),
        ] {
            assert_eq!(with_note_text(&paths, family, command, "note"), command);
        }
    }

    #[test]
    fn marked_handovers_alone_keeps_the_file_threads_name() {
        let temp = tempfile::tempdir().unwrap();
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        assert_eq!(
            note_file_path(&paths, MARKED_HANDOVERS_NOTE),
            paths.root_dir.join("marked-handovers").join("note.md")
        );
    }
}
