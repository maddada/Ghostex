//! The composer's reference pills: what a `[label](path)` in the draft is, and how wide it draws.
//!
//! Port of `packages/shared/session-chat-presentation/reference-pills.ts`. The TypeScript scanned
//! with `String.matchAll`; the regexes it used have no alternation a hand scanner cannot follow,
//! so the scan below is the same walk without a regex engine.
//!
//! CDXC:SessionChat 2026-09-18 DECISION:
//! User: the GPUI composer shows `[Image #1](/path)` as the same clickable reference pill the React
//! composer shows. Both read this one projection so a pill's kind, label, and width cannot drift.
//! Offsets count UTF-16 code units, which is what a JS string index is; the host converts them.

use serde::{Deserialize, Serialize};

use crate::composer::text::Utf16Text;

/// The marker that turns an expanded reference back into plain text.
pub const SESSION_CHAT_REFERENCE_REVEAL_MARKER: char = '·';

const REFERENCE_PILL_MAX_LABEL_CHARACTERS: usize = 18;
const REFERENCE_PILL_ICON_SPACE: &str = "\u{a0}\u{a0}\u{a0}\u{a0}\u{2009}";
const REFERENCE_PILL_TRAILING_SPACE: &str = "\u{2009}";

const EXTENSIONLESS_FILE_NAMES: &[&str] = &[
    "AGENTS",
    "AUTHORS",
    "BUILD",
    "Brewfile",
    "CHANGELOG",
    "CODEOWNERS",
    "COPYING",
    "Caddyfile",
    "Containerfile",
    "Dockerfile",
    "Gemfile",
    "LICENSE",
    "Makefile",
    "NOTICE",
    "Podfile",
    "Procfile",
    "README",
    "SKILL",
    "WORKSPACE",
];

/// What a reference points at, which picks its icon and its styling.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReferenceKind {
    /// A private attachment has a tile outside the text field.
    Secret,
    File,
    Folder,
    Image,
    Skill,
    Url,
    /// The Side chat pill: the `/btw ` prefix at the start of the chat box (side_chat.rs).
    SideChat,
    /// A Changes view review comment (`review_comments.rs`).
    Comment,
    /// Another agent session, `[<title>](<Global Ref>)` (`transcript/session_mentions.rs`).
    Session,
    /// A coordinator board item, `[<title>](board:B4)` (`extras/coordinator_board/`).
    Board,
    /// What a Reply in chat box answers, `[<title>](answering:W7.Q12)`
    /// (`questions/answer_pills.rs`).
    Answer,
    /// One of the user's earlier messages, `[M12](message:M12)`
    /// (`transcript/message_numbers.rs`).
    Message,
    /// A Boost for this message, `[Live page](boost:live-page)` (`extras/boosts.rs`).
    Boost,
    /// A question pointed at, `[<title>](question:Q4933)` (`transcript/item_references.rs`).
    QuestionRef,
    /// A Live page pointed at, `[<title>](page:<id>)` (`transcript/item_references.rs`).
    PageRef,
    /// Words quoted from a message, `[first words](ghostex-quote:…)` (`quote_pills.rs`).
    Quote,
    /// Text added from a terminal, `[Terminal, 18 lines](ghostex-terminal:…)`
    /// (`terminal_snippets.rs`).
    Terminal,
    /// A model picked in the `@` list, `[Sonnet 5.5](model:claude/claude-sonnet-5-5)`
    /// (`model_mentions.rs`).
    Model,
    /// A pull request the `#` list picked, `[#1081](https://github.com/o/r/pull/1081)`
    /// (`pull_requests.rs`).
    PullRequest,
}

impl ReferenceKind {
    /// The wire spelling, which is what the identity string and the document carry.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Secret => "secret",
            Self::File => "file",
            Self::Folder => "folder",
            Self::Image => "image",
            Self::Skill => "skill",
            Self::Url => "url",
            Self::SideChat => "sideChat",
            Self::Comment => "comment",
            Self::Session => "session",
            Self::Board => "board",
            Self::Answer => "answer",
            Self::Message => "message",
            Self::Boost => "boost",
            Self::QuestionRef => "questionRef",
            Self::PageRef => "pageRef",
            Self::Quote => "quote",
            Self::Terminal => "terminal",
            Self::Model => "model",
            Self::PullRequest => "pullRequest",
        }
    }
}

/// One `[label](path)` the composer draws as a pill.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposerReference {
    /// UTF-16 offset just past the closing `)`.
    pub end: usize,
    pub identity: String,
    pub kind: ReferenceKind,
    pub label: String,
    pub path: String,
    /// UTF-16 offset of the opening `[`.
    pub start: usize,
}

