//! Long connector tool answers saved whole to a private file per chat, so an agent gets the
//! beginning, the exact length, Ghostex's size limit and the path to read the rest instead of
//! losing everything past 30,000 characters.
//!
//! CDXC:Connectors 2026-12-29 WHY:
//! Own MCP servers (`servers/tools.rs`) and Composio (`composio/tools.rs`) used to cut every
//! answer at 30,000 characters and drop the rest. Moving the limit here (`agent/calls.rs`) covers
//! every connector provider in one step and always writes on the chat's computer, even when
//! another main computer ran Composio or Executor. Files go under `<app data>/connector-answers/
//! <project-hash>/<session-hash>/` with owner-only permissions rather than `<app data>/i` or `/f`
//! (which every chat may read without asking), never use the server's or tool's own text in the
//! file name, and put the notice with the path and full length before a 10,000-character preview
//! so an agent that shortens long tool answers itself never drops the path.
//! SEE-ALSO: server/src/acp/driver_claude/messages.rs (`handed_read`),
//! server/src/acp/claude_flagged.rs (`read_stays_inside`),
//! server/src/pi_chat_channel.rs (`read_grants`),
//! server/src/agents/home_secret_folders.rs (`gxserver_private_paths`),
//! server/src/platform/owner_only.rs (`private_dirs`),
//! server/src/server/session_remove.rs,
//! server/src/storage_cleanup/caches.rs (`prune_connector_answers`).

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};
use sha2::{Digest as _, Sha256};

use crate::paths::GxserverPaths;

use super::session::AgentSession;

/// Folder under `app_data_dir` that holds per-chat saved connector answers.
pub(crate) const CONNECTOR_ANSWERS_DIR: &str = "connector-answers";
/// Answers up to this many characters stay inline, unchanged.
pub(crate) const INLINE_LIMIT_CHARS: usize = 30_000;
/// How much of a saved long answer the agent gets inline after the notice line.
pub(crate) const PREVIEW_LIMIT_CHARS: usize = 10_000;
/// The largest answer Ghostex writes to one saved file (10 MiB).
pub(crate) const MAX_FILE_BYTES: usize = 10 * 1024 * 1024;
/// [`MAX_FILE_BYTES`] in MiB, for user- and agent-facing messages.
pub(crate) const MAX_FILE_MIB: usize = MAX_FILE_BYTES / (1024 * 1024);
/// Total saved answer bytes kept for one chat before its oldest answer files are dropped.
const MAX_SESSION_BYTES: u64 = 100 * 1024 * 1024;
/// Suffix an older Ghostex's `clip(..., 30_000)` appended to cut answers.
const OLDER_TRUNCATED_SUFFIX: &str = "…[truncated]";

fn hash_prefix(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            hasher.update([0]);
        }
        hasher.update(part.as_bytes());
    }
    let digest = hasher.finalize();
    hex::encode(&digest[..16])
}

fn root_dir(paths: &GxserverPaths) -> PathBuf {
    paths.app_data_dir.join(CONNECTOR_ANSWERS_DIR)
}

fn project_dir(paths: &GxserverPaths, project_id: &str) -> PathBuf {
    root_dir(paths).join(hash_prefix(&["connector-answers-project-v1", project_id]))
}

fn session_dir(paths: &GxserverPaths, project_id: &str, session_id: &str) -> PathBuf {
    project_dir(paths, project_id).join(hash_prefix(&[
        "connector-answers-session-v1",
        project_id,
        session_id,
    ]))
}

/// True when `path` exists as a real directory (never a symbolic link).
fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|meta| !meta.file_type().is_symlink() && meta.file_type().is_dir())
        .unwrap_or(false)
}

/// Canonical folder for `(project_id, session_id)` if it exists as a real directory under the
/// real `connector-answers` root (no symbolic links at any level). Used to let only this chat's
/// agent read its own saved answers without a permission card.
pub(crate) fn session_dir_if_present(
    paths: &GxserverPaths,
    project_id: &str,
    session_id: &str,
) -> Option<PathBuf> {
    if project_id.trim().is_empty() || session_id.trim().is_empty() {
        return None;
    }
    let root = root_dir(paths);
    let project = project_dir(paths, project_id);
    let session = session_dir(paths, project_id, session_id);
    if !is_real_dir(&root) || !is_real_dir(&project) || !is_real_dir(&session) {
        return None;
    }
    let canon_root = fs::canonicalize(&root).ok()?;
    let canon_project = fs::canonicalize(&project).ok()?;
    let canon_session = fs::canonicalize(&session).ok()?;
    if canon_project.parent() != Some(canon_root.as_path())
        || canon_session.parent() != Some(canon_project.as_path())
    {
        return None;
    }
    Some(canon_session)
}

