# Antigravity's private profile: removed, and how to bring it back

Read this when a user reports that Native Antigravity chats bill the wrong Google key, load their custom agents or fill their own Antigravity chat list, or when someone proposes a separate Antigravity profile again.

## The decision

- 2026-11-29 (Q5525 option A, Q5535): built as a switch in Settings > Agents > Antigravity, off until turned on. First shipped in 12.7.0.
- 2026-12-01: "lets hide the private profile thing for now". The switch left Settings and read as off.
- 2026-12-24 (Q2547): removed. "ok so let's remove it for now. then later we'll revisit this if we notice issues with it. keep an md file somewhere about this decision and what we had etc so we bring it back in the future easily if needed but for now no one complained i guess".

Nobody had reported the problems it was made for; they came from comparing Ghostex with other agent apps.

## What it was for

1. A Google key set on the computer for something else (`GEMINI_API_KEY`, `GOOGLE_APPLICATION_CREDENTIALS`) could pay for a chat. Whether agy really uses such a key was never tested.
2. The user's own custom agents could be billed at about 4x the usual quota.

## What it did

- New Native chats ran `agy acp --stdio --gemini-dir ~/.gemini-profiles/ghostex`: chats and settings of their own, with only the user's skills and AGENTS.md linked in. No custom agents, plugins, hooks or MCP servers.
- agy got `XDG_CONFIG_HOME=~/.gemini-profiles/ghostex-config`, with the user's other config folders linked in, and none of the inherited Google or agy variables.
- Settings had the switch and a Profile account row with a sign-in, a code box and a check.
- Terminal-based chats and older chats did not change. Linux only, agy 1.5.20 or newer, and a reachable keyring.

## What we learned

- It is not a second account. agy keeps one Google sign-in per computer, in one keyring entry, so signing the profile in with another account replaces the user's own.
- The interactive `agy` has no `--gemini-dir`, so Terminal view cannot open a chat that lives in the profile.
- Without a keyring (SSH, containers, WSL) agy may keep the token in a file, so the profile was refused there.
- The profile's `status` and `check` ran agy, so only the user could call them (security review of PR #888).

## What is still in the code

`server/src/acp/antigravity_profile.rs` keeps what chats already in the profile need: they resume there, readers find them, and Terminal view refuses them. No new chat starts there.

## Bringing it back

The last commit that had all of it is `b5db8ef5b2`. The commit that added this file removed it, so reverting that commit's Antigravity parts restores:

- the switch: `antigravityPrivateProfile` in `packages/settings-catalog` (`pages/agents.rs`, `data/defaults.rs`, the agent-denied key in `help/mod.rs`, and `NOT_OFFERED` in `availability.rs`, which hid it)
- the rows: `apps/desktop/src/app/window/settings_modal/tabs/agents/antigravity_profile.rs`, drawn from `panel.rs`
- the sign-in: `antigravity-profile` in `server/src/agent_sign_in.rs` and its user-only checks in `server/src/server/route_http/agents.rs`
- `turned_on`, `sign_out` and `has_config_folder` in `antigravity_profile.rs`

It was built in 456a90037d, e3396cd876 (security review), 3f92e88f9c (sign-in wording) and abb730a2a3 (code box), and hidden in 327f5967e1.

Consider the Codex shape first: a coordinator's workers get a history of their own and keep every tool (`server/src/codex_workers/`), and one switch, `codexShowGhostexChats`, does the same for the user's own chats. That may answer a report about crowded lists without taking anyone's tools away. For a report about a Google key, dropping the key for Native chats may be enough on its own.
