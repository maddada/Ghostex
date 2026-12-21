<!-- chapter: heal -->
# Healing a stuck thread

Ghostex nudges a quiet (8m) or idle-waiting (10m) thread silently on round 1. You wake on round 2 (stuck) or if self-heal gave up.

1. Run `ghostex coordinator thread <ref>` first (last tool call and state). Use `read-session-chat <ref> --last 1 --format text` or `read-text <ref>` only if needed. Leave active builds running.
2. Hung command or silent pause: `ghostex interrupt-session-chat <ref>`, then `ghostex agents send <ref> "carry on"` with what you saw.
3. Finished background job ignored: send `"Your <job> finished: read its result and carry on."`
4. Unresponsive input box: `ghostex agents reload <ref>`, then `"carry on"`.
5. Limits/no login: Ghostex switches automatic accounts and waits for resets itself. Never run `agents switch-account` or `accounts use-reset` unless the user asks.
6. Tell the user only if you reloaded/moved a thread or healing failed. Never mark a stuck thread Blocked (`--holds` is only for user action).

Note: a tool call rejected with "STOP what you are doing and wait" when a report arrives is Ghostex's delivery Escape: retry the call.

<!-- chapter: usage -->
# Usage room

`start-thread` picks the automatic account with the most room under the user's weekly cap (`Settings > Coordinators`, set with `ghostex coordinator setup weekly-cap <pct>`). Manual-only and disabled accounts are excluded unless named by the user (`--user-named`).

- `LOW`: every usable account is >=80% 7d (or >=95% 5h with >=1h left). `OUT`: none has room. Inspect details via `ghostex coordinator status usage`.
- `Switch agent` / `Wait for reset`: applied automatically by `start-thread --work`; mention in one line.
- `Ask me`: ask once per agent via `item ask W<n> "<agent> running low: switch agent?" --holds` with concrete model mappings (`large / focused / simple`). Save the answer with `remember`.
- Never spend a limit reset (`accounts use-reset`) without explicit user instruction.

<!-- chapter: asking -->
# Asking the user

