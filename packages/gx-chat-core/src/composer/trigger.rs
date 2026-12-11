//! The composer's `$skill`, `@path` and `+session` triggers, and the lists the first two filter
//! (the `+` list is `transcript/session_mentions.rs`).
//!
//! Port of `packages/core-ui/chat/session-chat-composer-trigger.ts`.
//!
//! Detection is caret-relative, not draft-relative: the token under the caret is the one being
//! typed, so the pickers open when a mention is written anywhere in the draft instead of only when
//! the draft ends with the token. The token boundary is whitespace only, mirroring how the agent
//! CLIs parse these mentions: a token that starts with `$` or `@` right after whitespace (or at the
//! start of the draft) is a mention, anything else ("cost$5", "user@host") is ordinary text.

use serde::{Deserialize, Serialize};

use crate::composer::references::is_js_whitespace;
use crate::composer::text::Utf16Text;

/// Which picker a trigger opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TriggerKind {
    Path,
    Skill,
    /// `+`: another agent session of the project (`session_mentions.rs`).
    Session,
    /// `#M`: one of the user's earlier messages in this chat (`message_numbers.rs`).
    Message,
    /// `*`: a Boost for this message (`extras/boosts.rs`).
    Boost,
    /// `#`: one of the project's pull requests (`composer/pull_requests.rs`).
    PullRequest,
}

/// The mention under the caret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposerTrigger {
    pub kind: TriggerKind,
    /// Token text after the `$`, `@` or `+` sigil.
    pub query: String,
    /// Draft offset of the sigil, in UTF-16 code units.
    pub start: usize,
    /// Draft offset just past the token (the caret), in UTF-16 code units.
    pub end: usize,
    /// A skill trigger typed with `/` rather than `$`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub slash: bool,
}

/// One skill the `$` picker can offer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Skill {
    pub name: String,
    pub directory_path: String,
    pub skill_file_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant_label: Option<String>,
    /// One of Ghostex's bundled skills (gxserver marks them).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ghostex: bool,
    /// The customer description of a Ghostex skill.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// How the agent's own input runs a Ghostex skill (`/name` or `$name`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invocation: Option<String>,
    /// The skill runs only when typed (`disable-model-invocation: true`); gxserver marks it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub manual_only: bool,
}

/// The token under the caret, or `None` when it is not a mention.
pub fn detect_composer_trigger(text: &str, caret: Option<usize>) -> Option<ComposerTrigger> {
    let indexed = Utf16Text::new(text);
    // `clampCaret` floors a fractional caret and treats a non-finite one as the end of the draft.
    let cursor = match caret {
        Some(caret) => indexed.index_of_offset(caret.min(indexed.utf16_len())),
        None => indexed.len(),
    };
    let mut index = cursor as isize - 1;
    while index >= 0 && !indexed.at(index as usize).is_some_and(is_js_whitespace) {
        index -= 1;
    }
    let start = (index + 1) as usize;
    let token = indexed.slice(start, cursor);
    let kind = if token.starts_with('$') || is_slash_skill_token(&token) {
        TriggerKind::Skill
    } else if token.starts_with('@') {
        TriggerKind::Path
    } else if is_session_token(&token) {
        TriggerKind::Session
    } else if is_message_token(&token) {
        TriggerKind::Message
    } else if is_boost_token(&token) {
        TriggerKind::Boost
    } else if is_pull_request_token(&token) {
        TriggerKind::PullRequest
    } else {
        return session_words_trigger(&indexed, cursor);
    };
    Some(ComposerTrigger {
        kind,
        slash: token.starts_with('/'),
        query: token.chars().skip(1).collect(),
        start: indexed.offset(start),
        end: indexed.offset(cursor),
    })
}

/// A `/` token that can still be a skill name: `/`, `/rel`, `/plugin:name`, but not a path such as
/// `/usr/bin` or `/C:\`, which has a second separator.
///
/// CDXC:AgentSkills 2026-11-08 DECISION:
/// User (Q2012 to Q2016 on the reference syntax page): one Ghostex syntax, `/` for skills and commands with every agent, anywhere in the message; `$` keeps opening the same list for good, `@` stays files and `+` Ghostex agents. Each agent receives its own spelling (`skill_invocation.rs`).
fn is_slash_skill_token(token: &str) -> bool {
    token
        .strip_prefix('/')
        .is_some_and(|rest| !rest.contains(['/', '\\']))
}

