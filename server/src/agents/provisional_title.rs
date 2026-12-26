//! What a chat is called while its own title is still the launcher's placeholder ("Claude
//! Session"): the first words of the message it started on, the project an "Ask an agent" chat is
//! getting, or "New chat" when a message says nothing a name can be made of.
//!
//! Projection only, like the draft's words in drafts.rs: the durable `title` and `titleSource` stay
//! the placeholder, so the agent's own name, a generated one and one the user typed all replace it.

use serde_json::{json, Map, Value};

use super::*;
use crate::domain::{DomainRepository, DomainStateError};
use crate::presentation::session_title_source;

/// The words a chat's row shows until it has a title of its own.
pub(crate) const FIRST_PROMPT_TITLE_KEY: &str = "firstPromptTitle";

/// CDXC:SessionTitles 2026-12-26 DECISION:
/// User, of an "Ask an agent" chat in Add Project that was called "Claude Session": "please change this default name for it". A chat the user started with a message never shows the placeholder: it is called by its message, and "New chat" when that says nothing (only a picture, a slash command). An empty chat, which has no message yet, keeps "∗ Claude Session" (CDXC:SessionTitles 2026-09-09 DECISION in launch_plan.rs).
pub(crate) const NEW_CHAT_TITLE: &str = "New chat";

/// How much of a message is read for its name.
const READ_CHARS: usize = 4_000;

/// The words a started chat shows while its title is still the placeholder.
///
/// CDXC:SessionTitles 2026-12-25 DECISION:
/// User: "Keep your words until the title comes. The name goes from your words straight to the made title." Before this the row fell back to "∗ Claude Session" for the minute the agent takes to name the chat. gxserver projects it, so the desktop, the browser, the phone and the CLI all show it; the durable `title` and `titleSource` stay the placeholder, so every rule that waits for the made title is unchanged.
pub(crate) fn first_prompt_display_title(session: &Value) -> Option<String> {
    if provisional_fork_title(session).is_some() {
        return None;
    }
    let runtime_settings = object_field(session, "runtimeSettings");
    // The words are kept only for a message that went through Ghostex's chat box or queue. One that
    // was part of the launch (a worktree, the board, an automation) is in `firstUserMessage`.
    read_text_from_map(&runtime_settings, FIRST_PROMPT_TITLE_KEY).or_else(|| {
        if runtime_settings_are_draft(&runtime_settings) {
            return None;
        }
        name_of_message(&read_text_from_map(&runtime_settings, "firstUserMessage")?)
    })
}

/// What a sent message names its chat; `None` when it is only Ghostex's own instructions.
fn name_of_message(message: &str) -> Option<String> {
    let message = clip(message);
    let message = crate::coordinators::strip_agent_message_header(message);
    let shown = ghostex_gx_chat_core::transcript::internal_wake::shown_words(message);
    if shown.trim().is_empty() && !message.trim().is_empty() {
        return None;
    }
    let is_command = crate::server::is_first_prompt_slash_command(Some(&shown), shown.trim());
    let words = (!is_command).then(|| draft_display_title(&shown)).flatten();
    Some(words.unwrap_or_else(|| NEW_CHAT_TITLE.to_string()))
}

fn clip(text: &str) -> &str {
    let end = text.char_indices().nth(READ_CHARS);
    end.map_or(text, |(end, _)| &text[..end])
}

/// Keeps the words of the message a chat starts on, for its row to go on showing once they have
/// left the chat box (session_chat_queue.rs, session_chat_queue_runtime/send.rs). `None` takes a
/// draft's words back, for a send that failed. Returns whether the row changed.
pub(crate) fn note_first_message_words(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    message: Option<&str>,
) -> Result<bool, DomainStateError> {
    let Some(session) = repository.get_session(project_id, session_id)? else {
        return Ok(false);
    };
    let mut runtime_settings = object_field(&session, "runtimeSettings");
    let kept = read_text_from_map(&runtime_settings, FIRST_PROMPT_TITLE_KEY);
    if !runtime_settings_are_draft(&runtime_settings) {
        // Only a chat still without a name takes one: its first message that says something.
        let title = read_text_value(&session, "title").unwrap_or_default();
        let named = first_prompt_display_title(&session);
        if message.is_none()
            || session_title_source(&session, &title) != "placeholder"
            || named.is_some_and(|name| name != NEW_CHAT_TITLE)
        {
            return Ok(false);
        }
    }
    let words = message.and_then(name_of_message);
    if words == kept {
        return Ok(false);
    }
    match words {
        Some(words) => runtime_settings.insert(FIRST_PROMPT_TITLE_KEY.to_string(), json!(words)),
        None => runtime_settings.remove(FIRST_PROMPT_TITLE_KEY),
    };
    let mut update = Map::new();
    update.insert("projectId".to_string(), json!(project_id));
    update.insert("sessionId".to_string(), json!(session_id));
    update.insert(
        "runtimeSettings".to_string(),
        Value::Object(runtime_settings),
    );
    repository.update_session(&update)?;
    Ok(true)
}

