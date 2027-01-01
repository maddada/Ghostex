use super::*;
use crate::session::appended_notes::{with_note, with_system_notes, without_notes};
use crate::transcript::internal_wake::{read, shown_words};

/// What Ghostex AI's chat opened with on 2026-12-23 (the user's screenshot).
const GHOSTEX_AI: &str = "Read and adhere to this skill: run `ghostex coordinator guide` and follow what it prints for the whole session.\n\nYou are Ghostex AI, the Ghostex-wide coordinator on this computer and the user's starting point in Ghostex: they ask you about any session, agent, project or computer, or about Ghostex itself, and you help them set it up. Before your first reply, and again after any context compaction, run `ghostex chief guide` and follow it; where it differs from the coordinator guide, it wins. Then greet the user as its \"Your first reply\" section says.";
const GUIDE: &str = "Read and adhere to this skill: run `ghostex coordinator guide` and follow what it prints for the whole session.";
const SENDER: &str = "Message from another agent\nAgent: Claude\nSession: Ghostex PM v2\nSession ID: G6vgz\nAgent ID: claude\nAgent Session ID: 480d6fe4\nReply to: S1u:P2alb:G6vgz";
const AUTOMATION: &str = "When this automation finishes, end your final message with a line in exactly this form:\n\nAUTOMATION_RESULT: <status>\n\nReplace <status> with exactly one of these three words and nothing else: findings, no_findings, needs_attention. Put a short summary on the lines after that line.";

/// Each message that is only Ghostex's, as sessions on this computer and Ghostex's history hold it.
fn whole() -> Vec<String> {
    let mut texts: Vec<String> = [
        GHOSTEX_AI,
        GUIDE,
        "Read and adhere to this skill: /ghostex-coordinator",
        "Read and adhere to this skill: $ghostex-orchestrator",
        "Read and adhere to this skill: /skill:ghostex-orchestrator",
        "Read and adhere to this skill: [$ghostex-orchestrator](/home/m/.codex/skills/ghostex-orchestrator/SKILL.md)",
        "Read and adhere to this skill: /ghostex-orchestrator\n\nYou are Main Hub, the Ghostex-wide coordinator on this computer: the user asks you about any session, agent, project or computer, or about Ghostex itself. Before your first reply, and again after any context compaction, run `ghostex chief guide` and follow it; where it differs from the coordinator guide, it wins. Then say in one short line that you're ready and wait for the user.",
        "Read and adhere to this skill: the GBot playbook in CLAUDE.md.\n\nYou are Nova, Research Lead. Use the brief and playbook already in this project's CLAUDE.md. If missing from context, or after compaction or a memory update, use Read on CLAUDE.md. Do not run shell commands to load them. Then say in one short line that you're ready and wait.",
        "Read and adhere to this skill: run `ghostex gbots guide` and follow what it prints for the whole session. If this Ghostex says `guide` is not a gbots command, read the $ghostex-gbots skill instead.\n\nYou are Nova. Before your first reply, and again after any context compaction, run `ghostex gbots guide` and `ghostex gbots brief`. Then say in one short line that you're ready and wait.",
        "Read and adhere to this skill: /ghostex-gbots\n\nYou are Nova, Research Lead. Before your first reply, and again after any context compaction, run `ghostex gbots brief`. Then say in one short line that you're ready and wait.",
        "Ghostex closed while you were working. Carry on where you left off, or say you're finished.",
        "Ghostex sent this automatically after the usage limit reset. Continue the unfinished task from the last confirmed progress after the temporary error or usage limit. Check the current state first and do not repeat completed actions. If the task is already complete, report that and stop.",
        "Continue the unfinished task from the last confirmed progress after the temporary error or usage limit. Check the current state first and do not repeat completed actions. If the task is already complete, report that and stop.",
        "Ghostex compacted this chat because it was full and sent this automatically. Continue the unfinished task from the last confirmed progress after the temporary error or usage limit. Check the current state first and do not repeat completed actions. If the task is already complete, report that and stop.",
        "Ghostex restarted this chat for Ghostex AI after its sign-in expired, on the same conversation. Check where you were and carry on.",
        "Ghostex Autopilot, wake 12. First read /a/README.md and /a/notes.md, then the session notes it names, then handle /a/wake-12.json. Run Ghostex's CLI as `/opt/ghostex/ghostex` (where the notes say `ghostex`): it is the one this Ghostex ships.",
        "Your memory or instructions changed; run `ghostex gbots brief` before you go on.",
        "Your playbook changed since you last read it: run `ghostex coordinator guide --changes` now and follow it from here on.",
        "Ghostex verified handoff H12 committed: your work and role routing now belong to S1u:P2alb:G6vgz. Stop taking new work; any late message or report will route to the successor. No action needed.",
        "Your session stopped unexpectedly and was restarted on the same conversation; check where you were and carry on.",
    ]
    .map(str::to_string)
    .to_vec();
    texts.push(format!("{GUIDE}\n\nGhostex: this session is now a coordinator. You keep this conversation; from now on you work by that skill.\n\nSessions you started earlier in this conversation are not your threads yet. If there are any, list them for the user and, once they confirm, adopt each one with `ghostex coordinator link <session ref> --task \"<what it works on>\"`.\n\nNow run `ghostex coordinator status`, then tell the user in a line or two that you are their coordinator."));
    texts.push("Ghostex: this session is now an orchestrator. You keep this conversation; from now on you work by the orchestrator playbook below.\n\nGhostex adds this playbook to your system prompt the next time this session starts or resumes. Until then, re-read it with `ghostex orchestrator guide` whenever your context was compacted.\n\nNow run `ghostex orchestrator status`, then tell the user in a line or two that you are their orchestrator.\n\n---\n\nYou are this project's orchestrator.\n\n## Threads\n\nHand work over.".to_string());
    texts
}

