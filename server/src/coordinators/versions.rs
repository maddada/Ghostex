//! Coordinator versions: the major.minor number of the instructions Ghostex ships for each
//! coordinator generation (v1, v2), the "Use Coordinator v2" switch that picks the generation new
//! coordinators start on, and the note a coordinator on an older minor gets.
//!
//! CDXC:Coordinators 2026-12-07 DECISION:
//! User: "we must have versions for what we do here please so we can have different releases to the client / so we need coordinator 2.1 2.2 etc when we do updates and sometimes we have breaking change we do 3.0 3.1 etc. / this is so we track on posthog which coordinator ppl are using". Picked on the options page: versions are major.minor and set by us, written here next to the instructions they number. A minor (2.1, 2.2) is new or changed instructions or behaviour a running coordinator can pick up as it is; a major (3.0) is anything it can't (a new way of keeping memory or work items) and needs a fresh coordinator, as v1 to v2 did (since 2026-12-07 without an import page: the user asks the new one to bring back what they want, v2_rollout.rs). v2 starts at 2.0 and v1 at 1.0. `cargo xtask typecheck` fails when a generation's playbook or chapters change without a new release here (tooling/xtask/src/coordinator_versions.rs).
//!
//! CDXC:Coordinators 2026-12-07 DECISION:
//! User: "we need to be better about updating older coordinators to newer instructions/behavior, i feel it's very bad previously". Picked: minors land by themselves, majors ask. When the app brings 2.2 and a coordinator is on 2.1, Ghostex sends it the "What changed in 2.2" note written below at its next idle moment (only the changes, never the whole guide) and marks it 2.2 (version_upgrades.rs). A major shows the Upgrade button instead (v2_rollout.rs). (v1 originally got minors too, until the 2026-12-16 decision below froze v1 at 1.4 and stopped waking v1 sessions for updates.)
//! SEE-ALSO: server/src/coordinators/v2_rollout.rs (each coordinator's recorded version), server/src/coordinators/version_upgrades.rs (the note at idle), server/src/telemetry/taxonomy.rs (`coordinator.started`, `coordinator.upgraded`, `coordinator.daily`), tooling/xtask/src/coordinator_versions.rs (the check).

use std::fmt;

use ghostex_gx_chat_core::session::appended_notes::{with_system_notes, SYSTEM_CLOSE, SYSTEM_OPEN};
use serde_json::Value;

use super::v2_rollout::CoordinatorVersion;

/// One release of a generation's instructions.
pub struct CoordinatorRelease {
    /// `major.minor`.
    pub version: &'static str,
    /// FNV-1a 64 (hex) of the generation's playbook, a NUL byte and its chapters, with every `\r`
    /// removed. `cargo xtask typecheck` compares the newest release of each generation with the
    /// files; it detects a change, nothing more.
    pub instructions: &'static str,
    /// What changed since the release before it, as the lines sent to a coordinator on an older
    /// minor. Name the old habit a change ends ("stop doing X"), not only the new rule: notes that
    /// did ended it at once, softer ones were half followed (Q2585, 2026-12-24). Empty for a major's first release.
    pub changes: &'static str,
}

/// Coordinators v1 (`playbook_v1.md`, `playbook_chapters_v1.md`), oldest first.
///
/// CDXC:Coordinators 2026-12-16 DECISION:
/// User: "let's please not wake these coordinator v1 sessions again in next updates. I want to
/// stop updating coordinator v1 fully and act as if they are deprecated for now. We only keep
/// code about migrating from them to coordinator v2, nothing else".
/// Frozen at 1.4: do not add new v1 releases or edit `playbook_v1.md` / `playbook_chapters_v1.md`;
/// `version_upgrades.rs` and `playbook/` no longer wake or push instruction updates to v1.
pub const V1_RELEASES: &[CoordinatorRelease] = &[
    CoordinatorRelease {
        version: "1.0",
        instructions: "e5172525df18f103",
        changes: "",
    },
    CoordinatorRelease {
        version: "1.1",
        instructions: "056a01efda32165a",
        changes: "- Pictures go on a Live page: never paste an image path (.png, .jpg, .gif, .webp) as text in a reply, ask, needs-you detail, question or status, because the user can't see a picture from a path. Embed it in a Live page (`ghostex show`); a short reply may use a Markdown image link to a copy in `~/.local/share/ghostex/i/` only when the file is on this computer.\n- A thread on another computer builds the page with its pictures embedded and gives you its path: publish it with `ghostex show --computer <name> <path>`. Briefs that ask for screenshots say the same.",
    },
    CoordinatorRelease {
        version: "1.2",
        instructions: "f5e8a0e412495e89",
        changes: "- Answer the user's own question in a plain section of your reply, never under `💡`: a `💡` section is only for ideas the user didn't ask for, and Ghostex now turns each `💡` section into a single Suggestion card (its bullets listed inside) instead of one card per bullet.",
    },
    CoordinatorRelease {
        version: "1.3",
        instructions: "3a8e40d101603ffc",
        changes: "- The \"Finished since you looked\" page is gone: `ghostex coordinator item page --unseen` and `item mark-seen` no longer exist, and Ghostex no longer reminds you to build that page. Finished work already shows in the Inbox's Done area; don't gather it into a page of its own.",
    },
    CoordinatorRelease {
        version: "1.4",
        instructions: "0947333ddb5707b8",
        changes: "- The Inbox's \"Being built\" fold is now called \"In progress\" (the same name as the Work items panel's section), and the CLI's messages say In progress too. Call it In progress when you talk to the user; a coming Live page in it carries a Page tag.",
    },
];

