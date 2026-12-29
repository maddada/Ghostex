//! GBots: Ghostex's own bots, led by Chief of Staff in Main Hub. A GBot is a lasting persona (a
//! `gbots_bots` row) with its own folder and project; its chats are ordinary coordinator sessions
//! in that project.
//!
//! - [`record`]: the `gbots_bots` table, its limits and colours, and the `gbots_changes` journal.
//! - [`folder`]: the bot folder (`<app data>/gbots/bots/<botId>/`): `SOUL.md`, `MEMORY.md`,
//!   `memory/`, `files/`, the generated `CLAUDE.md` / `AGENTS.md`.
//! - [`brief`]: what loads into a bot (the instruction files and `ghostex gbots brief`).
//! - [`memory`]: `MEMORY.md` within its budget, the archive, topic notes, the daily log, the
//!   journal with undo, the shared preferences, and the `/api/gbots` memory ops.
//! - [`project`]: the bot's project (`launchSettings.gbotsBotId`).
//! - [`session`]: its chats (create, list, close), the Chief of Staff way.
//! - [`presentation`]: `gbotsBot` on the project row, `gbotsChat` on each chat.
//! - [`look`]: the GBots space's faces, pins, main chats, last replies and a new GBot's hello.
//! - [`feature`]: on only while Main Hub and the GBots switch are both on; [`sweep`] keeps that
//!   current and puts bot chats to sleep when GBots go off.
//! - [`assign`]: `ghostex gbots ask`, work handed to a bot or a question asked of it, reported back
//!   the coordinator-thread way; [`assignments`] is its table.
//! - [`departments`]: GBots grouped under a name with shared instructions and a lead;
//!   [`department_ops`] is their `/api/gbots` ops and the lead's right to change its members'
//!   instructions.
//! - [`desk`]: a GBot's desk (`/api/gbots` `desk`, `ghostex gbots desk`, `coordinatorThreads.gbotDesk`):
//!   what it is doing, its next run, routines, open work, recent results, memory peek and files.
//! - [`level`]: the approval level, and following the computer's permission level.
//! - [`changes`]: the change journal read back, Undo, Chief of Staff's caps; [`card`]: the "GBot
//!   added" card.
//! - [`endpoint`]: `/api/gbots`.
//! - [`routines`]: a GBot's routines (`/api/gbots` `routine…` ops, the "Routine set" card, Undo);
//!   [`routine_runs`]: whether one may run, the chat it runs in and where its result goes.
//! - [`day_watch`]: "keep an eye on my day", the Day Watcher GBot and its daily brief to Chief
//!   of Staff; [`apps_access`]: GBots that may only read the user's connected apps.
//! - [`problems`]: problems and escalations of GBot chats, reported to Chief of Staff
//!   (`ghostex gbots problem …`, `ghostex gbots flag`).
//! - [`team_file`]: GBots exported as one JSON team file and imported with a preview first
//!   (`ghostex gbots team …`), and the presets New GBot starts from (`ghostex gbots preset …`).
//! - [`api`]: the GBot API, an app or script messaging a GBot with its key (`/hooks/gbots/…`,
//!   `ghostex gbots api …`).
//! - [`call`]: calls with a GBot through the Voice agent: its voice, the chat a call talks to,
//!   the call's line in its daily log.
//! - [`computer`]: where a GBot's chats run (this computer, a connected computer or a Cloud Box)
//!   and computer use there.
//! - [`main_computer`]: the one computer every GBot lives on, and moving GBots there.
//! - [`retire`]: the one-time removal of the previous GBots; [`trash`]: folders to the Trash.
//!
//! CDXC:GBots 2026-11-08 DECISION:
//! User: remove the previous GBots fully, "we are doing our own bots thing." The previous GBots, a downloaded runtime gxserver ran beside itself, is gone with its runtime download, transcript mirror, chat agent, Bots space source and settings; its bots and chats are not imported. Native GBots keep the name, the extension switch (`gbotsEnabled`), the `ghostex gbots` command and the `/api/gbots` route. Existing computers lose the old bots once, in retire.rs.