/// CDXC:SessionChat 2026-09-25 WHY:
/// Markdown only escapes ASCII punctuation. Unescaping every backslash turns a Windows image path into `C:Users...`, which is rejected as a URI scheme instead of becoming a reference pill.
pub fn unescape_markdown(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(character) = chars.next() {
        if character == '\\' && chars.peek().is_some_and(char::is_ascii_punctuation) {
            out.push(chars.next().unwrap());
        } else {
            out.push(character);
        }
    }
    out
}

/// `/\.(?:avif|bmp|gif|heic|heif|ico|jpe?g|png|svg|tiff?|webp)(?:[?#].*)?$/i`.
///
/// The optional tail is `.*`, which never crosses a line break, so a query string containing a
/// newline is not an image path.
fn image_path_with_query(path: &str) -> bool {
    if ends_with_image_extension(path) {
        return true;
    }
    for (index, character) in path.char_indices() {
        if character != '?' && character != '#' {
            continue;
        }
        if path[index + character.len_utf8()..].contains('\n') {
            continue;
        }
        if ends_with_image_extension(&path[..index]) {
            return true;
        }
    }
    false
}

const IMAGE_EXTENSIONS: &[&str] = &[
    ".avif", ".bmp", ".gif", ".heic", ".heif", ".ico", ".jpg", ".jpeg", ".png", ".svg", ".tif",
    ".tiff", ".webp",
];

/// `/\.(avif|bmp|gif|heic|heif|ico|jpe?g|png|svg|tiff?|webp)$/i`, the plain form.
pub fn ends_with_image_extension(path: &str) -> bool {
    let lowered = crate::transcript::jsstr::ascii_lower(path);
    IMAGE_EXTENSIONS
        .iter()
        .any(|extension| lowered.ends_with(extension))
}

const VIDEO_EXTENSIONS: &[&str] = &[
    ".3gp", ".avi", ".flv", ".m2ts", ".m4v", ".mkv", ".mov", ".mp4", ".mpeg", ".mpg", ".mts",
    ".ogv", ".webm", ".wmv",
];
const AUDIO_EXTENSIONS: &[&str] = &[
    ".aac", ".aif", ".aiff", ".flac", ".m4a", ".mp3", ".oga", ".ogg", ".opus", ".wav", ".wma",
];

/// Files that only a system app can play or show; opening them in Code is never right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Audio,
    Pdf,
    Video,
}

/// CDXC:SessionChat 2026-09-24 DECISION:
/// User: a pasted video reads "Video #1" instead of "File #1", its menu names what it is, and clicking it never opens the code editor. Audio and PDFs follow the same rule. Where the click lands is the host's call: since 2026-09-27 the desktop plays video and audio in its Files view or opens them in the system app, as its "Videos / Audio open in" settings say (CDXC:SessionChat 2026-09-27).
/// SEE-ALSO: `open_session_chat_file_for_session` in `apps/desktop/src/app/session_chat/file_open.rs` routes the click.
pub fn media_kind(path: &str) -> Option<MediaKind> {
    let lowered = crate::transcript::jsstr::ascii_lower(without_position(path));
    let has = |extensions: &[&str]| {
        extensions
            .iter()
            .any(|extension| lowered.ends_with(extension))
    };
    if has(VIDEO_EXTENSIONS) {
        Some(MediaKind::Video)
    } else if has(AUDIO_EXTENSIONS) {
        Some(MediaKind::Audio)
    } else if lowered.ends_with(".pdf") {
        Some(MediaKind::Pdf)
    } else {
        None
    }
}

/// The kinds a browser shows well, which get Open in Embedded Browser and Open in External Browser
/// in their menu: pages, PDFs, pictures, plain text and data, video and audio. Code, archives and
/// other app files stay out.
///
/// CDXC:SessionChat 2026-12-05 SEE-ALSO: the user's picks (Q465 to Q470) are on
/// server/src/project_docs/browser_link.rs, whose `BROWSER_EXTENSIONS` must list the same kinds:
/// the link the rows open is refused for any other.
const BROWSER_EXTENSIONS: &[&str] = &[
    ".html",
    ".htm",
    ".svg",
    ".pdf",
    ".md",
    ".markdown",
    ".mdx",
    ".txt",
    ".log",
    ".csv",
    ".json",
    ".xml",
    ".png",
    ".jpg",
    ".jpeg",
    ".gif",
    ".webp",
    ".avif",
    ".bmp",
    ".ico",
    ".mp4",
    ".m4v",
    ".webm",
    ".ogv",
    ".mp3",
    ".m4a",
    ".wav",
    ".ogg",
    ".oga",
    ".opus",
    ".flac",
];