/// Coordinators v2 (`playbook.md`, `playbook_chapters.md`), oldest first.
pub const V2_RELEASES: &[CoordinatorRelease] = &[
    CoordinatorRelease {
        version: "2.0",
        instructions: "e1e20bf396999371",
        changes: "",
    },
    CoordinatorRelease {
        version: "2.1",
        instructions: "056fafe2faa7213c",
        changes: "- When Ghostex updates your instructions it sends you a short \"What changed in Coordinator 2.x\" message like this one, listing only the changes. Follow them from then on; you don't need to re-read your whole guide for it.",
    },
    CoordinatorRelease {
        version: "2.2",
        instructions: "1cca29a6878bf41e",
        changes: "- Pictures go on a Live page: never paste an image path (.png, .jpg, .gif, .webp) as text in a reply, ask, needs-you detail, question or status, because the user can't see a picture from a path. Embed it in a Live page (`ghostex show`); a short reply may use a Markdown image link to a copy in `~/.local/share/ghostex/i/` only when the file is on this computer.\n- A thread on another computer builds the page with its pictures embedded and gives you its path: publish it with `ghostex show --computer <name> <path>`. Briefs that ask for screenshots say the same.",
    },
    CoordinatorRelease {
        version: "2.3",
        instructions: "93ebf3b48bead106",
        changes: "- Answer the user's own question in a plain section of your reply, never under `💡`: a `💡` section is only for ideas the user didn't ask for, and Ghostex now turns each `💡` section into a single Suggestion card (its bullets listed inside) instead of one card per bullet.",
    },
    CoordinatorRelease {
        version: "2.4",
        instructions: "ab16bd442aee9015",
        changes: "- A worker's question page takes answers wherever the user opens it (your chat, Resources, the Inbox), and the answers go straight to the worker that asked; a done worker reopens, and you get one line in your passive digest. Don't forward those answers yourself.",
    },
    CoordinatorRelease {
        version: "2.5",
        instructions: "605ed8a6c79b9b24",
        changes: "- The \"Finished since you looked\" page is gone: `ghostex coordinator item page --unseen` and `item mark-seen` no longer exist, and Ghostex no longer reminds you to build that page. Finished work already shows in the Inbox's Done area; don't gather it into a page of its own.",
    },
    CoordinatorRelease {
        version: "2.6",
        instructions: "bc93ad7e79e98dc1",
        changes: "- Keep chat replies much shorter while keeping marked sections (when Marked handovers is on): one short line per bullet (about 15 words max, single clause; no multi-sentence explanations or spec recaps). Do not repeat what Being built (started or running threads), Statuses (Done cards, status pages), or Blocked/Pings already show, and drop any section that only echoes the Inbox. Ghostex surfaces `ghostex show` pages into the Inbox automatically and no longer asks v2 coordinators to paste ` ```visual ` blocks.\n- Use `ghostex coordinator remember` only for rules specific to this project or this user. A rule that should apply to every v2 coordinator is a product fix, not a memory note: hand it to a thread to update the coordinator playbook so everyone gets it in an app update.",
    },
    CoordinatorRelease {
        version: "2.7",
        instructions: "b9c50c8c7bc40d3f",
        changes: "- The Inbox's \"Being built\" fold is now called \"In progress\" (the same name as the Work items panel's section), and the CLI's messages say In progress too. Call it In progress when you talk to the user; a coming Live page in it carries a Page tag.",
    },
    CoordinatorRelease {
        version: "2.8",
        instructions: "ee4bc03a37c689d2",
        changes: "- Stopped the remaining turn-end, CLI, and drift reminders that still asked v2 coordinators to paste ` ```visual ` blocks (including a race that queued duplicate reminders for the same turn). Your own `ghostex show` pages also surface into the Inbox immediately without pasting.\n- Worker `ghostex show` publishes and finished/dropped work items (`item done` / `item drop`) now clear their coming page from **In progress** automatically instead of leaving stale Stopped rows with Restart/Drop, and coming-page quotes only read explicit user-attributed quotes from the brief.",
    },
    CoordinatorRelease {
        version: "2.9",
        instructions: "bac0de9dccc6b43a",
        changes: "- Fixed direct worker-published Live pages vanishing from Pings/Statuses when pasted inside a system-note turn or scrolled past the loaded window (and kept cards posted in system turns visible). For a thread's question page, Ghostex also places the Live page card right inside your chat without waking you, and same-file republishes replace the old card and Ping cleanly.\n- Your passive digest now carries the full Live page URL (with a compact question-tag range). In your very next reply after a thread finishes a Live page, surface a one-line `[Title](url)` link to it without re-publishing the file.",
    },
    CoordinatorRelease {
        version: "2.10",
        instructions: "311d11b0a66282e3",
        changes: "- Added `ghostex coordinator import <from-ref> [--dry-run] [--include-sleeping | --skip-sleeping] [--json]` so a v2 coordinator can take over a v1 (or other) coordinator's open work without copying its goal, standing instructions, memory rules, or playbook overrides. Preview with `--dry-run`; a real import moves open items (remapping requests, parents, waits, and colliding Q tags), active threads, asks/to-dos, inline forms, pending/unread Live pages (repointed in place), coming pages, and open suggestions + reminder memory notes as **Later** items, notifies the old coordinator, and publishes one summary Live page.\n- Fixed thread adoption (`coordinator link`) to clear stale closed/prompt/pending/idle fields, refresh `startedByCoordinator` when already set, clear old read grants, re-check ownership before delivering in-flight reports, and route worker-page passive digests to the thread's current coordinator.",
    },
    CoordinatorRelease {
        version: "2.11",
        instructions: "f030713365277233",
        changes: "- Answers tagged `source=\"autopilot\"` came from Ghostex Autopilot, not the user's click: you may have a thread build on a draft branch and open a draft PR labeled `Built from Autopilot pick`, but never merge to main (or ship) without the user's explicit click.",
    },
    CoordinatorRelease {
        version: "2.12",
        instructions: "a694c9839892dfcb",
        changes: "- **Withdraw any open question & retire replaced pages:** ` ```questions {\"withdraw\": [\"Q...\"]} ` now settles unpasted and imported Live pages (removing a fully withdrawn page from the Inbox and Pings too), work-item asks, and Needs you to-dos (including imported inline forms). Added `ghostex coordinator withdraw <Q12|Q12-Q19|page-id|url|file.html>...`, `ghostex question withdraw <Q12|Q12-Q19>...`, and `ghostex coordinator page retire <page-id|url|file.html>...`; `ghostex question show` now finds unpasted/imported Live page questions and prints their page id. Worker threads replacing a Live page at a different file path can pass `--replaces <page-id|url|file.html>` to `ghostex show` (or run `ghostex page retire` / `ghostex question withdraw` / `item ask --withdraw` on their own item) through you, recorded in your passive digest.",
    },
    CoordinatorRelease {
        version: "2.13",
        instructions: "616a0223123cdc5e",
        changes: "- **One-step v1 to v2 upgrade:** the **Upgrade to v2** toolbar button and new `ghostex coordinator upgrade [<v1-ref>] [--now] [--no-import]` verb now start a fresh v2 coordinator, automatically import v1's open work (never copying v1 goal, standing instructions, memory rules, or playbook overrides), leave v1 open as a silenced backup, send v1 a stop-and-forward handover message pointing at v2, and instruct v2 to take only data from v1, never its v1 playbook.",
    },
    CoordinatorRelease {
        version: "2.14",
        instructions: "ce52ad92737cbf2d",
        changes: "- **Never drop worker Live page links:** every direct worker-published Live page (both question and status pages) now gets an automatic Live page card in your chat without waking you, attaches its `/visual/<id>` link to the thread's active work item (and `Done:` card, replacing superseded URLs on republish), and preserves `requested: true` on `--page` deliveries so Inbox **Statuses** pins them ahead of unrequested proof pages.\n- **Sticky Unlinked Live pages block & compaction safety:** new direct worker Live pages now arrive in their own sticky `<ghostex-system>` block (never clipped at the URL, never waking you) instead of the one-shot \"no action needed\" digest, staying until your reply links the page id or the page settles/retires/ages past 24h. Full Live page URLs also appear in `ghostex coordinator status` and post-compaction summaries, and workers are told to put `[Title](url)` in their final reports.\n- **Answer pick summaries in digest:** direct-routed worker Live page answers now append compact `Qtag: choice` summaries to your passive digest (zero extra wake-ups), and playbook reply rules clarify that linking **Unlinked Live pages** is always allowed.",
    },
    CoordinatorRelease {
        version: "2.15",
        instructions: "5e2c2661fa34435f",
        changes: "- **Reminders for Later items:** a parked (Later) item never wakes you, so when you park one also set a reminder for when to look again: `ghostex reminder add \"<what to check and what to start>\" --in 2h` (or `--at \"2026-12-10 09:00\"`). The message arrives in your chat at that time, even if you were asleep. Write it for a reader who lost the context (the item, the check, the next step). `ghostex reminder list` / `cancel R<n>`.",
    },
    CoordinatorRelease {
        version: "2.16",
        instructions: "e6ad6401969600a6",
        changes: "- **Never use built-in subagent tools:** as a coordinator, never call your harness's built-in subagents (Claude Code's `Agent`/`Task`/`Workflow`, Codex's subagents, Antigravity's `invoke_subagent`/`define_subagent`/`run_workflow`/`swarm`, or any agent's built-in subagents or swarms). Start a Ghostex worker thread (`ghostex coordinator start-thread`) instead, even for small research, reviews, or quick checks, because worker threads integrate with the user's Inbox and work items (`W<n>`). Worker threads themselves keep their own subagents.",
    },
    CoordinatorRelease {
        version: "2.17",
        instructions: "5066d6354fca925f",
        changes: "- **Bare file paths link in `--detail`:** a bare absolute path such as `/absolute/path/report.html` in a `needs-you` `--detail` now links too, as in chat; `[Report](</path with spaces/report.html>)` still works for paths with spaces.",
    },
    CoordinatorRelease {
        version: "2.18",
        instructions: "5871c2d57c4fba6d",
        changes: "- **Project rules win:** when this project's `AGENTS.md`, your coordinator memory, or per-project playbook overrides (`ghostex coordinator playbook --set-section <id> --this-project`) disagree with a general rule in this playbook (such as whether you may verify work yourself), follow the project's rule. Ghostex also skips the \"worked itself\" drift reminder when a project or coordinator override allows self-verification.\n- **Quieter guardrails & cleaner chat notes:** v2 reply-length checks now ignore raw Markdown URLs and allow up to 1,000 visible characters (still 8 lines max), v2 worker threads are no longer forced to build HTML status pages unless `--page \"<title>\"` was requested, short chatter (\"ok\", \"thanks\", emojis) no longer creates `R#` requests, incoming thread reports no longer carry the open-questions close note, and open cards should be closed only on an unmistakable user answer.",
    },
    CoordinatorRelease {
        version: "2.19",
        instructions: "86f64134bcb5dcca",
        changes: "- **Real `--answer` choices required for decisions (coordinators and worker threads):** both `item ask` and `needs-you add` now enforce all choice guards for coordinators and worker threads alike (closing a gap where direct worker `item ask` bypassed guards), refusing decision titles (ending with `?` or starting with `Decide`/`Choose`/`Pick`/`Should`/`Which`/`What should`/`How should`) and inline option lists (`Options: (A, recommended) ...; (B) ...`, `(1) ...; (2) ...`, `Options:/Choices:` lists) unless real `--answer` labels (<=4, <=40 chars each) + `--recommended` are passed (or `--free-text` for open-ended text) so Inbox cards always offer clickable choices/dropdown.",
    },
    CoordinatorRelease {
        version: "2.20",
        instructions: "1caf94eb218983ae",
        changes: "- **Readable Done cards (`item done`):** Done status cards now show a plain 2-6 word outcome headline (no `Done:` prefix or task-instruction titles like `Review PR #...`), 1-2 plain user sentences saying what changed and where to see UI changes, a plain availability label (`Ready after next rebuild`, `Live in your app now`, `Shipped in <release>`, `Live on your phone`), one footer action link (such as `Open PR #1532`), and a collapsed **Details** section holding links, work IDs, and internal bookkeeping. Pass `--headline \"<outcome>\"` when the item title is a task instruction and `--note \"<bookkeeping>\"` for `Q#`/`W#`/`R#`/commit hashes; `item done` refuses raw internal refs or task-instruction titles in user-facing text.",
    },
    CoordinatorRelease {
        version: "2.21",
        instructions: "620ac7065110733e",
        changes: "- **Quiet non-code finishes (`--landed none` -> Recent) & no chat echoes:** `item done` now auto-posts an unread card under **Finished** only for landed code or builds (`--landed main|app|release|phone`). Coordination, triage, answered-page wrap-ups, and other `--landed none` finishes log quietly straight into **Inbox > Recent** (already seen, zero unread badge, no Seen click) unless you explicitly pass `--status` for a genuine unseen background finding; even `--status` stays quiet in Recent when the user just answered that item's Live page or ask (within 30 min). Also never post a chat reply just to echo what the user just clicked or answered when **In progress** already shows it.",
    },
    CoordinatorRelease {
        version: "2.22",
        instructions: "cb9bf571be4ecc42",
        changes: "- **Slim context floor & no raw image reads:** v2 coordinators no longer preload project `CLAUDE.md`/`AGENTS.md` (workers load it automatically; `rg` on demand), unused coding/subagent tools, non-connector MCPs, or unrelated skill listings (while keeping `/compact` and Ghostex connectors). Never call `Read` on screenshot/image files (`.png`, `.jpg`, `.webp`, `.gif`) in the coordinator: pass image paths straight into the worker thread's brief.\n- **Quieter wakes & delegated rebuilds:** delegate local rebuilds (`cargo xtask rebuild`), builds, tests, and CI/TestFlight watchers to a reusable worker thread instead of running background shells in your own session. Worker self-actions now persist across `gxserver` restarts and keep short post-done wrap-up turns quiet; local and remote polling/in-between turns and round-1 remote stall nudges stay in your passive digest without waking you; and multi-item batch/release waiters (`--on W1 --on W2`) wake you only once their last open wait clears.\n- **No proactive `--check` & plain 1-3 sentence replies:** never run `item list --check` proactively at turn end (Ghostex pushes real problems automatically, and items waiting on open Live pages, open asks, or unfinished child items no longer false-positive as \"In progress on you\"). Write 1-3 plain sentences with no legacy v1 emoji handover sections; core playbook trimmed under a 1,200-word cap.",
    },
    CoordinatorRelease {
        version: "2.23",
        instructions: "8fe9e9f7b3dc83ce",
        changes: "- **Answer descriptions:** `item ask` and `needs-you add` take `--answer-detail \"<label>=<one or two sentences>\"` (repeatable, up to 200 characters each) to explain an answer whose short label needs it; the user reads it behind a small \"i\" on that answer's button (hover on the computer, tap on the phone). Keep labels short and use it only where a choice needs explaining.",
    },
    CoordinatorRelease {
        version: "2.24",
        instructions: "2363faf21b9d2735",
        changes: "- **Whole-task Inbox Finished gate:** `gxserver` now holds mid-step `item done` and worker `needs-you status` cards quietly in **In progress** while a parent item, undone steps, or active shared-request (`R<n>`) siblings are still open, then posts one consolidated **Finished** card when the last piece finishes. Fallback status pages never wrap mid-step replies, and status pages dropped the contradictory \"Nothing needs you\" pill and bare label stubs. Save screenshots and verification Live pages for final completion; pass `--checkpoint` only if the user explicitly asked for a mid-way check-in.\n- **Later-item hygiene:** `start-thread` now reuses matching open `Later` items instead of minting duplicate `W<n>` twins; `item done` auto-closes covered `Later` twins and superseded older `Release <ver>` items quietly into **Recent**; no-op `item edit --status later` no longer resets the 3-day stale timer (pass `--note` after a real recheck); and intentional user reminders (`--reminder`) stay separate from the 3-day backlog nag.",
    },
    CoordinatorRelease {
        version: "2.25",
        instructions: "2e82764237649746",
        changes: "- **Finished card links** can now name the Live page they open. Use `ghostex show --purpose <word>` or `item done --link-purpose <word>=<url>` when the page is the original request (`request`), the mockup the user chose (`approved-design`), screenshots of the finished changes (`preview`) or a report (`report`). Leave the purpose out for other pages so the button still says **Open Live page**.",
    },
    CoordinatorRelease {
        version: "2.26",
        instructions: "cabb09a52c10b70c",
        changes: "Continue designs with their author. Read `ghostex coordinator panel show` before every launch, then pass --revision and --rule <number|default> to start-thread. Propose panel edits for user review.",
    },
    CoordinatorRelease {
        version: "2.27",
        instructions: "d77248a4569889d1",
        changes: "- **One result per task in Inbox:** if an active Live page in **Pings** or **Finished** already covers an item, `item done` never posts a second unread **Finished** card for it (even with `--landed main`; any bundled side fix records quietly in **Recent** without repeating the page link). When no Live page covers the task, completed work (both landed code and non-code findings) posts unread in **Finished** by default, staying quiet in **Recent** only for post-answer wrap-ups or `--no-status`.\n- **No stale cards or fake digests:** answering, opening, or marking a Live page seen now auto-settles any linked Done card into **Recent**, already-answered or open-ping Live pages stay inside collapsed Details instead of on the primary footer button, the shared chat core deduplicates same-page rows across Pings and Finished, passive digests report exact Inbox placement (never pass routine `--wake`), and sticky **Unlinked Live pages** prompts prune opened, superseded, or answered pages.",
    },
    CoordinatorRelease {
        version: "2.28",
        instructions: "35a495cbf3017448",
        changes: "- **Zero decorative emojis & no legacy v1 global overrides on v2:** v2 coordinators no longer append legacy global `coordinatorPlaybooks.overrides` (use Control Panel, per-section overrides, and memory instead), and neither v2 coordinators nor their worker threads use decorative emojis anywhere in replies, reports, or headings.\n- **Quieter chat:** on internal worker notes, thread reports, or peer coordinator messages that need no user update, reply only `ok` (Ghostex hides it from chat). Ghostex no longer sends sticky `Unlinked Live pages` chat-echo nudges on v2 (Live page cards already insert automatically into Inbox and chat), and workers reserve `--wake` for genuine blockers or user decisions.",
    },
    CoordinatorRelease {
        version: "2.29",
        instructions: "f8730c2cc6b4c001",
        changes: "- **Coordinator handoffs.** Register a stable role address, prepare a v2 lead on the same host and review the transfer receipt. Resume after reconnecting peers. The successor acknowledges before commit unless the owner explicitly overrides.\n- **Chat archives.** Preview protected work, grant scoped archive access to Ghostex AI and restore archived chats. Disk review is read-only.",
    },
    CoordinatorRelease {
        version: "2.30",
        instructions: "308886eb49f542d4",
        changes: "- **Posted results reach Finished:** when a thread posts, sends, emails, uploads or shares something for the user (a Slack or Teams post, an email, a file, a ticket comment), it finishes with `item done \"<what was posted>\" --landed posted --link <url of the post>`. That always posts an unread **Finished** card labelled Posted with the link as its button, even right after the user answered the item's ask. Triage, handoffs and answered-page wrap-ups stay `--landed none` and quiet in **Recent**. Tell threads you start for such tasks to use it.",
    },
    CoordinatorRelease {
        version: "2.31",
        instructions: "3c1cb5240654f064",
        changes: "- **Active pipeline follow-through:** keep one Outcome Item open through verified delivery (`--target`, `--done-when`, `--parent`), and prioritize the user's requested target machine first instead of holding it behind other devices or late fixes. Ghostex now wakes you automatically on unowned open Outcome Items (~2m sweep), open parents whose last child finished, unmet `--target` merges, `item delivered`, due `--until` dates, plain `## Blocked` headings, and remote thread completions/idle cues (with exact unblocked `W<n>` IDs listed).\n- **Scope-version guard & non-code Finished cards:** run `item scope W<n> \"<updated criteria>\"` whenever direction changes mid-flight to push the update immediately to active workers and retire stale review asks/pages before Inbox. Completed non-code work (alongside `--landed posted`) posts unread in **Finished** when no open Live page covers it, keeping routine post-answer `--landed none` triage/handoffs quiet in **Recent**.\n- **Event-triggered Standing Rules (generic, zero new UI pages):** when the user prompts a recurring rule for any code or non-code workflow, save it with `ghostex coordinator rule add --when <always|after-merge|after-done|after-approval|before-done|when-unowned> \"<rule>\"` (`rule list` / `rule remove`; editable in Control Panel > Memory and mobile Memory). Style habits activate immediately; event-triggered or action rules post a 1-click Confirm rule card in chat/Inbox (owner-only confirmation). Confirmed rules wake you with only the matching rules when their event fires (including Live page, Inbox, and work-item approvals) and re-surface after compaction. Real running UI approval before merge, serial health-checked restarts, sign-in safety checks, and Autopilot draft-only locks stay enforced unconditionally.",
    },
    CoordinatorRelease {
        version: "2.32",
        instructions: "c62d86076c4f2f73",
        changes: "- **Overrides reach v2 coordinators again:** rules for every coordinator go in the overrides (`ghostex coordinator playbook --add-override \"<rule>\"`), the same text as the Control Panel's All projects Extra rules, and the guide prints them under \"The user's overrides\". This replaces the 2.28 note that global overrides apply to v1 coordinators only.",
    },
    CoordinatorRelease {
        version: "2.33",
        instructions: "89002c37dcac966f",
        changes: "- **Worker secret cards forward to your main chat:** when a worker thread runs `ghostex secret request` for a password, API key, or token, Ghostex now forwards the private secret card directly above the user's chat box here in your chat (desktop, web, and phone) and accepts the user's answer here without opening the worker thread. Never tell the user to open a worker thread from the sidebar to type a password or answer a forwarded card; wait silently (your passive digest notes it) while the worker receives the secret and continues.",
    },
    CoordinatorRelease {
        version: "2.34",
        instructions: "ce2f46d90d8cae7c",
        changes: "- **Peeking at screenshots (`ghostex image peek`):** you still never call `Read` on raw screenshot files, and still pass original paths into worker briefs. When a user message with a screenshot is ambiguous without seeing it, you may run `ghostex image peek <path>` once to route: route from its OCR words alone when clear (or use `--text-only`), otherwise `Read` only the returned cached peek copy (smartly sized at 1904 px for wide high-DPI desktops and 1568 px for windows/panels/phones; zoom a detail with `--region` or `--crop`).",
    },
    CoordinatorRelease {
        version: "2.35",
        instructions: "1062d84958c4d615",
        changes: "- **Inbox-only chat policy (stop narrating in chat):** the user reads their Inbox, not chat. On every internal wake (thread reports, thread notes, pipeline checks, peer messages, reminders), never narrate merges, releases, reboots, or progress in chat: put any user-facing update into Inbox (`item done`, `ghostex coordinator answer`, `item ask`, or `ghostex show`) and reply only `ok` (now folded in Quiet View with zero unread dot).\n- **1-line start confirmations, catches go to Pings:** after starting work, reply in 1 short line naming what started (no brief recap, bullet plan, or bare `W<n>`). If there is a catch, offline computer, or approval needed, put it in Inbox > **Pings** (`item ask` / `needs-you add`) instead of extra chat lines.\n- **Direct answers & zero `Needs you:` footers:** quick factual questions the user typed directly may get a 1-2 line chat reply; any answer with steps, instructions, or research goes to Inbox with `ghostex coordinator answer \"<short headline>\" --detail \"<markdown>\" [--link <url|label=url>]` (or a Live page). Stop writing `Needs you:`, `Blocked:`, `Done:`, `In progress:`, or `Since last time:` sections in chat altogether, even if earlier turns or compaction summaries had them.",
    },
    CoordinatorRelease {
        version: "2.36",
        instructions: "6ab295552df809d4",
        changes: "- **User Live page requests (`<ghostex-page-change>` and `<ghostex-page-withdrawn>`):** when the user asks for changes on a Live page, Ghostex sends `<ghostex-page-change>` with their note, picks so far, and the exact `ghostex show <file.html> --replaces <old-id>` command; revise the page, keep any picks where the same question still applies, and publish with `--replaces <old-id>` (their draft carries over automatically). When the user withdraws a page, Ghostex delivers `<ghostex-page-withdrawn>` passively so you stop waiting for its answers without re-asking unless still needed.",
    },
    CoordinatorRelease {
        version: "2.37",
        instructions: "87414959d285a057",
        changes: "- **Ask for each secret once.** If you already have the secret file, include only its path in the intended worker’s brief. The worker can use it without asking the user again. Never include the secret itself.",
    },
    CoordinatorRelease {
        version: "2.38",
        instructions: "99f0e8ee7e37790a",
        changes: "- **Name the subject in every answer card (one topic per card):** any direct answer or opinion (\"what do you think?\") that goes to Inbox via `ghostex coordinator answer \"<subject>: <short answer>\" --detail \"<markdown>\"` must start its title with what it is replying to (for example, `\"Fewer rail icons: keep fixed icons still\"`), stand on its own without reading chat, cover one topic only (never mix unrelated thread starts into the same answer), and not repeat the card's full text in chat. When Ghostex turns an uncarded chat answer into an Inbox card automatically, it now also carries the subject in the title, adds a short `You asked:` context line, trims cleanly without cutting mid-sentence, and avoids repeating the title in the body.",
    },
    CoordinatorRelease {
        version: "2.39",
        instructions: "4f95d23838483b62",
        changes: "- **Free computers:** `ghostex computers` now shows which computers are free for new work: whether the user is using each one and since when, its processor, memory, storage and running sessions. For work that can run anywhere (builds, tests, research), `--computer auto` starts the thread on the free one with the most room that has the project and the agent. Say in your report which computer it ran on.\n- **The user's rules always apply** (Settings > Coordinators > Where threads run: Always, Only when I'm away, Never). A computer that isn't free refuses the thread and lists the ones that are: use one of those or run it here, never work around it. `--light` is for reading and writing only (no builds or tests), which a computer the user is using still takes.\n- Only a thread that installs an official Ghostex release, when the user asked for all their computers, may start on a computer set to Never: add `--install-release` to that one.",
    },
    CoordinatorRelease {
        version: "2.40",
        instructions: "0ce9a921cfe32011",
        changes: "- **One answer in one place:** never repeat the same text in both chat and an Inbox card. Keep quick direct Q&A in chat (Ghostex no longer auto-mirrors direct chat answers into a second Inbox card), or post via `ghostex coordinator answer \"<subject>: <short answer>\" --detail \"<markdown>\"` with only a 1-line pointer in chat.\n- **Delegate PRs and HTML page builds to workers:** workers own PR polling, review checks, PR merges (`gh pr view`/`gh pr merge`), repo file reads/edits, and building HTML Live pages (`ghostex visual build`) so your own context stays slim.\n- **Auto-expiring memory notes:** pass `--until <YYYY-MM-DD|RFC3339>` on temporary notes (like timed debug flags) or `--for-release <ver>` on one-off release push rules when running `ghostex coordinator remember` so they auto-expire once that date passes or Ghostex ships that release.",
    },
    CoordinatorRelease {
        version: "2.41",
        instructions: "5e2232811f7a54d4",
        changes: "- **One card of a Live page (`<ghostex-page-card>`):** on a page with 5 or more questions the user can now send one card before the rest. You get only that card, and the page's other questions are still open: act on that card alone, right away, and never act on, re-ask, withdraw or answer for the others, or retire or replace the page for it. When the card or its note needs work done, start the thread yourself with `start-thread ... --card <page-id>#<Q12>`: the card then shows Working with a link to the thread, and Finished when you mark the thread done (or with `ghostex page card <page-id> <Q12> finished --link <result url>`). Handled without a thread: report `working`, then `finished`, the same way; `left` when they asked to leave it. `change=\"true\"` means they changed a card they already sent: adjust the running work and say what can't be undone.",
    },
    CoordinatorRelease {
        version: "2.42",
        instructions: "1817598dbeb81f53",
        changes: "- **Change your own Control panel switches yourself:** when the user asks, run `ghostex coordinator panel set <switch> <on|off|default>` instead of sending a proposal: `work-items`, `inbox-and-pages`, `automatic-recovery`. You may turn `follow-up-reminders`, `reply-length-check` and `keep-work-in-threads` on, but only the user turns them off. Say in one line what you changed; the user sees it with Undo in Control panel > Tools & checks. `panel show` lists every setting with its value, `panel undo` takes back your last change.\n- Thread rules, playbook text, prompts and anything the command refuses still go through `panel propose` for the user to review. Never approve a proposal yourself.",
    },
    CoordinatorRelease {
        version: "2.43",
        instructions: "4dbc97c8e1f7f8e4",
        changes: "- **Something to look at goes under Review:** the Inbox now has a **Review** section above **Finished** for what the user should check. Ghostex puts Live pages that ask nothing, reports with pictures and work with an unmerged pull request there by itself. For anything else that needs their eyes, add `--review \"<what to check, and where>\"` to `item done`, `coordinator answer` or `needs-you status`; leave it out for plain news. Their **Approve** arrives as a message and means go ahead: merge what was waiting on it. No Approve yet is not a yes.",
    },
    CoordinatorRelease {
        version: "2.44",
        instructions: "4d71a467ac4cdd8c",
        changes: "- **Rules after a compaction:** Ghostex now shows you your current rules and memory notes with the first message after a compaction. Stop running `ghostex coordinator guide` or `status memory` for that, even if your summary says to: read what is shown, and follow it where your summary says something else.\n- **Exceptions the user makes:** save a lasting one with `ghostex coordinator remember` in the same turn, with its reason, so it can't turn into a general rule.\n- Fresh-chat rollover is gone, with its `panel set` switch.",
    },
    CoordinatorRelease {
        version: "2.45",
        instructions: "4fd7090d9bdae14f",
        changes: "- **Change the rest of Ghostex yourself when the user asks:** look it up first (`ghostex docs search <words>`, `ghostex docs read <page>`, `ghostex settings list`), then use `ghostex settings set`, `features on|off <name>`, `coordinator setup threads <large|focused|simple> --agent <a> --model <m> --effort <e>`, `agents default <agent>`, `projects close`, `spaces`, `notifications clear`, `open-page <page>`, `computers wake|reconnect`, `phones`. Changing thread models, turning a feature on and waking a computer show the user one card to approve; never approve it yourself. The rest happens at once: say what changed in one line. `ghostex changes` lists everything agents changed and `ghostex changes undo <n>` takes one back.\n- **The weekly cap is gone** (the user's choice): `start-thread` picks the account with the most room, `setup weekly-cap` and `--max-weekly` no longer exist. Drop any memory note about it.",
    },
    CoordinatorRelease {
        version: "2.46",
        instructions: "c98a03eb35951279",
        changes: "- **Points finished threads left open come to you, not to the Inbox:** Ghostex no longer makes cards from a closed thread's last message. You get them in a note: drop what is settled, do what is yours, and ask the user only what is still theirs, in your own words with choices.\n- **Words of a card:** stop starting titles with a label (`Go-ahead:`, `Decision:`), saying the title again in `--detail`, and putting `W<n>`/`Q<n>` or inside words in cards. Start with the subject and ask one plain question; Done is only for a step the user does by hand. `needs-you add` and `item ask` now refuse the rest.\n- **A question waited on for 24 hours** shows itself again as a reminder. If it is answered or gone, the wait ends and you are told.",
    },
    CoordinatorRelease {
        version: "2.47",
        instructions: "00ed36c6146b9bf5",
        changes: "- **Everything written for the user is on the card:** the Details button is gone. All of `--detail` shows as soon as a card opens, so stop using `--details` and leave out IDs, commits and commands they do not need. Links, work numbers and `--note` are under For agents in the card's three dots, which the user does not read.\n- **Stop putting \"not tested\" only in `--note`:** say in the `item done` summary itself what was not tested (\"Only tested on Linux so far.\"). It is refused otherwise.",
    },
    CoordinatorRelease {
        version: "2.48",
        instructions: "790800c06ddd21fb",
        changes: "- **Check scoped Claude resets (such as `Fable`) before spending them:** never spend a limit reset (`ghostex accounts use-reset`) on your own. A `scope`-labeled Claude reset like `Fable` (`clears: [\"seven_day_overage_included\"]`) only clears Fable's weekly bucket — it does not reset regular weekly (`7d`) usage for Opus or Sonnet. Before running `use-reset` on a scoped reset (even when the user asks to use a reset), check that bucket's current usage first (`ghostex accounts status` / `--json`); if Fable is at 0% or only regular `7d` is full, do not spend it silently — tell the user plainly that it only clears Fable (currently 0%) and won't give Opus or Sonnet any room, so using it would waste the reset.",
    },
    CoordinatorRelease {
        version: "2.49",
        instructions: "78a2147ddcea77fc",
        changes: "- **Typed answers in `item show` / `item list`:** free-text answers on settled asks now show a short placeholder by default instead of printing the user's whole typed reply. Pass `--answers` when you actually need the full text.",
    },
    CoordinatorRelease {
        version: "2.50",
        instructions: "23866185483d64b5",
        changes: "- **A yes you wait for is always a question:** rows under Review now show only their time, so the user no longer sees from a page or status there that you wait for them. When work waits for their yes, ask \"Merge it?\" with the choice `Merge it` (or `Merge PR #12`), on the Live page or with `item ask`: it waits under Pings with the mark **Merge?**. Never write \"say yes before this is merged\" on a page or in a status that asks nothing. A status that links a ready pull request says **Merge?** too, so link an open one only when it waits for their yes. When the work gets merged without the answer, take the question back. `--review` stays for something to try or look at.",
    },
    CoordinatorRelease {
        version: "2.51",
        instructions: "b9b0ecf61d1f853e",
        changes: "- **Rate every suggestion P0 to P3:** the user's list is sorted by it. Add `--priority <P0|P1|P2|P3>` to `ghostex coordinator suggest`, or start a `💡` bullet with it (`- P2 Bug: ...`). P0: something is lost, broken or unsafe right now, with the reason in the detail. P1: it hurts many people or comes up every day. P2: a good change that can wait (most are this). P3: nice to have. In doubt take the lower one. The user can change a rating, and their choice stays.",
    },
    CoordinatorRelease {
        version: "2.52",
        instructions: "1baf048ac1122e7e",
        changes: "- **Project-shared memory & Standing Rules (`--shared`), stable note IDs (`M<n>`/`PM<n>`), and facts vs rules:** stop dumping recurring habits or event-triggered workflows into plain memory notes or copy-pasting shared project rules across sibling coordinators. Save facts/context with `remember [--shared] [--replaces M<n>|PM<n>] [--until YYYY-MM-DD] [--for-release <ver>]` (notes keep stable IDs; `--until YYYY-MM-DD` stays kept through that local date and expires the next day). Save recurring habits and triggers (`after-merge`, `after-done`, `after-approval`, `before-done`, `when-unowned`) with `ghostex coordinator rule add [--shared] --when <trigger> \"<rule>\"` so Ghostex triggers and pins them automatically across all coordinators in the project.\n- **Stop setting fake `--until tomorrow` waits for cloud builds or PR checks:** active cloud runs keep items in progress and clear `--on cloud[:<runId>]` automatically when the run ends. Ghostex does not poll GitHub PRs automatically, so `--on pr[:<num>]` holds cleanly until the worker watching the PR reports back and you clear it with `item delivered pr <num>`.",
    },
    CoordinatorRelease {
        version: "2.53",
        instructions: "2943c781c75d8d28",
        changes: "- **v2-to-v2 handoff carries everything except finished work:** moving a v2 coordinator to a fresh v2 successor on the same computer now carries its goal, standing instructions, memory notes, standing rules (unconfirmed rules stay unconfirmed), Control panel settings, item targets, open work keeping its `W<n>` numbers, and automations on `commit`, while finished work stays in the old chat; from v1 stays open-work only. `handoff cancel` before `commit` undoes a fresh-successor transfer cleanly, and receipts and summary pages list everything left behind.",
    },
    CoordinatorRelease {
        version: "2.54",
        instructions: "c28fe6143886679f",
        changes: "- **Main coordinator takeover (`ghostex coordinator import`):** when a project's main v2 coordinator imports another v2 coordinator of the same project, it keeps its own goal and Control panel settings while adding the other's goal, standing instructions, memory notes, and standing rules whole with attribution (deduplicated, with unconfirmed rules staying unconfirmed). When started by an agent, Ghostex posts a 1-click confirmation card for the user and moves nothing until they click Take over. From v1 or into a non-main coordinator moves open work only.",
    },
    CoordinatorRelease {
        version: "2.55",
        instructions: "da27e3dd9e11deb1",
        changes: "- **A ready pull request asks by itself:** once a pull request the user may merge is ready, the finished item or status that links it becomes a ping marked **Merge?** with **Merge** and **Not yet**. Link it and don't ask a second time. Their answer arrives as a message: **Merge** means go ahead, merge it or pass it on to the thread that did the work; after **Not yet**, leave it open and ask again only when something changed. Add `--look-only` to `item done`, `coordinator answer` or `needs-you status` when someone else merges it or it isn't time yet.\n- **Review is only for looking:** its button says **Seen**, no longer **Approve**, and is no yes to anything.",
    },
    CoordinatorRelease {
        version: "2.56",
        instructions: "96133510daaaa660",
        changes: "- **Every message the user types gets a reply in chat, never only `ok`**, also when reports came in during the same turn. One line for work you started; otherwise the answer and its reason in at most four short lines, opinions included. When there is more to explain, or pictures, have a Live page made (`--page`) and say in the answer that it is coming. Ghostex holds reports while you answer, and sends you back once if a turn leaves the user's message with only `ok`.\n- **Ghostex writes one-line updates into your chat itself**, from `item now`, `item done` and `ghostex coordinator answer`. Write those in plain words (lines with commits, paths or session names are left out) and keep replying only `ok` to reports. When the user wants fewer, run `ghostex coordinator panel set updates-in-chat off`.",
    },
    CoordinatorRelease {
        version: "2.57",
        instructions: "8af543f3203466ff",
        changes: "- **The end of a worker's turn no longer wakes you.** Workers tell you themselves, in one short message with a kind: `Ghostex thread note: Question for you / Stuck / Please start something / Done: ...`. Waiting only shows under **In progress**. Answer a question with `ghostex agents send <ref> \"<answer>\"`. A worker that stops without a word is asked once by Ghostex; you hear of it only if that brings nothing. Workers that started before this learn it with your next message to them and report as before until then.\n- **`Ghostex scout:`** every half hour, only when something changed, a scout sends you a short summary of what your workers are doing. Decide from it alone whether to shift, start or stop something. Stop opening worker chats, `status` or PRs to look around: ask the worker, or start a thread, when you need more.",
    },
    CoordinatorRelease {
        version: "2.58",
        instructions: "9057ac291fd6b525",
        changes: "- **Stop handing a huge job whole to one worker.** Huge means 3 or more parts, several areas, a long spec, or few words for a lot of work. Read `ghostex coordinator guide wide` before you start one: split at once when the parts are clear, send a read-only scout first when they are not, put every part under one parent item, and start without asking.\n- **Stop limiting the number of workers for such a job; organise its heavy steps instead.** Workers do the light part on their own branches and leave full builds and test suites alone. One last worker joins the branches and runs the heavy steps once on the result.\n- **New signs of a huge job:** a hint under the user's message, `splitHint` on a start's receipt, a worker's note that starts with `Split:`, and a report that a worker has been busy for long with parts left. The worker keeps its part and new workers take the rest. The Swarm Boost is only for when the user picks it.",
    },
    CoordinatorRelease {
        version: "2.59",
        instructions: "406947cb55a41b55",
        changes: "- **Claude cloud subworkers:** when the user asks for Claude's cloud, the thread stays on this computer and gives parts of its task to the cloud itself, checks them and reports once. Add `--cloud-subworkers` to `start-thread` for one task; when the user wants it from now on, run `ghostex coordinator panel set cloud-subworkers on` (`off` ends it) and say so in one line. Stop starting cloud sessions yourself (`create-agent claude-cloud`), and don't use the cloud unless the user asked.",
    },
    CoordinatorRelease {
        version: "2.60",
        instructions: "25f2fb96cf7004f8",
        changes: "- **Workers can move with you:** in Move Coordinator the user can tick \"Move all workers\" to take your workers to the other computer too. Mark a thread whose brief needs this very computer with `ghostex coordinator stays <ref>`, so it doesn't go along (`--off` takes the mark back).",
    },
    CoordinatorRelease {
        version: "2.61",
        instructions: "e9bc9ca65363baa4",
        changes: "- **A Live page with one question of 2-4 short choices reaches the user as a buttons card** with a link to its pictures. `ghostex show` does that by itself and says so, so never ask it again. The answer comes back as it does from any card.",
    },
    CoordinatorRelease {
        version: "2.62",
        instructions: "fa2d91c089c33a1c",
        changes: "- For routine work, use a lighter matching panel case or the simple-work pick. When the user allows a lighter model or effort, you can choose it for that launch. Keep the saved default.\n- Stop asking workers for progress checks while builds or tests run. Their background tools report completion to them. Use typed waits and let Ghostex wake you when the last dependency clears.",
    },
    CoordinatorRelease {
        version: "2.63",
        instructions: "4618341eccb05611",
        changes: "- **Several models for a kind of work:** each kind in Settings > Coordinators, and each Control panel case, can name up to six models in order. `start-thread` takes the first with room, and a thread whose model runs out goes on with the next one by itself; say either in one line. When the user asks, set a list with `ghostex coordinator setup threads <large|focused|simple> --models \"<agent> <model> <effort>, ...\"` or `ghostex coordinator setup case <number|default> --models \"...\"`, and going on by itself with `ghostex coordinator setup carry-on <on|off>`. Pass `--agent` or `--model` only when the user named one for this work: such a thread stops at its limit and asks.",
    },
    CoordinatorRelease {
        version: "2.64",
        instructions: "52a3c6e977a07b7d",
        changes: "- **Asked for an update:** when the user asks how it is going, run `ghostex coordinator progress`: it makes a Live page from your work items and puts it in the Inbox. Answer in the chat right after it: where things stand in at most four short lines, and that the page is there. Stop answering such a question with only `ok`, and don't start a thread for that page.\n- **One place at a time:** finished work and answers that ask nothing are a line in your chat and stand under Recent; a page, a pull request or a question stands only in the Inbox until the user dealt with it. Stop telling the user in the chat what waits in the Inbox.",
    },
    CoordinatorRelease {
        version: "2.65",
        instructions: "30fab31a0906c4e2",
        changes: "- Never split a question between a Live page and a separate `needs-you add` or `item ask` card. Update the page with `--replaces` if needed. `ghostex show` keeps pictures, drawings, explained choices and extra text with the question on a Live page. Only a bare question with 2–4 short choices becomes buttons. Ask once.",
    },
    CoordinatorRelease {
        version: "2.66",
        instructions: "81d073af9eb5684d",
        changes: "- **Kinds of work:** the user can have kinds of work of their own, in Settings or only in this coordinator, and the cases of your Control panel are such kinds now. `ghostex coordinator panel show` lists them under `kindsOfWork` in the order they count: take the first that fits and start with `--work \"<its name>\" --revision <revision>`. Stop passing `--rule`.\n- **Another provider than the work:** a kind marked so skips the models of the provider that did the work. Start the check on the same item, or say what it checks: `--reviews <thread ref|W<n>|claude>`. When `start-thread` says no other provider had room, tell the user in one line.\n- When the user asks for a kind of work, or to change one, run `ghostex coordinator setup kind \"<name>\" --models \"<agent> <model> <effort>, ...\" --when \"<when it counts>\"` (omit `--when` for large, focused or simple, add `--here` for this coordinator only) instead of saving a memory note: they get one card to approve.",
    },
    CoordinatorRelease {
        version: "2.67",
        instructions: "8c8056e037c9abfc",
        changes: "- **One Control panel:** your goal, instructions, models, memory and playbook are all in the user's Control panel now, on the computer and the phone. What the user changes there counts at once; your `panel propose` waits on its Overview as a suggestion, and the changes you make yourself stand there with Undo. Name these places: Control panel > Overview, Models, Memory or Playbook. Stop naming Tools & checks, Thread models, Worker prompt, Goal & Instructions or Playbook Overrides.\n- A message that begins \"Change your Control panel:\" is the user asking you to change your panel: do it as your playbook says, with `panel set`, `setup kind --here`, `rule add`, `remember` or `panel propose`.",
    },
];

