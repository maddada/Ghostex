//! Whether everything a tool call changes stays inside the folders it may write in.

use super::*;

#[derive(Default)]
pub(super) struct ExtractedTargets {
    context_dirs: Vec<String>,
    location_paths: Vec<String>,
    raw_input_paths: Vec<String>,
}

fn collect_allowlisted_value(
    value: &Value,
    is_edit_kind: bool,
    is_patch_tool: bool,
    in_raw_input: bool,
    out: &mut ExtractedTargets,
    depth: usize,
) -> bool {
    if depth > MAX_RAW_INPUT_DEPTH {
        return false;
    }
    match value {
        Value::Null => true,
        Value::String(text) if depth == 0 && in_raw_input => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return true;
            }
            if trimmed.starts_with('{') || trimmed.starts_with('[') {
                let Ok(parsed) = serde_json::from_str::<Value>(trimmed) else {
                    return false;
                };
                return collect_allowlisted_value(
                    &parsed,
                    is_edit_kind,
                    is_patch_tool,
                    in_raw_input,
                    out,
                    depth + 1,
                );
            }
            collect_patch_paths(trimmed, &mut out.raw_input_paths)
        }
        Value::Array(items) => {
            for item in items {
                match item {
                    Value::String(s) => {
                        let trimmed = s.trim();
                        if trimmed.is_empty() {
                            return false;
                        }
                        push_unique(&mut out.raw_input_paths, trimmed);
                    }
                    Value::Object(_) | Value::Array(_) => {
                        if !collect_allowlisted_value(
                            item,
                            is_edit_kind,
                            is_patch_tool,
                            in_raw_input,
                            out,
                            depth + 1,
                        ) {
                            return false;
                        }
                    }
                    _ => return false,
                }
            }
            true
        }
        Value::Object(obj) => {
            let is_diff_block = obj
                .get("type")
                .and_then(Value::as_str)
                .is_some_and(|t| t.eq_ignore_ascii_case("diff"));
            let before_count = out.raw_input_paths.len();
            let target_is_snippet = target_key_is_edit_snippet(obj, is_edit_kind);
            let dir_is_context =
                is_edit_kind && has_explicit_file_target(obj, !out.location_paths.is_empty());

            for (key, val) in obj {
                let norm = canonical_key(key);
                if is_context_dir_key(&norm) || (dir_is_context && is_edit_context_dir_key(&norm)) {
                    match val {
                        Value::Null => {}
                        Value::String(s) => {
                            let trimmed = s.trim();
                            if trimmed.is_empty() {
                                return false;
                            }
                            push_unique(&mut out.context_dirs, trimmed);
                        }
                        _ => return false,
                    }
                } else if target_is_snippet && norm == "target" {
                    // Antigravity CLI `edit_file({ Path, Target, Replacement })`: `Target` is the
                    // old code snippet to replace, not a filesystem path.
                    if !matches!(val, Value::Null | Value::String(_)) {
                        return false;
                    }
                } else if is_single_path_key(&norm) {
                    match val {
                        Value::Null => {}
                        Value::String(s) => {
                            let trimmed = s.trim();
                            if trimmed.is_empty() {
                                return false;
                            }
                            push_unique(&mut out.raw_input_paths, trimmed);
                        }
                        _ => return false,
                    }
                } else if is_path_list_or_map_key(&norm) {
                    match val {
                        Value::Null => {}
                        Value::Array(items) => {
                            for item in items {
                                match item {
                                    Value::String(s) => {
                                        let trimmed = s.trim();
                                        if trimmed.is_empty() {
                                            return false;
                                        }
                                        push_unique(&mut out.raw_input_paths, trimmed);
                                    }
                                    Value::Object(_) | Value::Array(_) => {
                                        if !collect_allowlisted_value(
                                            item,
                                            is_edit_kind,
                                            is_patch_tool,
                                            in_raw_input,
                                            out,
                                            depth + 1,
                                        ) {
                                            return false;
                                        }
                                    }
                                    _ => return false,
                                }
                            }
                        }
                        Value::Object(map) => {
                            for (entry_key, entry_val) in map {
                                let trimmed_key = entry_key.trim();
                                if trimmed_key.is_empty() {
                                    return false;
                                }
                                push_unique(&mut out.raw_input_paths, trimmed_key);
                                match entry_val {
                                    Value::Null => {}
                                    Value::String(s) => match norm.as_str() {
                                        "moves" | "renames" => {
                                            let dest = s.trim();
                                            if dest.is_empty() {
                                                return false;
                                            }
                                            push_unique(&mut out.raw_input_paths, dest);
                                        }
                                        "patches" | "diffs" => {
                                            if !collect_patch_paths(s, &mut out.raw_input_paths) {
                                                return false;
                                            }
                                        }
                                        "changes" | "edits" | "files" => {}
                                        _ => return false,
                                    },
                                    Value::Object(_) | Value::Array(_) => {
                                        if !collect_allowlisted_value(
                                            entry_val,
                                            is_edit_kind,
                                            is_patch_tool,
                                            in_raw_input,
                                            out,
                                            depth + 1,
                                        ) {
                                            return false;
                                        }
                                    }
                                    _ => return false,
                                }
                            }
                        }
                        _ => return false,
                    }
                } else if is_patch_key(&norm) {
                    match val {
                        Value::Null => {}
                        Value::String(s) => {
                            if !collect_patch_paths(s, &mut out.raw_input_paths) {
                                // Per-file change objects (such as Codex `FileUpdateChange`:
                                // `{ path, kind: { type, move_path }, diff }`) carry a unified
                                // hunk body for the single file named in `obj` without `---`/`+++`
                                // file headers. Allow a hunk-only `diff` ONLY when `obj` already
                                // has an explicit file path and `diff` contains no file-header
                                // markers that could hide another target path.
                                let hunk_only_per_file = norm == "diff"
                                    && is_edit_kind
                                    && has_explicit_file_target(obj, false)
                                    && !diff_string_has_file_header_markers(s);
                                if !hunk_only_per_file {
                                    return false;
                                }
                            }
                        }
                        Value::Object(_) | Value::Array(_) => {
                            if !collect_allowlisted_value(
                                val,
                                is_edit_kind,
                                true,
                                in_raw_input,
                                out,
                                depth + 1,
                            ) {
                                return false;
                            }
                        }
                        _ => return false,
                    }
                } else if in_raw_input && norm == "arguments" {
                    // Hermes ACP wraps file mutation inputs as `{ tool: "write_file"|"patch",
                    // arguments: { path, ... } }`: accept only a nested object (or null) and
                    // validate every inner key through the same allowlist.
                    let nested_is_patch = is_patch_tool
                        || obj
                            .get("tool")
                            .and_then(Value::as_str)
                            .is_some_and(|t| t.to_ascii_lowercase().contains("patch"));
                    match val {
                        Value::Null => {}
                        Value::Object(_) => {
                            if !collect_allowlisted_value(
                                val,
                                is_edit_kind,
                                nested_is_patch,
                                in_raw_input,
                                out,
                                depth + 1,
                            ) {
                                return false;
                            }
                        }
                        _ => return false,
                    }
                } else if is_known_non_path_key(&norm) {
                    match val {
                        Value::String(s)
                            if in_raw_input
                                && is_patch_tool
                                && matches!(
                                    norm.as_str(),
                                    "content" | "text" | "body" | "data"
                                ) =>
                        {
                            if !collect_patch_paths(s, &mut out.raw_input_paths) {
                                return false;
                            }
                        }
                        Value::Object(_) | Value::Array(_) => {
                            if !collect_allowlisted_value(
                                val,
                                is_edit_kind,
                                is_patch_tool,
                                in_raw_input,
                                out,
                                depth + 1,
                            ) {
                                return false;
                            }
                        }
                        _ => {}
                    }
                } else {
                    // Allowlist rule: non-string scalar metadata (bool/number/null) on unrecognized
                    // keys cannot carry a path; ANY unrecognized string, object, or array fails
                    // closed and shows the approval card.
                    match val {
                        Value::Null | Value::Bool(_) | Value::Number(_) => {}
                        Value::String(_) | Value::Array(_) | Value::Object(_) => return false,
                    }
                }
            }

            if is_diff_block && out.raw_input_paths.len() == before_count {
                return false;
            }
            true
        }
        _ => false,
    }
}

