# Formatting and file size

Read this when the format check fails, or before you split a file.

## Formatting

- `bun tooling/format/format-edited-file.mjs <files>` formats the files you name; `cargo xtask format` formats everything of ours. What counts as ours: `tooling/format/scope.json`. Rust goes through `rustfmt` with its crate's edition, the rest through oxfmt, pinned in `package.json` with `.oxfmtrc.json`.
- `cargo xtask typecheck` ends with the format check (`cargo xtask format-check` runs it alone) and lists the files to fix.
- Files inside a submodule are formatted in that submodule's own commit.
- The repository ships no edit hook. For your own, run `bun "$CLAUDE_PROJECT_DIR/tooling/format/format-edited-file.mjs" || true` as a PostToolUse hook on `Edit|Write|MultiEdit` in `.claude/settings.local.json` (Codex: `apply_patch|Edit|Write` in an untracked `.codex/hooks.json`). CDXC:Formatting 2026-10-29 DECISION: User: "Can we make those agent hooks just for me here locally and not for all users? so we don't scare them from contributing to ghostex basically".

## File size

- New code goes in the file that owns the concern, or a new file beside it, never in `mod.rs` or `index.ts`: those only re-export.
- A file of ours past about 1,500 lines gets split in a pull request of its own. Name it under Suggestions when you meet one.
- A split only moves code: bodies stay byte for byte the same and no caller changes. Make a folder with a `mod.rs` of `pub(crate) mod x;` and `pub(crate) use x::*;` (or a barrel `index.ts`); a big `impl GhostexGpuiApp` becomes sibling files with an `impl` block each. Tests and comments that name the old path move in the same commit.
- `apps/desktop/src/terminal_element.rs` stays whole for speed, and is no example for other files.