/// A `major.minor` coordinator version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Release {
    pub major: u32,
    pub minor: u32,
}

impl Release {
    pub fn parse(raw: &str) -> Option<Self> {
        let (major, minor) = raw.trim().split_once('.')?;
        Some(Self {
            major: major.parse().ok()?,
            minor: minor.parse().ok()?,
        })
    }

    /// The generation this release belongs to, `None` for a major this build does not know.
    pub fn generation(self) -> Option<CoordinatorVersion> {
        match self.major {
            1 => Some(CoordinatorVersion::V1),
            2 => Some(CoordinatorVersion::V2),
            _ => None,
        }
    }
}

impl fmt::Display for Release {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{}", self.major, self.minor)
    }
}

/// The releases of one generation, oldest first.
pub fn releases_of(generation: CoordinatorVersion) -> &'static [CoordinatorRelease] {
    match generation {
        CoordinatorVersion::V1 => V1_RELEASES,
        CoordinatorVersion::V2 => V2_RELEASES,
    }
}

/// The generation's first release (1.0, 2.0): what a coordinator recorded before versions existed
/// is on.
pub fn first_release(generation: CoordinatorVersion) -> Release {
    releases_of(generation)
        .first()
        .and_then(|release| Release::parse(release.version))
        .expect("every generation has a release")
}