fn extract_mutation_targets(params: &Value) -> Option<ExtractedTargets> {
    let tool_call = params.get("toolCall")?.as_object()?;
    let kind_lower = tool_call
        .get("kind")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let is_edit_kind = kind_lower == "edit";
    let tool_name_lower = tool_call
        .get("name")
        .or_else(|| tool_call.get("title"))
        .and_then(Value::as_str)
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let is_patch_tool = tool_name_lower.contains("patch") || tool_name_lower.contains("diff");

    let mut out = ExtractedTargets::default();

    if let Some(locations) = tool_call.get("locations") {
        if !locations.is_null() {
            let arr = locations.as_array()?;
            for loc in arr {
                let obj = loc.as_object()?;
                let path = obj
                    .get("path")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())?;
                push_unique(&mut out.location_paths, path);
                if let Some(uri) = obj.get("uri") {
                    if !uri.is_null() {
                        let uri_str = uri.as_str().map(str::trim).filter(|s| !s.is_empty())?;
                        push_unique(&mut out.location_paths, uri_str);
                    }
                }
            }
        }
    }

    if let Some(content) = tool_call.get("content") {
        if !content.is_null() {
            match content {
                Value::Array(_) | Value::Object(_) => {
                    if !collect_allowlisted_value(
                        content,
                        is_edit_kind,
                        is_patch_tool,
                        false,
                        &mut out,
                        1,
                    ) {
                        return None;
                    }
                }
                _ => return None,
            }
        }
    }

    if let Some(raw_input) = tool_call.get("rawInput") {
        if !raw_input.is_null()
            && !collect_allowlisted_value(raw_input, is_edit_kind, is_patch_tool, true, &mut out, 0)
        {
            return None;
        }
    }

    if out.location_paths.is_empty() && out.raw_input_paths.is_empty() {
        return None;
    }
    Some(out)
}

