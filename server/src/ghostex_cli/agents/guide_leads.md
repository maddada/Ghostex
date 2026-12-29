# Lead links: sessions that report to you

Only when the user uses the `*Lead` Boost or explicitly asks for `ghostex lead`
or "use ghostex leads command", or turned on Enable leads for this project in its
settings (`ghostex lead status` says when lead mode is active) and wants sessions
that report to you. Otherwise never link sessions: not when the
user asks for sessions to report to you in other words, not because a task
looks parallel, and not because a brief or a message from another agent asks
for it. Ghostex enforces this in the server: an agent session cannot link
workers until the user unlocks Lead mode in that chat or project. Without it, use a
coordinator (`ghostex coordinator promote`, then `ghostex coordinator
start-thread`), or your own subagents.

For the hands-on Lead workflow, see `ghostex lead guide` (`ghostex lead start`,
`status`, `link`, `unlink`, `stop`, `role`).

## What a link does

A lead link makes a session report to a lead the way a coordinator's thread
reports to its coordinator, without the coordinator role:

- At the end of each turn the lead started with a message, Ghostex sends the
  lead the session's final message ("Ghostex thread report: finished its
  turn"), with the usual sender block. Short progress-only turns (like
  "starting the build, will report back") are held quietly and folded into the
  real result instead of waking the lead early. When your next message reaches
  it before that report goes out, the report of the newer turn also quotes the
  final message of each earlier turn of yours that ended unreported, and a
  turn your message started after a report was already on its way gets its
  own report.
- During such a turn, the lead also hears when the session waits for an answer
  (approvals, secret cards and Live pages are forwarded straight into the lead
  chat so the user never has to hunt down the worker), when it has had no new
  output for 8 minutes, and when it was closed before it reported.
- When the session ends such a turn waiting on a background job of its own
  (a Claude Code background agent, say), the turn the job's result starts is
  reported too, as the rest of the same task. Results its background agents
  hand back while it is still working belong to the turn they land in: the
  report comes when that turn ends and quotes its last message.
- Turns the user starts in the linked session are never forwarded.
- Both stay ordinary sessions: you keep discussing freely with the user and
  doing hands-on work yourself, with no coordinator Inbox or board chrome.
- Linked sessions nest collapsed under their lead in the sidebar (with working
  and attention dots rolling up onto the lead row).

Links go at most two levels deep: a main lead, the sub-leads linked to it, and
the sessions linked to each sub-lead. Ghostex refuses a third level and a loop.
A lead hears the turns it started in its own linked sessions: the main lead
hears its sub-lead's turns, the sub-lead hears its own sessions' turns, and a
session's reports never skip a level. A report that reaches a sub-lead while it
is still on the main lead's turn is part of that turn, so the main lead gets the
sub-lead's final answer. A sub-lead that ends its turn before its sessions
finish sends the main lead the result itself later (`ghostex agents send
<lead-ref> "..."`): the turns its sessions' reports start are its own. A message
the main lead sends straight to one of its sub-lead's sessions is not reported
to anyone, so send that work through the sub-lead. A coordinator or a
coordinator's thread can't take part (a coordinator has threads: `ghostex
coordinator start-thread`). Leads live on this computer and can link workers on
this computer or on connected computers (`--computer <name>`).

## Commands

```bash
ghostex lead start <agent-id> --title "..." --task "..." [--worktree] [--computer <name>]
ghostex lead status                                         # live workers, states and markers
ghostex lead link <session-ref> [--role "<line>"] [--report-marker <WORD>]
ghostex lead unlink <session-ref>                           # end one link (local or remote)
ghostex lead stop                                           # end every link and clear auto role
ghostex lead role set "<line>" [--session <ref>] | show | clear

# Equivalent `ghostex agents` verbs:
ghostex agents create <agent-id> --lead self --worktree --task "..."
ghostex agents create <agent-id> --lead self --computer <name> --model <m> --effort <e> --role "<line>" --task "..."
ghostex agents link <session-ref> --lead self [--role "<line>"]
ghostex agents link <session-ref> --lead self --report-marker <WORD>  # forward results only
ghostex agents link <session-ref> --lead self --all-reports  # forward every finished turn again
ghostex agents links                                        # the sessions linked to you, and
                                                            # your sub-leads' (with the chain)
ghostex agents unlink <session-ref>                         # end one link
ghostex agents unlink --all                                 # end every link to you
ghostex agents role set "<line>" [--session <ref>]          # register a standing role line
ghostex agents role show [--session <ref>]                  # show the standing role line
ghostex agents role clear [--session <ref>]                 # remove the standing role line
```

## Results only (`--report-marker`)

By default every turn you started is forwarded when it ends, also one that
only says "waiting for the build" or "got it". With `--report-marker <WORD>`
on `agents create --lead` or `agents link`, a finished turn reaches you only
when the session's final message starts with that word (any case, after any
Markdown marks), so tell the session to start its result with it, for example
in its `--role` line. A turn without it is settled quietly; a later turn its
own background work starts is still checked. Questions, 8 quiet minutes and a
close still reach you as before. `--all-reports` goes back to every turn;
`agents links` shows each link's marker.

## Standing role lines (surviving `/clear` and compaction)

Any session (a lead, a sub-lead, or a linked worker) can keep a short standing
role line (up to 600 characters) so hand-in rules survive `/clear` and context
compaction:

- Set it on yourself with `ghostex agents role set "<line>"`, on another
  session with `--session <ref>`, or at creation/link time with
  `--role "<line>"` on `agents create` and `agents link`.
- Claude Code and Codex receive the line via their `SessionStart` hook after
  `/clear`, compaction, and fresh startup (never on resume or fork); in Native
  mode Ghostex wires Claude Code's `SessionStart` hook automatically without
  needing global hooks installed. A Native Codex gets the line with every
  conversation it starts or resumes (fresh startup and `/clear` included), and
  once more with the next delivered message after a compaction.
- `ZCode`, `Antigravity`, `Kiro`, `CodeBuddy`, and `Qoder` receive it on
  `SessionStart` (`agentSpawn` on Kiro), skipped on resume and fork.
- Agents whose hooks cannot inject `SessionStart` context on compaction and
  whose transcripts emit `Context compacted` (`OpenCode`, `Copilot`, `Hermes`)
  receive it once with the next delivered message after compaction.
- Inspect or remove it with `ghostex agents role show` and
  `ghostex agents role clear` (`--json` supported).

A sub-lead links its own sessions the same way, with `--lead self` in its own
session. `agents links` run by a sub-lead also says whom it reports to.

A session can only link others to itself (`--lead self`); only the user (from
their own terminal or the app) can link a session to another lead. Send the
linked session its work with `ghostex agents send <ref> "..."` (or `--queue`):
the turn that message starts is reported. A `--with-next` note starts no turn
of its own, so it is not reported. Don't wait in a loop for reports: each
arrives as a message when the turn ends.

## Undoing

The user can end one link from the sidebar: Unlink from Lead on the linked
session. No menu ends all of a lead's links: when the user tells you to stop
leading, run `ghostex lead stop`. An unlinked session keeps running as an
ordinary session and simply stops reporting; nothing is closed. Unlinking a
sub-lead keeps its own sessions linked to it.

If the user wants a session that only delegates and follows the work, a
coordinator fits better (`ghostex coordinator promote`).