/// Whether a browser shows `path` well (a `:line` suffix ignored).
pub fn opens_in_browser(path: &str) -> bool {
    let lowered = crate::transcript::jsstr::ascii_lower(without_position(path));
    BROWSER_EXTENSIONS
        .iter()
        .any(|extension| lowered.ends_with(extension))
}

/// The noun a reference to `path` is named with: `Video` in "[Video #1](clip.mp4)", "Open Video
/// Location".
pub fn path_noun(path: &str) -> &'static str {
    match media_kind(path) {
        Some(MediaKind::Audio) => "Audio",
        Some(MediaKind::Pdf) => "PDF",
        Some(MediaKind::Video) => "Video",
        None => match reference_kind("", path) {
            ReferenceKind::Image => "Image",
            ReferenceKind::Folder => "Folder",
            _ => "File",
        },
    }
}

/// `/(?:^|[\\/])SKILL\.md$/i`, or a Claude Code command: `/[\\/]commands[\\/][^\\/]+\.md$/i`, or
/// any `.md` file a `$`/`/` pill `label` names as a plugin command (`plugin:name`), since a plugin's
/// commands can sit in any folder its plugin.json names.
/// SEE-ALSO: `is_skill_file` in `server/src/session_chat_skill_invocation.rs` must accept exactly the
/// same links (CDXC:AgentSkills 2026-11-08).
fn is_skill_file(label: &str, path: &str) -> bool {
    let lowered = crate::transcript::jsstr::ascii_lower(path);
    if lowered == "skill.md" {
        return true;
    }
    lowered.ends_with("/skill.md")
        || lowered.ends_with("\\skill.md")
        || (lowered.ends_with(".md")
            && (lowered.rsplit(['/', '\\']).nth(1) == Some("commands")
                || label
                    .strip_prefix(['$', '/'])
                    .is_some_and(is_plugin_command_name)))
}

/// `plugin:name` or `plugin:folder:name`, as Claude Code names a plugin's commands: segments of
/// `[A-Za-z0-9_-]`, the last not all digits, so `/notes.md:12` is not one.
fn is_plugin_command_name(name: &str) -> bool {
    let segments = name.split(':').collect::<Vec<_>>();
    segments.len() >= 2
        && segments.iter().all(|segment| {
            !segment.is_empty()
                && segment.chars().all(|character| {
                    character.is_ascii_alphanumeric() || matches!(character, '-' | '_')
                })
        })
        && !segments
            .last()
            .is_some_and(|last| last.chars().all(|character| character.is_ascii_digit()))
}

/// `/^https?:\/\//i`.
pub fn is_web_url(path: &str) -> bool {
    let lowered = crate::transcript::jsstr::ascii_lower(path);
    lowered.starts_with("http://") || lowered.starts_with("https://")
}

/// `/^Image #\d+$/`, `/^(?:Audio|File|PDF|Video) #\d+$/`, `/^Folder #\d+$/`.
fn numbered_label(label: &str, prefix: &str) -> bool {
    let Some(rest) = label.strip_prefix(prefix) else {
        return false;
    };
    !rest.is_empty() && rest.chars().all(|character| character.is_ascii_digit())
}

/// A label a paste, drop or attach writes (`Image #1`, `File #2`, `PDF #1`, `Audio #1`,
/// `Video #1`, `Folder #1`): its path is a file the chat box attached, kept on one computer.
pub fn is_attachment_label(label: &str) -> bool {
    [
        "Image #", "Audio #", "File #", "PDF #", "Video #", "Folder #",
    ]
    .iter()
    .any(|prefix| numbered_label(label, prefix))
}

fn explicit_reference_kind(label: &str) -> Option<ReferenceKind> {
    if label.ends_with(SESSION_CHAT_REFERENCE_REVEAL_MARKER) {
        return None;
    }
    if numbered_label(label, "Image #") {
        return Some(ReferenceKind::Image);
    }
    if ["Audio #", "File #", "PDF #", "Video #"]
        .iter()
        .any(|prefix| numbered_label(label, prefix))
    {
        return Some(ReferenceKind::File);
    }
    if numbered_label(label, "Folder #") {
        return Some(ReferenceKind::Folder);
    }
    if label.starts_with('$') || is_slash_command_label(label) {
        return Some(ReferenceKind::Skill);
    }
    None
}

