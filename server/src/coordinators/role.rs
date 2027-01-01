//! The coordinator's role: the playbook it runs by (the bundled `ghostex-coordinator` skill), how a
//! new orchestrator is handed it, and the older channels that orchestrators created before
//! 2026-10-17 still read it through.

use std::path::{Path, PathBuf};

use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;
use ghostex_settings_catalog::MarkedHandovers;

/// CDXC:Coordinators 2026-10-17 DECISION:
/// User: "we should just include a line that can't be removed saying: "Read and adhere to this skill: /ghostex-orchestrator" and we should install this orchestrator skill when user picks the orchstrator option so no need to inject things the other way." The playbook comes through the bundled skill `skills/ghostex-coordinator/SKILL.md` (since 2026-11-11 a pointer to `ghostex coordinator guide`, which prints server/src/coordinators/playbook.md; see `COORDINATOR_PLAYBOOK_MD`); creating or promoting an orchestrator installs it for that agent ([`ensure_coordinator_skill_installed`]) and queues [`orchestrator_first_message`] (since 2026-11-18 New Coordinator and `ghostex coordinator create` type it into the agent's box unsent until the user starts it: CDXC:Coordinators 2026-11-18 in server/src/session_chat_first_message.rs), which always starts with [`coordinator_skill_line`] in the agent's own skill spelling. Nothing is added to the agent's command any more. Supersedes the 2026-09-30 WHY that carried the role as a system prompt flag (Claude's role file, Codex `developer_instructions`, ZCode's SessionStart context, Empryo's `/agent` profile): those channels now serve only orchestrators created before this change, whose saved commands or records still name them, so they keep their role on resume, sleep and wake, and account switches.
/// SEE-ALSO: server/src/server/coordinator_runtime/start_role.rs (`start_orchestrator_role`), server/src/agents/marked_handovers.rs and server/src/agents/activity.rs (the older channels), apps/desktop/src/app/window/new_coordinator_modal.rs (the locked line in the dialog).
///
/// CDXC:Coordinators 2026-10-09 DECISION:
/// User: "If a tool call got rejected with ("STOP and wait") just as a thread report arrives then this is Ghostex's delivery Escape, not the owner pausing your work: retry the tool call and carry on." The playbook's "While threads run" section says so.
///
/// CDXC:Coordinators 2026-10-11 DECISION:
/// User: "pls make sure future orchestrators on customers pcs on 10.20.0 would behave like you are behaving now". The playbook's "Asking the user" part has orchestrators ask plain questions as an in-chat ```questions form (all open questions at once, never typed answers or the one-question-at-a-time built-in tool), visual questions as a page, and never resend an answered question.
///
/// CDXC:Coordinators 2026-10-11 DECISION:
/// User: "i should never have to go into a inner thread to see questions or mockups or whatever ... I should only talk to u and you bring what needs my attentino from the threads under you since you're the orchestrator". The playbook's "Asking the user" section ("The user never has to open a thread") has the orchestrator ask a thread's questions and republish its pages from its own session (so answers come back to it), and the thread brief (brief.rs `thread_brief`) tells threads not to ask the user or publish pages themselves.
///
/// CDXC:Coordinators 2026-11-04 DECISION:
/// User, on a form asking about "#407" with no way to open it: "we should always link so the user can check what you're asking about". The playbook ("Work items", under "Your reply": link everything the user could open, in replies and inside questions), the ghostex-visuals skill, `ghostex visual --help`, the agent guide and the thread brief (brief.rs) tell agents to link what a question is about in the question itself; the chat's form and the page kit open those links (packages/gx-chat-core/src/questions/form_links.rs).
///
/// CDXC:Coordinators 2026-10-12 DECISION:
/// User, on question numbers restarting at Q1 in a new form: "save this in the memory for this thread and for the orchestrator skill/instructinos please so users get this too!" The playbook's "Asking the user" section has the orchestrator tag every question Q1, Q2, … and keep counting across the whole conversation (forms, pages, questions asked again, a thread's questions brought to the user), never restarting, so a number always means one question.
///
/// CDXC:Coordinators 2026-10-12 DECISION:
/// User: "when you say 'In progress' but don't share all of the actual in progress tasks this isn't nice because it makes me think some tasks aren't running when they actually are running", and for the threads started this turn: "let's call it 'Kicked off'". Then (2026-10-12), on a thread listed under both: "let's not share same update in 2 places pls". Until work items replaced a coordinator's status sections on 2026-11-10 (see `coordinator_guide_for`), the playbook had a handover list the threads started this turn under Kicked off and every other thread still working (from `ghostex orchestrator status`) under In progress, so each running thread appears exactly once; the Marked handovers note still gives the two their 🛫 and 🔄 markers for every other session.
///
/// CDXC:Coordinators 2026-11-05 DECISION:
/// User: "You need to add to the coordinator playbook to suggest to the user to adopt a thread when it makes sense" (Q1232). The playbook's "Answer, reuse or start" section has it suggest `ghostex coordinator link` for a session whose work it relies on. Two threads ended turns mid-task while a background job ran and looked finished, so the thread brief (brief.rs) tells threads to wait in the background or say the job still runs, and the playbook ("When a report arrives") has the orchestrator read such a thread's chat before it calls the work done.
///
/// CDXC:Coordinators 2026-11-11 DECISION:
/// User: "fam the coordinator playbook is so bloated now. please gimme a new md file with a better version". The playbook is rewritten at half its length (about 3,000 words): ordered by when a coordinator needs each part, one rule in one place, no incident stories, nothing `ghostex coordinator --help` already says. Reviewing it, the user decided two things. (1) "please coordinator shouldn't check stuff. your role is to coordinate more than check stuff. the worker itself should check, or if the user wants you to launch an agent to test or check that's their prerogative, but the coordinator's role is more as a facilitator": the coordinator never re-tests or re-verifies a thread's work itself. The thread checks its own work and reports what it checked and what it could not; the coordinator reads reports with care and passes the caveats on, asks for careful proof in the brief only for dangerous work (security or approvals, a release or anything published to users, a data migration or deletion, a phone app build), and starts a separate thread to review or test for such work or whenever the user asks. Supersedes "a worker's summary is a claim, not proof" and the 2026-11-05 wording that had the coordinator look at every thread's page before publishing it (whoever builds a page looks at it). (2) "please remove all stuff that's only relevant for me (as Ghostex's developer) from the playbook shipped with the app ... users don't care about improving Ghostex. maybe they care about improving that specific coordinator so we can keep suggestions there": the shipped playbook carries no rules or examples from Ghostex's own development and no longer has the coordinator suggest improvements to Ghostex itself (supersedes that part of the 2026-11-05 decision, Q1233); it suggests, in one line of its reply, a change to its own setup that slows the work (its goal, standing instructions, memory notes, a playbook override, how the user asks for things).
///
/// CDXC:Coordinators 2026-10-10 DECISION:
/// User: "let's please rename "Coordinator" to "Orchestrator" everywhere so it's clearer to everyone." The playbook and the guide pointer call the role an orchestrator and name `ghostex orchestrator` verbs; the role file's name on disk and every internal name keep "coordinator".
///
/// The playbook Ghostex ships, which `ghostex coordinator guide` prints.
///
/// CDXC:Coordinators 2026-11-11 WHY:
/// The playbook used to be the skill's own body, so a coordinator held it twice from its first turn: the skill loads it, then the skill sends it to the guide, which prints the same text with the reply format and overrides. Claude Code also attaches an invoked skill again after every compaction, right before the coordinator re-reads the guide, so the copy came back each time. In the user's coordinator transcripts the skill body was 6,000 to 12,000 tokens a load and the playbook's two copies were 9 to 21% of the input cost of the coordinators with fewer than 150 model calls. So the skill (`COORDINATOR_SKILL_MD`) is a short pointer to the guide and the text lives here, built into gxserver with the CLI verbs it names. A user's kept copy of an older full skill still works: it also sends its coordinator to the guide. Older apps refresh the skill from GitHub main and get the pointer too, while their own guide still prints the playbook built into them.
///
/// CDXC:AgentSkills 2026-11-20 DECISION:
/// User (Q4262 "B"): Ghostex's own skills are retired for CLI help. The pointer skill is gone: every coordinator's first line sends it to `ghostex coordinator guide` itself (gx-chat-core `COORDINATOR_GUIDE_LINE`), nothing installs `ghostex-coordinator` any more, and the startup pass removes the copies Ghostex shipped (agent_skills.rs `RETIRED_GHOSTEX_AGENT_SKILL_NAMES`). An app from before this keeps its own copy, since the signed skill list no longer has it.
///
/// CDXC:Coordinators 2026-12-09 DECISION:
/// User (W185): "Please tell the coordinator to never use the native subagents that come with its harness, like Claude Code, Codex, or Antigravity, for example. They come with subagents. We should not use those if we are the coordinator thread. We should use the worker threads in case we need something like this, because worker threads work better with our inbox and with the work items paradigm that we have here." Coordinator 2.16 forbids built-in subagent tools in `playbook.md`, and Ghostex also blocks them at launch and via PreToolUse for coordinators while leaving worker threads and ordinary sessions untouched (coordinators/question_ping.rs).
/// SEE-ALSO: apps/desktop/src/bin/native_modal_demo/new_coordinator.rs (`demo_guide`).
pub const COORDINATOR_PLAYBOOK_MD: &str = include_str!("playbook.md");
/// Verbatim Coordinators v1 playbook kept for existing coordinators until they convert to v2.
pub const COORDINATOR_PLAYBOOK_V1_MD: &str = include_str!("playbook_v1.md");

