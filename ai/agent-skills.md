---
trigger: model_decision
description: "Read before you touch skills/ or the instructions Ghostex gives its agents: skills reach installed apps without a new release."
paths:
  - "skills/**"
---

# Bundled agent skills reach installed apps between releases

Read this before you touch `skills/**`, the code that installs skills, or the instructions Ghostex gives its agents.

- **How they reach people:** gxserver downloads the bundled skills at its start, but takes only files on the list Ghostex signed (user decision 2026-11-08, `server/src/agent_skills_remote.rs`). A change on `main` reaches nobody until the "Publish agent skills" workflow signs it, which every release does (the ghostex-release skill). From then on every installed Ghostex has it at its next start: treat a skill edit as customer-facing and never merge a half-finished one.
- **Old apps read new skills:** a skill keeps working with the CLI of the oldest release still in use. When it needs a new command, say so in its text, and prefer `ghostex guide` over copying details in.
- **Manual only** (user decision 2026-11-17): every bundled skill has `disable-model-invocation: true` and `allow_implicit_invocation: false`. Ghostex names a skill where a session needs it.
- **Agent instructions go in the CLI guides, not in a new skill** (user decision Q4262, 2026-11-20): `ghostex coordinator|gbots|agents|board|secret|help guide`, `ghostex visual guide`, `ghostex guide`, `ghostex agent-guide`. They always match the installed app. `skills/` holds one skill, `ghostex`, which points there.
- **A retired skill's** shipped revisions go in `server/src/agent_skills_retired_sha256.txt`, so the start removes installed copies.
- `bundled_cli_skill_assets` in `apps/desktop/scripts/build-macos-app.sh` needs every skill's name for offline installs.
- **Testing local skill edits:** `GHOSTEX_AGENT_SKILLS_REMOTE=off` (or `gxserver agent-skills install --offline` for one command) keeps the download from replacing them.