/// Removes one chat's saved connector answers (and its project folder if that leaves it empty).
/// Refuses to follow symbolic links.
pub(crate) fn remove_session_answers(paths: &GxserverPaths, project_id: &str, session_id: &str) {
    if project_id.trim().is_empty() || session_id.trim().is_empty() {
        return;
    }
    let root = root_dir(paths);
    let project = project_dir(paths, project_id);
    let session = session_dir(paths, project_id, session_id);
    if !is_real_dir(&root) || !is_real_dir(&project) || !is_real_dir(&session) {
        return;
    }
    let _ = fs::remove_dir_all(&session);
    // Succeeds only when no other chat of this project has saved answers left.
    let _ = fs::remove_dir(&project);
}

/// Removes every chat's saved connector answers for a deleted project. Refuses to follow symlinks.
pub(crate) fn remove_project_answers(paths: &GxserverPaths, project_id: &str) {
    if project_id.trim().is_empty() {
        return;
    }
    let root = root_dir(paths);
    let project = project_dir(paths, project_id);
    if !is_real_dir(&root) || !is_real_dir(&project) {
        return;
    }
    let _ = fs::remove_dir_all(&project);
}

fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "refusing non-directory or symlink path",
                ));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if meta.permissions().mode() & 0o777 != 0o700 {
                    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
                }
            }
            crate::platform::owner_only::restrict_dir_or_fail(dir).map_err(io::Error::other)?;
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            #[cfg(unix)]
            let created = {
                use std::os::unix::fs::DirBuilderExt;
                fs::DirBuilder::new().mode(0o700).create(dir)
            };
            #[cfg(not(unix))]
            let created = fs::create_dir(dir);
            match created {
                Ok(()) => {}
                Err(create_err) if create_err.kind() == io::ErrorKind::AlreadyExists => {
                    let meta = fs::symlink_metadata(dir)?;
                    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "refusing non-directory or symlink path",
                        ));
                    }
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        if meta.permissions().mode() & 0o777 != 0o700 {
                            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
                        }
                    }
                }
                Err(create_err) => return Err(create_err),
            }
            crate::platform::owner_only::restrict_dir_or_fail(dir).map_err(io::Error::other)?;
            Ok(())
        }
        Err(error) => Err(error),
    }
}

fn ensure_session_dir(
    paths: &GxserverPaths,
    project_id: &str,
    session_id: &str,
) -> io::Result<PathBuf> {
    if project_id.trim().is_empty() || session_id.trim().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "missing session identity",
        ));
    }
    fs::create_dir_all(&paths.app_data_dir)?;
    let root = root_dir(paths);
    ensure_private_dir(&root)?;
    let project = project_dir(paths, project_id);
    ensure_private_dir(&project)?;
    let session = session_dir(paths, project_id, session_id);
    ensure_private_dir(&session)?;
    fs::canonicalize(&session)
}

fn prune_session_quota(dir: &Path, incoming_bytes: u64, max_session_bytes: u64) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    let mut total: u64 = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.file_type().is_file() {
            continue;
        }
        let len = meta.len();
        total = total.saturating_add(len);
        let modified = meta.modified().unwrap_or(UNIX_EPOCH);
        files.push((modified, len, path));
    }
    if total.saturating_add(incoming_bytes) <= max_session_bytes {
        return;
    }
    files.sort_by_key(|(modified, _, _)| *modified);
    for (_, len, path) in files {
        if total.saturating_add(incoming_bytes) <= max_session_bytes {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
        }
    }
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}