/// The most a `+` query reaches back over words, in code points.
const SESSION_QUERY_MAX_CHARS: usize = 60;

/// A `+` mention whose query has words in it (`+fix login`): session titles have spaces, so the
/// `+` list keeps filtering past the first one. The `+` still has to start a word, be followed by
/// a letter rather than a space, and sit on the caret's line within [`SESSION_QUERY_MAX_CHARS`];
/// the list itself opens only while a title matches (`composer/suggestions.rs`), so ordinary prose
/// after a `+` closes it.
fn session_words_trigger(indexed: &Utf16Text, cursor: usize) -> Option<ComposerTrigger> {
    let floor = cursor.saturating_sub(SESSION_QUERY_MAX_CHARS);
    let mut index = cursor;
    while index > floor {
        index -= 1;
        let character = indexed.at(index)?;
        if character == '\n' {
            return None;
        }
        if character != '+' && character != '#' {
            continue;
        }
        let starts_word = index == 0 || indexed.at(index - 1).is_some_and(is_js_whitespace);
        let token = indexed.slice(index, cursor);
        let after = token.chars().nth(1);
        // `#` takes words too, for pull request titles (`#side panel`). A `#` that starts no pull
        // request (`##`, `a#b`, `# heading`) is skipped like any other character, so a `+` before
        // it still opens the session list.
        let kind = if character == '#' {
            let first_word: String = token
                .chars()
                .take_while(|c| !is_js_whitespace(*c))
                .collect();
            if !starts_word
                || after.is_none_or(is_js_whitespace)
                || !is_pull_request_token(&first_word)
            {
                continue;
            }
            TriggerKind::PullRequest
        } else if !starts_word || after.is_none_or(is_js_whitespace) || !is_session_token(&token) {
            return None;
        } else {
            TriggerKind::Session
        };
        return Some(ComposerTrigger {
            kind,
            slash: false,
            query: token.chars().skip(1).collect(),
            start: indexed.offset(index),
            end: indexed.offset(cursor),
        });
    }
    None
}

/// A `#M` token that is a message ID being typed: `#M`, `#M1`, `#m12`. `#12` stays a GitHub
/// issue, and `#Make` (a heading's word) is no ID (CDXC:SessionChat 2026-11-20 in
/// transcript/message_numbers.rs).
fn is_message_token(token: &str) -> bool {
    token
        .strip_prefix("#M")
        .or_else(|| token.strip_prefix("#m"))
        .is_some_and(|digits| digits.chars().all(|c| c.is_ascii_digit()))
}

/// A `#` token that is a pull request being picked: `#`, `#12`, `#side`, but not `#M12` (a
/// message), `##` or `# ` (a heading). The list opens only while a pull request matches
/// (`composer/suggestions.rs`), so a `#tag` in prose stays text.
fn is_pull_request_token(token: &str) -> bool {
    let Some(rest) = token.strip_prefix('#') else {
        return false;
    };
    !is_message_token(token) && rest.chars().next().is_none_or(char::is_alphanumeric)
}

/// A `*` token that is a Boost being picked: `*`, `*ch`, but not `**` (bold) or `*` followed by
/// anything but a letter. A space ends the token, so `* item` (a list) and `2 * 3` never keep it open.
///
/// CDXC:Boosts 2026-11-20 DECISION:
/// User (Q4260 "A"): `*` at the start of any word opens the Boost picker, like `/`, `@` and `$`; a
/// space right after it closes it.
fn is_boost_token(token: &str) -> bool {
    let mut chars = token.chars();
    chars.next() == Some('*')
        && chars.all(|character| character.is_alphanumeric() || character == '-')
}

/// A `+` token that is a mention being typed: `+`, `+fix`, but not `+1`, `++` or `+-`.
///
/// CDXC:SessionChat 2026-10-28 WHY:
/// The `+` picker shares the whitespace boundary of `$` and `@`, so "1+1" and "C++" (a `+` inside a word) never open it. A `+` followed by a digit or another sign is arithmetic or a vote ("+1", "+5%", "++"), which the picker would turn Enter into a pick for, so those stay text too.
fn is_session_token(token: &str) -> bool {
    let mut chars = token.chars();
    chars.next() == Some('+')
        && chars
            .next()
            .is_none_or(|next| !next.is_ascii_digit() && !matches!(next, '+' | '-' | '=' | '.'))
}