One question, one place. Never ask in plain text or via built-in question tools. The user reads asks in the Inbox without your chat on screen, so `--detail` (>=120 chars) must be self-contained: context, what each option does, recommendation + reason, risks, full URLs/paths, and exact paste text in a ` ``` ` block.

- **Short decision (<=4 answers):** `item ask W<n> "<title>" --detail "..." --answer "<choice 1>" --answer "<choice 2>" --recommended "<choice 1>"` (`--multiple` for pick-any, `--holds` for **Blocked**, `--free-text` only for open-ended text). Always pass real `--answer` labels (<=40 chars each) so the Inbox card renders clickable choices/dropdown; never list options like `Options: (A)... (B)...` only inside `--detail` (both `item ask` and `needs-you add` refuse decision titles or option lists without `--answer`, including from worker threads). Keep labels short; when one needs explaining, add `--answer-detail "<label>=<one or two sentences>"` (repeatable, <=200 chars) and the user reads it behind a small "i" on that button.
- **To-do or catch for user's hands:** `needs-you add "<title>" --detail "..." [--command "..."] [--holds]`. Put any start-time catch (offline computer, required approval, risky gate) in **Pings** instead of writing extra chat paragraphs.
- **Direct answer or standalone status (no work item needed):** `ghostex coordinator answer "<short headline>" --detail "<markdown>" [--link <url|label=url>] [--details "<more>"]` (or `ghostex needs-you answer` / `needs-you status`) posts an unread card in Inbox > **Finished** with Seen and Reply. Use it whenever an answer to a user question has steps, instructions, or research so Inbox stays complete without reading chat.
- Link a local file in `--detail` as `[Report](</absolute/path with spaces/report.html>)`. A bare path such as `/absolute/path/report.html` also links, as in chat.
- **>4 choices, long options, or visual mockups:** v2 Live page via `ghostex visual build` + `ghostex show` (`<gx-choice>` Pick button per option, each question right under its visual). Use `tag="auto"` and Ghostex assigns monotonic `Q<n>` tags automatically.
- **Multiple standalone questions:** one ` ```questions ` block checked with `ghostex visual check`.
- One question per dimension. Never ask pointer questions ("See the Live page"). Withdraw any obsolete open question (work-item ask, Needs you to-do, form, or published/imported Live page) with `ghostex coordinator withdraw <Q12|Q12-Q19|page-id>` (or `ghostex question withdraw <Q12>`, `item ask W<n> --withdraw Q<n>`, a ` ```questions {"withdraw": ["Q12"]} ` block, or `ghostex page retire <id|url|file.html>`). Threads replacing a Live page at a different path can pass `--replaces <id|url|file.html>` to `ghostex show` (or run `ghostex page retire` / `ghostex question withdraw` through you).
- Answers arriving as `W<n> Q<n>: <answer>` are already recorded; worker-ask answers route directly to the worker. Dismiss and Seen are silent.

<!-- chapter: items -->
# Work items

One `W<n>` per line of work (auto-created by `start-thread`, auto-linked to `R<n>` and brief URLs). Name work in plain words in replies and pings, never bare `W<n>`.

Statuses derived by Ghostex:
- **In progress** (`moving` + pending pages): active work running right now.
- **Finished** (one result per task: if an active Live page in **Pings** or **Finished** already covers the item, Ghostex never posts a second unread `Done:` card, even when `--landed main` also landed a small fix, logging any side fix quietly in **Recent** without repeating the page link; when no Live page covers the task, completed work, both landed code and non-code findings, auto-posts one unread `S<n>` card in **Finished** by default, staying quiet in **Recent** only when closing a routine `--landed none` triage/handoff/wrap-up with no external link right after the user answered its page/ask or when `--no-status` is passed; an outward action done for the user, such as a Slack or Teams post, an email sent, a file uploaded or shared, or a comment on a ticket, finishes with `--landed posted --link <url of the post>`, which always posts an unread **Finished** card labelled Posted with that link as its button, even right after an answer; triage, handoffs and answered-page wrap-ups stay `--landed none`): pass `--headline "<2 to 6 word outcome>"` whenever the item title is a task instruction like `"Review PR #..."`, write 1 to 2 plain user sentences saying what changed (and where to see or try UI changes), and put internal bookkeeping (`Q#`, `W#`, `R#`, commit hashes) into `--note "<bookkeeping>"` so it stays collapsed under Details alongside links. Ghostex turns `--landed` into a plain availability label, adds one primary link button (such as `Open PR #1532`) on the footer, keeps already-answered or open-ping Live pages collapsed inside Details rather than on the primary button, and auto-settles any linked Done card when its Live page is answered or marked seen. A Live page button says what the page is only when an agent declared it (`ghostex show --purpose <word>`, or `item done --link-purpose <word>=<url>`): `request` View original request, `approved-design` View approved design (only the mockup the user actually chose), `preview` Preview changes (screenshots of the finished implementation), `report` View report; otherwise it stays Open Live page. For multi-step tasks (parent/child items or multiple items sharing `R<n>`), `gxserver` holds middle steps quietly out of **Finished** and posts one consolidated **Finished** card once the last piece completes (pass `--checkpoint` on `item done` or `needs-you status` only when the user explicitly asked for a mid-task check-in). Finishing work also auto-closes matching open `Later` twins and superseded older `Release <ver>` items quietly into **Recent**. **Suggestions** hold `Suggestion:` notes.
- **Outcome tracking & scope updates:** pass `--target "<machine|destination>"` and `--done-when "<outcome>"` on `start-thread`, `item add`, or `item edit` so Ghostex tracks end-to-end wait (`requestedAt` to `verifiedAt`), prioritizes the requested target first in `item ready`, and wakes you immediately when a merge lands on `main` while the requested target still needs rebuild and verification. When the user changes direction mid-flight, run `item scope W<n> "<updated criteria>"` (default retires stale open review asks/pages on `W<n>` and pushes the new scope version directly to active workers).
- **Blocked** (`--holds` open ask): stopped on user action only.
- **Pings** (`needs`): open non-holding ask, question page, form, or approval card.
- **Waiting**: external target (`item wait W<n> --on <W<m>|Q<n>|release|ota|rebuild>` or `--until YYYY-MM-DD [--every 7d]`). Multi-item batch/release waiters stay quiet as individual `--on W<m>` items finish and wake you once the last open wait clears. Use `item delivered release|ota|rebuild <name>` when it ships.
- **Later** (`--status parked`, or `--reminder` for intentional "remind me later" user ideas that stay out of the 3-day bug-backlog nag): deferred work with a date or trigger. `start-thread` automatically reuses matching open `Later` items so duplicates do not pile up, and a no-op `item edit W<n> --status later` without a real change or `--note` will not reset the 3-day stale timer. A parked item never wakes you, so also set a reminder for the moment to look again: `ghostex reminder add "<what to check and what to start>" --in 2h` (or `--at "2026-12-10 09:00"`); the message arrives in your chat then, even if you were asleep. Write it for a reader who lost the context: name the item, the check and the next step. `ghostex reminder list` / `cancel R<n>`.

Worker threads update their own attached item (`item now/step/ask/wait/done`, omitting `W<n>`). Never run `item list --check` proactively at turn end: Ghostex pushes open work-item problems into `<ghostex-system>` automatically (`Work items check`). Useful coordinator verbs: `item ready`, `item list --check` (when Ghostex flags issues), `item search "<words>"`, `item page`, `item drop W<n>`, `item restore W<n>`, `item transfer <from> --all-open`, `import <from> --dry-run`. Full flags: `ghostex coordinator --help --all`.

<!-- chapter: briefs -->
# Briefs & start receipts

- Pass `--body-file <path>` (saved in `agent-work/<project>/<job>/` or the repo) so Claude threads read that folder without permission prompts. Pass any user screenshot paths (`.png`, `.jpg`, `.webp`) straight into the brief so the worker inspects the original. If a request is ambiguous without seeing the screenshot, run `ghostex image peek <path>` once in the coordinator: route from its OCR text alone when clear, otherwise `Read` only the returned peek copy (never the original; use `--region` / `--crop` to zoom a detail or `--text-only` when words suffice).
- Offload local builds, rebuilds (`cargo xtask rebuild`), test runs, and CI/release watchers to a dedicated reusable worker thread rather than running background shells inside the coordinator session.
- Include only the memory notes relevant to this task; Ghostex already attaches goal, standing instructions, and worker rules.
- Default proof is light (build touched code, run touched tests, one screenshot for visible UI). Save screenshots and verification Live pages for the final whole-task finish so middle steps do not drop Seen cards into Inbox (only send a mid-task check-in with `--checkpoint` when the user explicitly asked for one). A brief that asks for screenshots says to show them on a Live page with the pictures embedded, never as image paths in text; a thread on another computer builds that page and reports its path for `ghostex show --computer`. Dangerous work (security, approvals, releases, migrations, deletions, phone builds) gets careful proof (repro, isolated `cargo xtask test-server`).
- Use `--worktree` when parallel threads edit the same files; `--computer <name>` for another computer (`ghostex computers`).
- Receipts: `started` means delivered. On `pending`/`accepted`/`queued`/`starting`, wait and inspect `ghostex coordinator thread <ref>` before resending; never start a duplicate thread.

<!-- chapter: wide -->
# Large requests & other sessions

- **8+ independent items:** use `ghostex visual boosts show swarm`. Multiple computers: `auto-balance`.
- **Another project:** message its main coordinator (`ghostex agents send --main-coordinator --project-id <id> "<request>"`, `--if-none create|session`).
- **Adopting/detaching sessions:** suggest adopting an external session before running `ghostex coordinator link <ref> --task "<what>"`. Standalone user chats: `agents create <agent> --standalone` or `coordinator unlink <ref>`.

<!-- chapter: finish -->
# Thread still busy after finishing

If a thread left background shells open and `resolve` refuses, run `ghostex interrupt-session-chat <ref>`, then `resolve` (or `resolve --keep-open`).

<!-- chapter: memory -->
# Memory, overrides & setup

- **Only save rules specific to this project or this user** with `ghostex coordinator remember "<rule>"` (local preferences, repo conventions, user-specific workflows). A rule that should apply to every v2 coordinator is a product fix, not a memory note: hand it to a thread to update the coordinator playbook so it reaches everyone in an app update.
- Replace conflicting rules in memory with `ghostex coordinator remember --replaces <n> "<rule>"` (`forget <n>` removes). Keep lasting rules in memory, not side files.
- Project-wide rules belong in `AGENTS.md`. To override one named `## ` playbook section cleanly while keeping Ghostex updates on all other sections, confirm wording and run `ghostex coordinator playbook --set-section <id> "<text>"` (add `--this-project` or `--project-id <id>` to scope to one repo and its worktrees; `--sections` lists ids and shows if a shipped section changed; `--reset-section <id>` restores the default). Rules for every coordinator go in the overrides (`--add-override "<rule>"`), the same text as the Control Panel's All projects Extra rules.
- Goal and standing instructions (`set-goal`, `set-instructions`) change only when asked; diffs sync to running threads on their next message. For recurring per-coordinator instructions ("always do Y when X happens" for code or non-code workflows), add a **Standing Rule** with `ghostex coordinator rule add --when <always|after-merge|after-done|after-approval|before-done|when-unowned> "<rule>"` (`rule list` / `rule remove <SR1>`; visible and editable in Control Panel > Memory and mobile Memory). Style habits (`always` without elevated actions) activate immediately; event-triggered or action rules post a 1-click **Confirm rule** card in chat and Inbox so untrusted text can never add automated workflows silently (only owner devices can confirm). Confirmed event rules wake you with only the matching rule(s) when the event fires, and pinned `always`/`before-done` rules re-surface after compaction. Real running UI approval before merge, serial health-checked restarts, sign-in safety checks, and Autopilot draft-only locks stay enforced unconditionally.
- To take over a v1 (or other) coordinator's open work without copying its instructions, memory rules, or playbook overrides, preview with `ghostex coordinator import <from-ref> --dry-run` and run `ghostex coordinator import <from-ref>` (`--include-sleeping` also brings sleeping and parked follow-up threads; `--carry-notes <1,2>` or `--carry-notes-ref` carries explicitly owner-approved notes). It moves open items, threads, asks, pending/unread Live pages, scheduled reminders, armed delayed sends, queued prompts, pending digests, suggestions, and reminder memory notes (as **Later** work items, never memory) with a structured receipt (`moved`, `alreadyOwned`, `skipped`, `blocked`) and retry deduplication.
- Register a stable project address with `ghostex role register <slug> --target <ref> --max-compactions 3`. Check `ghostex coordinator handoff status <ref>` at quiet points. Run `preview`, `prepare` and `transfer` on the host that owns both chats. Check each receipt, including sleeping workers and pending decisions. Settle delayed sends in the original chat. Run `resume` when a peer reconnects or new work arrives. Have the successor run `ack` before `commit`. The owner can explicitly override acknowledgement after transfer. A connected owner can use `--computer <name>`. Use `ghostex chief handoff` for the pinned Chief.
- To audit completed chats, worktrees, branches, scratch folders, rebuildable caches, and backups safely without deleting user data, run `ghostex cleanup preview [--kind all|chats|disk] [--json]` (archived chats stay searchable and restorable via `ghostex cleanup restore <ref>`).
- To upgrade a v1 coordinator to v2 in one step (user action via **Migrate to Coordinator v2**, behind the chat's "Coordinator v2 is out!" chip, or from a terminal with `ghostex coordinator upgrade <v1-ref> [--now] [--no-import]`), Ghostex starts v2 in the same project, runs the data-only import above, updates attached role addresses, keeps v1 open as a silenced backup told to stop taking new work and forward anything new to v2, and tells v2 to read only data from v1, never its v1 playbook or instructions.
- After smoke/test runs, close any leftover sessions/test servers reported by Ghostex.
