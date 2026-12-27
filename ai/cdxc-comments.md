# CDXC comments: why the code exists, and what the user decided

Read this before you write a `CDXC:<Area> <yyyy-MM-dd> <KIND>:` comment. They keep non-obvious reasons and the user's decisions next to the code; `rg 'CDXC:.* DECISION:'` lists every decision.

## Kinds

- `DECISION`: an instruction the user gave, quoted or closely paraphrased. Only the user makes decisions; your own design choice is a `WHY`.
- `WHY`: a non-obvious reason, an outside constraint, or something that was tried, failed and must not come back.
- `SEE-ALSO`: other files or contracts that must change together with this one, only across crates, apps or the zmx and ghostty trees.

A comment without a kind (before 2026-09-03) reads as `WHY`. Don't rewrite those.

## When to write one

Only when a reader would ask "why not the obvious way?", the user gave an explicit instruction, an approach was removed and must not come back, or files must change together. Ordinary code, renames and obvious fixes get none.

Never describe what the code does, list what it "never touches", add an entry per iteration, or name a single change, PR, task or file as the area.

## Areas

`ai/AREAS.md` is the list. Use the closest existing area, also for a part of a feature, and put the detail in the text. Never make a variant of one, or name one after a file, struct or surface. Add an area only for a user-visible feature or a contract between crates that no area covers and several comments will share: add its line to `ai/AREAS.md` in the same commit and say so in your report.

## Format

- One line `CDXC:<Area> <yyyy-MM-dd> <KIND>:`, then plain sentences without manual line wrapping.
- A doc comment on the item that owns the behaviour, never in `mod.rs` or `index.ts`.
- When a requirement changes, replace the comment (new date, one sentence on what it supersedes) instead of adding one. Delete it when its code is gone.

```
/// CDXC:ZmxWireGeneration 2026-09-03 WHY:
/// Cycling used to compare binary identity and restarted 57 live sessions after three additive rebuilds in one day.
/// Only a generation bump may cycle daemons.
/// SEE-ALSO: server/src/zmx/wire_cycle.rs, .dependencies/zmx/src/ipc.zig.
```

## When your task goes against a DECISION

Stop and tell the user: quote the comment, say what the task wants instead, ask which wins. If they confirm, update the comment in the same commit. Never delete or weaken a `DECISION` without that.
