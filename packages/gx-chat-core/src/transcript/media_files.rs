//! The films, PDFs, documents and archives a message links, for the cards under it. A picture is
//! drawn as a picture and a sound has its player (`sounds.rs`); these, and a sound the player can't
//! play, had only their link.
//!
//! CDXC:SessionChat 2026-12-29 DECISION:
//! User: "make sure for all videos/images/audio/pdf etc media we have button to download (to download on another machine if the chat is on another machine, or to copy the file to my downloads folder no matter where they are so i can find the files i care about". A linked film, PDF, document or archive has a card with its name, its kind and Download. Code and text stay links: their Download is in the right-click menu, in Files and links and in the Files view.
//!
//! SEE-ALSO: apps/desktop/src/app/native_chat/media_files.rs and apps/mobile/app/src/chat/native/transcript/MediaFiles.tsx draw a message's `mediaFiles`.

use ghostex_gx_protocol::sound_file::{is_on_share, is_sound_path};
use serde_json::{json, Value};

use crate::composer::reference_pills::{path_noun, without_position};

const DOCUMENTS: &[&str] = &[
    "doc", "docx", "odt", "rtf", "pages", "xls", "xlsx", "ods", "numbers", "ppt", "pptx", "odp",
    "epub",
];
const ARCHIVES: &[&str] = &[
    "zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "xz", "zst", "dmg", "apk", "exe", "msi", "deb",
    "rpm", "appimage",
];

/// What the card calls a file: `Video`, `Audio`, `PDF`, `Document` or, for an archive or an
/// installer, `File`; `None` for a file without a card.
pub fn media_file_noun(path: &str) -> Option<&'static str> {
    let path = without_position(path);
    match path_noun(path) {
        noun @ ("Video" | "PDF") => return Some(noun),
        "Audio" if !is_sound_path(path) => return Some("Audio"),
        "File" => {}
        _ => return None,
    }
    document_or_archive_noun(path)
}

/// `Document`, or `File` for an archive or an installer: the kinds no browser and no player shows,
/// so they are only ever downloaded.
///
/// SEE-ALSO: server/src/project_docs/browser_link.rs (which of them a Download gets a link to).
pub fn document_or_archive_noun(path: &str) -> Option<&'static str> {
    let name = path.rsplit(['/', '\\']).next()?;
    let (stem, extension) = name.rsplit_once('.')?;
    let extension = extension.to_ascii_lowercase();
    if stem.is_empty() {
        None
    } else if DOCUMENTS.contains(&extension.as_str()) {
        Some("Document")
    } else if ARCHIVES.contains(&extension.as_str()) {
        Some("File")
    } else {
        None
    }
}

/// A message's `mediaFiles`: `{path, name, kind}` for each file its text links, once.
/// `references` are the message's `markdownReferences`.
pub(crate) fn message_media_files(references: &[Value]) -> Vec<Value> {
    let mut files: Vec<Value> = Vec::new();
    for reference in references {
        // Only a file reference has a path; a comment on one is no link to it.
        let Some(path) = reference["path"]
            .as_str()
            .filter(|path| reference["kind"] != "comment" && !is_on_share(path))
        else {
            continue;
        };
        let Some(kind) = media_file_noun(path) else {
            continue;
        };
        if files.iter().any(|file| file["path"] == path) {
            continue;
        }
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        files.push(json!({ "path": path, "name": name, "kind": kind }));
    }
    files
}
