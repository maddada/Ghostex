//! The saved history file: a joined chat's earlier rows, one JSON row per line, oldest first,
//! dividers included. Append-only, and written whole rows at a time.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::session_chat::SessionChatMessage;

/// The folder, under Ghostex's data folder, holding each joined chat's files.
pub(crate) const FOLDER: &str = "joined-chats";
const FILE_PREFIX: &str = "history-";
const READ_CHUNK_BYTES: u64 = 512 * 1024;

/// Whether `path` is a saved history file, which is a chat's transcript while its new agent has
/// not written anything yet.
pub(crate) fn is_history_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension == "jsonl")
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(FILE_PREFIX))
        && path
            .parent()
            .and_then(Path::parent)
            .and_then(Path::file_name)
            .is_some_and(|name| name == FOLDER)
}

/// A joined chat's own folder.
pub(crate) fn folder(app_data_dir: &Path, project_id: &str, session_id: &str) -> PathBuf {
    app_data_dir
        .join(FOLDER)
        .join(format!("{project_id}-{session_id}"))
}

/// What one file holds after a write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Written {
    pub(crate) path: PathBuf,
    pub(crate) bytes: u64,
}

/// Appends `rows` to the history that is `kept` bytes of `current`, and answers where the history
/// is now. Nothing a reader is using changes: the file only grows, and when someone else already
/// wrote past `kept` (a fork, or a switch that failed half way) the kept part is copied to a new
/// file in `folder` instead.
pub(crate) fn append(
    folder: &Path,
    current: Option<(&Path, u64)>,
    rows: &[SessionChatMessage],
) -> io::Result<Written> {
    fs::create_dir_all(folder)?;
    let in_place = match current {
        Some((path, kept)) if path.parent() == Some(folder) => {
            fs::metadata(path).is_ok_and(|meta| meta.len() == kept)
        }
        _ => false,
    };
    let path = match current {
        Some((path, _)) if in_place => path.to_path_buf(),
        _ => folder.join(format!(
            "{FILE_PREFIX}{}.jsonl",
            uuid::Uuid::new_v4().simple()
        )),
    };
    let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
    let mut bytes = 0;
    if let (Some((source, kept)), false) = (current, in_place) {
        bytes += io::copy(&mut File::open(source)?.take(kept), &mut file)?;
        if bytes != kept {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "The chat's saved history is shorter than it was.",
            ));
        }
    } else if let Some((_, kept)) = current {
        bytes = kept;
    }
    let mut writer = BufWriter::new(&mut file);
    for row in rows {
        let line = serde_json::to_string(row).map_err(io::Error::other)?;
        writer.write_all(line.as_bytes())?;
        writer.write_all(b"\n")?;
        bytes += line.len() as u64 + 1;
    }
    writer.flush()?;
    drop(writer);
    file.sync_all()?;
    Ok(Written { path, bytes })
}

/// Up to `limit` rows ending at byte `end`, oldest first, and the byte the first one starts at.
/// Each row carries its own place in this file as its `byteOffset`.
pub(crate) fn read_page(
    path: &Path,
    end: u64,
    limit: usize,
) -> io::Result<(Vec<SessionChatMessage>, u64)> {
    let mut file = File::open(path)?;
    let end = end.min(file.metadata()?.len());
    let mut start = end;
    let mut bytes: Vec<u8> = Vec::new();
    // Whole lines are known once the text before them ends in a line break, or is the file's start.
    let lines_from = loop {
        let wanted = bytes.iter().filter(|byte| **byte == b'\n').count();
        if start == 0 || wanted > limit {
            break if start == 0 {
                0
            } else {
                bytes
                    .iter()
                    .position(|byte| *byte == b'\n')
                    .map_or(0, |at| at + 1)
            };
        }
        let next = start.saturating_sub(READ_CHUNK_BYTES.max(bytes.len() as u64));
        let mut chunk = vec![0; (start - next) as usize];
        file.seek(SeekFrom::Start(next))?;
        file.read_exact(&mut chunk)?;
        chunk.extend_from_slice(&bytes);
        bytes = chunk;
        start = next;
    };
    let mut offset = start + lines_from as u64;
    let mut rows = Vec::new();
    for line in bytes[lines_from..].split_inclusive(|byte| *byte == b'\n') {
        let at = offset;
        offset += line.len() as u64;
        if let Ok(mut row) = serde_json::from_slice::<SessionChatMessage>(line) {
            row.byte_offset = Some(at);
            rows.push(row);
        }
    }
    let rows = rows.split_off(rows.len().saturating_sub(limit));
    let first = rows.first().and_then(|row| row.byte_offset).unwrap_or(0);
    Ok((rows, first))
}

/// Every row in the first `bytes` of the history.
pub(crate) fn read_all(path: &Path, bytes: u64) -> io::Result<Vec<SessionChatMessage>> {
    read_page(path, bytes, usize::MAX).map(|(rows, _)| rows)
}

/// Makes `rows` ready to be history: rows still waiting in an agent's own queue were never
/// delivered, and every row gets a time no earlier than the one before it, because chats sort by
/// time and a row without one would jump to the top of the whole chat. `now` stands in when no row
/// has a time.
pub(crate) fn settle(
    mut rows: Vec<SessionChatMessage>,
    since: i64,
    now: i64,
) -> Vec<SessionChatMessage> {
    rows.retain(|row| !row.queued);
    let mut last = rows
        .iter()
        .find_map(|row| row.timestamp)
        .unwrap_or(if since > 0 { since } else { now })
        .max(since);
    for row in &mut rows {
        last = row.timestamp.unwrap_or(last).max(last);
        row.timestamp = Some(last);
    }
    rows
}