/// `/name`, the label a Claude Code skill pill carries (`skill_invocation.rs`). One segment, so a
/// path label such as `/Users/me/SKILL.md` stays a file.
fn is_slash_command_label(label: &str) -> bool {
    label.strip_prefix('/').is_some_and(|name| {
        !name.is_empty()
            && !name.chars().any(|character| {
                character == '/'
                    || character == '\\'
                    || crate::transcript::jsstr::is_js_space(character)
            })
    })
}

/// A label that spells out its own destination, shown as its parent folder and name.
///
/// `None` when the label is anything else (`Image #1`, prose, a URL), which keeps its own words.
/// A label with no more than the two segments kept comes back unchanged, and a line suffix the label
/// carries (`:123`, `:12-40`, `:12:5`) stays on the end.
///
/// CDXC:SessionChat 2026-09-26 DECISION:
/// User: file and folder pills always show `…/parent folder/file name.ts:123`, "because it's enough this way", and a label that still has to shorten loses its start, never the file name. The desktop GPUI chat and the React Native chat both draw this label, so they cannot differ.
/// SEE-ALSO: `markdown_reference` in `transcript/markdown_links.rs` for the transcript, `reference_display_label` below for the composer, and `truncate_start` in `apps/desktop/src/app/native_chat/markdown_links.rs` for a pill still wider than the line.
pub fn reference_path_label(label: &str, path: &str, kind: ReferenceKind) -> Option<String> {
    if matches!(
        kind,
        ReferenceKind::Skill
            | ReferenceKind::Url
            | ReferenceKind::SideChat
            | ReferenceKind::Comment
            | ReferenceKind::Quote
            | ReferenceKind::Terminal
            | ReferenceKind::Session
            | ReferenceKind::PullRequest
    ) {
        return None;
    }
    let (label_path, _) = crate::composer::links::split_file_position(label);
    let position = &label[label_path.len()..];
    let normalized = label_path.replace('\\', "/");
    let named = normalized.strip_prefix("./").unwrap_or(&normalized);
    let (destination, _) = crate::composer::links::split_file_position(path);
    let destination = destination.replace('\\', "/");
    let destination = destination.strip_prefix("file://").unwrap_or(&destination);
    let spells_destination = !named.is_empty()
        && destination.ends_with(named)
        && (named.starts_with('/')
            || destination.len() == named.len()
            || destination[..destination.len() - named.len()].ends_with('/'));
    if !spells_destination {
        return None;
    }
    let segments: Vec<&str> = named
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    if segments.len() <= 2 {
        return Some(label.to_string());
    }
    let separator = if label_path.contains('/') { '/' } else { '\\' };
    let trailing = if named.ends_with('/') {
        separator.to_string()
    } else {
        String::new()
    };
    let (parent, name) = (segments[segments.len() - 2], segments[segments.len() - 1]);
    Some(format!(
        "\u{2026}{separator}{parent}{separator}{name}{trailing}{position}"
    ))
}

/// The compact label shared by every editable reference-pill backend.
///
/// A path label past the cap drops its parent folder, then its start, so the file name stays.
pub fn reference_display_label(label: &str, path: &str, kind: ReferenceKind) -> String {
    if kind == ReferenceKind::Skill
        || kind == ReferenceKind::Comment
        || kind == ReferenceKind::Terminal
        || kind == ReferenceKind::PullRequest
    {
        return label.to_string();
    }
    // CDXC:SessionChat 2026-11-02 DECISION: User: a session mentioned in the chat box shows its full name, as the sent message's pill does ("Restoring lost Main Coordinator thread", not "Restoring lost Ma…"). Only the chat box's own width may wrap it, never the 18-character cap other pills keep.
    if kind == ReferenceKind::Session
        || kind == ReferenceKind::Board
        || kind == ReferenceKind::Answer
        || kind == ReferenceKind::Message
        || kind == ReferenceKind::Boost
        || kind == ReferenceKind::QuestionRef
        || kind == ReferenceKind::PageRef
        || kind == ReferenceKind::Model
    {
        return crate::transcript::session_mentions::pill_label(label);
    }
    let path_label = reference_path_label(label, path, kind);
    let shown = path_label.as_deref().unwrap_or(label);
    let characters: Vec<char> = shown.chars().collect();
    if characters.len() <= REFERENCE_PILL_MAX_LABEL_CHARACTERS {
        return shown.to_string();
    }
    let keep = REFERENCE_PILL_MAX_LABEL_CHARACTERS - 1;
    if path_label.is_none() {
        let mut out: String = characters[..keep].iter().collect();
        out.push('\u{2026}');
        return out;
    }
    let named = shown.trim_end_matches(['/', '\\']);
    if let Some(separator) = named.rfind(['/', '\\']) {
        let name_only = format!("\u{2026}{}", &shown[separator..]);
        if name_only.chars().count() <= REFERENCE_PILL_MAX_LABEL_CHARACTERS {
            return name_only;
        }
    }
    let mut out = String::from('\u{2026}');
    out.extend(&characters[characters.len() - keep..]);
    out
}