/// Skills whose name contains the query, in catalog order.
pub fn filter_skills<'a>(skills: &'a [Skill], query: &str) -> Vec<&'a Skill> {
    let normalized = query.trim().to_lowercase();
    if normalized.is_empty() {
        return skills.iter().collect();
    }
    skills
        .iter()
        .filter(|skill| skill.name.to_lowercase().contains(&normalized))
        .collect()
}

/// `~/` for a path under the user's home, the way the `$` row shows it.
pub fn display_skill_directory_path(path: &str) -> String {
    // `/^\/Users\/[^/]+\//`.
    let Some(rest) = path.strip_prefix("/Users/") else {
        return path.to_string();
    };
    match rest.find('/') {
        Some(index) if index > 0 => format!("~/{}", &rest[index + 1..]),
        _ => path.to_string(),
    }
}

/// Secondary text of a `$` row; a same-name variation leads with its source so truncation keeps
/// rows distinguishable.
///
/// CDXC:AgentSkills 2026-12-11 WHY: GitHub #1491 asked to tell apart skills the agent never picks up by itself (`disable-model-invocation: true`), so their row leads with "manual only".
pub fn skill_detail(skill: &Skill) -> String {
    let path = display_skill_directory_path(&skill.directory_path);
    let detail = match skill.variant_label.as_deref() {
        Some(label) if !label.is_empty() => format!("{label} \u{b7} {path}"),
        _ => path,
    };
    if skill.manual_only {
        format!("manual only \u{b7} {detail}")
    } else {
        detail
    }
}

/// Markdown-linked skill mention: the label is the Ghostex spelling `/name` for every agent, and
/// the destination is the skill's `SKILL.md` (or command file), which is what a reader clicking the
/// mention wants open. The agent receives its own spelling (`skill_invocation::agent_skill_text`).
pub fn linked_skill_mention(skill: &Skill) -> String {
    file_reference(&skill.skill_file_path, &format!("/{}", skill.name))
}

/// A catalog entry that is a command file (`commands/<name>.md`) rather than a `SKILL.md`: the `/`
/// list shows those in their own section.
pub fn is_command_entry(skill: &Skill) -> bool {
    let path = skill.skill_file_path.to_ascii_lowercase();
    !(path == "skill.md" || path.ends_with("/skill.md") || path.ends_with("\\skill.md"))
}

/// The `@` picker completes to a named file link using the draft's next reference number.
/// A folder entry (`src/hooks/`) is labelled by its own name and keeps its trailing separator in
/// the link, which makes it a folder pill (`reference_kind`).
pub fn file_mention(path: &str, index: u32) -> String {
    let name = path_entry_name(path);
    let name = if is_folder_path(path) {
        &name[..name.len() - 1]
    } else {
        name
    };
    file_reference(path, &format!("{name} #{index}"))
}

/// CDXC:SessionChat 2026-09-06 DECISION:
/// User: Ghostex-generated file references use descriptive Markdown links instead of @filepath,
/// with a purpose and reference number or a session-title Handoff label.
pub fn file_reference(path: &str, label: &str) -> String {
    let collapsed = label.split_whitespace().collect::<Vec<_>>().join(" ");
    let escaped_label: String = collapsed
        .trim()
        .chars()
        .flat_map(|character| {
            if matches!(character, '\\' | '[' | ']') {
                vec!['\\', character]
            } else {
                vec![character]
            }
        })
        .collect();
    let destination = if path
        .chars()
        .any(|character| is_js_whitespace(character) || character == '<' || character == '>')
    {
        let inner: String = path
            .chars()
            .flat_map(|character| {
                if matches!(character, '\\' | '<' | '>') {
                    vec!['\\', character]
                } else {
                    vec![character]
                }
            })
            .collect();
        format!("<{inner}>")
    } else {
        path.chars()
            .flat_map(|character| {
                if matches!(character, '\\' | '(' | ')') {
                    vec!['\\', character]
                } else {
                    vec![character]
                }
            })
            .collect()
    };
    format!("[{escaped_label}]({destination})")
}

/// The last path segment, whichever separator the platform used.
pub fn file_basename(path: &str) -> &str {
    match path.rfind(['/', '\\']) {
        Some(index) => &path[index + 1..],
        None => path,
    }
}