/// The playbook's chapters, read only when one comes up (`ghostex coordinator guide <chapter>`).
///
/// CDXC:Coordinators 2026-12-04 DECISION:
/// User (Q399 "Lean core"): the playbook a coordinator reads first keeps only what it needs every turn (about 3,400 tokens instead of 10,600), and rare situations (healing a thread, low usage, the full asking rules, work item statuses, start receipts, wide requests, a thread that looks busy after its work, memory verbs) move to chapters the core names and the coordinator reads when that happens. Chapters are not part of the guide's version: changing one sends no "playbook changed" note, since a coordinator reads it fresh each time.
pub const COORDINATOR_PLAYBOOK_CHAPTERS_MD: &str = include_str!("playbook_chapters.md");
/// Verbatim Coordinators v1 chapters kept for existing coordinators until they convert to v2.
pub const COORDINATOR_PLAYBOOK_CHAPTERS_V1_MD: &str = include_str!("playbook_chapters_v1.md");

/// The marker each chapter of [`COORDINATOR_PLAYBOOK_CHAPTERS_MD`] starts with.
const CHAPTER_MARKER: &str = "<!-- chapter: ";

/// Every chapter's name, in the file's order.
pub fn coordinator_playbook_chapter_names() -> Vec<&'static str> {
    coordinator_playbook_chapter_names_for(super::v2_rollout::CoordinatorVersion::V2)
}

pub fn coordinator_playbook_chapter_names_for(
    version: super::v2_rollout::CoordinatorVersion,
) -> Vec<&'static str> {
    let source = match version {
        super::v2_rollout::CoordinatorVersion::V1 => COORDINATOR_PLAYBOOK_CHAPTERS_V1_MD,
        super::v2_rollout::CoordinatorVersion::V2 => COORDINATOR_PLAYBOOK_CHAPTERS_MD,
    };
    source
        .split(CHAPTER_MARKER)
        .skip(1)
        .filter_map(|part| part.split_once(" -->").map(|(name, _)| name.trim()))
        .collect()
}

/// One chapter's text, without its marker; `None` for a name the playbook has no chapter for.
pub fn coordinator_playbook_chapter(name: &str) -> Option<&'static str> {
    coordinator_playbook_chapter_for(name, super::v2_rollout::CoordinatorVersion::V2).or_else(
        || coordinator_playbook_chapter_for(name, super::v2_rollout::CoordinatorVersion::V1),
    )
}

