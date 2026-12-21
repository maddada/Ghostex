//! The `cargo xtask typecheck` step that fails when a coordinator generation's instructions (its
//! playbook and chapters) changed without a new release in server/src/coordinators/versions.rs,
//! where the user's decision on coordinator versions is written.

use std::fs;

use crate::bail;
use crate::util::{root, Res};

const VERSIONS: &str = "server/src/coordinators/versions.rs";

/// Hard word-count ceiling for the Coordinator v2 core playbook (`playbook.md`).
///
/// CDXC:Coordinators 2026-12-12 DECISION:
/// User picked `cap-playbook-budget` (Q1096) after the 74-hour `Ghostex PM v2` audit showed
/// `playbook.md` had grown 82% (964 -> 1,754 words) across 21 minor bumps. `cargo xtask typecheck`
/// fails if `playbook.md` exceeds 1,200 words so detailed edge cases stay in `playbook_chapters.md`.
const V2_PLAYBOOK_MAX_WORDS: usize = 1_200;

/// Each generation: its name, the releases constant in [`VERSIONS`], its playbook and chapters.
const GENERATIONS: &[(&str, &str, &str, &str)] = &[
    (
        "v1",
        "V1_RELEASES",
        "server/src/coordinators/playbook_v1.md",
        "server/src/coordinators/playbook_chapters_v1.md",
    ),
    (
        "v2",
        "V2_RELEASES",
        "server/src/coordinators/playbook.md",
        "server/src/coordinators/playbook_chapters.md",
    ),
];

/// FNV-1a 64 as hex, the fingerprint [`VERSIONS`] records (see `CoordinatorRelease::instructions`).
fn fnv1a64(bytes: impl IntoIterator<Item = u8>) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// The quoted value after the first `field: "` in `text` (respecting `\"` escapes).
fn quoted<'a>(text: &'a str, field: &str) -> Option<&'a str> {
    let start = text.find(&format!("{field}: \""))? + field.len() + 3;
    let rest = &text[start..];
    let mut escaped = false;
    for (idx, ch) in rest.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '"' {
            return Some(&rest[..idx]);
        }
    }
    None
}

/// The newest (last) release of the `constant` list in `source`, as `(version, instructions, changes)`.
fn newest_release<'a>(source: &'a str, constant: &str) -> Option<(&'a str, &'a str, &'a str)> {
    let start = source.find(&format!("pub const {constant}"))?;
    let block = &source[start..];
    let block = &block[..block.find("];")?];
    let last = block.rfind("CoordinatorRelease {")?;
    let release = &block[last..];
    Some((
        quoted(release, "version")?,
        quoted(release, "instructions")?,
        quoted(release, "changes")?,
    ))
}

pub fn check() -> Res {
    let versions = fs::read_to_string(root().join(VERSIONS))
        .map_err(|error| format!("{VERSIONS}: {error}"))?;
    for (generation, constant, playbook, chapters) in GENERATIONS {
        let read =
            |path: &str| fs::read(root().join(path)).map_err(|error| format!("{path}: {error}"));
        let playbook_bytes = read(playbook)?;
        if *generation == "v2" {
            let text = String::from_utf8_lossy(&playbook_bytes);
            let words = text.split_whitespace().count();
            if words > V2_PLAYBOOK_MAX_WORDS {
                bail!(
                    "Coordinator v2 core playbook ({playbook}) has {words} words, exceeding the {V2_PLAYBOOK_MAX_WORDS}-word budget.\nMove detailed flags and edge-case rules into {chapters} so `ghostex coordinator guide` stays slim."
                );
            }
        }
        let mut bytes = playbook_bytes;
        bytes.push(0);
        bytes.extend(read(chapters)?);
        let fingerprint = fnv1a64(bytes.into_iter().filter(|byte| *byte != b'\r'));
        let Some((version, recorded, changes)) = newest_release(&versions, constant) else {
            bail!("{VERSIONS}: no release found in {constant}.");
        };
        if *generation == "v1" && version != "1.4" {
            bail!(
                "Coordinator v1 is deprecated and frozen at 1.4 (found {version} in {constant}).\nDo not add new v1 releases; put coordinator changes in Coordinator v2 (`playbook.md` / `playbook_chapters.md`) and bump `V2_RELEASES` instead."
            );
        }
        if recorded != fingerprint {
            if *generation == "v1" {
                bail!(
                    "Coordinator v1 is deprecated and frozen ({playbook} / {chapters} must not be edited; expected frozen {version} fingerprint \"{recorded}\", got \"{fingerprint}\").\nPut coordinator changes in Coordinator v2 (`playbook.md` / `playbook_chapters.md`) and bump `V2_RELEASES` instead."
                );
            }
            bail!(
                "Coordinator {generation} instructions changed ({playbook} or {chapters}), but the newest release in {VERSIONS} is still {version}.\nAdd a release after it in {constant}: the next minor (a running coordinator can follow the change as it is) with a short `changes` note of exactly what changed, which Ghostex sends to coordinators on {version}; or a new major if it can't. Use `instructions: \"{fingerprint}\"`."
            );
        }
        // Every non-.0 minor release must carry a non-empty `changes` summary so running
        // coordinators receive what changed at their next idle turn boundary (W187).
        if !version.ends_with(".0") && changes.trim().is_empty() {
            bail!(
                "Coordinator {generation} release {version} in {VERSIONS} has an empty `changes` note.\nWrite a short summary of what changed so running coordinators on older minors receive the update."
            );
        }
    }
    Ok(())
}