mod api;
mod apps_access;
mod assign;
mod assignments;
mod brief;
mod call;
mod card;
mod changes;
mod computer;
mod day_watch;
mod department_ops;
mod departments;
mod desk;
mod endpoint;
mod feature;
mod folder;
mod level;
pub(crate) mod look;
mod main_computer;
mod markers;
pub(crate) mod memory;
mod presentation;
mod problems;
mod project;
mod record;
mod retire;
mod routine_runs;
mod routines;
mod session;
mod skill;
mod sweep;
mod team_file;
mod trash;
mod user_start;

/// The GBot playbook, which `ghostex gbots guide` prints.
///
/// CDXC:AgentSkills 2026-11-20 DECISION:
/// User (Q4262 "B", on the skills-vs-CLI page): Ghostex's own skills are retired for CLI help, keeping one tiny `ghostex` skill that points at the CLI. The GBot playbook was the `ghostex-gbots` skill's body; it now lives here, built into the CLI with the verbs it names, so a GBot always reads the playbook of the Ghostex it runs on. Local Claude gets the same playbook in CLAUDE.md (folder.rs).
pub const GBOT_PLAYBOOK_MD: &str = include_str!("playbook.md");

pub(crate) use api::{is_api_chat, is_api_chat_session, serve_bot_api, BOT_API_ROUTE_PREFIX};
pub(crate) use apps_access::{project_reads_apps_only, read_only_refusal};
pub(crate) use assign::{
    report_heading as assignment_report_heading, settle_report as settle_assignment_report,
};
pub(crate) use brief::refresh_instruction_files;
pub(crate) use call::{
    call_chat as gbot_call_chat, call_refusal as gbot_call_refusal, log_call as log_gbot_call,
    CallBot, CallRefusal,
};
pub(crate) use computer::{
    app_state as computer_app_state, call_computer, handle_gbots_remote_http, GBOTS_REMOTE_ENDPOINT,
};
pub(crate) use day_watch::{brief_turn_alerts as day_brief_turn_alerts, day_brief_generation};
pub use desk::desk_text as gbot_desk_text;
pub(crate) use desk::{
    chat_desk_cached as gbot_chat_desk_cached, chat_desk_for_read as gbot_chat_desk_for_read,
};
pub(crate) use endpoint::{handle_gbots_http, GBOTS_ENDPOINT};
pub use feature::{gbots_off_message, gbots_on, gbots_shown};
pub(crate) use folder::gbots_dir as gbots_folder;
pub(crate) use folder::write_atomic as write_private_file;
pub(crate) use level::{chat_follows, FOLLOW as FOLLOWS_COMPUTER};
pub(crate) use main_computer::picked as main_computer_picked;
pub(crate) use markers::keep_gbot_marks;
pub(crate) use memory::{
    coordinator_remember as gbot_coordinator_remember, observe_activity as observe_gbot_activity,
    observe_reflection as observe_gbot_reflection, redact as redact_secrets,
};
pub(crate) use presentation::{
    insert_gbots_project_presentation, insert_gbots_session_presentation, presented_bots_generation,
};
pub(crate) use problems::start_gbots_problem_watch;
pub(crate) use project::{
    add_create_project_path, gbots_bot_id as gbots_project_bot_id, refuse_bot_project_create,
    BOT_PROJECT_KEY,
};
pub(crate) use record::{color_hex as gbot_color_hex, list_bots as all_gbots};
pub(crate) use record::{find_bot, read_bot, Bot};
pub(crate) use retire::retire_previous_gbots;
pub(crate) use routine_runs::{
    routine_folder, routine_gate, routine_run_settled, start_routine_run, RoutineGate,
    SettledRoutineRun,
};
pub(crate) use session::{
    apply_approval, bot_agent_family, bot_agent_rows_from_projects, chat_of, check_agent,
    check_agent_asks, edits_flags, rewrite_queued_gbots_first_lines, role_for_new_agent, CHAT_KEY,
};
pub(crate) use skill::install_for_visiting_chat as install_gbots_skill_for_visiting_chat;
pub(crate) use skill::{is_gbots_skill_openai_yaml, is_unedited_gbots_skill_md};
pub(crate) use sweep::start_gbots_sweep;
pub(crate) use user_start::{
    card_words as handed_card_words, chat_waits_for_user_start,
    forget_started as forget_user_started, hand_startup_send_to_user, hand_waiting_row_to_user,
    note_refused_send, note_started as note_user_started,
};
