---
trigger: model_decision
description: "Read before you edit zmx or wmx: a wrong step ends every live session."
paths:
  - ".dependencies/zmx/**"
  - ".dependencies/wmx/**"
  - "server/src/zmx/**"
  - "server/src/terminal_ws.rs"
  - "apps/desktop/src/terminal_model.rs"
---

# zmx wire generation and the wire-cycle pass (plus wmx parity)

Referenced from `AGENTS.md` ("Session daemons: zmx and wmx"). `AGENTS.md` only points here: these rules stand nowhere else, and they bind. The byte sequences zmx, the desktop, gxserver and the phone share are under "zmx behaviour" in `ai/repository-map.md`: read that before touching one.

## Windows session parity: wmx

`.dependencies/wmx/` is the independent [maddada/wmx](https://github.com/maddada/wmx) submodule, the native Windows ConPTY counterpart to `.dependencies/zmx/`. Its README contains the shared API/behavior table and its AGENTS.md contains maintenance rules. The server selects wmx on native Windows and zmx on POSIX, including WSL. App-specific startup and paths belong in `server/src/zmx/scripts_windows.rs`, not wmx.

Whenever changing a Ghostex-consumed zmx feature, inspect the matching wmx implementation and update both providers or explain why the other is unaffected. In particular, keep visibility OSCs, the 200-column resting grid, client leadership, attach/detach persistence, history/refresh, title coalescing, and prompt-editor capabilities aligned. Run wmx's real Windows smoke script after changes to these contracts. Each provider has its own wire generation; bump only for incompatible IPC changes. Existing `nativeSessionProtocol: 1` sessions migrate as wmx generation 1 without being killed.

## Changing zmx: the wire generation and the wire-cycle pass

A zmx daemon keeps running the code of the binary that spawned it, and the bundled zmx client talks to it over a private IPC tag contract (`.dependencies/zmx/src/ipc.zig`). When that contract breaks (tags renumbered, a payload layout changed, an existing tag given a new meaning), a new client and a surviving old daemon cannot talk at all: `zmx attach` shows a blank pane and every request is ignored. gxserver therefore runs a **wire-cycle pass** on every startup (`cycle_wire_incompatible_zmx_session_daemons` in `server/src/zmx/wire_cycle.rs`, called from `server/src/server/foreground.rs`):

- zmx declares the generation of the contract it speaks as `WIRE_GENERATION` in `ipc.zig`, printed by `zmx version` as a `wire_generation\t<n>` line. Every provider start records that number in the session's `providerState` (`zmxWireGeneration`).
- On startup, every live daemon whose recorded generation differs from the bundled binary's (or that has no record at all) is signalled directly (SIGTERM, then SIGKILL after a grace period; all of them at once on macOS and Linux), never through `zmx kill`, since a daemon of another generation may not parse the new client's IPC header at all (generation 3 changed it, and every kill then waited out a 5 s timeout), and marked sleeping. The session is restored lazily through the ordinary wake-on-open path with its saved agent resume command (`claude --resume …`, etc.). The log event is `zmxIncompatibleSessionDaemonCycled` in `~/.local/state/ghostex/logs/gxserver.jsonl`.
- A daemon whose generation matches is left alone no matter how different its binary is. Rebuilding, re-signing, and reinstalling zmx with an unchanged generation cycles nothing.
- **Cycling kills the agent running inside the session.** Killing the daemon hangs up the PTY, so a Claude Code / Codex process dies mid-turn. The resume brings the conversation back, but in-flight background subagents, background Bash jobs, and unfinished tool calls are lost. Before 2026-09-03 the pass compared binary identity instead, and three additive zmx rebuilds in one day cycled 57 sessions, several with agents mid-task; that is why the generation number exists.
- Sessions stamped by the retired binary-identity scheme (`zmxBinaryStamp`) count as generation 1, since every binary since the 2026-08-23 tag renumbering speaks it. Do not "clean up" that migration.

What this means when you edit zmx:

- **Bump `WIRE_GENERATION` exactly when an old daemon can no longer serve a new client**: a `Tag` value renumbered or removed, the payload layout of an existing tag changed (`Resize`, `Visibility`, the `Init` header, a JSON reply a client parses strictly), an existing tag given a new meaning, or a client that starts to _require_ a reply to a new tag without a compatibility probe. The bump is the whole mechanism; you do not add cycling code. Update the frozen-tag tests in `ipc.zig`, the `CDXC:ZmxWireGeneration` comment there with the date and what moved, and every emitter of the Ghostex private OSCs (listed under "zmx behaviour" in `ai/repository-map.md`).
- **Do not bump for additive or internal changes**: a new tag old daemons drop through their `_` arm while clients tolerate the silence (`Visibility`, `GridInfo` are the models), a daemon-side bug fix, a log line, a performance change, or an upstream merge that leaves the framing alone. If the new client needs an answer from the daemon, do what `SendAcked` does: probe first, and treat no reply as "old daemon", so the change stays additive.
- **A bump restarts every live session on the next `cargo xtask start`.** Say so in your report, check `ghostex sessions` for `running` entries as in the commit rules in `AGENTS.md`, and let the user pick a quiet moment to install. Sessions whose agent is idle lose nothing but a resume; sessions mid-task lose background work.
- **Never skip the stamp or bypass the pass** with an env switch, a build flag, or by leaving `wire_generation` out of `zmx version`. A binary that does not print the line makes gxserver log `zmxWireGenerationUnreadable` and cycle nothing, which turns the next real wire break into blank panes.
- Verify with `zmx version` from `.dependencies/zmx/zig-out/bin/zmx` and run `zig build test` inside `.dependencies/zmx` before shipping the binary. On macOS the plain Zig build can fail inside libc++ with an `INFINITY` error from the current SDK; `prepare-macos-runtime.sh` builds through an SDK overlay and an `xcrun` shim to work around it, so build the way it does rather than patching the SDK.
- `ghostex server stop` stops only the control plane and leaves daemons running; `ghostex server stop-all` kills every tracked zmx session. Neither is a substitute for the wire-cycle pass and neither should be used to "test" a zmx change on a machine with live agents.