fn write_private_answer(
    dir: &Path,
    ext: &str,
    bytes: &[u8],
    max_session_bytes: u64,
) -> io::Result<PathBuf> {
    prune_session_quota(dir, bytes.len() as u64, max_session_bytes);
    let stamp = now_ms();
    for _ in 0..8 {
        let token = &uuid::Uuid::new_v4().simple().to_string()[..8];
        let path = dir.join(format!("answer-{stamp}-{token}.{ext}"));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = match options.open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        };
        crate::platform::owner_only::restrict_file(&path);
        if let Err(error) = file.write_all(bytes).and_then(|()| file.flush()) {
            let _ = fs::remove_file(&path);
            return Err(error);
        }
        return Ok(path);
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "couldn't pick a unique answer filename",
    ))
}

fn slice_chars(text: &str, max_chars: usize) -> &str {
    match text.char_indices().nth(max_chars) {
        Some((index, _)) => &text[..index],
        None => text,
    }
}

fn floor_char_boundary(text: &str, max_bytes: usize) -> usize {
    let mut end = max_bytes.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    end
}

fn format_count(count: usize) -> String {
    let digits = count.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Drops Windows' `\\?\` verbatim prefix from a canonicalized path shown to an agent so tools
/// receive a normal path (`C:\…` or `\\host\share\…`). Comparisons still resolve both sides.
fn without_verbatim_prefix(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}");
    }
    match path.strip_prefix(r"\\?\") {
        Some(rest)
            if rest.len() >= 3
                && rest.as_bytes()[0].is_ascii_alphabetic()
                && rest.as_bytes()[1] == b':'
                && rest.as_bytes()[2] == b'\\' =>
        {
            rest.to_string()
        }
        _ => path.to_string(),
    }
}

fn looks_like_json(text: &str) -> bool {
    let trimmed = text.trim();
    (trimmed.starts_with('{') || trimmed.starts_with('['))
        && serde_json::from_str::<Value>(trimmed).is_ok()
}

/// True when `text` matches what an older Ghostex's `clip(..., 30_000)` produced on a remote main
/// computer (`30,000` characters followed by `…[truncated]`, optionally preceded by `"Error: "` or
/// a SpaceApps header line).
fn looks_cut_by_older_main(text: &str) -> bool {
    let Some(before_suffix) = text.strip_suffix(OLDER_TRUNCATED_SUFFIX) else {
        return false;
    };
    let body = before_suffix
        .strip_prefix("Error: ")
        .unwrap_or(before_suffix);
    if body.chars().count() == INLINE_LIMIT_CHARS {
        return true;
    }
    // `space_apps::Reach::Found` prepends `<note>\n\n` in front of `COMPOSIO_SEARCH_TOOLS`.
    before_suffix.split_once("\n\n").is_some_and(|(_, rest)| {
        let rest = rest.strip_prefix("Error: ").unwrap_or(rest);
        rest.chars().count() == INLINE_LIMIT_CHARS
    })
}

struct ExtractedAnswer {
    text: String,
    non_text_blocks: Vec<Value>,
    is_error: bool,
    has_structured_content: bool,
}

fn extract_answer(answer: &Value) -> Option<ExtractedAnswer> {
    let is_error = answer.get("isError").and_then(Value::as_bool) == Some(true);
    let mut text_parts = Vec::new();
    let mut non_text_blocks = Vec::new();
    if let Some(content) = answer.get("content").and_then(Value::as_array) {
        for block in content {
            if block.get("type").and_then(Value::as_str) == Some("text") {
                if let Some(text) = block.get("text").and_then(Value::as_str) {
                    text_parts.push(text);
                }
            } else {
                non_text_blocks.push(block.clone());
            }
        }
    }
    let has_structured_content = answer
        .get("structuredContent")
        .is_some_and(|value| !value.is_null());
    let joined = text_parts.join("\n");
    if !joined.is_empty() {
        return Some(ExtractedAnswer {
            text: joined,
            non_text_blocks,
            is_error,
            has_structured_content,
        });
    }
    if has_structured_content {
        let structured = answer.get("structuredContent")?;
        let text = serde_json::to_string_pretty(structured).unwrap_or_default();
        return Some(ExtractedAnswer {
            text,
            non_text_blocks,
            is_error,
            has_structured_content,
        });
    }
    None
}

fn rebuild_answer(text: String, non_text_blocks: Vec<Value>, is_error: bool) -> Value {
    let mut content = Vec::with_capacity(1 + non_text_blocks.len());
    content.push(json!({ "type": "text", "text": text }));
    content.extend(non_text_blocks);
    let mut map = Map::new();
    map.insert("content".to_string(), Value::Array(content));
    map.insert("isError".to_string(), Value::Bool(is_error));
    Value::Object(map)
}