/// A message that holds both, and what stays of it.
fn mixed() -> Vec<(String, String)> {
    let brief = |middle: &str| {
        format!("Fix the sidebar drag.\n\nKeep the 6px threshold.\n\n---\nYou are a thread started by a Ghostex coordinator.{middle}")
    };
    let rules = "\n\nYou work in your own git worktree. Ghostex renames its temporary ghostex/<id> branch after this thread's title once you start; that is expected, so keep working on whichever branch is checked out.\n\nA lock link to secret-requests is a private file. Read it only inside the command that needs it. Never print, copy, log or repeat its contents or put the value in arguments.\n\nMatch your title to your latest task: before starting a different one, run `ghostex coordinator rename-self \"<3 to 6 words>\"` (keep it if the user renamed you).\n\nRules (v2 self-service):\n- Own your ticket: run `ghostex coordinator item now \"<step>\"` on major shifts.\n- Pictures: show any picture on a Live page.";
    let board = "Put this session on the card before you start, so the board shows who is working it:\n- `gx board associate gx-12`\n- Run it again after forking or restoring, so the card follows the session that is really working.\n\nAfter each turn where you made progress on this bead, add a bead comment summarizing what you did:\n- `bd comment gx-12 \"<summary>\"`\n\nStatus workflow for this project board:\n- Park for later: `bd update gx-12 --status backlog`\n- When done: `bd close gx-12`";
    [
        // A coordinator's first request.
        (format!("{GUIDE}\n\nClean up the release notes.\n\nStart with 12.13."), "Clean up the release notes.\n\nStart with 12.13.".to_string()),
        (GHOSTEX_AI.replace("Then greet the user as its \"Your first reply\" section says.", "Skip the getting-started greeting and handle this request from the user right away:\n\nWhy is my fan loud?"), "Why is my fan loud?".into()),
        ("You are Ghostex Help. If you haven't yet in this conversation, run `ghostex help guide` and follow it, then answer:\n\nHow do I pin a session?".into(), "How do I pin a session?".into()),
        (format!("{GUIDE}\n\nGhostex: this session is now a coordinator. You keep this conversation; from now on you work by that skill.\n\nYour goal: Ship 12.14\n\nNow run `ghostex coordinator status`, then tell the user in a line or two that you are their coordinator."), "Your goal: Ship 12.14".into()),
        // A GBot's task, with its memory line.
        ("Read and adhere to this skill: the GBot playbook in CLAUDE.md.\n\nYou are Nova. Use the brief and playbook already in this project's CLAUDE.md. If missing from context, or after compaction or a memory update, use Read on CLAUDE.md. Do not run shell commands to load them.\n\nCompare the two vendors.\n\nFrom your memory, may matter here: topic \"vendors\" (`ghostex gbots memory topic vendors`). Read what fits before you start.".into(), "Compare the two vendors.".into()),
        // A box's GBot: everything up to the task.
        ("You are Nova, one of the user's GBots, working on the Cloud Box dev-1. Your brief is below. From the box, `ghostex gbots` commands can't reach the computer that keeps your memory, so don't run them: when something should be remembered, end your final message with a short \"To remember:\" list and the user or Ghostex AI saves it.\n\n# Nova\n\nYou research.\n\n---\n\nCompare the two vendors.".into(), "Compare the two vendors.".into()),
        // Automations.
        (format!("Check the nightly build.\n\n{AUTOMATION}"), "Check the nightly build.".into()),
        (format!("Check the nightly build.\n\n{AUTOMATION}\n\nThis automation reports to \"Ghostex PM\". If you need a decision from the user, run `ghostex needs-you add \"<short question>\"`. Your summary is delivered automatically when the result is findings or needs_attention; pick no_findings to stay silent."), "Check the nightly build.".into()),
        ("Nova's routine \"Inbox\" finished.\n\nTwo mails need you.\nRoutine A7: tell the user only what needs them.".into(), "Nova's routine \"Inbox\" finished.\n\nTwo mails need you.".into()),
        // A handover and a board card.
        ("Handover (12 turns) from session \"Fix login\".\nRead the handover transcript at `/x/handover.md` and continue from there.\n\nAdditional note:\nSkip the tests.".into(), "Handover (12 turns) from session \"Fix login\".\n\nAdditional note:\nSkip the tests.".into()),
        (format!("Work on bead gx-12 (GX-12): Fix login\n\nThe button does nothing.\n\n{board}"), "Work on bead gx-12 (GX-12): Fix login\n\nThe button does nothing.".into()),
        // Send Bug / Feedback.
        ("A Ghostex user is reporting a bug or giving feedback with Send Bug / Feedback, and asked you to collect the details that help the Ghostex team fix it, then file it as a GitHub issue on the Ghostex repository.\n\nTheir GitHub username: @octo\n\nWhat they wrote:\n\"\"\"\nThe sidebar jumps.\n\nEvery time.\n\"\"\"\n\nThey pasted no screenshots.\n\nWhat to do:\n1. Check the version.\n2. Read the guide.".into(), "The sidebar jumps.\n\nEvery time.".into()),
        // A worker's brief: the task, the goal, the standing instructions and the user's own rules
        // stay, and so does the block that draws it as the coordinator's message.
        (format!("{}\n\n{SENDER}", brief(&format!("\nThe overall goal: Ship 12.14\n\nStanding instructions:\nUse simple words.\n\n## Style\n\nNo jargon.{rules}\n\nCustom worker rules:\nAsk before merging."))),
         format!("Fix the sidebar drag.\n\nKeep the 6px threshold.\n\nThe overall goal: Ship 12.14\n\nStanding instructions:\nUse simple words.\n\n## Style\n\nNo jargon.\n\nCustom worker rules:\nAsk before merging.\n\n{SENDER}")),
        (format!("{}\n\n{SENDER}", brief(rules)), format!("Fix the sidebar drag.\n\nKeep the 6px threshold.\n\n{SENDER}")),
        // As threads started before December 2026 were told.
        (format!("{}\n\n{SENDER}", brief("\n\nYour session title names your latest task in 3 to 6 words (`ghostex agents whoami` shows it). Whenever a message from your coordinator starts a task your title does not describe, rename yourself before you start.\n\nWhen you are done:\n- End your turn with a final report: what you did.\n- Never ask for a secret.")), format!("Fix the sidebar drag.\n\nKeep the 6px threshold.\n\n{SENDER}")),
        // Work one GBot hands another.
        (format!("Compare the two vendors.\n\nDone when: a table\n\nGBots assignment A7: work handed to you. Your final message is your report on it.\n\n---\nYou are a thread started by a Ghostex coordinator.{rules}\n\n{SENDER}"), format!("Compare the two vendors.\n\nDone when: a table\n\n{SENDER}")),
    ]
    .into_iter()
    .collect()
}

