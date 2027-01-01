//! The files a patch or diff changes.

pub(super) fn push_unique(paths: &mut Vec<String>, path: &str) {
    if !paths.iter().any(|existing| existing == path) {
        paths.push(path.to_string());
    }
}

/// Clean a single unquoted diff path token (stripping trailing `\t` timestamp and `a/` / `b/`).
/// Fails closed (`Err(())`) on quoted paths (`"`), backslash escapes (`\`), or ASCII spaces
/// (which could hide space-delimited timestamps such as `+++ b/evil_link 2026-11-22 15:00:00`).
fn parse_diff_path_token(raw: &str) -> Result<Option<String>, ()> {
    let without_tab = raw.split('\t').next().unwrap_or(raw).trim();
    if without_tab.is_empty() {
        return Err(());
    }
    if without_tab.contains('"')
        || without_tab.contains('\\')
        || without_tab.chars().any(char::is_whitespace)
    {
        return Err(());
    }
    if without_tab == "/dev/null" {
        return Ok(None);
    }
    let stripped = without_tab
        .strip_prefix("a/")
        .or_else(|| without_tab.strip_prefix("b/"))
        .unwrap_or(without_tab)
        .trim();
    if stripped.is_empty() {
        return Err(());
    }
    if stripped == "/dev/null" {
        return Ok(None);
    }
    Ok(Some(stripped.to_string()))
}

/// Parse unified diff hunk header `@@ -a[,b] +c[,d] @@` into `(old_lines, new_lines)`.
fn parse_unified_hunk_counts(line: &str) -> Option<(usize, usize)> {
    let rest = line.strip_prefix("@@ -")?;
    let (ranges, _) = rest.split_once(" @@")?;
    let (old_part, new_part) = ranges.split_once(" +")?;
    let parse_count = |part: &str| -> Option<usize> {
        match part.split_once(',') {
            Some((_, count)) => count.trim().parse::<usize>().ok(),
            None => Some(1),
        }
    };
    Some((parse_count(old_part)?, parse_count(new_part)?))
}

/// Strip `prefix` followed by at least one ASCII space or tab (`--- `, `---\t`, `+++ `, `+++\t`).
fn strip_diff_marker_ws<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(marker)?;
    let first = rest.as_bytes().first().copied()?;
    if first == b' ' || first == b'\t' {
        Some(rest.trim_start_matches([' ', '\t']))
    } else {
        None
    }
}

