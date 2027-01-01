//! What a chat is besides a conversation (a coordinator, a coordinator's thread, a GBot's chat,
//! Ghostex AI), so its new agent takes that over too: which agents may have it, the settings its
//! launch needs and what the new agent is told.
//!
//! CDXC:SessionChat 2026-12-24 DECISION:
//! User, on the page that asked to merge the switch in place: "Merge this. But implement this too
//! please: Coordinators and their threads, GBots, Ghostex AI and chats in a box don't switch this
//! way yet." So these change their agent in the same chat too. Supersedes leaving them out
//! (2026-12-23) and Change Agent starting a new Ghostex AI chat (2026-11-08). Still left out: a
//! side chat, a GBot API chat, and the chats with no chat view of their own agent to pick from
//! (`switch.rs` `keeps_its_agent`).
//!
//! WHY: the records behind these chats (goal, instructions, memory, threads, work items) are keyed
//! by session and survive the switch. What an agent got once, in its first message or on its
//! launch line, does not, so it is given again here.

use std::path::Path;

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::record::JoinedChat;
use crate::coordinators::{self, ThreadRecord};
use crate::domain::{DomainRepository, DomainStateError};
use crate::gbots::Bot;
use crate::server::{read_session_text, AppState};
use crate::session_chat::{SessionChatBlock, SessionChatMessage, SessionChatRole};

const BRIEF_FILE: &str = "brief.md";

/// Set on a switch whose model Ghostex chose, so it is not remembered as the user's pick.
pub(crate) const MODEL_PICKED_BY_GHOSTEX: &str = "agentModelPickedByGhostex";

/// The agent that takes a chat over.
pub(crate) struct NewAgent<'a> {
    pub(crate) family: &'a str,
    /// The row as it will be: its agent, runtime and launch settings.
    pub(crate) session: &'a Value,
    /// It had this chat before and goes on with its own conversation.
    pub(crate) returning: bool,
}

pub(crate) struct Role {
    chief: bool,
    coordinator: bool,
    thread: Option<ThreadRecord>,
    /// A thread of a coordinator on another computer, whose record is there.
    remote_thread: bool,
    bot: Option<Bot>,
}

fn runtime<'a>(session: &'a Value, key: &str) -> Option<&'a Value> {
    session.pointer(&format!("/runtimeSettings/{key}"))
}

fn is_on(session: &Value, key: &str) -> bool {
    runtime(session, key).and_then(Value::as_bool) == Some(true)
}

impl Role {
    pub(crate) fn of(db: &Connection, session: &Value) -> Self {
        let id = |key: &str| read_session_text(session, key).unwrap_or_default();
        let (project_id, session_id) = (id("projectId"), id("sessionId"));
        let thread = coordinators::read_thread(db, &project_id, &session_id)
            .ok()
            .flatten();
        Self {
            chief: crate::chief::read_record(db).is_some_and(|record| {
                record.project_id == project_id && record.session_id == session_id
            }),
            coordinator: coordinators::read_coordinator(db, &project_id, &session_id)
                .ok()
                .flatten()
                .is_some(),
            remote_thread: thread.is_none()
                && runtime(session, coordinators::REMOTE_COORDINATOR_THREAD_KEY)
                    .is_some_and(|value| !value.is_null()),
            thread,
            bot: crate::gbots::chat_of(session)
                .and_then(|(bot, _)| crate::gbots::read_bot(db, bot).ok().flatten()),
        }
    }

    pub(crate) fn is_chief(&self) -> bool {
        self.chief
    }

    /// A GBot's chat here for another computer, whose GBot is there.
    pub(crate) fn is_visiting_bot(&self, session: &Value) -> bool {
        self.bot.is_none() && crate::gbots::chat_of(session).is_some()
    }