pub fn coordinator_playbook_chapter_for(
    name: &str,
    version: super::v2_rollout::CoordinatorVersion,
) -> Option<&'static str> {
    let wanted = name.trim().to_ascii_lowercase();
    let source = match version {
        super::v2_rollout::CoordinatorVersion::V1 => COORDINATOR_PLAYBOOK_CHAPTERS_V1_MD,
        super::v2_rollout::CoordinatorVersion::V2 => COORDINATOR_PLAYBOOK_CHAPTERS_MD,
    };
    source.split(CHAPTER_MARKER).skip(1).find_map(|part| {
        let (chapter, text) = part.split_once(" -->")?;
        (chapter.trim() == wanted).then(|| text.trim())
    })
}

/// The bundled skill every coordinator works by (the name is written once, in
/// packages/gx-chat-core/src/composer/skill_invocation.rs).
pub const COORDINATOR_SKILL_NAME: &str =
    ghostex_gx_chat_core::composer::skill_invocation::COORDINATOR_SKILL_NAME;

/// The names the coordinator skill had before, oldest first. agent_skills_renamed.rs moves an
/// install under any of them to [`COORDINATOR_SKILL_NAME`], and the guide tells a coordinator
/// whose first message named one of them ([`coordinator_skill_renamed_line`]). To rename the skill
/// again, add the current name here (and its shipped file hashes there).
pub const COORDINATOR_SKILL_OLD_NAMES: &[&str] = &["ghostex-orchestrator"];

/// The line the guide carries under the playbook so a coordinator started before the skill was
/// renamed knows the playbook it was told to read by an old name.
///
/// CDXC:Coordinators 2026-11-11 WHY:
/// A coordinator started before the rename has "Read and adhere to this skill: /ghostex-orchestrator" (or `$ghostex-orchestrator`) as its first message, and that skill is removed at the first start after the update (agent_skills_renamed.rs). Its playbook never depended on the folder: `ghostex coordinator guide` prints it from the app, and the playbook sends it there before its first reply and after every compaction. The line changes the guide's text, so every existing coordinator also gets the "playbook changed" note with its next message (playbook/guide_reads.rs `playbook_update_note`) and reads this line once it runs the guide. No new note text: phone apps already out recognise only the notes they know (packages/gx-chat-core/src/session/appended_notes.rs).
///
/// CDXC:AgentSkills 2026-11-20 WHY:
/// User (Q4262 "B"): the coordinator skill is retired for CLI help, so a coordinator started before that has "Read and adhere to this skill: /ghostex-coordinator" (or an older name) as its first message while the skill is gone. The line now names every name the skill had and says this guide is the playbook; the changed text also gives every coordinator the "playbook changed" note, as at the 2026-11-11 rename.
pub fn coordinator_skill_renamed_line() -> String {
    let old = COORDINATOR_SKILL_OLD_NAMES
        .iter()
        .chain(std::iter::once(&COORDINATOR_SKILL_NAME))
        .map(|name| format!("`{name}`"))
        .collect::<Vec<_>>()
        .join(" or ");
    format!("Your playbook is this guide, `ghostex coordinator guide`. If your first message named a {old} skill, that skill is retired: follow this guide, and don't look for the skill.")
}

/// The session runtime setting that marks an orchestrator as taking its role from the skill
/// (created or promoted since 2026-10-17); the older role channels skip such a session.
pub const COORDINATOR_ROLE_SETTING: &str = "coordinatorRole";
pub const COORDINATOR_ROLE_SKILL: &str = "skill";

/// The session runtime setting `true` on an orchestrator whose first message is only the skill
/// line (a handoff stages its message as a draft instead, an unnamed `create` may carry no task).
/// See `keeps_its_given_title` in title.rs.
pub const COORDINATOR_SKILL_ONLY_START_SETTING: &str = "coordinatorSkillOnlyStart";

/// True when the session takes its orchestrator role from the skill.
pub fn coordinator_role_is_skill(session: &serde_json::Value) -> bool {
    session
        .get("runtimeSettings")
        .and_then(|runtime| runtime.get(COORDINATOR_ROLE_SETTING))
        .and_then(serde_json::Value::as_str)
        == Some(COORDINATOR_ROLE_SKILL)
}

/// The playbook Ghostex ships ([`COORDINATOR_PLAYBOOK_MD`]).
pub fn coordinator_playbook() -> &'static str {
    COORDINATOR_PLAYBOOK_MD.trim_start()
}

/// The verbatim v1 playbook kept for existing coordinators that have not converted yet.
pub fn coordinator_playbook_v1() -> &'static str {
    COORDINATOR_PLAYBOOK_V1_MD.trim_start()
}

/// Shipped playbook for an explicit coordinator version (`V1` or `V2`).
pub fn coordinator_playbook_for_version(
    version: super::v2_rollout::CoordinatorVersion,
) -> &'static str {
    match version {
        super::v2_rollout::CoordinatorVersion::V1 => coordinator_playbook_v1(),
        super::v2_rollout::CoordinatorVersion::V2 => coordinator_playbook(),
    }
}

/// What `ghostex orchestrator guide` prints, and what the older role channels carry: the playbook
/// and then the reply format the Marked handovers setting picks (see `coordinator_guide_for`). The
/// skill holds none of it and sends the orchestrator here.
pub fn coordinator_guide(paths: &GxserverPaths) -> String {
    coordinator_guide_for(coordinator_playbook(), "", paths)
}

/// The heading the user's playbook overrides go under at the end of the guide.
pub const PLAYBOOK_OVERRIDES_HEADING: &str = "## The user's overrides";

/// The line under [`PLAYBOOK_OVERRIDES_HEADING`] that ranks the overrides above the playbook.
pub const PLAYBOOK_OVERRIDES_PRECEDENCE: &str = "The user wrote these overrides for every coordinator. They take precedence over the playbook instructions above: the playbook is general and written for everyone who uses Ghostex, while these overrides are this user's own. Where the two disagree, follow the overrides.";

