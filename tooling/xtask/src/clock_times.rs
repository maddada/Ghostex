//! The `cargo xtask typecheck` step that fails when code writes a time of day by itself: a Rust
//! strftime literal with `%H:%M` or `%p` that ends at the minutes, or `toLocaleTimeString` or
//! `new Date(…).toLocaleString()` in a page. Times people read follow
//! Settings > General > Time format through the shared formatter (CDXC:TimeFormat 2026-12-31 in
//! packages/i18n/src/clock.rs, where the user's decision is, and "Shared UI controls" in
//! ai/ui-rules.md). A form a machine reads (command input, a file name, a report's UTC stamp) says
//! so with a `machine-time: <why>` comment on its line or just above it. One with seconds
//! (`%H:%M:%S`, SQLite's `%f`) is a log or ISO form and passes, unless it has an AM or PM.

use std::fs;
use std::path::{Path, PathBuf};

use crate::util::{root, Res};

const ROOTS: &[&str] = &[
    "apps/desktop/src",
    "apps/gpui-web/src",
    "apps/history-cli/src",
    "packages",
    "server/src",
    "server/collab/src",
];
/// Page scripts, where `toLocaleTimeString` would follow the computer's own switch. The phone has
/// its own test (`src/time/clockGuard.test.ts`).
const SCRIPT_ROOTS: &[&str] = &["apps/desktop/views", "server/src/visual_pages"];
const ALLOW: &str = "machine-time:";
/// How many lines above a literal its comment may stand (rustfmt splits call chains).
const ALLOW_ABOVE: usize = 4;

fn files_in(dir: &Path, extensions: &[&str], out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        // gpui-web links most of the desktop's files; they are checked once, in the desktop.
        if kind.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        if kind.is_dir() {
            if name != "target" && name != "node_modules" && name != "tests" {
                files_in(&path, extensions, out);
            }
        } else if path
            .extension()
            .is_some_and(|ext| extensions.iter().any(|wanted| ext == *wanted))
        {
            out.push(path);
        }
    }
}

/// Whether `line` holds a strftime time of day meant for a reader.
fn writes_a_time(line: &str) -> bool {
    let code = line.trim_start();
    if code.starts_with("//") {
        return false;
    }
    if code.contains("toLocaleTimeString(")
        || (code.contains("new Date(") && code.contains(".toLocaleString()"))
    {
        return true;
    }
    let minutes = [
        "%H:%M", "%-H:%M", "%k:%M", "%I:%M", "%-I:%M", "%l:%M", "%H.%M",
    ]
    .into_iter()
    .flat_map(|pattern| {
        code.match_indices(pattern)
            .map(move |(at, _)| at + pattern.len())
    })
    .any(|end| {
        ![":%S", ":%f", ".%S"]
            .into_iter()
            .any(|seconds| code[end..].starts_with(seconds))
    });
    let meridiem = code.contains('"')
        && ["%p", "%P"].into_iter().any(|word| {
            code.match_indices(word).any(|(at, _)| {
                code[..at].contains("%M") || code[..at].contains("%I") || code[..at].contains("%-I")
            })
        });
    minutes || meridiem
}

/// The first line of the file's own `#[cfg(test)] mod`, where the check stops.
fn code_lines(text: &str) -> Vec<&str> {
    let lines: Vec<&str> = text.lines().collect();
    let tests = lines
        .windows(2)
        .position(|pair| {
            pair[0].trim() == "#[cfg(test)]"
                && pair[1].trim_start().starts_with("mod ")
                && pair[1].contains('{')
        })
        .unwrap_or(lines.len());
    lines[..tests].to_vec()
}

fn violations(text: &str) -> Vec<(usize, String)> {
    let lines = code_lines(text);
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| writes_a_time(line))
        .filter(|(index, _)| {
            !lines[index.saturating_sub(ALLOW_ABOVE)..=*index]
                .iter()
                .any(|line| line.contains(ALLOW))
        })
        .map(|(index, line)| (index + 1, line.trim().to_string()))
        .collect()
}

pub fn check() -> Res<i32> {
    let mut files = Vec::new();
    for dir in ROOTS {
        files_in(&root().join(dir), &["rs"], &mut files);
    }
    for dir in SCRIPT_ROOTS {
        files_in(&root().join(dir), &["js", "ts", "tsx"], &mut files);
    }
    files.sort();
    let mut found = Vec::new();
    for file in &files {
        let Ok(text) = fs::read_to_string(file) else {
            continue;
        };
        let shown = file.strip_prefix(root()).unwrap_or(file).display();
        found.extend(
            violations(&text)
                .into_iter()
                .map(|(line, code)| format!("{shown}:{line}: {code}")),
        );
    }
    if found.is_empty() {
        return Ok(0);
    }
    eprintln!(
        "A time of day written past Settings > General > Time format (CDXC:TimeFormat 2026-12-31 in packages/i18n/src/clock.rs). Use the shared formatter with `{{time}}` in the pattern (\"Times of day\" in ai/ui-rules.md), or say `machine-time: <why>` above it:"
    );
    for line in &found {
        eprintln!("  {line}");
    }
    Ok(1)
}

#[cfg(test)]
mod tests {
    use super::violations;

    #[test]
    fn finds_only_times_for_readers() {
        for bad in [
            r#"at.format("%b %-d %H:%M")"#,
            r#"at.format("%-I:%M %p")"#,
            r#"at.format("%-I:%M:%S %p")"#,
            "d.toLocaleTimeString([])",
            "new Date(at).toLocaleString()",
        ] {
            assert_eq!(violations(bad).len(), 1, "{bad}");
        }
        for good in [
            r#"moment(&at, "%b %-d {time}")"#,
            r#"at.format("%Y-%m-%dT%H:%M:%S")"#,
            r#"strftime('%Y-%m-%dT%H:%M:%fZ', 'now')"#,
            r#"at.format("%Y-%m-%d %H.%M.%S")"#,
            "count.toLocaleString()",
            "// machine-time: a file name.\nat.format(\"%H.%M\")",
            r#"/// "%H:%M" in a comment"#,
            r#"like("%r%f%p%")"#,
            "#[cfg(test)]\nmod tests {\n    at.format(\"%H:%M\")",
        ] {
            assert!(violations(good).is_empty(), "{good}");
        }
    }
}