/// Visible text whose measured width owns the pill icon and label.
pub fn reference_pill_text(label: &str, path: &str, kind: ReferenceKind) -> String {
    if kind == ReferenceKind::Secret {
        // GPUI discards an empty replacement. Keep the source range atomic.
        return "\u{200b}".into();
    }
    // CDXC:SessionChat 2026-09-27 DECISION: User: there must be a space after the Side Chat pill in the chat box. The pill stands for `/btw ` including its space (so Backspace takes the whole pill), so it draws that space at full width instead of the thin gap other pills end with.
    let trailing = if kind == ReferenceKind::SideChat {
        "\u{a0}"
    } else {
        REFERENCE_PILL_TRAILING_SPACE
    };
    format!(
        "{REFERENCE_PILL_ICON_SPACE}{}{trailing}",
        reference_display_label(label, path, kind).replace(' ', "\u{a0}")
    )
}

/// `/\b(?:folder|directory)\b/i` over a label.
fn mentions_folder(label: &str) -> bool {
    let lowered = crate::transcript::jsstr::ascii_lower(label);
    let bytes = lowered.as_bytes();
    for word in ["folder", "directory"] {
        let mut from = 0;
        while let Some(found) = lowered[from..].find(word) {
            let start = from + found;
            let end = start + word.len();
            let before_is_word = start > 0 && is_word_byte(bytes[start - 1]);
            let after_is_word = end < bytes.len() && is_word_byte(bytes[end]);
            if !before_is_word && !after_is_word {
                return true;
            }
            from = start + 1;
        }
    }
    false
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// `value.replace(/:\d+(?::\d+)?$/, '')`.
pub(crate) fn without_position(value: &str) -> &str {
    let trimmed = strip_digit_group(value);
    match trimmed {
        Some(rest) => strip_digit_group(rest).unwrap_or(rest),
        None => value,
    }
}

/// Removes one trailing `:\d+`, or `None` when there is none.
fn strip_digit_group(value: &str) -> Option<&str> {
    let digits = value.len() - value.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    if digits == 0 {
        return None;
    }
    let head = &value[..value.len() - digits];
    head.strip_suffix(':')
}

/// `/\.[A-Za-z][A-Za-z0-9_+-]*$/` over a basename.
fn has_file_extension(basename: &str) -> bool {
    let Some(dot) = basename.rfind('.') else {
        return false;
    };
    let rest = &basename[dot + 1..];
    let mut characters = rest.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    if !first.is_ascii_alphabetic() {
        return false;
    }
    characters.all(|character| {
        character.is_ascii_alphanumeric()
            || character == '_'
            || character == '+'
            || character == '-'
    })
}

/// Classifies any rendered machine-path link for the shared pill styling.
pub fn reference_kind(label: &str, path: &str) -> ReferenceKind {
    // `explicitReferenceKind(label.trim())`: `String.prototype.trim` strips U+FEFF and leaves
    // U+0085, and Rust's `str::trim` does the exact opposite.
    if crate::composer::review_comments::is_review_comment_href(path) {
        return ReferenceKind::Comment;
    }
    if crate::composer::terminal_snippets::is_terminal_snippet_href(path) {
        return ReferenceKind::Terminal;
    }
    if crate::composer::quote_pills::is_quote_href(path) {
        return ReferenceKind::Quote;
    }
    let explicit = explicit_reference_kind(crate::transcript::jsstr::js_trim(label));
    if let Some(kind) = explicit {
        if kind != ReferenceKind::Skill
            || is_skill_file(crate::transcript::jsstr::js_trim(label), path)
        {
            return kind;
        }
    }
    if is_web_url(path) {
        return ReferenceKind::Url;
    }
    if image_path_with_query(path) {
        return ReferenceKind::Image;
    }
    if mentions_folder(label) || path.ends_with('/') || path.ends_with('\\') {
        return ReferenceKind::Folder;
    }
    let trimmed = without_position(path);
    let separator = trimmed
        .rfind(['/', '\\'])
        .map(|index| index as isize)
        .unwrap_or(-1);
    let basename = &trimmed[(separator + 1) as usize..];
    let dotfile = basename.starts_with('.') && basename.len() > 1 && !basename[1..].contains('.');
    if !basename.is_empty()
        && !has_file_extension(basename)
        && !EXTENSIONLESS_FILE_NAMES.contains(&basename)
        && !dotfile
    {
        return ReferenceKind::Folder;
    }
    ReferenceKind::File
}

struct Destination {
    /// Code point index just past the closing `)`.
    end: usize,
    path: String,
}

/// The `(...)` half of a Markdown link, angle-bracketed or nested-paren form.
fn linked_destination(text: &Utf16Text, destination_start: usize) -> Option<Destination> {
    let path_start = destination_start + usize::from(text.at(destination_start) == Some('<'));
    // Native paste writes literal Windows paths. A single drive separator (or a two-slash UNC
    // leader) must also survive before punctuation, such as `C:\_images\photo.png`.
    // Doubled Markdown separators still use the ordinary escape decoder.
    let literal_windows = (text.at(path_start).is_some_and(|c| c.is_ascii_alphabetic())
        && text.at(path_start + 1) == Some(':')
        && text.at(path_start + 2) == Some('\\')
        && text.at(path_start + 3) != Some('\\'))
        || (text.at(path_start) == Some('\\')
            && text.at(path_start + 1) == Some('\\')
            && text.at(path_start + 2) != Some('\\'));
    let decode = |start, end| {
        let source = text.slice(start, end);
        if literal_windows {
            source
        } else {
            unescape_markdown(&source)
        }
    };
    if text.at(destination_start) == Some('<') {
        let mut index = destination_start + 1;
        while index < text.len() {
            let character = text.at(index)?;
            if character == '\n' || character == '\r' {
                return None;
            }
            if !literal_windows
                && character == '\\'
                && text.at(index + 1).is_some_and(|c| c.is_ascii_punctuation())
            {
                index += 2;
                continue;
            }
            if character == '>' && text.at(index + 1) == Some(')') {
                return Some(Destination {
                    end: index + 2,
                    path: decode(destination_start + 1, index),
                });
            }
            index += 1;
        }
        return None;
    }

    let mut depth = 1;
    let mut index = destination_start;
    while index < text.len() {
        let character = text.at(index)?;
        if character == '\n' || character == '\r' {
            return None;
        }
        if !literal_windows
            && character == '\\'
            && text.at(index + 1).is_some_and(|c| c.is_ascii_punctuation())
        {
            index += 2;
            continue;
        }
        if character == '(' {
            depth += 1;
            index += 1;
            continue;
        }
        if character != ')' {
            index += 1;
            continue;
        }
        depth -= 1;
        if depth == 0 {
            return Some(Destination {
                end: index + 1,
                path: decode(destination_start, index),
            });
        }
        index += 1;
    }
    None
}

/// Read a link destination after its opening `(`, returning the path and consumed byte length.
/// The transcript uses the composer's decoder so escaped and angle-bracketed image paths agree.
pub(crate) fn markdown_destination(source: &str) -> Option<(String, usize)> {
    let source = source.split(['\r', '\n']).next()?;
    let destination = linked_destination(&Utf16Text::new(source), 0)?;
    let consumed = source
        .chars()
        .take(destination.end)
        .map(char::len_utf8)
        .sum();
    Some((destination.path, consumed))
}

/// `/\[((?:\\.|[^\]\\\r\n])+)]\(/g` from `start`, as one leftmost match.
///
/// The label alternation cannot contain an unescaped `]`, so the greedy run ends at the first one
/// and no shorter match can end at a `]` either: the scan below is the regex engine's whole search.
fn next_label(text: &Utf16Text, from: usize) -> Option<(usize, String, usize)> {
    let mut start = from;
    while start < text.len() {
        if text.at(start) != Some('[') {
            start += 1;
            continue;
        }
        let mut index = start + 1;
        let mut empty = true;
        let mut label = String::new();
        loop {
            match text.at(index) {
                Some('\\') => {
                    let Some(escaped) = text.at(index + 1) else {
                        break;
                    };
                    label.push('\\');
                    label.push(escaped);
                    index += 2;
                    empty = false;
                }
                // A scratch draft may contain an unfinished bracket before a saved file.
                Some('[')
                    if text.at(index + 1) == Some('🔒') && text.at(index + 2) == Some(' ') =>
                {
                    start = index;
                    label.clear();
                    empty = true;
                    index += 1;
                }
                Some(']') => break,
                Some('\r') | Some('\n') | None => break,
                Some(character) => {
                    label.push(character);
                    index += 1;
                    empty = false;
                }
            }
        }
        if !empty && text.at(index) == Some(']') && text.at(index + 1) == Some('(') {
            return Some((start, label, index + 2));
        }
        start += 1;
    }
    None
}

/// `/^[a-z][a-z0-9+.-]*:/i`.
fn has_uri_scheme(value: &str) -> bool {
    let mut characters = value.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    if !first.is_ascii_alphabetic() {
        return false;
    }
    for character in characters {
        if character == ':' {
            return true;
        }
        if !(character.is_ascii_alphanumeric()
            || character == '+'
            || character == '.'
            || character == '-')
        {
            return false;
        }
    }
    false
}

/// `/^(?:[a-z]:[\\/]|file:\/\/|https?:\/\/)/i`.
fn is_openable_scheme(value: &str) -> bool {
    let lowered = crate::transcript::jsstr::ascii_lower(value);
    if lowered.starts_with("file://") || is_web_url(&lowered) {
        return true;
    }
    let bytes = lowered.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

/// `value.replace(/:\d+(?:-\d+|:\d+)?$/, '')`, the composer's own coordinate strip.
fn path_without_coordinates(value: &str) -> &str {
    // The optional tail is tried first (greedy `?`), then the bare `:\d+`.
    let digits = value.len() - value.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    if digits == 0 {
        return value;
    }
    let head = &value[..value.len() - digits];
    if let Some(before) = head.strip_suffix('-').or_else(|| head.strip_suffix(':')) {
        if let Some(stripped) = strip_digit_group(before) {
            return stripped;
        }
    }
    head.strip_suffix(':').unwrap_or(value)
}

/// Finds file, skill, image, and HTTP(S) links for every composer backend.
pub fn composer_references(text: &str) -> Vec<ComposerReference> {
    let indexed = Utf16Text::new(text);
    let mut references = Vec::new();
    if let Some(len) = crate::composer::side_chat::side_chat_prefix_len(text) {
        let prefix = &text[..len];
        references.push(ComposerReference {
            end: prefix.encode_utf16().count(),
            identity: format!("sideChat:{}", crate::composer::side_chat::SIDE_CHAT_LABEL),
            kind: ReferenceKind::SideChat,
            label: crate::composer::side_chat::SIDE_CHAT_LABEL.to_string(),
            path: prefix.trim_end().to_string(),
            start: 0,
        });
    }
    let mut cursor = 0;
    while let Some((start, source_label, destination_start)) = next_label(&indexed, cursor) {
        cursor = destination_start;
        let label = unescape_markdown(&source_label);
        if label.ends_with(SESSION_CHAT_REFERENCE_REVEAL_MARKER)
            || (start > 0 && indexed.at(start - 1) == Some('!'))
        {
            continue;
        }
        let Some(destination) = linked_destination(&indexed, destination_start) else {
            continue;
        };
        if destination.path.is_empty() {
            continue;
        }
        // A mention of another session (Copy ID, the `+` picker) is its agent pill.
        if ghostex_gx_protocol::parse_global_session_ref(destination.path.trim()).is_some() {
            references.push(ComposerReference {
                end: indexed.offset(destination.end),
                identity: format!("session:{}", destination.path.trim()),
                kind: ReferenceKind::Session,
                label,
                path: destination.path.trim().to_string(),
                start: indexed.offset(start),
            });
            continue;
        }
        // A board item (a card's click puts it here) is the board's pill.
        if crate::extras::coordinator_board::board_item(&destination.path).is_some() {
            references.push(ComposerReference {
                end: indexed.offset(destination.end),
                identity: format!("board:{}", destination.path.trim()),
                kind: ReferenceKind::Board,
                label,
                path: destination.path.trim().to_string(),
                start: indexed.offset(start),
            });
            continue;
        }
        // One of the user's earlier messages: its ID in a pill (`message_numbers.rs`).
        if let Some(reference) = destination
            .path
            .trim()
            .strip_prefix(crate::transcript::message_numbers::MESSAGE_LINK_SCHEME)
            .and_then(crate::transcript::message_numbers::parse_message_ref)
        {
            references.push(ComposerReference {
                end: indexed.offset(destination.end),
                identity: format!("message:{}", reference.written()),
                kind: ReferenceKind::Message,
                label,
                path: destination.path.trim().to_string(),
                start: indexed.offset(start),
            });
            continue;
        }
        // A question or Live page pointed at: its title in a pill (`item_references.rs`).
        let pointed = destination.path.trim();
        let item_kind =
            if crate::transcript::item_references::parse_question_href(pointed).is_some() {
                Some(ReferenceKind::QuestionRef)
            } else if crate::transcript::item_references::parse_page_href(pointed).is_some() {
                Some(ReferenceKind::PageRef)
            } else {
                None
            };
        if let Some(kind) = item_kind {
            references.push(ComposerReference {
                end: indexed.offset(destination.end),
                identity: format!("{}:{pointed}", kind.as_str()),
                kind,
                label,
                path: pointed.to_string(),
                start: indexed.offset(start),
            });
            continue;
        }
        // A model picked in the `@` list: its name in a pill (`model_mentions.rs`).
        if crate::composer::model_mentions::is_model_href(&destination.path) {
            references.push(ComposerReference {
                end: indexed.offset(destination.end),
                identity: format!("model:{}", destination.path.trim()),
                kind: ReferenceKind::Model,
                label,
                path: destination.path.trim().to_string(),
                start: indexed.offset(start),
            });
            continue;
        }
        // A Boost for this message: its name in a pill (`extras/boosts.rs`).
        if let Some(id) = crate::extras::boosts::boost_id_of_href(&destination.path) {
            let label =
                crate::extras::boosts::boost(id).map_or(label, |boost| boost.label.to_string());
            references.push(ComposerReference {
                end: indexed.offset(destination.end),
                identity: format!("boost:{id}"),
                kind: ReferenceKind::Boost,
                label,
                path: destination.path.trim().to_string(),
                start: indexed.offset(start),
            });
            continue;
        }
        // What a Reply in chat box answers: its title in a pill, its tags only in the link.
        if crate::questions::answer_pills::parse_href(&destination.path).is_some() {
            references.push(ComposerReference {
                end: indexed.offset(destination.end),
                identity: format!("answer:{}", destination.path.trim()),
                kind: ReferenceKind::Answer,
                label,
                path: destination.path.trim().to_string(),
                start: indexed.offset(start),
            });
            continue;
        }
        // Words quoted from a message: their start in a pill (`quote_pills.rs`).
        if crate::composer::quote_pills::is_quote_href(&destination.path) {
            references.push(ComposerReference {
                end: indexed.offset(destination.end),
                identity: format!("quote:{}", destination.path.trim()),
                kind: ReferenceKind::Quote,
                label,
                path: destination.path.trim().to_string(),
                start: indexed.offset(start),
            });
            continue;
        }
        // A pull request the `#` list picked: its number in a pull request pill.
        if label.starts_with('#')
            && crate::composer::pull_requests::pull_request_number_of_url(&destination.path)
                .is_some()
        {
            references.push(ComposerReference {
                end: indexed.offset(destination.end),
                identity: format!("pullRequest:{}", destination.path.trim()),
                kind: ReferenceKind::PullRequest,
                label,
                path: destination.path.trim().to_string(),
                start: indexed.offset(start),
            });
            continue;
        }
        let bare = path_without_coordinates(&destination.path);
        if destination.path.starts_with('#')
            || (has_uri_scheme(bare)
                && !is_openable_scheme(bare)
                && !crate::composer::review_comments::is_review_comment_href(bare)
                && !crate::composer::terminal_snippets::is_terminal_snippet_href(bare))
        {
            continue;
        }
        // CDXC:Secrets 2026-12-20 DECISION: Q2058 D. Keep the original link in the
        // draft for undo, sync and send, but show a removable row above the field
        // and the same row below a sent message, without the folder or emoji.
        let (kind, label) = match label.strip_prefix("🔒 ") {
            Some(name)
                if !name.is_empty()
                    && crate::composer::links::private_secret_file(&destination.path) =>
            {
                (ReferenceKind::Secret, name.to_owned())
            }
            _ => (reference_kind(&label, &destination.path), label),
        };
        if label.starts_with('$') && !is_skill_file(&label, &destination.path) {
            continue;
        }
        references.push(ComposerReference {
            end: indexed.offset(destination.end),
            identity: format!("{}:{label}", kind.as_str()),
            kind,
            label,
            path: destination.path,
            start: indexed.offset(start),
        });
    }
    references
}

#[cfg(test)]
mod session_chip_tests {
    use super::*;

    #[test]
    fn a_mention_in_the_draft_is_a_session_chip() {
        let references = composer_references("ask [Fix login](S90:P3lv0:G1) and [x](https://a.b)");
        assert_eq!(references[0].kind, ReferenceKind::Session);
        assert_eq!(references[0].path, "S90:P3lv0:G1");
        assert_eq!(references[1].kind, ReferenceKind::Url);
        assert_eq!(
            reference_display_label("Fix login", "S90:P3lv0:G1", ReferenceKind::Session),
            "Fix login"
        );
        assert_eq!(
            reference_display_label(
                "Restoring lost Main Coordinator thread",
                "S90:P3lv0:G1",
                ReferenceKind::Session
            ),
            "Restoring lost Main Coordinator thread"
        );
    }
}