/// Fast check before offloading to `spawn_blocking`: returns `false` when `answer` fits inline
/// and does not need disk I/O.
pub(crate) fn needs_fitting(answer: &Value, remote_main: Option<&str>) -> bool {
    let Some(extracted) = extract_answer(answer) else {
        return false;
    };
    if remote_main.is_some() && looks_cut_by_older_main(&extracted.text) {
        return true;
    }
    if extracted.text.chars().count() > INLINE_LIMIT_CHARS {
        return true;
    }
    if extracted.has_structured_content {
        if let Some(structured) = answer.get("structuredContent") {
            let structured_text = serde_json::to_string(structured).unwrap_or_default();
            if structured_text.chars().count() > INLINE_LIMIT_CHARS {
                return true;
            }
        }
    }
    false
}

/// Fits a connector answer for an agent: answers up to 30,000 characters pass through unchanged;
/// longer ones are saved whole (up to 10 MiB) to a private file in this chat's own folder, and
/// the agent receives a notice line (with the full length, size limit and path) followed by the
/// first 10,000 characters. Preserves `isError`.
pub(crate) fn fit(
    paths: &GxserverPaths,
    session: &AgentSession,
    answer: Value,
    remote_main: Option<&str>,
) -> Value {
    fit_with_limits(
        paths,
        session,
        answer,
        remote_main,
        MAX_FILE_BYTES,
        MAX_SESSION_BYTES,
    )
}

#[cfg(test)]
pub(crate) fn save_for_test(
    paths: &GxserverPaths,
    project_id: &str,
    session_id: &str,
    answer: Value,
) -> Value {
    let session = AgentSession {
        project_id: project_id.to_string(),
        session_id: session_id.to_string(),
        workspace: "default".to_string(),
        reads_only: false,
        api_chat: false,
    };
    fit(paths, &session, answer, None)
}