    /// Why this chat can't go to another project or computer; `None` for an ordinary one.
    pub(crate) fn stays(&self) -> Option<&'static str> {
        if self.is_plain() {
            None
        } else if self.chief {
            Some("Ghostex AI's chat stays on its computer.")
        } else if self.bot.is_some() {
            Some("A GBot's chat stays with the GBot.")
        } else if self.coordinator {
            Some("A coordinator stays in its project.")
        } else {
            Some("A coordinator's thread stays in its project.")
        }
    }

    /// Why this coordinator can't go to another computer either: it is also something that stays.
    pub(crate) fn keeps_a_coordinator_here(&self) -> Option<&'static str> {
        if self.chief {
            Some("Ghostex AI's chat stays on its computer.")
        } else if self.bot.is_some() {
            Some("A GBot's chat stays with the GBot.")
        } else if self.thread.is_some() || self.remote_thread {
            Some("This coordinator works for another one, which leads it on this computer.")
        } else {
            None
        }
    }

    fn is_plain(&self) -> bool {
        !self.chief
            && !self.coordinator
            && !self.remote_thread
            && self.thread.is_none()
            && self.bot.is_none()
    }

    /// Refuses an agent that can't have this chat.
    pub(crate) fn check_agent(
        &self,
        project: &Value,
        session: &Value,
        agent_id: &str,
        family: Option<&str>,
    ) -> Result<(), DomainStateError> {
        let projects = std::slice::from_ref(project);
        if self.chief {
            let runs = crate::chief::chief_agent_rows(projects)
                .iter()
                .any(|row| row.get("agentId").and_then(Value::as_str) == Some(agent_id));
            if !runs {
                return Err(DomainStateError::bad_request(format!(
                    "Ghostex AI can't run on {agent_id}: pick one of {}.",
                    coordinators::coordinator_agent_families_text()
                )));
            }
        } else if let Some(bot) = &self.bot {
            let rows = crate::gbots::bot_agent_rows_from_projects(projects);
            crate::gbots::check_agent(&rows, agent_id)?;
            crate::gbots::check_agent_asks(&rows, agent_id, bot_approval(bot, session))?;
        } else if self.coordinator
            && !family.is_some_and(coordinators::coordinator_agent_family_supported)
        {
            return Err(DomainStateError::bad_request(format!(
                "A coordinator can't run on {agent_id}: pick one of {}.",
                coordinators::coordinator_agent_families_text()
            )));
        }
        if is_on(session, coordinators::READ_ONLY_THREAD_KEY) {
            coordinators::check_read_only_thread_family(family)?;
        }
        Ok(())
    }

    /// `agents` (`available_draft_agents`) without the ones that can't have this chat.
    pub(crate) fn agents(&self, project: &Value, session: &Value, agents: Value) -> Value {
        if self.is_plain() && !is_on(session, coordinators::READ_ONLY_THREAD_KEY) {
            return agents;
        }
        let current = read_session_text(session, "agentId");
        let Value::Array(agents) = agents else {
            return agents;
        };
        Value::Array(
            agents
                .into_iter()
                .filter(|agent| {
                    let text = |key: &str| agent.get(key).and_then(Value::as_str);
                    let Some(agent_id) = text("agentId") else {
                        return false;
                    };
                    current.as_deref() == Some(agent_id)
                        || self
                            .check_agent(project, session, agent_id, text("baseAgentId"))
                            .is_ok()
                })
                .collect(),
        )
    }

    /// What the launch of a new agent needs besides the agent itself, in `create` (the params of
    /// `create_agent_session_params_for_project`).
    pub(crate) fn prepare_launch(
        &self,
        create: &mut Map<String, Value>,
        project: &Value,
        session: &Value,
        agent_id: &str,
    ) {
        // A create takes a thread's marks only from its own params (agents/launch_plan.rs).
        for key in [
            "markedHandovers",
            crate::agents::codex_lean::COORDINATOR_THREAD_KEY,
        ] {
            if is_on(session, key) {
                create.insert(key.to_string(), json!(true));
            }
        }
        if let Some(models) = session.pointer("/runtimeSettings/threadModels") {
            create.insert(coordinators::THREAD_MODELS_KEY.to_string(), models.clone());
        }
        // A coordinator from before roles came from the guide carried its own on its launch line.
        if self.coordinator {
            if let Some(runtime) = create
                .get_mut("runtimeSettings")
                .and_then(Value::as_object_mut)
            {
                runtime.insert(
                    coordinators::COORDINATOR_ROLE_SETTING.to_string(),
                    json!(coordinators::COORDINATOR_ROLE_SKILL),
                );
            }
        }
        let projects = std::slice::from_ref(project);
        if let Some(bot) = &self.bot {
            let rows = crate::gbots::bot_agent_rows_from_projects(projects);
            let family = crate::gbots::bot_agent_family(&rows, agent_id);
            let mut launch = create
                .get("launchSettings")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            if let Value::Object(own) = coordinators::launcher_launch_settings(&rows, agent_id) {
                launch.extend(own);
            }
            create.insert("launchSettings".into(), Value::Object(launch));
            crate::gbots::apply_approval(create, bot_approval(bot, session), family.as_deref());
        } else if self.chief {
            // Codex's sandbox below Full keeps `ghostex` from gxserver (chief/session.rs).
            let codex = crate::chief::chief_agent_rows(projects)
                .iter()
                .find(|row| row.get("agentId").and_then(Value::as_str) == Some(agent_id))
                .and_then(coordinators::coordinator_launcher_family)
                == Some("codex");
            if let Some(launch) = create
                .get_mut("launchSettings")
                .and_then(Value::as_object_mut)
                .filter(|_| codex)
            {
                launch.insert("acceptAllMode".into(), json!("enabled"));
            }
        }
    }

    /// Whether the agent's `launch` from when it had the chat before lets a GBot do more, or
    /// something else, than the GBot is allowed now.
    pub(crate) fn allowed_less_than(
        &self,
        launch: &Map<String, Value>,
        session: &Value,
        family: &str,
    ) -> bool {
        let Some(bot) = &self.bot else {
            return false;
        };
        let approval = bot_approval(bot, session);
        let text = |key: &str| launch.get(key).and_then(Value::as_str).unwrap_or_default();
        if approval == crate::gbots::FOLLOWS_COMPUTER {
            return !matches!(text("acceptAllMode"), "" | "inherit")
                || crate::gbots::edits_flags(family)
                    .is_some_and(|flags| text("agentCommand").contains(flags));
        }
        let runs_without_asking = text("acceptAllMode") == "enabled";
        let edits = crate::gbots::edits_flags(family)
            .is_some_and(|flags| text("agentCommand").contains(flags));
        runs_without_asking != (approval == "full") || (edits && approval == "ask")
    }

    /// What the agent that takes the chat over is told it is; a thread's brief goes to a file next
    /// to the conversation. `None` for an ordinary chat.
    pub(crate) fn told(
        &self,
        state: &AppState,
        db: &Connection,
        project: &Value,
        session: &Value,
        to: &NewAgent<'_>,
        joined: &JoinedChat,
    ) -> Result<Option<String>, DomainStateError> {
        let id = |key: &str| read_session_text(session, key).unwrap_or_default();
        let key = (id("projectId"), id("sessionId"));
        // Its conversation still holds what it was told.
        if to.returning {
            return Ok(self.coordinator.then(|| {
                "This session is still a Ghostex coordinator. Run `ghostex coordinator status` before you answer: its threads and work items may have changed while you were away.".to_string()
            }));
        }
        // Claude and a terminal Codex get the coordinator's and the standing role from their start
        // hook (agents/activity.rs).
        let hook = crate::agents::standing_role::hook_hands_role_back(to.session);
        let mut told: Vec<String> = Vec::new();
        if let Some(bot) = &self.bot {
            crate::gbots::refresh_instruction_files(&state.paths, db, bot);
            told.push(crate::gbots::role_for_new_agent(bot));
        } else if self.coordinator {
            if !hook {
                told.extend(coordinators::coordinator_role_again(
                    db, &key, to.family, "switch",
                ));
            }
            if self.chief {
                told.push("You are Ghostex AI, the Ghostex-wide coordinator on this computer. Run `ghostex chief guide` before your next reply, and again after any context compaction, and follow it; where it differs from the coordinator guide, it wins. The user knows you already, so don't greet them again.".to_string());
            }
        }
        let brief = match &self.thread {
            Some(thread) => Some(thread_brief(db, state, project, thread)?),
            None if self.remote_thread => {
                let rows =
                    super::history::read_all(Path::new(&joined.history), joined.history_bytes)
                        .map_err(super::leave::internal)?;
                first_words_of_user(&rows)
            }
            None => None,
        };
        if let Some(brief) = brief {
            let file = Path::new(&joined.history).with_file_name(BRIEF_FILE);
            std::fs::write(&file, brief).map_err(super::leave::internal)?;
            told.push(format!(
                "You are a thread started by a Ghostex coordinator. Your task and the rules you work by are in {}: read that file first. Your final message of each turn goes to the coordinator as your report.",
                file.display()
            ));
        }
        if let Some(record) =
            crate::agents::standing_role::read_standing_role(db, &key.0, &key.1).filter(|_| !hook)
        {
            told.push(format!("Standing role for this session: {}", record.role));
        }
        let told = told.join("\n\n");
        Ok((!told.is_empty())
            .then(|| ghostex_gx_chat_core::session::appended_notes::neutralised_held_note(&told)))
    }

    /// The chat has its new agent: what else named the old one follows.
    pub(crate) fn follow(
        &self,
        state: &AppState,
        session: &Value,
        agent_id: &str,
        family: &str,
        params: &Map<String, Value>,
    ) {
        if !self.chief {
            return;
        }
        let id = |key: &str| read_session_text(session, key).unwrap_or_default();
        let (project_id, session_id) = (id("projectId"), id("sessionId"));
        crate::chief::follow_agent_switch(&state.paths, &project_id, &session_id, agent_id);
        let picked = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
        let by_ghostex = params.get(MODEL_PICKED_BY_GHOSTEX).and_then(Value::as_bool) == Some(true);
        if !picked("agentModel").is_empty() && !by_ghostex {
            crate::chief::remember_hand_pick(
                &state.paths,
                &project_id,
                &session_id,
                family,
                picked("agentModel"),
                picked("agentEffort"),
            );
        }
    }

    /// Tells the coordinator of a thread that changed agents before its last turn was reported:
    /// the new agent's conversation does not hold that turn, so the supervisor could only report
    /// an empty one (server/coordinator_runtime/). `told` when the caller says it itself.
    pub(crate) fn settle_thread(
        &self,
        db: &Connection,
        session: &Value,
        from: &str,
        to: &str,
        stopped: bool,
        last_words: Option<String>,
        told: bool,
    ) {
        let Some(thread) = &self.thread else {
            if self.remote_thread && !told {
                // Its coordinator's computer knows whether the old agent's turn was reported.
                let id = |key: &str| read_session_text(session, key).unwrap_or_default();
                coordinators::note_agent_change(
                    (id("projectId"), id("sessionId")),
                    from,
                    to,
                    stopped,
                    last_words,
                );
            }
            return;
        };
        let now = coordinators::read_thread(db, &thread.project_id, &thread.session_id)
            .ok()
            .flatten();
        let Some(now) = now.filter(|now| !now.is_resolved()) else {
            return;
        };
        if let Some(sent_at) = now.pending_message_at.as_deref() {
            // The old agent took it; the new one's conversation never shows it.
            let _ = coordinators::clear_thread_pending_message(
                db,
                &now.project_id,
                &now.session_id,
                sent_at,
            );
        }
        if !now.observed_working && !stopped {
            return;
        }
        let _ = coordinators::clear_thread_observed_working(db, &now.project_id, &now.session_id);
        if told {
            return;
        }
        crate::session_self_heal::queue_report(
            &now.key(),
            crate::session_self_heal::HealReportKind::AgentChanged {
                from: from.to_string(),
                to: to.to_string(),
                stopped,
                last_words,
            },
        );
    }
}