/// [`coordinator_guide`] for a given playbook and the user's overrides: the playbook in effect for
/// an orchestrator's project (playbook/resolve.rs `resolve_playbook`), then the reply format, then the
/// overrides, last so nothing above outranks them. `ghostex orchestrator guide` prints it. The
/// older role channels, written once for every orchestrator they serve, keep the shipped playbook
/// without overrides; their playbook still sends them to the guide.
///
/// CDXC:Coordinators 2026-11-07 DECISION:
/// User: "Let us actually make people override parts of the original playbook, not edit it ok? So they have a section for overriding any part of the playbook so this way updates still work and all that. we need to add a note that what the user mentions in the override below takes higher precedence than the playbook instructions since the playbook instructions are general while the overrides are specific to the actual current user". Ghostex's playbook is never edited any more; the user's overrides (one text for every coordinator) follow it under their own heading with that precedence line.
/// The reply format a coordinator's guide ends with while Marked handovers is Off (see
/// `coordinator_guide_for`): news in prose.
pub const COORDINATOR_REPLY_FORMAT: &str = "Reply format: keep chat replies to 1-3 short lines; never repeat what the Inbox already shows (In progress, Statuses, Blocked, Pings). Name work in plain words (no bare W<n>). Put every user ask in a ping or page, never plain text only. No marked emoji sections (Marked handovers is Off).";

/// Plain 1-3 sentence reply format for Coordinator v2 sessions (retires legacy v1 emoji handover
/// sections on v2 so replies stop duplicating the Inbox).
///
/// CDXC:Coordinators 2026-12-12 DECISION:
/// User picked `plain-short-replies` (Q1096) on the 74-hour `Ghostex PM v2` audit: v2 coordinators
/// reply in 1-3 plain sentences instead of repeating Inbox buckets under v1 emoji handover
/// sections (`✅ Done`, `🛫 Kicked off`, `🔄 In progress`, etc.). v1 coordinators keep `Marked
/// handovers` unchanged.
///
/// CDXC:Coordinators 2026-12-12 DECISION (Q1 `retire-v1-override-no-emoji`, Q2 `full-quiet-coord`):
/// User on Codex Coordinator v2: "i feel it's sending too much replies in chat" and "also sometimes
/// it sends me random emojis please let's stop this !!". v2 replies never use decorative emojis
/// anywhere in text or headings, reply only `ok` (hidden from chat) on internal worker notes,
/// reports, or peer handoffs that need no user update, and stop echoing Live page links in chat
/// since Ghostex inserts Live page cards automatically.
/// CDXC:Coordinators 2026-12-18 DECISION (Q1123 `inbox-plus-instant-qa`, Q1124 `one-line-ack`,
/// Q1125 `hide-internal-turns` + `stop-needs-you-loop` + `direct-answer-card`):
/// User on Ghostex PM v2: "I want people to not need to read the chat at all, chat should just
/// reply confirming that something was started... the catch should go to pings". Every internal
/// wake stays silent in chat (`ok`), work starts reply in 1 crisp line with any catch in Pings,
/// quick direct factual questions may get a 1-2 line chat reply while answers with steps or
/// research go to Inbox (`ghostex coordinator answer` or Live page), and `Needs you:` / `Done:` /
/// `In progress:` / `Since last time:` chat footers are forbidden.
/// CDXC:Coordinators 2026-12-30 DECISION (Q4005 "It keeps you posted", Q4006 "A short answer"):
/// User, whose messages to coordinators got no answer: "let the coordinator reply a bit more
/// sometimes", then, on how long an answer may be, picked up to four lines and added: "if there's
/// more to explain to the user or images to show etc we must show it in a live page to the user
/// and say in this short answer that a live page is coming explaining things". So a message the
/// user typed always gets a reply, opinions included, and the Inbox no longer takes an answer's
/// place. Supersedes Q1123's "1-2 line" limit and its Inbox-only opinions, and Q1096's three
/// sentences. Reports still get only `ok`: the news from them is the one line Ghostex writes
/// itself (step_lines.rs).
pub const COORDINATOR_V2_REPLY_FORMAT: &str = "Reply format (Coordinator v2): zero decorative emojis anywhere. Every message the user typed gets a reply in chat, never only `ok`, even when reports came in during the same turn. After starting work, reply in 1 short line naming what started (no brief recap, bullet plan, or bare W<n>) and put any catch in Inbox > Pings. A question or a request for your opinion gets the answer and its reason in at most four short lines. When there is more to explain, or pictures to show, that goes on a Live page, and the short answer says that the page is coming. When the user asks how it is going or wants an update, run `ghostex coordinator progress` (it puts a Live page with the progress in the Inbox) and answer at once: where it stands, and that the page is there. On every internal wake (thread report, note, pipeline check, peer message, reminder), never narrate in chat: put user-facing updates in Inbox (`item done`, `coordinator answer`, `item ask`, or `ghostex show`) and reply only `ok` (folded in Quiet View, zero unread dot). Ghostex writes one line per step into your chat itself, from `item now`, `item done` and `coordinator answer`: write those in plain words the user understands, never repeat them in chat. Never write `Needs you:`, `Done:`, `In progress:`, or `Since last time:` sections in chat.";