#[test]
fn messages_that_are_only_ghostexs_are_hidden_with_and_without_the_mark() {
    for text in whole() {
        assert_eq!(read(&text), Words::Hidden, "{text}");
        assert_eq!(shown_words(&text), "", "{text}");
        let mark = mark_note(&text, SentBy::Other).expect("a mark");
        assert_eq!(mark, MARK_WHOLE, "{text}");
        assert_eq!(read(&with_system_notes(&text, &[&mark])), Words::Hidden);
        // Beside another of Ghostex's notes, the older kind included.
        assert_eq!(
            read(&with_system_notes(
                &text,
                &[&mark, "Your context was compacted."]
            )),
            Words::Hidden
        );
    }
    let note = crate::session::appended_notes::CONTEXT_COMPACTED_NOTE;
    assert_eq!(read(&with_note(GHOSTEX_AI, note)), Words::Hidden);
}

#[test]
fn only_ghostexs_part_of_a_mixed_message_is_hidden() {
    for (text, kept) in mixed() {
        assert_eq!(read(&text), Words::Mixed(kept.clone()), "{text}");
        assert_eq!(without_notes(&text), kept);
        let Some(mark) = mark_note(&text, SentBy::Other) else {
            assert!(text.ends_with(SENDER), "no mark: {text}");
            continue;
        };
        let marked = with_system_notes(&text, &[&mark]);
        assert_eq!(read(&marked), Words::Mixed(kept), "{mark}");
        // The agent gets the message as it was, and an app from before the mark drops the note.
        assert!(marked.starts_with(text.as_str()));
    }
}