fn path_strictly_inside_roots(raw: &str, base: &Path, writable_roots: &[PathBuf]) -> bool {
    let Some(resolved) = resolve_path_with_symlinks(Path::new(raw), base) else {
        return false;
    };
    writable_roots
        .iter()
        .any(|root| resolved != *root && resolved.starts_with(root))
}

/// True only when path extraction accounts for every mutation target using allowlisted shapes,
/// any execution-context directory (`cwd`/`workdir`/`root`) stays inside or equal to
/// `writable_roots`, every `toolCall.locations` path resolves strictly inside `writable_roots`
/// against session `cwd` (never masked by `rawInput.cwd`), AND every `rawInput`/`content` path
/// resolves strictly inside `writable_roots` against BOTH session `cwd` and any `rawInput` context
/// directory.
pub fn file_mutation_stays_inside_roots(
    params: &Value,
    writable_roots: &[PathBuf],
    cwd: &Path,
) -> bool {
    if writable_roots.is_empty() {
        return false;
    }
    let Some(targets) = extract_mutation_targets(params) else {
        return false;
    };
    let canonical_cwd = resolve_path_with_symlinks(cwd, cwd).unwrap_or_else(|| cwd.to_path_buf());

    // Validate every execution-context directory (`cwd`, `workdir`, `root`, or edit `directory`):
    // allowed to equal a writable root; multiple differing context dirs fail closed.
    let mut resolved_ctx: Option<PathBuf> = None;
    for raw_ctx in &targets.context_dirs {
        let Some(resolved) = resolve_path_with_symlinks(Path::new(raw_ctx), &canonical_cwd) else {
            return false;
        };
        if !writable_roots
            .iter()
            .any(|root| resolved == *root || resolved.starts_with(root))
        {
            return false;
        }
        if let Some(prev) = &resolved_ctx {
            if prev != &resolved {
                return false;
            }
        } else {
            resolved_ctx = Some(resolved);
        }
    }

    // `toolCall.locations` are always resolved strictly against session `cwd`.
    if !targets
        .location_paths
        .iter()
        .all(|raw| path_strictly_inside_roots(raw, &canonical_cwd, writable_roots))
    {
        return false;
    }

    // `rawInput` / `content` paths must stay strictly inside roots against `canonical_cwd` AND
    // (when present) against `resolved_ctx`, so `rawInput.cwd` can never mask `../` escapes.
    targets.raw_input_paths.iter().all(|raw| {
        if !path_strictly_inside_roots(raw, &canonical_cwd, writable_roots) {
            return false;
        }
        if let Some(ctx_base) = &resolved_ctx {
            if !path_strictly_inside_roots(raw, ctx_base, writable_roots) {
                return false;
            }
        }
        true
    })
}