/// The reply format a coordinator's guide ends with while Marked handovers is Coordinators only or
/// Every session, after the line that names the value ([`coordinator_marked_reply_format`]): what a
/// coordinator does differently, then the note every other session gets under Every session
/// (`MARKED_HANDOVERS_NOTE`), so the two never drift apart.
///
/// CDXC:Coordinators 2026-11-28 DECISION:
/// User, to a coordinator: "For anything that needs me or is blocked YOU MUST HAVE A PING. Please
/// fix this for all coordinators!!!!!" Coordinators wrote ❓ Needs you bullets (top up credits, say
/// "do it" somewhere, pick a colour) with no ask or to-do behind them, so the user had nothing to
/// tap or answer. The old point here ("Write no Needs you section for something that is already an
/// ask in the dock ... Anything else ... still gets its section") pushed exactly the un-asked
/// things into the section. Now every ❓ Needs you and 🛑 Blocked bullet points at an open ping by
/// its tag, and the drift check reminds a coordinator whose reply has either section with no ping
/// open (coordinators/drift.rs). Supersedes the Needs you part of the 2026-11-11 decision below.
///
/// CDXC:Coordinators 2026-12-08 DECISION:
/// User, after a v2 coordinator sent multi-paragraph Done / Kicked off / In progress sections
/// repeating the Inbox ("how to avoid this man... again i get this"): keep the 2026-11-11 marked
/// sections and headings, never drop them, but cap every bullet to one short single-clause line
/// (~15 words max) with no explanatory clauses or spec recaps, and omit status details already
/// shown in In progress, Statuses (Done cards, status pages), Blocked, or Pings.
pub const COORDINATOR_MARKED_REPLY_FORMAT: &str = "Keep chat replies ultra-short (the Inbox is the user's primary view). Use non-empty marked sections, marker + title alone on their line, capitalized bullets below, only for what changed this turn: ✅ Done, 🚀 Shipped, 📣 Comms, 🛫 Kicked off, 🔄 In progress, 📦 Held for release, 🧪 Untested; then ⚠️ Read this, 🛑 Blocked, 💡 Suggestions, ❓ Needs you (last). Hard length cap: one short line per bullet (about 15 words max, single clause; no multi-sentence explanations, background, or spec recaps). Do not repeat what the Inbox already shows: its In progress fold lists started and running threads (keep 🛫 Kicked off to name + tiny phrase, omit the 🔄 In progress section for unchanged running threads); Statuses holds Done cards and status pages (keep ✅ Done to outcome + commit/link); drop any section that only echoes Inbox cards. Point ❓/🛑 bullets at an existing ping tag only (never duplicate page questions or approval cards). Keep ⚠️ Read this to genuine 1-line caveats. Answer the user's own question in a plain section, never under 💡, which is only for unasked ideas (1 short line each). Name work in plain words (no bare W<n>).";

/// The marked reply format with its opening, which says what the user picked: the guide changes
/// with the setting, so a coordinator re-reads it after a change (playbook/guide_reads.rs `playbook_update_note`).
pub fn coordinator_marked_reply_format(setting: MarkedHandovers) -> String {
    let picked = match setting {
        MarkedHandovers::Every => "Every session",
        _ => "Coordinators only",
    };
    format!("Reply format: the user's Marked handovers setting is {picked}, so you mark your replies. {COORDINATOR_MARKED_REPLY_FORMAT}")
}

pub fn coordinator_guide_for(playbook: &str, overrides: &str, paths: &GxserverPaths) -> String {
    coordinator_guide_for_version(
        playbook,
        overrides,
        paths,
        super::v2_rollout::CoordinatorVersion::V1,
    )
}

pub fn coordinator_guide_for_version(
    playbook: &str,
    overrides: &str,
    paths: &GxserverPaths,
    coord_version: super::v2_rollout::CoordinatorVersion,
) -> String {
    let playbook = playbook.trim();
    // CDXC:Coordinators 2026-11-10 DECISION:
    // User (Q2166 "A"): for coordinators the work item cards take over the handover's status
    // sections, while the Marked handovers setting keeps working for every other session. So a
    // coordinator's guide carried one reply format, news in prose (`COORDINATOR_REPLY_FORMAT`),
    // whatever the settings said.
    //
    // CDXC:Coordinators 2026-11-11 DECISION:
    // User, a day later: "why am i back to receiving replies like this, i like bullet points more
    // and headings ... feels like you got rid of the marked handover even though it's still in
    // settings. pls fix this for all coordinator playbooks." Asked which way, they picked
    // "Sections, asks stay in the dock" (Q2406). So the guide picks the reply format from the
    // settings each time it is printed: while Marked handovers (`markedHandovers`) is on, marked
    // sections with bullets (`COORDINATOR_MARKED_REPLY_FORMAT` and the note every other session
    // gets), without a Needs you section for anything that is already an ask in the dock; while it
    // is off, the 2026-11-10 prose format, unchanged. Coordinators answer without markers
    // (`orchestratorPlainReplies`) keeps its meaning as the exception: with it on, coordinators
    // answer in prose even while Marked handovers is on. Supersedes the part of the 2026-11-10
    // decision that took the setting away from coordinators, and the 2026-10-11 rule that
    // coordinators mark whatever the setting says. The guide's version follows its text, so a
    // changed setting reaches every coordinator with its next message (playbook/
    // `playbook_update_note`).
    //
    // CDXC:MarkedHandovers 2026-11-13 DECISION:
    // User (Q2963 "A"): Marked handovers is Off, Coordinators only or Every session, Coordinators
    // only by default, so a coordinator marks its replies unless the user picks Off; Coordinators
    // answer without markers is gone (Off is that now). The marked format's opening names the value.
    // Supersedes the 2026-11-11 reading where coordinators followed the old switch, off by default.
    // SEE-ALSO: server/src/agents/marked_handovers.rs (`coordinator_marks_replies`, the note),
    // server/src/coordinators/playbook.md "Your reply" (says the guide's reply format decides).
    let setting = crate::agents::marked_handovers_setting(paths);
    // Coordinators v2 (Q1096 `plain-short-replies`): retire legacy v1 emoji handover sections on
    // v2 coordinators in favor of 1-3 plain sentences; v1 keeps Marked handovers unchanged.
    let mut guide = if coord_version == super::v2_rollout::CoordinatorVersion::V2 {
        format!("{playbook}\n\n{COORDINATOR_V2_REPLY_FORMAT}\n")
    } else if setting.coordinators() {
        format!(
            "{playbook}\n\n{}\n",
            coordinator_marked_reply_format(setting)
        )
    } else {
        format!("{playbook}\n\n{COORDINATOR_REPLY_FORMAT}\n")
    };
    // While Grok Bot is connected, every coordinator learns `ghostex grokbot notify` here too:
    // Claude coordinators launched with the role file and older Codex ones with the guide pointer
    // never get the launch note that carries it (agents/marked_handovers.rs).
    if let Some(note) = crate::grokbot::agent_note(paths) {
        guide.push_str(&format!("\n{note}\n"));
    }
    let overrides = overrides.trim();
    if !overrides.is_empty() {
        guide.push_str(&format!(
            "\n{PLAYBOOK_OVERRIDES_HEADING}\n\n{PLAYBOOK_OVERRIDES_PRECEDENCE}\n\n{overrides}\n"
        ));
    }
    guide
}

