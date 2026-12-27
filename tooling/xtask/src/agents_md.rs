//! The `cargo xtask typecheck` step that keeps AGENTS.md short enough for every agent to read whole,
//! and its links to `ai/` alive. Agents cut a long rules file from the end without the thread
//! noticing: Antigravity after 24,000 bytes, Codex after 32,768 for all AGENTS.md files together.

use std::fs;

use crate::util::{root, Res};

/// CDXC:RepoStructure 2026-12-28 WHY:
/// AGENTS.md passed Codex's cut on 2026-09-02 and stayed over it until 2026-12-24, then passed its own 32,000 byte rule again within three days, because nothing checked it. Every Antigravity thread since at least 2026-11-22 lost the end of it, and broke rules that stood there. User (2026-12-28): "we don't need all the actual instructions there", so the limit sits just above what every thread needs, far below any cut.
const LIMIT: usize = 8_000;

/// 1 when AGENTS.md is over the limit or names an `ai/` file that is gone, else 0.
pub fn check() -> Res<i32> {
    let root = root();
    let text = fs::read_to_string(root.join("AGENTS.md"))
        .map_err(|error| format!("AGENTS.md could not be read: {error}"))?;
    let mut failed = false;
    if text.len() > LIMIT {
        failed = true;
        eprintln!(
            "AGENTS.md is {} bytes; the limit is {LIMIT}. Agents drop the end of a longer file. Move a rule that only one area needs into that area's ai/ file.",
            text.len()
        );
    }
    let mut named: Vec<&str> = text
        .split('`')
        .filter(|word| word.starts_with("ai/") && word.ends_with(".md"))
        .collect();
    named.sort_unstable();
    named.dedup();
    for path in named {
        if !root.join(path).is_file() {
            failed = true;
            eprintln!("AGENTS.md sends agents to {path}, which does not exist.");
        }
    }
    Ok(i32::from(failed))
}
