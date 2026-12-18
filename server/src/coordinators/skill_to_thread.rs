//! A skill typed to a v2 coordinator (`/session-wrap …`) goes to a thread that runs it.
//!
//! CDXC:Coordinators 2026-12-19 DECISION:
//! GitHub #1872, the user's pick on Q1944: "Fix: coordinator hands the skill to a thread". A v2
//! coordinator still loads no skills (Q1094, CDXC:Coordinators 2026-12-12 in question_ping.rs), so
//! Claude answered a typed `/skill` itself with `Skill "…" is disabled via skillOverrides` and the
//! coordinator never saw the request. gxserver now puts a note before such a message: with text in
//! front of the `/`, Claude Code reads it as a message instead of running it, and the note asks the
//! coordinator to start a thread that runs the skill with the rest of the message as its task. The
//! chat hides the note and shows what the user typed.
//! Claude's own commands (`/compact`, `/clear`, `/advisor`) and the user's own command files, which
//! a coordinator does run, go as they are, and so does everything sent to a v1 coordinator, a thread
//! or an ordinary chat.
//! Only Claude: on another agent a v2 coordinator starts with its skills on, so a typed skill runs
//! there.
//! SEE-ALSO: server/src/session_chat_queue_runtime/send.rs (where the note goes in),
//! packages/gx-chat-core/src/session/appended_notes.rs (`with_leading_system_notes`).

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::domain::DomainRepository;
use crate::server::AppState;
use crate::session_chat_queue_runtime::SessionChatMessageSource;

/// Claude commands that stay commands whatever skill shares their name: the two Ghostex sends
/// itself, and `/advisor`, which Claude Code still answers with the skill of that name off.
const ALWAYS_COMMANDS: &[&str] = &["compact", "clear", "advisor"];

/// A typed skill as the coordinator gets it.
pub(crate) struct TypedSkillRequest {
    /// Goes before the message, in a `<ghostex-system>` block.
    pub(crate) note: String,
    /// The message as a plain request, for the coordinator's request list.
    pub(crate) request: String,
}

/// The skill `text` opens with, when it goes to a v2 coordinator that cannot run it.
pub(crate) async fn typed_skill_request(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    text: &str,
    source: SessionChatMessageSource,
) -> Option<TypedSkillRequest> {
    if source == SessionChatMessageSource::GhostexNote {
        return None;
    }
    // A picked skill is a `[/name](…/SKILL.md)` pill; Claude gets the bare `/name`.
    let picked = crate::session_chat_skill_invocation::leading_skill_file(text);
    let text =
        crate::session_chat_skill_invocation::agent_skill_text(Some("claude"), text).into_owned();
    split_command(&text)?;
    let state = state.clone();
    let key = (project_id.to_string(), session_id.to_string());
    tokio::task::spawn_blocking(move || {
        let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
        super::read_coordinator(&db, &key.0, &key.1)
            .ok()
            .flatten()?;
        if !super::is_coordinator_v2(&db, &key) {
            return None;
        }
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let session = repository.get_session(&key.0, &key.1).ok().flatten()?;
        if crate::session_chat_follower::session_chat_agent_for_session(&session).as_deref()
            != Some("claude")
        {
            return None;
        }
        let project = repository.get_project(&key.0).ok().flatten();
        let folder = |value: &Value, field: &str| {
            value
                .get(field)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|path| Path::new(path).is_absolute())
                .map(PathBuf::from)
        };
        let project_path = folder(&session, "cwd")
            .or_else(|| project.as_ref().and_then(|project| folder(project, "path")));
        let claude_config_dir = crate::server::read_runtime_text(&session, "agentSessionPath")
            .map(|path| crate::session_chat_agent_tasks::claude_config_directory(Some(&path)));
        let (name, rest) = split_command(&text)?;
        let skill = find_skill(
            &state.paths,
            project_path.as_deref(),
            claude_config_dir.as_deref(),
            name,
        );
        let skill = match picked.filter(|file| file.is_file()) {
            Some(file) => picked_skill(file, skill),
            None => skill?,
        };
        Some(request_for(name, rest, &skill))
    })
    .await
    .ok()
    .flatten()
}

/// `/name` and what follows it, for a message that opens with a name a skill can have (so not
/// `/home/me/file`).
fn split_command(text: &str) -> Option<(&str, &str)> {
    let body = text.trim().strip_prefix('/')?;
    let end = body.find(char::is_whitespace).unwrap_or(body.len());
    let (name, rest) = body.split_at(end);
    let named = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'));
    (named && !ALWAYS_COMMANDS.contains(&name)).then(|| (name, rest.trim()))
}