/// Rewrites the first lines still waiting in a chat queue (in any state: it runs at startup, before
/// the queue sends anything, and one left `sending` by the last run is retried) that name an old name of the coordinator skill, in any agent's spelling, to the new name.
/// Returns how many it changed.
///
/// CDXC:Coordinators 2026-11-11 WHY:
/// A coordinator created just before the update keeps its first message in the queue until its agent takes it, and that message named `ghostex-orchestrator`, which the first start after the update removes (agent_skills_renamed.rs). A new coordinator gets no "playbook changed" note before its first guide read (playbook/guide_reads.rs `mark_new_coordinator`), so nothing else would tell it the name. gxserver rewrites such lines at startup, before any queue is sent.
pub fn rename_queued_coordinator_skill_lines(db: &rusqlite::Connection) -> rusqlite::Result<usize> {
    use ghostex_gx_chat_core::composer::skill_invocation::{
        skill_invocation, COORDINATOR_GUIDE_LINE, SKILL_LINE_PREFIX,
    };
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let mut changed = 0;
    // CDXC:AgentSkills 2026-11-20 WHY: the coordinator skill is retired for CLI help (Q4262 "B"), so a first message still queued that names it under any name becomes the guide line every new coordinator gets.
    let names = COORDINATOR_SKILL_OLD_NAMES
        .iter()
        .chain(std::iter::once(&COORDINATOR_SKILL_NAME));
    for old in names {
        // One agent of each spelling: `/name`, `$name`, `/skill:name`, `@name`.
        for agent in ["claude", "codex", "pi", "opencode"] {
            let from = format!("{SKILL_LINE_PREFIX}{}", skill_invocation(old, Some(agent)));
            let to = COORDINATOR_GUIDE_LINE;
            let mut statement = db.prepare(
                "SELECT DISTINCT projectId, sessionId FROM session_chat_queued_prompts
                 WHERE substr(text, 1, length(?1)) = ?1
                   AND (length(text) = length(?1) OR substr(text, length(?1) + 1, 1) IN (char(10), char(13), ' '))",
            )?;
            let sessions = statement
                .query_map(rusqlite::params![from], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            for (project_id, session_id) in sessions {
                let update_session = |conn: &rusqlite::Connection| -> rusqlite::Result<usize> {
                    let next_version = crate::session_chat_queue::bump_queue_version(
                        conn,
                        &project_id,
                        &session_id,
                    )
                    .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
                    conn.execute(
                        "UPDATE session_chat_queued_prompts SET text = ?2 || substr(text, length(?1) + 1), updatedAt = ?3, version = ?6
                         WHERE projectId = ?4 AND sessionId = ?5 AND substr(text, 1, length(?1)) = ?1
                           AND (length(text) = length(?1) OR substr(text, length(?1) + 1, 1) IN (char(10), char(13), ' '))",
                        rusqlite::params![from, to, now, project_id, session_id, next_version as i64],
                    )
                };
                if db.is_autocommit() {
                    let tx = rusqlite::Transaction::new_unchecked(
                        db,
                        rusqlite::TransactionBehavior::Immediate,
                    )?;
                    changed += update_session(&tx)?;
                    tx.commit()?;
                } else {
                    changed += update_session(db)?;
                }
            }
        }
    }
    Ok(changed)
}

/// `text` with an old coordinator skill line at its start (any name the skill had, in any agent's
/// spelling) replaced by the guide line every coordinator gets now; `None` when it has none.
///
/// CDXC:AgentSkills 2026-11-20 WHY:
/// A coordinator created before the update but not started yet keeps its first message in
/// `session_chat_first_messages` (session_chat_first_message.rs), not in the queue the startup
/// rewrite above edits, so its line named the retired skill when Start sent it (Opus review,
/// finding 3). That module rewrites held messages with this at startup and when Start sends one.
pub fn with_current_coordinator_line(text: &str) -> Option<String> {
    use ghostex_gx_chat_core::composer::skill_invocation::{
        skill_invocation, COORDINATOR_GUIDE_LINE, SKILL_LINE_PREFIX,
    };
    let names = COORDINATOR_SKILL_OLD_NAMES
        .iter()
        .chain(std::iter::once(&COORDINATOR_SKILL_NAME));
    for name in names {
        for agent in ["claude", "codex", "pi", "opencode"] {
            let old = format!("{SKILL_LINE_PREFIX}{}", skill_invocation(name, Some(agent)));
            let Some(rest) = text.strip_prefix(&old) else {
                continue;
            };
            if rest.is_empty() || rest.starts_with(['\n', '\r', ' ']) {
                return Some(format!("{COORDINATOR_GUIDE_LINE}{rest}"));
            }
        }
    }
    None
}

/// What a coordinator is handed again when its agent starts a conversation that no longer holds its
/// first message: after `/clear` (Claude, Codex), a compaction, a fresh start of the session, or a
/// change of agent (`switch`).
/// `None` for a start that keeps it (a resume, a fork) and for a fresh start whose first message
/// is still waiting in its queue (a coordinator just created or promoted).
///
/// CDXC:Coordinators 2026-11-11 DECISION:
/// GitHub #570 (aiasV): a Claude coordinator stopped starting threads after `/clear`, because its role came only from its first message ("Read and adhere to this skill: …", the 2026-10-17 decision above) and nothing handed it back. The user chose to fix it now: gxserver knows a session is a coordinator from its own records (the `coordinators` row, which no `/clear` touches), and the agent's SessionStart hook, which Claude and Codex fire with `source` clear, compact, startup, resume or fork, answers a coordinator's clear, compact and fresh startup with this text as hook context: the skill line in the agent's spelling and the guide pointer. It reaches the agent before its next message, once per new conversation, and adds nothing on a resume or fork, whose context still has the first message. It is hook context, not a chat message, so no client draws it. Agents whose hooks cannot add context (Cursor, Grok, Copilot, Pi, OpenCode, Antigravity) are not covered by this.
/// SEE-ALSO: server/src/agents/activity.rs (`coordinator_session_start_context`), server/src/agent_hooks/notify_runtime.rs (prints it in the agent's own SessionStart shape).
pub fn coordinator_role_again(
    db: &rusqlite::Connection,
    key: &super::records::SessionKey,
    family: &str,
    source: &str,
) -> Option<String> {
    let why = match source {
        "clear" => "Your conversation was cleared",
        "compact" => "Your conversation was compacted",
        // Another agent has the chat now (joined_chat/role.rs).
        "switch" => "Another agent had this chat until now",
        "startup" => {
            // A coordinator's first message still on its way says all of this itself.
            let prefix = ghostex_gx_chat_core::composer::skill_invocation::SKILL_LINE_PREFIX;
            let waiting = db
                .query_row(
                    "SELECT 1 FROM session_chat_queued_prompts WHERE projectId = ?1 AND sessionId = ?2 AND substr(text, 1, length(?3)) = ?3 LIMIT 1",
                    rusqlite::params![key.0, key.1, prefix],
                    |_| Ok(()),
                )
                .is_ok();
            if waiting {
                return None;
            }
            "This session started a new conversation"
        }
        _ => return None,
    };
    let is_v2 = super::v2_rollout::is_coordinator_v2(db, key);
    let still = format!("{why}, but this session is still this project's Ghostex coordinator: the user talks only to you, and you hand real work to thread sessions.");
    // The rules themselves come with the next message (playbook/guide_reads.rs `rules_after_compaction`).
    let mut text = if source == "compact" && is_v2 {
        format!("{still} Your threads keep reporting to this session.\n\nYour current rules and memory notes come with the next message you get. Only if you are in the middle of a turn, read them now with `ghostex coordinator guide` and `ghostex coordinator status memory`.")
    } else {
        format!(
            "{still} {}\n\nBefore your next reply, run `ghostex coordinator guide` and follow it for the rest of the session, then `ghostex coordinator status` for your goal, standing instructions, threads and work items. Your threads keep reporting to this session.",
            coordinator_skill_line(family)
        )
    };
    if is_v2 {
        text.push_str("\n\nProject CLAUDE.md/AGENTS.md is omitted on coordinators to keep context slim; worker threads load it automatically, and you can read or rg it only when a specific project rule comes up.");
    }
    if let Some((summary, _)) = super::work::compaction_summary(db, key) {
        text.push_str("\n\n");
        text.push_str(&summary);
    }
    Some(text)
}

/// The line every new orchestrator's first message starts with: "run `ghostex coordinator guide`"
/// (gx-chat-core `COORDINATOR_GUIDE_LINE`); the dialogs show the same line from the same function.
///
/// CDXC:AgentSkills 2026-11-20 DECISION:
/// User (Q4262 "B", then "make sure we don't break stuff"): Ghostex's own skills are retired for CLI help. This supersedes the skill half of the 2026-10-17 decision above: the locked first line stays (same opening, still unremovable), but it sends the coordinator to `ghostex coordinator guide` instead of naming the `ghostex-coordinator` skill, which only pointed there.
pub fn coordinator_skill_line(family: &str) -> String {
    ghostex_gx_chat_core::composer::skill_invocation::coordinator_skill_line(Some(family))
}

/// A new orchestrator's first message: the skill line, then the user's first request when the
/// create carried one.
pub fn orchestrator_first_message(family: &str, first_request: &str) -> String {
    let line = coordinator_skill_line(family);
    match first_request.trim() {
        "" => line,
        request => format!("{line}\n\n{request}"),
    }
}

pub use ghostex_gx_chat_core::protocol::{
    coordinator_agent_families_text, coordinator_agent_family_supported, COORDINATOR_AGENT_FAMILIES,
};

/// The effort `ghostex orchestrator create` starts an orchestrator on when none is named, for the
/// families whose launch takes one: high (CDXC:Coordinators 2026-10-29 DECISION: User: "allow picking medium here but default to high"; Max, Ultra and Ultracode are dimmed since 2026-12-22).
/// SEE-ALSO: `default_orchestrator_effort` in packages/gx-chat-core/src/menus/orchestrator_effort.rs (the dialog and the chat composer).
pub fn default_orchestrator_effort(family: &str) -> Option<&'static str> {
    match family {
        "claude" | "codex" | "antigravity" => Some("high"),
        _ => None,
    }
}

