//! A picture or file still uploading, held in the chat box as its reference with a stand-in
//! destination: `[Image #2](ghostex-upload:7)`. The chat box draws it as a pill the user types
//! around, moves or deletes while it uploads; when the upload lands only its destination changes,
//! in place, wherever the pill is by then (never at the caret). One the user deleted keeps the
//! upload out of the text. A failed one stays as a failed pill until Send uploads it again or the
//! user removes it.
//!
//! CDXC:Clipboard 2026-12-08 DECISION: User: "when i paste an image in the chat box please make it paste instantly a placeholder there so i can continue typing and move that placeholder around and then when image path is ready etc it can replace that placeholder. right now it's very bad i paste an image and wait wait wait then randomly the image gets pasted wherever my caret is. pls this on mobile and desktop apps". The phone has done this since 2026-11-15 (CDXC:Clipboard in apps/mobile/app/src/chat/rust/uploadTokens.ts); the desktop chat box now writes the same stand-in at the caret on the frame it takes the paste, with these rules. A send strips the stand-ins and the landed references go where the first one stood (`caret` on the send, `attaching.rs`); a stand-in nothing is uploading any more (a draft reloaded after a restart) is a failed pill, and Send refuses while one is there instead of sending the words without the picture (CDXC:Clipboard 2026-11-08 in apps/desktop/src/app/native_chat/composer_attach.rs).
//!
//! CDXC:Clipboard 2026-12-08 WHY: The stand-in rides in the draft's own text, so it moves with every edit, cut, paste, undo and drag the field already handles, survives a reload, and needs no position bookkeeping. `composer_references` reads it as a picture by its `Image #N` label, so each host draws it as its own pill and leaves it out of the picture tiles (`isUploadPath` on the phone, `sync_stand_in_references` on the desktop); its label still counts when the next picture is numbered (`next_image_reference_index`), so two pastes in a row are Image #2 and Image #3.
//! SEE-ALSO: apps/mobile/app/src/chat/rust/uploadTokens.ts (the phone's copy of these rules, same scheme and labels), apps/desktop/src/app/native_chat/composer_attach.rs (the desktop's uploads), apps/desktop/src/app/native_chat/composer_references.rs (the pill).

use serde::Serialize;

use crate::composer::reference_pills::{path_noun, ReferenceKind};
use crate::composer::references::{
    insert_reference, next_file_reference_index, next_named_reference_index, ComposerEdit,
};

/// The stand-in destination's scheme.
pub const UPLOAD_SCHEME: &str = "ghostex-upload:";

/// One stand-in in a draft.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadToken {
    pub token: u64,
    /// UTF-16 range of the whole `[label](ghostex-upload:N)`.
    pub start: usize,
    pub end: usize,
    /// Byte range of the same, for a host that edits Rust strings.
    #[serde(skip)]
    pub bytes: std::ops::Range<usize>,
    pub label: String,
}

/// The stand-in destination of upload `token`.
pub fn upload_path(token: u64) -> String {
    format!("{UPLOAD_SCHEME}{token}")
}

/// The token a stand-in destination names.
pub fn upload_token_of_path(path: &str) -> Option<u64> {
    path.strip_prefix(UPLOAD_SCHEME)?.parse().ok()
}

/// Every `[label](ghostex-upload:N)` in `text`, in order. The label is what `read_numbered_label`
/// reads: no line break and no `]` in it.
pub fn find_upload_tokens(text: &str) -> Vec<UploadToken> {
    let opener = format!("]({UPLOAD_SCHEME}");
    let mut tokens = Vec::new();
    let mut from = 0;
    while let Some(found) = text[from..].find(&opener) {
        let close = from + found;
        from = close + 1;
        let digits_at = close + opener.len();
        let digits = text[digits_at..]
            .bytes()
            .take_while(u8::is_ascii_digit)
            .count();
        if digits == 0 || text.as_bytes().get(digits_at + digits) != Some(&b')') {
            continue;
        }
        let Some(open) = text[..close].rfind(['[', ']', '\n', '\r']) else {
            continue;
        };
        if text.as_bytes()[open] != b'[' {
            continue;
        }
        let Ok(token) = text[digits_at..digits_at + digits].parse() else {
            continue;
        };
        let end = digits_at + digits + 1;
        tokens.push(UploadToken {
            token,
            start: text[..open].encode_utf16().count(),
            end: text[..end].encode_utf16().count(),
            bytes: open..end,
            label: text[open + 1..close].to_string(),
        });
        from = end;
    }
    tokens
}

/// The highest stand-in token `text` holds (0 when none), so a new upload never reuses the number
/// of a stand-in a saved draft kept from an earlier run.
pub fn highest_upload_token(text: &str) -> u64 {
    find_upload_tokens(text)
        .iter()
        .map(|entry| entry.token)
        .max()
        .unwrap_or(0)
}