/// Everything before the last separator, or the empty string.
pub fn file_directory(path: &str) -> &str {
    match path.rfind(['/', '\\']) {
        Some(index) => &path[..index],
        None => "",
    }
}

/// The `@` picker's folder entries end with their separator (`src/hooks/`), which is how a row,
/// and the link a pick writes, tells a folder from a file.
pub fn is_folder_path(path: &str) -> bool {
    path.ends_with(['/', '\\'])
}

/// A folder entry's own name with its separator (`hooks/`), or a file's basename.
pub fn path_entry_name(path: &str) -> &str {
    if is_folder_path(path) {
        let trimmed = &path[..path.len() - 1];
        let start = trimmed.rfind(['/', '\\']).map_or(0, |index| index + 1);
        &path[start..]
    } else {
        file_basename(path)
    }
}

/// The folder that holds a picker entry, file or folder, without its trailing separator.
pub fn path_entry_directory(path: &str) -> &str {
    if is_folder_path(path) {
        file_directory(&path[..path.len() - 1])
    } else {
        file_directory(path)
    }
}

/// Every folder the project's file list passes through, each ending in its separator, in the
/// order the list first reaches them.
///
/// CDXC:SessionChat 2026-12-08 DECISION:
/// The user picked "Folder rows in the same list" for mentioning a whole folder with `@`: a folder
/// shows as a row of the file list, worked out from the files gxserver already sends, so nothing
/// changes on the server or the wire. A folder with no listed file in it (empty, or holding only
/// ignored files) does not show.
pub fn project_folders(files: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut folders = Vec::new();
    for path in files {
        for (index, character) in path.char_indices() {
            if matches!(character, '/' | '\\') && index > 0 {
                let folder = &path[..=index];
                if seen.insert(folder) {
                    folders.push(folder.to_string());
                }
            }
        }
    }
    folders
}

const FILE_MATCH_LIMIT: usize = 60;

/// Ranks project-relative paths for the `@` picker: basename prefix first, then basename
/// substring, then anywhere in the path. Ties break on the shortest path so top-level files
/// outrank deeply nested namesakes.
pub fn filter_files<'a>(files: &'a [String], query: &str) -> Vec<&'a str> {
    filter_files_and_folders(files, &[], query)
}

/// [`filter_files`] over the files and the folders ([`project_folders`]) together. A folder ranks
/// on its own name; the folder a query ending in a separator names (`OrganizationChart/`, or the
/// end of its path) comes first, above the files inside it.
pub fn filter_files_and_folders<'a>(
    files: &'a [String],
    folders: &'a [String],
    query: &str,
) -> Vec<&'a str> {
    let normalized = query.trim().to_lowercase();
    if normalized.is_empty() {
        return files
            .iter()
            .chain(folders)
            .take(FILE_MATCH_LIMIT)
            .map(String::as_str)
            .collect();
    }
    let names_folder = is_folder_path(&normalized);
    let mut scored: Vec<(u8, &str)> = Vec::new();
    for path in files.iter().chain(folders) {
        let lowered = path.to_lowercase();
        let folder = is_folder_path(&lowered);
        let name = path_entry_name(&lowered);
        let name = if folder {
            &name[..name.len() - 1]
        } else {
            name
        };
        let score = if names_folder
            && folder
            && (lowered == normalized
                || lowered
                    .strip_suffix(normalized.as_str())
                    .is_some_and(|before| before.ends_with(['/', '\\'])))
        {
            0
        } else if name.starts_with(&normalized) {
            1
        } else if name.contains(&normalized) {
            2
        } else if lowered.contains(&normalized) {
            3
        } else {
            4
        };
        if score < 4 {
            scored.push((score, path.as_str()));
        }
    }
    // `Array.prototype.sort` is stable, and the comparator falls through to `localeCompare`, so
    // the tie-break below reproduces its order without a locale table for ASCII paths.
    scored.sort_by(|left, right| {
        left.0
            .cmp(&right.0)
            .then_with(|| {
                crate::composer::text::utf16_len(left.1)
                    .cmp(&crate::composer::text::utf16_len(right.1))
            })
            .then_with(|| left.1.cmp(right.1))
    });
    scored
        .into_iter()
        .take(FILE_MATCH_LIMIT)
        .map(|(_, path)| path)
        .collect()
}