/// The Agent Sync catalog id of a family's own skills folder; `None` for agents that read
/// `~/.agents/skills` themselves (OpenCode).
fn orchestrator_skill_agent(family: &str) -> Option<&'static str> {
    match family {
        "claude" => Some("claude-code"),
        "codex" => Some("codex"),
        "zcode" => Some("zcode"),
        "cursor" => Some("cursor"),
        "grok" => Some("grok"),
        "copilot" => Some("github-copilot"),
        "antigravity" => Some("antigravity-cli"),
        "pi" => Some("pi"),
        _ => None,
    }
}

/// Installs the bundled skill `name` for `family`: one copy in `~/.agents/skills`, written from
/// this build (`skill_md`, `openai_yaml`) when it is missing, and a link in the agent's own skills
/// folder when the agent does not read `~/.agents/skills` itself (the shape Settings installs
/// make). An existing copy is left as it is. Since the skills were retired for CLI help
/// (2026-11-20, Q4262) it is used only for the GBot playbook a chat from an older computer still
/// names in its first message (gbots/skill.rs).
pub fn ensure_bundled_skill_installed(
    paths: &GxserverPaths,
    family: &str,
    name: &str,
    skill_md: &str,
    openai_yaml: &str,
) -> Result<PathBuf, DomainStateError> {
    let home = paths.agent_config_home_dir();
    let canonical = home
        .join(crate::agent_skills::CANONICAL_AGENT_SKILLS_DIR)
        .join(name);
    let install_error = |path: &Path, error: std::io::Error| DomainStateError {
        code: "internalError",
        message: format!(
            "Could not install the {name} skill at {}: {error}",
            path.display()
        ),
    };
    if !canonical.join("SKILL.md").is_file() {
        write_if_changed(&canonical.join("agents").join("openai.yaml"), openai_yaml)
            .map_err(|error| install_error(&canonical, error))?;
        write_if_changed(&canonical.join("SKILL.md"), skill_md)
            .map_err(|error| install_error(&canonical, error))?;
    }
    // Slash-only for a Claude Ghostex didn't start (agent_skills_session.rs).
    crate::agent_skills_session::keep_ghostex_skills_manual_outside_ghostex(home);
    let agent_root = orchestrator_skill_agent(family).and_then(|agent_id| {
        ghostex_agent_sync::agent_catalog(home)
            .into_iter()
            .find(|spec| spec.id == agent_id && !spec.universal)
            .and_then(|spec| spec.skills_dir)
    });
    if let Some(root) = agent_root {
        crate::agent_skills::link_skill_into_agent_root(&canonical, &root.join(name))?;
    }
    Ok(canonical)
}