/// The noun a reference to a file named `name` takes (`path_noun`); nothing uploads as a folder.
pub fn reference_noun(name: &str) -> &'static str {
    match path_noun(name) {
        "Folder" => "File",
        noun => noun,
    }
}

/// The label the next reference named `noun` gets in `text`, as `native_path_reference` numbers
/// one.
pub fn next_reference_label(text: &str, noun: &str) -> String {
    let index = if noun == "File" {
        next_file_reference_index(text)
    } else {
        next_named_reference_index(text, noun)
    };
    format!("{noun} #{index}")
}

/// `text` with one stand-in per upload (`(token, file name)`) put over `[start, end)` (UTF-16),
/// each after the last, with the spaces `insert_reference` adds. The caret goes after the last.
pub fn insert_upload_tokens(
    text: &str,
    start: usize,
    end: usize,
    uploads: &[(u64, &str)],
) -> ComposerEdit {
    let mut edit = ComposerEdit {
        text: text.to_string(),
        caret: start.min(end),
    };
    let mut finish = start.max(end);
    for (token, name) in uploads {
        let label = next_reference_label(&edit.text, reference_noun(name));
        let reference = format!("[{label}]({})", upload_path(*token));
        edit = insert_reference(&edit.text, &reference, edit.caret, finish);
        finish = edit.caret;
    }
    edit
}

/// The references `paths` become in place of `stand_in`: its own label when it names the same
/// kind (so "Image #2" stays "Image #2"), else the next label of the right kind; several paths one
/// after another.
pub fn landed_references(text: &str, stand_in: &UploadToken, paths: &[&str]) -> String {
    let others = format!(
        "{}{}",
        &text[..stand_in.bytes.start],
        &text[stand_in.bytes.end..]
    );
    let mut references: Vec<String> = Vec::new();
    for path in paths {
        let noun = reference_noun(path);
        let label = if references.is_empty() && stand_in.label.starts_with(&format!("{noun} #")) {
            stand_in.label.clone()
        } else {
            next_reference_label(&format!("{others}{}", references.join(" ")), noun)
        };
        references.push(format!("[{label}]({path})"));
    }
    references.join(" ")
}

/// Upload `token` landed at `paths`: `text` with its stand-in turned into their references where it
/// stands, or removed with the space after it when `paths` is empty. Answers the new text and the
/// byte range the edit replaced with how far later text moved, or `None` when the stand-in is gone
/// (the user deleted it).
pub fn land_upload(text: &str, token: u64, paths: &[&str]) -> Option<LandedUpload> {
    let stand_in = find_upload_tokens(text)
        .into_iter()
        .find(|entry| entry.token == token)?;
    let replacement = if paths.is_empty() {
        String::new()
    } else {
        landed_references(text, &stand_in, paths)
    };
    let mut end = stand_in.bytes.end;
    if replacement.is_empty() && text.as_bytes().get(end) == Some(&b' ') {
        end += 1;
    }
    Some(LandedUpload {
        text: format!(
            "{}{replacement}{}",
            &text[..stand_in.bytes.start],
            &text[end..]
        ),
        start: stand_in.bytes.start,
        end,
        inserted: replacement.len(),
    })
}

/// What `land_upload` changed: bytes `[start, end)` of the old text became `inserted` bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LandedUpload {
    pub text: String,
    pub start: usize,
    pub end: usize,
    pub inserted: usize,
}

impl LandedUpload {
    /// Where byte offset `offset` of the old text is now: before the edit it stays, after it it
    /// moves with the text, inside it it goes to the end of the new references.
    pub fn map_offset(&self, offset: usize) -> usize {
        if offset <= self.start {
            offset
        } else if offset >= self.end {
            offset - (self.end - self.start) + self.inserted
        } else {
            self.start + self.inserted
        }
    }
}

/// `text` without its stand-ins (a send), each with the space after it, and the UTF-16 offset in
/// the stripped text where the first one stood.
pub fn strip_upload_tokens(text: &str) -> (String, Option<usize>) {
    let mut first_at = None;
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for token in find_upload_tokens(text) {
        out.push_str(&text[cursor..token.bytes.start]);
        if first_at.is_none() {
            first_at = Some(out.encode_utf16().count());
        }
        cursor = if text.as_bytes().get(token.bytes.end) == Some(&b' ') {
            token.bytes.end + 1
        } else {
            token.bytes.end
        };
    }
    out.push_str(&text[cursor..]);
    (out, first_at)
}

/// The kind a stand-in's pill draws as: a picture's or any other file's.
pub fn stand_in_kind(label: &str) -> ReferenceKind {
    if label.starts_with("Image #") {
        ReferenceKind::Image
    } else {
        ReferenceKind::File
    }
}
