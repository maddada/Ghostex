//! A Live page read from another computer brings its recordings and pictures along.
//!
//! CDXC:SessionChat 2026-12-22 WHY:
//! A page's HTML names its recordings by a token that only the gxserver holding the file knows (files.rs). A page read there and published here kept those addresses, so every video in it answered 404 here and the reader saw "Can't play here" on the phone and the computer alike. The recordings are copied, not streamed from the other computer on demand, because the page has to play while that computer sleeps.
//! SEE-ALSO: server/src/visual_pages/forward.rs (`/api/readVisualPage` `{video, offset}`), server/src/ghostex_cli/show.rs (`--computer`), coordinator_remote_runtime.rs and lead_runtime/remote.rs (a thread's page moved to its coordinator).

use std::{
    fs,
    io::{Error, ErrorKind, Read, Seek, SeekFrom},
};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};

use super::{super::shared::page_media_links, files, separate::snapshot_any};

/// One answer's share of a recording: small enough for a slow link inside the reader's timeout.
const CHUNK_BYTES: u64 = 2 * 1024 * 1024;
/// The largest recording copied from another computer.
const CARRY_MAX_BYTES: u64 = 1024 * 1024 * 1024;

/// The answer to `{video, offset}`: that part of a recording a page stored here names.
pub(crate) fn read_chunk(link: &str, offset: u64) -> Option<Value> {
    let mut file = fs::File::open(files::resolve(link)?).ok()?;
    let total = file.metadata().ok()?.len();
    let length = total.checked_sub(offset)?.min(CHUNK_BYTES);
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut bytes = vec![0; length as usize];
    file.read_exact(&mut bytes).ok()?;
    Some(json!({ "bytes": STANDARD.encode(bytes), "total": total }))
}

/// Copies the recordings `html` names from the computer it was read from and points the page at
/// the copies. `ask` sends `/api/readVisualPage` parameters there. The second value holds one line
/// for each recording that could not be copied; its address stays as it was.
pub(crate) fn carry_videos(
    mut html: String,
    mut ask: impl FnMut(Value) -> Option<Value>,
) -> (String, Vec<String>) {
    let mut missing = Vec::new();
    for link in page_media_links(&html) {
        if files::resolve(&link).is_some() {
            continue;
        }
        let copied = snapshot_any(RemoteRecording {
            link: &link,
            ask: &mut ask,
            offset: 0,
            total: None,
            chunk: Vec::new(),
            at: 0,
        })
        .ok()
        .and_then(|file| files::stream_link(&file));
        match copied {
            Some(local) => html = html.replace(&link, &local),
            None => missing.push(
                "A picture or video could not be copied from the other computer, so it will not show here. Update Ghostex there if it is older, then publish the page again."
                    .to_string(),
            ),
        }
    }
    (html, missing)
}

/// Reads a recording on the other computer one chunk at a time.
struct RemoteRecording<'a, F> {
    link: &'a str,
    ask: &'a mut F,
    offset: u64,
    total: Option<u64>,
    chunk: Vec<u8>,
    at: usize,
}

impl<F: FnMut(Value) -> Option<Value>> RemoteRecording<'_, F> {
    fn next_chunk(&mut self) -> std::io::Result<()> {
        let broken = || Error::new(ErrorKind::InvalidData, "The recording could not be read.");
        let answer = (self.ask)(json!({ "video": self.link, "offset": self.offset }))
            .ok_or_else(|| Error::from(ErrorKind::ConnectionAborted))?;
        let total = answer
            .get("total")
            .and_then(Value::as_u64)
            .ok_or_else(broken)?;
        // A recording that changed size meanwhile is not the one the page names.
        if total > CARRY_MAX_BYTES || self.total.is_some_and(|known| known != total) {
            return Err(broken());
        }
        let bytes = answer
            .get("bytes")
            .and_then(Value::as_str)
            .and_then(|text| STANDARD.decode(text).ok())
            .ok_or_else(broken)?;
        let end = self.offset + bytes.len() as u64;
        if end > total || (bytes.is_empty() && end < total) {
            return Err(broken());
        }
        self.total = Some(total);
        self.offset = end;
        self.chunk = bytes;
        self.at = 0;
        Ok(())
    }
}

impl<F: FnMut(Value) -> Option<Value>> Read for RemoteRecording<'_, F> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if self.at == self.chunk.len() && self.total != Some(self.offset) {
            self.next_chunk()?;
        }
        let count = out.len().min(self.chunk.len() - self.at);
        out[..count].copy_from_slice(&self.chunk[self.at..self.at + count]);
        self.at += count;
        Ok(count)
    }
}