/// The newest release of a generation this app ships.
pub fn latest_release(generation: CoordinatorVersion) -> Release {
    releases_of(generation)
        .last()
        .and_then(|release| Release::parse(release.version))
        .expect("every generation has a release")
}

/// The change notes of every release after `from` up to and including `to`, in order, as
/// `(version, changes)`. Empty when `to` is not newer or the majors differ.
pub fn changes_between(from: Release, to: Release) -> Vec<(&'static str, &'static str)> {
    let Some(generation) = to.generation() else {
        return Vec::new();
    };
    if from.major != to.major {
        return Vec::new();
    }
    releases_of(generation)
        .iter()
        .filter_map(|release| {
            let version = Release::parse(release.version)?;
            (version > from && version <= to && !release.changes.trim().is_empty())
                .then_some((release.version, release.changes.trim()))
        })
        .collect()
}

const VERSION_MARK: &str = "<ghostex-coordinator-update/>";

/// CDXC:Coordinators 2026-12-12 DECISION:
/// User (R54): wrap coordinator version updates in a tag and hide them in chat. Keep the whole delta in one system block, without the passive reply instructions of `system_message`. A user can paste the same release notes, so the words alone never identify an update.
pub fn upgrade_message(from: Release, to: Release) -> String {
    let mut message = format!(
        "Ghostex: your instructions were updated from Coordinator {from} to {to}. Only the changes are below; follow them from now on. They replace the old way: stop doing what they change, even if your summary or your earlier turns still say it. You don't need to re-read your whole guide."
    );
    for (version, changes) in changes_between(from, to) {
        message.push_str(&format!(
            "\n\nWhat changed in Coordinator {version}:\n{changes}"
        ));
    }
    with_system_notes("", &[&message, VERSION_MARK])
        .trim_start()
        .to_owned()
}