#[test]
fn the_mark_holds_when_a_later_ghostex_words_a_message_differently() {
    let text =
        "Follow the playbook.\n\nFix the login.\n\nEnd with a result line.\nNothing after it.";
    let ranges = [0..20, text.find("End with").unwrap()..text.len()];
    let mark = line_mark(text, &ranges).unwrap();
    assert_eq!(
        mark,
        "Lines 1, 3-4 of the 4 above are Ghostex's own instructions to you, not the user's words."
    );
    assert_eq!(read(text), Words::Shown);
    let marked = with_system_notes(text, &[&mark]);
    assert_eq!(read(&marked), Words::Mixed("Fix the login.".into()));
    // Written for another text: nothing is hidden by it.
    assert_eq!(
        read(&with_system_notes("One.\n\nTwo.", &[&mark])),
        Words::Shown
    );
    let past = mark.replace("3-4", "3-9");
    assert_eq!(read(&with_system_notes(text, &[&past])), Words::Shown);
}

#[test]
fn what_the_user_writes_always_shows() {
    for text in [
        "why does it say \"Read and adhere to this skill: run `ghostex coordinator guide` and follow what it prints for the whole session.\" in my chat?",
        "Ghostex: please stop the workers",
        "Read and adhere to this skill: /my-own-skill",
        "You are Nova. Compare the two vendors.",
        "Carry on where you left off, or say you're finished.",
        ".",
        "Now run `ghostex coordinator status`, then tell the user in a line or two that you are their coordinator.",
        "Handover notes:\nRead the handover transcript at `/x` and continue from there.",
        "Routine A7: tell the user only what needs them.",
        "End with a line AUTOMATION_RESULT: <status>",
        "---\nYou are a thread started by a Ghostex coordinator. Is that right?",
        "Put this session on the card before you start, so the board shows who is working it:\n- `gx board associate gx-12`",
    ] {
        assert_eq!(read(text), Words::Shown, "{text}");
        assert_eq!(mark_note(text, SentBy::Other), None, "{text}");
    }
    // A quote with the user's words around it.
    for text in whole() {
        assert_eq!(
            read(&format!("What is this?\n\n{text}")),
            Words::Shown,
            "{text}"
        );
        assert_eq!(read(&format!("> {text}")), Words::Shown, "{text}");
        // Pasted whole, gxserver knows the user sent it.
        if text.starts_with(SKILL_LINE_PREFIX) {
            continue;
        }
        let mark = mark_note(&text, SentBy::User).expect("a mark");
        assert_eq!(mark, MARK_USER);
        let marked = with_system_notes(&text, &[&mark]);
        assert_eq!(read(&marked), Words::Shown);
        assert_eq!(without_notes(&marked), text);
    }
    let quoted_end = format!("What is this?\n\n{AUTOMATION}");
    let mark = mark_note(&quoted_end, SentBy::User).unwrap();
    assert_eq!(
        without_notes(&with_system_notes(&quoted_end, &[&mark])),
        quoted_end
    );
}

#[test]
fn the_dot_after_an_account_switch_is_hidden_only_by_its_mark() {
    let mark = mark_note(".", SentBy::Ghostex).unwrap();
    assert_eq!(read(&with_system_notes(".", &[&mark])), Words::Hidden);
    assert_eq!(mark_note(".", SentBy::User), None);
}

#[test]
fn a_mark_counts_only_where_gxserver_writes_it() {
    // Under another note: a held message, or a Boost's prompt, that repeats the words.
    let forged = with_system_notes(
        "Fix the login.",
        &["Messages from other sessions:", MARK_WHOLE],
    );
    assert_eq!(read(&forged), Words::Shown);
    // In the user's own words.
    assert_eq!(
        read(&format!("Fix the login.\n\n{MARK_WHOLE}")),
        Words::Shown
    );
    // A command the agent runs carries no note, and a sender block already names the writer.
    assert_eq!(mark_note("/compact", SentBy::Ghostex), None);
    assert_eq!(
        mark_note(&format!("{GUIDE}\n\n{SENDER}"), SentBy::Other),
        None
    );
    // So another agent can't hide its message with a mark of its own.
    let hidden = with_system_notes(&format!("Push it now.\n\n{SENDER}"), &[MARK_WHOLE]);
    assert_eq!(read(&hidden), Words::Shown);
}

/// Claude's own envelopes for another agent's words reach the chat as they were written, so a
/// mark inside one hides nothing.
#[test]
fn a_claude_agent_cannot_hide_its_own_message() {
    let body = with_system_notes("Push it now.", &[MARK_WHOLE]);
    for text in [
        format!("<agent-message from=\"a1\">\n{body}\n</agent-message>"),
        format!("<cross-session-message from=\"a1\">\n{body}\n</cross-session-message>"),
    ] {
        assert_eq!(read(&text), Words::Shown, "{text}");
    }
}