/// Hunk-aware extractor for `apply_patch` headers and unified diff headers.
/// - Ignores hunk body lines so code/comments inside diffs (like SQL `-- ` or strings mentioning
///   `*** Update File:`) are never mistaken for file headers.
/// - Accepts both spaces and tabs after `---`/`+++`.
/// - Fails closed (`false`) on quoted/escaped diff headers, malformed `diff --git` lines, or any
///   non-empty patch yielding zero paths.
pub(super) fn collect_patch_paths(patch: &str, paths: &mut Vec<String>) -> bool {
    if patch.trim().is_empty() {
        return false;
    }
    let mut found = 0usize;
    let mut in_apply_patch = false;
    let mut in_apply_hunk = false;
    let mut hunk_old_rem: usize = 0;
    let mut hunk_new_rem: usize = 0;
    let mut prev_hunk_line_was_triple_minus = false;

    for raw_line in patch.lines() {
        // Inside a unified diff hunk: consume exact expected old/new lines without scanning body.
        // Fail closed if an inflated hunk hides a `--- ` + `+++ ` file header pair or terminates
        // early at a non-hunk header or EOF with remaining lines.
        if hunk_old_rem > 0 || hunk_new_rem > 0 {
            if prev_hunk_line_was_triple_minus && strip_diff_marker_ws(raw_line, "+++").is_some() {
                return false;
            }
            if raw_line.starts_with('-') {
                if hunk_old_rem == 0 {
                    return false;
                }
                prev_hunk_line_was_triple_minus = strip_diff_marker_ws(raw_line, "---").is_some();
                hunk_old_rem -= 1;
                continue;
            } else if raw_line.starts_with('+') {
                if hunk_new_rem == 0 {
                    return false;
                }
                prev_hunk_line_was_triple_minus = false;
                hunk_new_rem -= 1;
                continue;
            } else if raw_line.starts_with(' ') || raw_line.is_empty() {
                if hunk_old_rem == 0 || hunk_new_rem == 0 {
                    return false;
                }
                prev_hunk_line_was_triple_minus = false;
                hunk_old_rem -= 1;
                hunk_new_rem -= 1;
                continue;
            } else if raw_line.starts_with("\\ No newline") {
                prev_hunk_line_was_triple_minus = false;
                continue;
            }
            // Non-hunk line while counts are still non-zero: inflated/malformed hunk -> fail closed.
            return false;
        }
        prev_hunk_line_was_triple_minus = false;

        let trimmed = raw_line.trim_start();
        if (!in_apply_patch && trimmed == "*** Begin Patch") || raw_line == "*** Begin Patch" {
            in_apply_patch = true;
            in_apply_hunk = false;
            continue;
        }
        // Only match `*** End Patch` at column 0 when inside an `apply_patch` hunk so an indented
        // context line `" *** End Patch"` never exits hunk tracking prematurely.
        if (in_apply_hunk && raw_line == "*** End Patch")
            || (!in_apply_hunk && trimmed == "*** End Patch")
        {
            in_apply_patch = false;
            in_apply_hunk = false;
            continue;
        }

        // `apply_patch` file header lines start at column 0 (or after Begin Patch, never inside a
        // `+`/`-`/` ` hunk body line).
        if !in_apply_hunk || raw_line.starts_with("*** ") {
            let mut matched_apply = false;
            let candidate = if in_apply_patch { raw_line } else { trimmed };
            if let Some(rest) = candidate.strip_prefix("*** Move File:") {
                let Some((src, dst)) = rest.split_once("->") else {
                    return false;
                };
                let src = src.trim();
                let dst = dst.trim();
                if src.is_empty() || dst.is_empty() || src.contains('"') || dst.contains('"') {
                    return false;
                }
                push_unique(paths, src);
                push_unique(paths, dst);
                found += 2;
                in_apply_patch = true;
                in_apply_hunk = false;
                continue;
            }
            for prefix in [
                "*** Update File:",
                "*** Add File:",
                "*** Delete File:",
                "*** Move to:",
            ] {
                if let Some(rest) = candidate.strip_prefix(prefix) {
                    let target = rest.trim();
                    if target.is_empty() || target.contains('"') {
                        return false;
                    }
                    push_unique(paths, target);
                    found += 1;
                    in_apply_patch = true;
                    in_apply_hunk = false;
                    matched_apply = true;
                    break;
                }
            }
            if matched_apply {
                continue;
            }
        }

        if in_apply_patch {
            if raw_line.starts_with("@@") {
                in_apply_hunk = true;
            }
            continue;
        }

        // Unified diff hunk header.
        if let Some((old_c, new_c)) = parse_unified_hunk_counts(raw_line) {
            hunk_old_rem = old_c;
            hunk_new_rem = new_c;
            continue;
        }

        // Unified diff `diff --git a/foo b/bar` (strictly 2 unquoted tokens; fail closed otherwise).
        if let Some(rest) = raw_line.strip_prefix("diff --git ") {
            if rest.contains('"') || rest.contains('\\') {
                return false;
            }
            let tokens: Vec<&str> = rest.split_whitespace().collect();
            if tokens.len() != 2 {
                return false;
            }
            for token in tokens {
                match parse_diff_path_token(token) {
                    Ok(Some(p)) => {
                        push_unique(paths, &p);
                        found += 1;
                    }
                    Ok(None) => {}
                    Err(()) => return false,
                }
            }
            continue;
        }

        // Unified diff `---` / `+++` headers (space OR tab after marker).
        if let Some(rest) =
            strip_diff_marker_ws(raw_line, "---").or_else(|| strip_diff_marker_ws(raw_line, "+++"))
        {
            match parse_diff_path_token(rest) {
                Ok(Some(p)) => {
                    push_unique(paths, &p);
                    found += 1;
                }
                Ok(None) => {}
                Err(()) => return false,
            }
            continue;
        }

        // Git rename/copy headers.
        for prefix in ["rename from ", "rename to ", "copy from ", "copy to "] {
            if let Some(rest) = raw_line.strip_prefix(prefix) {
                match parse_diff_path_token(rest) {
                    Ok(Some(p)) => {
                        push_unique(paths, &p);
                        found += 1;
                    }
                    Ok(None) => {}
                    Err(()) => return false,
                }
                break;
            }
        }
    }

    if hunk_old_rem > 0 || hunk_new_rem > 0 {
        return false;
    }

    found > 0
}

/// True when `diff` contains any patch or unified-diff file-header marker (which must be parsed
/// by `collect_patch_paths` rather than treated as a single-file hunk body).
pub(super) fn diff_string_has_file_header_markers(diff: &str) -> bool {
    for raw_line in diff.lines() {
        let trimmed = raw_line.trim_start();
        if trimmed.starts_with("diff --git ")
            || strip_diff_marker_ws(trimmed, "---").is_some()
            || strip_diff_marker_ws(trimmed, "+++").is_some()
            || trimmed.starts_with("*** Begin Patch")
            || trimmed.starts_with("*** Update File:")
            || trimmed.starts_with("*** Add File:")
            || trimmed.starts_with("*** Delete File:")
            || trimmed.starts_with("*** Move to:")
            || trimmed.starts_with("rename from ")
            || trimmed.starts_with("rename to ")
            || trimmed.starts_with("copy from ")
            || trimmed.starts_with("copy to ")
        {
            return true;
        }
    }
    false
}