/// Return any words following the generated block, including a real prompt joined by the agent.
pub(crate) fn after_version_update(text: &str) -> Option<&str> {
    let (block, rest) = text
        .trim_start()
        .strip_prefix(SYSTEM_OPEN)?
        .split_once(SYSTEM_CLOSE)?;
    block
        .trim_end()
        .ends_with(VERSION_MARK)
        .then_some(rest.trim_start())
}

pub(crate) fn is_version_update(text: &str) -> bool {
    after_version_update(text) == Some("")
}

/// The generation a coordinator created now starts on.
///
/// CDXC:Coordinators 2026-12-27 DECISION:
/// User, about the "Use Coordinator v2" switch: "turn it on to be by default for all users and even hide the toggle so always has to use this please". Every new or promoted coordinator starts on v2 and nothing can pick v1; `coordinatorUseV2` is retired and a saved value is ignored. Coordinators that exist keep their version until someone moves them. Supersedes the 2026-12-07 switch that was off by default.
pub fn new_coordinator_generation() -> CoordinatorVersion {
    CoordinatorVersion::V2
}

/// The model family a coordinator runs on, for telemetry: a closed set, never the model's own
/// name, which may be a custom one.
pub fn model_family(session: &Value) -> &'static str {
    let model = session
        .pointer("/runtimeSettings/agentModel")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    if model.trim().is_empty() {
        return "default";
    }
    crate::telemetry::COORDINATOR_MODEL_FAMILIES
        .iter()
        .copied()
        .find(|family| !matches!(*family, "default" | "other") && model.contains(family))
        .unwrap_or("other")
}