fn fit_with_limits(
    paths: &GxserverPaths,
    session: &AgentSession,
    answer: Value,
    remote_main: Option<&str>,
    max_file_bytes: usize,
    max_session_bytes: u64,
) -> Value {
    let Some(extracted) = extract_answer(&answer) else {
        return answer;
    };

    if let Some(main_name) = remote_main {
        if looks_cut_by_older_main(&extracted.text) {
            let notice = format!(
                "[This answer was cut at {} characters by an older Ghostex on {main_name}, so the rest isn't available here. Update Ghostex on {main_name} to save long answers whole.]\n\n{}",
                format_count(INLINE_LIMIT_CHARS),
                extracted.text
            );
            return rebuild_answer(notice, extracted.non_text_blocks, extracted.is_error);
        }
    }

    let mut full_text = extracted.text;
    let mut total_chars = full_text.chars().count();
    let mut appended_structured = false;
    if total_chars <= INLINE_LIMIT_CHARS {
        // Handle an Executor answer whose text summary is short while `structuredContent` is huge.
        if extracted.has_structured_content {
            if let Some(structured) = answer.get("structuredContent") {
                let structured_text = serde_json::to_string_pretty(structured).unwrap_or_default();
                let structured_chars = structured_text.chars().count();
                if structured_chars > INLINE_LIMIT_CHARS {
                    full_text = structured_text;
                    total_chars = structured_chars;
                } else {
                    return answer;
                }
            } else {
                return answer;
            }
        } else {
            return answer;
        }
    } else if extracted.has_structured_content {
        // When `content` text is already long and `structuredContent` holds something different,
        // keep both in the saved file instead of silently dropping `structuredContent`.
        if let Some(structured) = answer.get("structuredContent") {
            let same_as_text = serde_json::from_str::<Value>(full_text.trim())
                .ok()
                .as_ref()
                == Some(structured);
            if !same_as_text {
                if let Ok(pretty) = serde_json::to_string_pretty(structured) {
                    full_text = format!("{full_text}\n\n--- structuredContent ---\n{pretty}");
                    total_chars = full_text.chars().count();
                    appended_structured = true;
                }
            }
        }
    }

    // Bot API chats are denied `gxserver_private_paths()` (including `connector-answers`) by
    // their sandbox, so they must not be handed a file path they cannot read.
    if session.api_chat {
        let preview = slice_chars(&full_text, INLINE_LIMIT_CHARS);
        let shown_chars = preview.chars().count();
        let replacement = format!(
            "[Only the first {} of {} characters are shown below. Bot API chats can't read saved connector answer files, so the rest isn't available here. Ask for fewer items or a smaller range.]\n\n{preview}",
            format_count(shown_chars),
            format_count(total_chars),
        );
        return rebuild_answer(replacement, extracted.non_text_blocks, extracted.is_error);
    }

    let capped = full_text.len() > max_file_bytes;
    let to_save = if capped {
        let end = floor_char_boundary(&full_text, max_file_bytes);
        &full_text[..end]
    } else {
        full_text.as_str()
    };
    let ext = if !capped && !appended_structured && looks_like_json(to_save) {
        "json"
    } else {
        "txt"
    };

    let saved = ensure_session_dir(paths, &session.project_id, &session.session_id)
        .and_then(|dir| write_private_answer(&dir, ext, to_save.as_bytes(), max_session_bytes));

    let replacement = match saved {
        Ok(path) => {
            let preview = slice_chars(&full_text, PREVIEW_LIMIT_CHARS);
            let shown_chars = preview.chars().count();
            let path_display = without_verbatim_prefix(&path.display().to_string());
            if capped {
                let saved_chars = to_save.chars().count();
                format!(
                    "[Only the first {} of {} characters are shown below. This answer exceeded Ghostex's {} MiB limit per saved connector answer, so the first {} characters were saved in {path_display}. Read them there, or ask for fewer items or a smaller range.]\n\n{preview}",
                    format_count(shown_chars),
                    format_count(total_chars),
                    MAX_FILE_MIB,
                    format_count(saved_chars),
                )
            } else {
                format!(
                    "[Only the first {} of {} characters are shown below. The whole answer ({} characters; Ghostex saves up to {} MiB per answer) is saved in {path_display}. Read the rest there.]\n\n{preview}",
                    format_count(shown_chars),
                    format_count(total_chars),
                    format_count(total_chars),
                    MAX_FILE_MIB,
                )
            }
        }
        Err(error) => {
            let preview = slice_chars(&full_text, INLINE_LIMIT_CHARS);
            let shown_chars = preview.chars().count();
            format!(
                "[Only the first {} of {} characters are shown below. Ghostex couldn't save the rest to a file ({error}).]\n\n{preview}",
                format_count(shown_chars),
                format_count(total_chars),
            )
        }
    };

    rebuild_answer(replacement, extracted.non_text_blocks, extracted.is_error)
}

#[cfg(test)]
mod tests {
    use super::super::calls::text_result;
    use super::*;

    fn test_paths(dir: &Path) -> GxserverPaths {
        crate::paths::get_gxserver_paths(Some(dir.to_path_buf()))
    }

    fn test_session(project_id: &str, session_id: &str) -> AgentSession {
        AgentSession {
            project_id: project_id.to_string(),
            session_id: session_id.to_string(),
            workspace: "default".to_string(),
            reads_only: false,
            api_chat: false,
        }
    }

    fn extract_saved_path(text: &str) -> PathBuf {
        let marker = "saved in ";
        let start = text.find(marker).expect("saved path marker") + marker.len();
        let rest = &text[start..];
        let end = rest.find(". Read ").expect("path end");
        PathBuf::from(&rest[..end])
    }

    #[test]
    fn answers_up_to_30000_chars_stay_unchanged() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let paths = test_paths(tmp.path());
        let session = test_session("proj-1", "sess-1");

