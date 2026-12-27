---
trigger: model_decision
description: "Read before you touch skills/: a push to main reaches every installed Ghostex."
paths:
  - "skills/**"
---

# Bundled agent skills ship from GitHub main, not only from releases

Moved here from `AGENTS.md` on 2026-12-24, wording kept. `AGENTS.md` only points here: these rules stand nowhere else, and they bind.

Read this before you touch `skills/**`, the code that installs skills, or the instructions Ghostex gives its agents.

gxserver installs the bundled skills under `skills/` by downloading them from this repository's `main` branch (verified against git blob shas, app-bundle copy as the offline source) and refreshes installed skills that differ from `main` on every start (`server/src/agent_skills_remote.rs`, `server/src/agent_skills.rs`). So a push to `main` touching `skills/**` reaches every installed Ghostex on its next start: treat skill edits as customer-facing and never push a half-finished skill. A skill must keep working with the CLI verbs of the oldest release still in use; when it needs a new verb, say so in the skill text and prefer `ghostex guide` over copying details in. `bundled_cli_skill_assets` in `apps/desktop/scripts/build-macos-app.sh` still needs every skill name for offline installs. `GHOSTEX_AGENT_SKILLS_REMOTE=off` (or `gxserver agent-skills install --offline` for one command) turns the download off; use it when testing local skill edits so a Reinstall does not fetch `main` over them. Every bundled skill ships `disable-model-invocation: true` and `allow_implicit_invocation: false` (user decision 2026-11-17): no agent, in Ghostex or not, picks one up on its own. Ghostex names a skill where a session needs it (Claude loads a manual-only skill when the message says `/name`, Codex on `$name`) and teaches the rest through the launch note (`server/src/agents/ghostex_note.rs`) or a thread's brief. An extension's skill without the flag is kept slash-only outside Ghostex through Claude's `skillOverrides` and turned back on for Ghostex's Claude launches (`server/src/agent_skills_session.rs`). Since 2026-11-20 (user decision Q4262) `skills/` holds one skill, `ghostex`, a pointer to `ghostex agent-guide`: Ghostex's own playbooks are built into the CLI (`ghostex coordinator|gbots|agents|board|secret|help guide`, `ghostex visual guide`, `ghostex guide`) so they always match the installed app. Put agent instructions there, not in a new skill; a retired skill's shipped revisions go in `server/src/agent_skills_retired_sha256.txt` so the startup pass removes installed copies.