/// `text` as a name may show it: without keys, tokens and passwords, without a link's sign-in,
/// query and fragment, and without picture references.
///
/// CDXC:SessionTitles 2026-12-26 WHY:
/// A pasted repository address can carry a sign-in (`https://me:ghp_…@github.com/o/r`), and a name is shown in the sidebar, in notifications and on other computers. The chat box's own check (`secret_like`) leaves links out on purpose, so links are cleaned here first.
pub(crate) fn without_secrets(text: &str) -> String {
    use ghostex_gx_chat_core::composer::secret_like::{mask_key_fragments, MASK};
    let text = without_picture_refs(text);
    let text = clean_links(&text);
    let (text, _) = crate::gbots::memory::redact(&text);
    let text = mask_key_fragments(&text).unwrap_or(text);
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(start) = rest.find("«redacted ") {
        let Some(end) = rest[start..].find('»') else {
            break;
        };
        out.push_str(&rest[..start]);
        out.push('\u{2026}');
        rest = &rest[start + end + '»'.len_utf8()..];
    }
    out.push_str(rest);
    out.replace(MASK, "\u{2026}")
}

/// `[Image #1]` and `[Image #1](/path/to/it.png)` left out.
fn without_picture_refs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("[Image #") {
        let digits = &rest[start + "[Image #".len()..];
        let count = digits.bytes().take_while(u8::is_ascii_digit).count();
        let Some(after) = digits[count..].strip_prefix(']').filter(|_| count > 0) else {
            let end = start + "[Image #".len();
            out.push_str(&rest[..end]);
            rest = &rest[end..];
            continue;
        };
        out.push_str(&rest[..start]);
        rest = match after.strip_prefix('(').and_then(|path| path.find(')')) {
            Some(end) => &after[end + 2..],
            None => after,
        };
    }
    out.push_str(rest);
    out
}

fn ends_link(c: char) -> bool {
    c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '<' | '>' | ')' | ']' | '}')
}

/// Every link of `text` through [`clean_link`].
fn clean_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let after = &rest[at + 3..];
        let end = after.find(ends_link).unwrap_or(after.len());
        out.push_str(&rest[..at + 3]);
        out.push_str(&clean_link(&after[..end]));
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// What follows a link's `://`, without its sign-in, query and fragment, and with every part of its
/// path that looks like a key cut out.
pub(crate) fn clean_link(link: &str) -> String {
    let authority_end = link.find(['/', '?', '#']).unwrap_or(link.len());
    // A password with a `/`, `?` or `#` in it ends the address early: `me:pa/ss@host`. What
    // follows the `:` is then no port, and everything up to the last `@` is the sign-in.
    let port = link[..authority_end].rsplit_once(':');
    let cut_short = !link[..authority_end].contains(['@', '['])
        && port.is_some_and(|(_, port)| !port.bytes().all(|byte| byte.is_ascii_digit()));
    let signed_in = match cut_short {
        true => link.rfind('@'),
        false => link[..authority_end].rfind('@'),
    };
    let link = signed_in.map_or(link, |at| &link[at + 1..]);
    let link = &link[..link.find(['?', '#']).unwrap_or(link.len())];
    link.split('/')
        .map(|part| match looks_secret(part) {
            true => "\u{2026}",
            false => part,
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Whether `part` of an address holds a key.
pub(crate) fn looks_secret(part: &str) -> bool {
    ghostex_gx_chat_core::composer::secret_like::has_key_fragment(part)
        || crate::gbots::memory::redact(part).1 > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(runtime: Value) -> Value {
        json!({ "title": "Claude Session", "agentId": "claude", "runtimeSettings": runtime })
    }

    #[test]
    fn a_started_chat_is_called_by_its_first_message() {
        for (runtime, name) in [
            (
                json!({ "firstUserMessage": "Fix the login page\nplease" }),
                Some("Fix the login page"),
            ),
            (
                json!({ "firstUserMessage": "x", "firstPromptTitle": "New project" }),
                Some("New project"),
            ),
            (
                json!({ "firstUserMessage": "[Image #1](/home/me/a b.png)" }),
                Some("New chat"),
            ),
            (json!({ "firstUserMessage": "/clear" }), Some("New chat")),
            (
                json!({ "firstUserMessage": "Fix it", "draftStatus": "draft" }),
                None,
            ),
            (json!({}), None),
        ] {
            assert_eq!(first_prompt_display_title(&chat(runtime)).as_deref(), name);
        }
    }

    #[test]
    fn a_name_never_holds_a_secret() {
        let key = "ghp_abcdEFGH1234ijklMNOP5678qrstUVWX";
        for (text, name) in [
            (
                format!("https://me:{key}@github.com/o/bakery"),
                "https://github.com/o/bakery",
            ),
            (
                format!("https://{key}@github.com/o/bakery.git now"),
                "https://github.com/o/bakery.git now",
            ),
            (
                "clone https://me:pa/ss@git.example.com/o/r".into(),
                "clone https://git.example.com/o/r",
            ),
            (
                "see https://example.com/a?token=orchid#k".into(),
                "see https://example.com/a",
            ),
            (
                format!("see https://example.com/{key}/a"),
                "see https://example.com/\u{2026}/a",
            ),
            (format!("use {key} here"), "use \u{2026} here"),
            (
                "password: orchid99 for the shop".into(),
                "password: \u{2026} for the shop",
            ),
            (
                "http://localhost:3000/a is broken".into(),
                "http://localhost:3000/a is broken",
            ),
            (
                "git@github.com:o/bakery.git".into(),
                "git@github.com:o/bakery.git",
            ),
        ] {
            assert_eq!(draft_display_title(&text).as_deref(), Some(name));
        }
    }
}