        let exact = "a".repeat(INLINE_LIMIT_CHARS);
        let original = text_result(exact.clone(), false);
        assert!(!needs_fitting(&original, None));
        let out = fit(&paths, &session, original.clone(), None);
        assert_eq!(out, original);
        assert!(session_dir_if_present(&paths, "proj-1", "sess-1").is_none());
    }

    #[test]
    fn answers_over_30000_chars_save_whole_with_multibyte_and_preserve_error() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let paths = test_paths(tmp.path());
        let session = test_session("proj-1", "sess-1");

        // 30,001 multibyte characters (emoji + CJK + ASCII)
        let mut body = "🚀界a".repeat(10_000);
        body.push('Ω');
        assert_eq!(body.chars().count(), INLINE_LIMIT_CHARS + 1);

        let answer = text_result(body.clone(), true);
        assert!(needs_fitting(&answer, None));
        let out = fit(&paths, &session, answer, None);
        assert_eq!(out["isError"], Value::Bool(true));

        let out_text = out["content"][0]["text"].as_str().expect("text");
        assert!(out_text.contains("10,000 of 30,001 characters"));
        assert!(out_text.contains("10 MiB"));
        let saved_path = extract_saved_path(out_text);
        assert_eq!(saved_path.extension().and_then(|e| e.to_str()), Some("txt"));
        let on_disk = fs::read_to_string(&saved_path).expect("read saved file");
        assert_eq!(on_disk, body);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file_mode = fs::metadata(&saved_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(file_mode, 0o600);
            let dir_mode = fs::metadata(saved_path.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700);
        }
    }

    #[test]
    fn json_answers_get_json_extension() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let paths = test_paths(tmp.path());
        let session = test_session("proj-1", "sess-1");

        let payload = json!({ "data": "x".repeat(INLINE_LIMIT_CHARS + 500) }).to_string();
        let out = fit(&paths, &session, text_result(payload.clone(), false), None);
        assert_eq!(out["isError"], Value::Bool(false));
        let out_text = out["content"][0]["text"].as_str().expect("text");
        let saved_path = extract_saved_path(out_text);
        assert_eq!(
            saved_path.extension().and_then(|e| e.to_str()),
            Some("json")
        );
        assert_eq!(fs::read_to_string(&saved_path).unwrap(), payload);
    }

    #[test]
    fn answers_over_max_file_bytes_cap_cleanly_and_state_limit() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let paths = test_paths(tmp.path());
        let session = test_session("proj-1", "sess-1");

        // Multibyte text exceeding a 64 KiB test cap
        let body = "é".repeat(40_000); // 80,000 bytes, 40,000 chars
        let out = fit_with_limits(
            &paths,
            &session,
            text_result(body.clone(), false),
            None,
            64 * 1024,
            MAX_SESSION_BYTES,
        );
        let out_text = out["content"][0]["text"].as_str().expect("text");
        assert!(out_text.contains("exceeded Ghostex's 10 MiB limit"));
        let saved_path = extract_saved_path(out_text);
        assert_eq!(saved_path.extension().and_then(|e| e.to_str()), Some("txt"));
        let on_disk = fs::read_to_string(&saved_path).expect("read capped file");
        assert!(on_disk.len() <= 64 * 1024);
        assert!(body.starts_with(&on_disk));
    }

    #[test]
    fn save_failure_falls_back_to_30000_chars_with_full_length() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let paths = test_paths(tmp.path());
        let session = test_session("proj-1", "sess-1");

        // Block `connector-answers` by putting a regular file at its path.
        fs::create_dir_all(&paths.app_data_dir).unwrap();
        fs::write(root_dir(&paths), b"blocker").unwrap();

        let body = "z".repeat(45_000);
        let out = fit(&paths, &session, text_result(body, true), None);
        assert_eq!(out["isError"], Value::Bool(true));
        let out_text = out["content"][0]["text"].as_str().expect("text");
        assert!(out_text.contains("30,000 of 45,000 characters"));
        assert!(out_text.contains("couldn't save the rest to a file"));
        assert!(out_text.ends_with(&"z".repeat(INLINE_LIMIT_CHARS)));
    }

    #[test]
    fn older_main_computer_truncation_is_not_called_whole() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let paths = test_paths(tmp.path());
        let session = test_session("proj-1", "sess-1");

        let truncated = format!("{}{OLDER_TRUNCATED_SUFFIX}", "x".repeat(INLINE_LIMIT_CHARS));
        let answer = text_result(truncated.clone(), false);
        assert!(needs_fitting(&answer, Some("Desk Mac")));
        let out = fit(&paths, &session, answer, Some("Desk Mac"));
        let out_text = out["content"][0]["text"].as_str().expect("text");
        assert!(out_text.contains("older Ghostex on Desk Mac"));
        assert!(!out_text.contains("The whole answer"));
        assert!(session_dir_if_present(&paths, "proj-1", "sess-1").is_none());
    }

    #[test]
    fn sessions_and_projects_are_isolated_and_cleaned_up() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let paths = test_paths(tmp.path());
        let body = "q".repeat(INLINE_LIMIT_CHARS + 5);

        let a = test_session("proj-1", "sess-1");
        let b = test_session("proj-1", "sess-2");
        let c = test_session("proj-2", "sess-1");

        let out_a = fit(&paths, &a, text_result(body.clone(), false), None);
        let out_b = fit(&paths, &b, text_result(body.clone(), false), None);
        let out_c = fit(&paths, &c, text_result(body, false), None);

        let path_a = extract_saved_path(out_a["content"][0]["text"].as_str().unwrap());
        let path_b = extract_saved_path(out_b["content"][0]["text"].as_str().unwrap());
        let path_c = extract_saved_path(out_c["content"][0]["text"].as_str().unwrap());

        assert_ne!(path_a.parent(), path_b.parent());
        assert_ne!(path_a.parent(), path_c.parent());
        assert_eq!(
            session_dir_if_present(&paths, "proj-1", "sess-1").as_deref(),
            path_a.parent()
        );

        remove_session_answers(&paths, "proj-1", "sess-1");
        assert!(!path_a.exists());
        assert!(session_dir_if_present(&paths, "proj-1", "sess-1").is_none());
        assert!(path_b.exists());
        assert!(path_c.exists());

        remove_project_answers(&paths, "proj-1");
        assert!(!path_b.exists());
        assert!(path_c.exists());
    }

    #[test]
    fn session_quota_prunes_oldest_answers_first() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let paths = test_paths(tmp.path());
        let session = test_session("proj-1", "sess-quota");
        let body = "m".repeat(40_000);

        let out1 = fit_with_limits(
            &paths,
            &session,
            text_result(body.clone(), false),
            None,
            MAX_FILE_BYTES,
            60_000,
        );
        let path1 = extract_saved_path(out1["content"][0]["text"].as_str().unwrap());
        assert!(path1.exists());

        // Second 40,000-byte write exceeds 60,000-byte cap and prunes the first.
        let out2 = fit_with_limits(
            &paths,
            &session,
            text_result(body, false),
            None,
            MAX_FILE_BYTES,
            60_000,
        );
        let path2 = extract_saved_path(out2["content"][0]["text"].as_str().unwrap());
        assert!(!path1.exists());
        assert!(path2.exists());
    }

    #[test]
    fn api_gbot_chat_gets_30000_chars_without_file_or_path() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let paths = test_paths(tmp.path());
        let mut session = test_session("proj-api", "sess-api");
        session.api_chat = true;

        let body = "b".repeat(45_000);
        let out = fit(&paths, &session, text_result(body, true), None);
        assert_eq!(out["isError"], Value::Bool(true));
        let out_text = out["content"][0]["text"].as_str().expect("text");
        assert!(out_text.contains("30,000 of 45,000 characters"));
        assert!(out_text.contains("Bot API chats can't read saved connector answer files"));
        assert!(!out_text.contains("saved in "));
        assert!(out_text.ends_with(&"b".repeat(INLINE_LIMIT_CHARS)));
        assert!(session_dir_if_present(&paths, "proj-api", "sess-api").is_none());
    }

    #[test]
    fn distinct_structured_content_is_saved_with_long_text() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let paths = test_paths(tmp.path());
        let session = test_session("proj-1", "sess-struct");

        let answer = json!({
            "content": [{ "type": "text", "text": "t".repeat(31_000) }],
            "structuredContent": { "extraKey": "must-not-be-lost" },
            "isError": false
        });
        let out = fit(&paths, &session, answer, None);
        let out_text = out["content"][0]["text"].as_str().expect("text");
        let saved_path = extract_saved_path(out_text);
        let on_disk = fs::read_to_string(&saved_path).unwrap();
        assert!(on_disk.contains("must-not-be-lost"));
    }

    #[test]
    fn without_verbatim_prefix_strips_windows_prefixes_only() {
        assert_eq!(
            without_verbatim_prefix(r"\\?\C:\Users\me\answer.json"),
            r"C:\Users\me\answer.json"
        );
        assert_eq!(
            without_verbatim_prefix(r"\\?\UNC\host\share\answer.json"),
            r"\\host\share\answer.json"
        );
        assert_eq!(
            without_verbatim_prefix("/home/me/answer.json"),
            "/home/me/answer.json"
        );
    }
}
