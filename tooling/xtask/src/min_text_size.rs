//! The `cargo xtask typecheck` step that fails when desktop or web-build code draws text under the
//! app's floor: a literal under 13 inside `.text_size(...)`, or a `*TEXT*`/`*FONT*` size constant
//! under 13. The floor is `UI_TEXT_MIN` in apps/desktop/src/app/window/native_modal_kit/scale.rs,
//! where the user's decision is written. A glyph used as an ornament (a ◆ between items) or a size
//! the user asked to be smaller (`UI_TEXT_MARK`) opts out with a `text-floor: <why>` comment on
//! its line or the line above.

use std::fs;
use std::path::{Path, PathBuf};

use crate::util::{root, Res};

const FLOOR: f32 = 13.0;
const ROOTS: &[&str] = &["apps/desktop/src", "apps/gpui-web/src"];
const ALLOW: &str = "text-floor:";

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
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
        if kind.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

/// The number literals in `arg` that are sizes: not an offset (`- 1.0`), a bound (`< 10`) or a
/// factor under 1.
fn small_sizes(arg: &str) -> Vec<f32> {
    let bytes = arg.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let starts_word = i == 0
            || !(bytes[i - 1].is_ascii_alphanumeric()
                || bytes[i - 1] == b'_'
                || bytes[i - 1] == b'.');
        if bytes[i].is_ascii_digit() && starts_word {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            let ends_word =
                i == bytes.len() || !(bytes[i].is_ascii_alphabetic() || bytes[i] == b'_');
            let before = arg[..start].trim_end();
            let operand = before.ends_with(['+', '-', '/', '%', '<', '>', '=']);
            if let (true, false, Ok(value)) = (
                ends_word,
                operand,
                arg[start..i].trim_end_matches('.').parse::<f32>(),
            ) {
                if (2.0..FLOOR).contains(&value) {
                    found.push(value);
                }
            }
        } else {
            i += 1;
        }
    }
    found
}

fn line_of(text: &str, at: usize) -> usize {
    text[..at].matches('\n').count() + 1
}

fn allowed(lines: &[&str], line: usize) -> bool {
    let here = lines.get(line - 1).is_some_and(|l| l.contains(ALLOW));
    let above = line >= 2 && lines.get(line - 2).is_some_and(|l| l.contains(ALLOW));
    here || above
}

/// Every place under the floor, as `path:line: what`.
fn violations(path: &Path, text: &str) -> Vec<String> {
    let rel = path
        .strip_prefix(root())
        .unwrap_or(path)
        .display()
        .to_string();
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(found) = text[from..].find(".text_size(") {
        let open = from + found + ".text_size(".len();
        let mut depth = 1;
        let mut end = open;
        for (offset, ch) in text[open..].char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                end = open + offset;
                break;
            }
        }
        let arg = &text[open..end];
        let line = line_of(text, open);
        if !small_sizes(arg).is_empty() && !allowed(&lines, line) {
            out.push(format!("{rel}:{line}: .text_size({})", arg.trim()));
        }
        from = end.max(open);
    }
    for (index, raw) in lines.iter().enumerate() {
        let line = raw.trim_start();
        let Some(rest) = line
            .strip_prefix("const ")
            .or_else(|| line.split_once(" const ").map(|(_, r)| r))
        else {
            continue;
        };
        let Some((name, value)) = rest.split_once(": f32 =") else {
            continue;
        };
        let name = name.trim();
        let text_like = name.contains("TEXT") || name.contains("FONT");
        let other = [
            "ICON",
            "WIDTH",
            "HEIGHT",
            "GAP",
            "PAD",
            "RADIUS",
            "ALPHA",
            "OPACITY",
            "STEP",
            "LINE",
            "INSET",
            "OFFSET",
            "CHAR",
            "STROKE",
            "MIN_TERMINAL",
        ]
        .iter()
        .any(|word| name.contains(word));
        if !text_like || other {
            continue;
        }
        let value = value.trim().trim_end_matches(';').trim();
        if let Ok(number) = value.parse::<f32>() {
            if (2.0..FLOOR).contains(&number) && !allowed(&lines, index + 1) {
                out.push(format!("{rel}:{}: const {name} = {value}", index + 1));
            }
        }
    }
    out
}

pub fn check() -> Res<i32> {
    let mut files = Vec::new();
    for dir in ROOTS {
        rust_files(&root().join(dir), &mut files);
    }
    files.sort();
    let mut found = Vec::new();
    for file in &files {
        if let Ok(text) = fs::read_to_string(file) {
            found.extend(violations(file, &text));
        }
    }
    if found.is_empty() {
        return Ok(0);
    }
    eprintln!(
        "Text under the app's 13px floor (UI_TEXT_MIN, the chat box pills' size; CDXC:DesignSystem 2026-12-12 in native_modal_kit/scale.rs). Raise it to 13 or more (times the area's zoom):"
    );
    for line in &found {
        eprintln!("  {line}");
    }
    Ok(1)
}