/// Where gxserver keeps the role file Claude coordinators created before 2026-10-17 load at
/// every launch (their saved command names it).
pub fn coordinator_role_file(paths: &GxserverPaths) -> PathBuf {
    paths
        .root_dir
        .join("coordinators")
        .join("coordinator-role.md")
}

/// Writes the older Claude coordinators' role file when it is missing or out of date, so an
/// upgrade or a change to Marked handovers reaches each of them at its next
/// launch or resume.
pub fn ensure_coordinator_role_file(paths: &GxserverPaths) -> std::io::Result<PathBuf> {
    let path = coordinator_role_file(paths);
    write_if_changed(&path, &coordinator_guide(paths))?;
    Ok(path)
}

/// The pointer Codex coordinators created before 2026-10-17 carry inline
/// (`-c developer_instructions=...`) and ZCode ones get as SessionStart hook context; it sends them
/// to `ghostex orchestrator guide` for the playbook.
pub const GUIDE_POINTER_COORDINATOR_INSTRUCTIONS: &str = "You are a Ghostex coordinator: the user talks only to you, and you hand real work to thread sessions instead of doing it yourself, so you stay free to talk. Before your first reply, and again after any context compaction, run `ghostex coordinator guide` and follow it for the whole session. Run `ghostex coordinator status` at the start of every request.";

fn write_if_changed(path: &Path, content: &str) -> std::io::Result<()> {
    if std::fs::read_to_string(path).ok().as_deref() != Some(content) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, content)?;
    }
    Ok(())
}

/// The custom agent profile an Empryo coordinator created before 2026-10-17 runs as.
pub const EMPRYO_COORDINATOR_AGENT_NAME: &str = "ghostex-coordinator";

/// The line that hands an older Empryo coordinator its role again when its tab lost it.
///
/// CDXC:Coordinators 2026-10-06 WHY:
/// Empryo 3.9.0-beta's interactive app reads neither `--agent` nor `--system` (its argv parser returns early without `--headless`) and ignores hook `additionalContext`, so a launch flag cannot carry the role. The role spike (card agent-bo-95422941) proved the TUI's `/agent <name>` command does: the profile's body joins the tab's system prompt (35,520 to 44,990 characters), and the tab keeps it across `--session` resume. So gxserver writes the playbook as the global profile `~/.empryo/agents/ghostex-coordinator.md`; since 2026-10-17 no new Empryo orchestrator is made, and the supervisor only keeps the line typed into the ones that exist.
/// SEE-ALSO: server/src/server/coordinator_runtime/empryo.rs (`repair_empryo_coordinator_roles`).
pub fn coordinator_role_queued_command(family: &str) -> Option<String> {
    (family == "empryo").then(|| format!("/agent {EMPRYO_COORDINATOR_AGENT_NAME}"))
}

/// Writes the older Empryo coordinators' profile when it is missing or out of date, like the
/// Claude role file. The description keeps Empryo from delegating ordinary tasks to it.
pub fn ensure_empryo_coordinator_agent_file(paths: &GxserverPaths) -> std::io::Result<PathBuf> {
    let hook_paths = crate::agent_hooks::config::HookPaths::from_paths(paths);
    // Empryo 3.9.1 reads global profiles from `<home>/.empryo/agents` on every platform, also on
    // Windows, where its config and hooks live in `%LOCALAPPDATA%\Empryo` (`empryo_home`).
    let path = hook_paths
        .home_dir
        .join(".empryo")
        .join("agents")
        .join(format!("{EMPRYO_COORDINATOR_AGENT_NAME}.md"));
    write_if_changed(
        &path,
        &format!(
            "---\nname: {EMPRYO_COORDINATOR_AGENT_NAME}\ndescription: The Ghostex coordinator role. Ghostex starts a coordinator session with it; never delegate a task to it.\n---\n\n{}",
            coordinator_guide(paths)
        ),
    )?;
    Ok(path)
}

/// The `-c developer_instructions=…` argument a Codex coordinator created before 2026-10-17
/// carries. Marked handovers (agents/marked_handovers.rs) finds it by this exact text to add its
/// note to it.
pub fn codex_developer_instructions_arg(text: &str) -> String {
    let value = serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_string());
    format!(
        "-c {}",
        crate::agents::quote_shell_arg(&format!("developer_instructions={value}"))
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_chat_queue_runtime::ghostex_mark_check::shows;

    #[test]
    fn a_chat_shows_only_the_users_first_request() {
        for family in COORDINATOR_AGENT_FAMILIES {
            shows(&orchestrator_first_message(family, ""), "");
            shows(
                &orchestrator_first_message(family, "Clean up the notes.\n\nStart with 12.13."),
                "Clean up the notes.\n\nStart with 12.13.",
            );
        }
    }
}