#[derive(Debug, PartialEq)]
enum Skill {
    /// Its SKILL.md, or a project's command file.
    File(PathBuf),
    /// The SKILL.md the user picked, while its name runs another skill.
    PickedFile(PathBuf),
    /// Ships inside Claude Code.
    BuiltIn,
}

/// The skill the user picked, `named` being what its name alone runs.
fn picked_skill(file: PathBuf, named: Option<Skill>) -> Skill {
    let real = |path: &Path| std::fs::canonicalize(path).ok();
    match named {
        Some(Skill::File(other)) if real(&other) != real(&file) => Skill::PickedFile(file),
        Some(Skill::BuiltIn) => Skill::PickedFile(file),
        _ => Skill::File(file),
    }
}

/// The skill `name` a v2 Claude coordinator cannot run.
fn find_skill(
    paths: &crate::paths::GxserverPaths,
    project_path: Option<&Path>,
    claude_config_dir: Option<&Path>,
    name: &str,
) -> Option<Skill> {
    // The two folders whose skills the launch turns off, first because Claude runs the user's own
    // skill over the project's of the same name. A skill goes by its folder name or the name in its
    // front matter.
    let roots = [
        paths.home_dir.join(".claude").join("skills"),
        paths
            .home_dir
            .join(crate::agent_skills::CANONICAL_AGENT_SKILLS_DIR),
    ];
    let files = || {
        roots.iter().flat_map(|root| {
            ghostex_agent_sync::fsx::child_names(root)
                .into_iter()
                .map(|folder| (root.join(&folder).join("SKILL.md"), folder))
                .filter(|(file, _)| file.is_file())
        })
    };
    if let Some((file, _)) = files().find(|(_, folder)| folder == name).or_else(|| {
        files().find(|(file, _)| {
            crate::session_chat_skills::front_matter_value(file, "name").as_deref() == Some(name)
        })
    }) {
        return Some(Skill::File(file));
    }
    let built_in =
        super::question_ping::CLAUDE_V2_COORDINATOR_DISABLED_BUNDLED_SKILLS.contains(&name);
    // A coordinator does not load the skills below, so a Claude command of the same name
    // (`/context`) still works there.
    let is_command = !built_in
        && ghostex_gx_chat_core::composer::slash_commands::slash_commands_for_agent(Some("claude"))
            .iter()
            .any(|command| command.name == name);
    if is_command {
        return None;
    }
    // The project's own skills and commands, which a v2 coordinator does not load (it starts with
    // the user's settings only), and plugin skills. The user's and plugins' command files run in
    // the coordinator as before.
    let listed = crate::session_chat_skills::read_session_chat_skills(
        paths,
        "claude",
        project_path,
        claude_config_dir,
    );
    let listed = listed["skills"].as_array().into_iter().flatten();
    for skill in listed {
        let Some(file) = skill["skillFilePath"].as_str().map(PathBuf::from) else {
            continue;
        };
        let is_skill = file
            .file_name()
            .is_some_and(|file| file.eq_ignore_ascii_case("SKILL.md"));
        let repository = skill["sourceKind"].as_str() == Some("repository");
        let named = skill["name"].as_str() == Some(name)
            || (is_skill
                && repository
                && crate::session_chat_skills::front_matter_value(&file, "name").as_deref()
                    == Some(name));
        if named && (is_skill || repository) {
            return Some(Skill::File(file));
        }
    }
    built_in.then_some(Skill::BuiltIn)
}

fn request_for(name: &str, rest: &str, skill: &Skill) -> TypedSkillRequest {
    let task = if rest.is_empty() {
        "The user gave no more detail than that".to_string()
    } else {
        "The rest of the message is its task".to_string()
    };
    let load = match skill {
        // Works for every agent, and for a skill marked manual-only, which an agent loads only
        // when the message names it.
        Skill::File(file) => format!(
            "Open the brief with \"Run this skill: /{name}\" and add that its instructions are in `{}`, to read there if the skill does not load by itself.",
            file.display()
        ),
        Skill::PickedFile(file) => format!(
            "The user picked the one in `{}`, and another skill has the same name: open the brief with \"Read and follow this skill: {}\", without `/{name}`.",
            file.display(),
            file.display()
        ),
        Skill::BuiltIn => format!(
            "It is built into Claude Code, so start the thread with `--agent claude` and open the brief with \"Run this skill: /{name}\"."
        ),
    };
    TypedSkillRequest {
        note: format!(
            "The message below starts with a skill, `/{name}`. You run no skills yourself: start a thread that runs it (`ghostex coordinator start-thread`), or send it to the thread it is about. {task}. {load} If the skill is about this chat, put what it needs from here in the brief."
        ),
        request: format!("Run the skill {name}{}{rest}", if rest.is_empty() { "" } else { ": " }),
    }
}