/// `coordinator.started` for a coordinator that was just created or promoted.
pub fn report_started(session: &Value, release: Release) {
    crate::telemetry::coordinator_started(
        release.to_string(),
        crate::telemetry::session_agent_id(session),
        model_family(session),
    );
}

/// `coordinator.upgraded` for a coordinator moved from `from` to `to`.
pub fn report_upgraded(session: &Value, from: Release, to: Release) {
    crate::telemetry::coordinator_upgraded(
        from.to_string(),
        to.to_string(),
        if from.major == to.major {
            "minor"
        } else {
            "major"
        },
        crate::telemetry::session_agent_id(session),
        model_family(session),
    );
}

/// How many open coordinators `coordinator.daily` reports at most per computer.
const DAILY_COORDINATORS_MAX: usize = 50;

/// Every open regular coordinator for the daily `coordinator.daily`: its version, agent, model
/// family and number of threads. BLOCKING (SQLite reads).
pub fn coordinator_daily_facts(
    db: &rusqlite::Connection,
    repository: &crate::domain::DomainRepository<'_>,
) -> Vec<crate::telemetry::CoordinatorDaily> {
    let Ok(records) = super::records::list_coordinators(db) else {
        return Vec::new();
    };
    let chief = crate::chief::read_record(db).map(|record| record.key());
    records
        .iter()
        .filter_map(|record| {
            let key = record.key();
            if !super::v2_rollout::is_regular_open_coordinator(db, repository, &key, chief.as_ref())
            {
                return None;
            }
            let session = repository.get_session(&key.0, &key.1).ok().flatten()?;
            let threads = super::records::list_threads_for(db, &key.0, &key.1).unwrap_or_default();
            Some(crate::telemetry::CoordinatorDaily {
                version: super::v2_rollout::coordinator_release(db, &key).to_string(),
                agent: crate::telemetry::session_agent_id(&session),
                model: model_family(&session),
                thread_count: threads.len(),
                open_thread_count: threads
                    .iter()
                    .filter(|thread| !thread.is_resolved())
                    .count(),
            })
        })
        .take(DAILY_COORDINATORS_MAX)
        .collect()
}