/// The approval level a GBot's chat has on another agent: the GBot's own, and asking when this chat
/// was started to ask.
fn bot_approval<'a>(bot: &'a Bot, session: &Value) -> &'a str {
    let asks = session
        .pointer("/launchSettings/acceptAllMode")
        .and_then(Value::as_str)
        == Some("disabled");
    let follows = session
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .is_some_and(crate::gbots::chat_follows);
    // A chat that didn't start following the computer isn't let do more by a change of agent.
    if (asks && bot.approval == "full")
        || (bot.approval == crate::gbots::FOLLOWS_COMPUTER && !follows)
    {
        "ask"
    } else {
        &bot.approval
    }
}

/// The thread's brief as its coordinator would give it now.
fn thread_brief(
    db: &Connection,
    state: &AppState,
    project: &Value,
    thread: &ThreadRecord,
) -> Result<String, DomainStateError> {
    let key = thread.coordinator_key();
    let coordinator = coordinators::read_coordinator(db, &key.0, &key.1)?;
    let repository = DomainRepository::new(db, &state.metadata.server_id);
    let mut custom =
        coordinators::resolve_customization(db, &repository, &state.paths, Some(&key.0));
    coordinators::apply_controls(db, &key, &mut custom)?;
    let (goal, instructions) = coordinator
        .as_ref()
        .map(|record| (record.goal.as_str(), record.instructions.as_str()))
        .unwrap_or_default();
    Ok(coordinators::thread_brief_with_custom(
        &coordinators::BriefContext {
            goal,
            instructions,
            worktree: project.get("worktree").is_some_and(Value::is_object),
        },
        &coordinators::WorkerBriefCustom {
            custom_mode: custom.mode == coordinators::CoordinatorMode::Custom,
            worker_rules: &custom.worker_rules,
            work_items: custom.work_items,
            inbox_and_pages: custom.inbox_and_pages,
            owns_ticket: coordinators::is_coordinator_v2(db, &key),
            tells: coordinators::is_coordinator_v2(db, &key),
        },
        &thread.task,
    ))
}

fn words(row: &SessionChatMessage) -> String {
    row.blocks
        .iter()
        .filter_map(|block| match block {
            SessionChatBlock::Text { text } => Some(text.trim()),
            _ => None,
        })
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn first_words_of_user(rows: &[SessionChatMessage]) -> Option<String> {
    rows.iter()
        .filter(|row| row.role == SessionChatRole::User)
        .map(words)
        .find(|text| !text.is_empty())
}

/// The agent's last words in `rows`, for a report.
pub(crate) fn last_words(rows: &[SessionChatMessage]) -> Option<String> {
    rows.iter()
        .rev()
        .filter(|row| row.role == SessionChatRole::Assistant)
        .map(words)
        .find(|text| !text.is_empty())
}
