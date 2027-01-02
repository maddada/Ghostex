//! Tells the user, once, that a share link can't come back, or that a visitor's answers could not be
//! taken: a Finished card in the Inbox of the chat its page belongs to (a thread's: its
//! coordinator's), else a notification.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::{
    domain::DomainRepository,
    notification_feed::store::{
        bounded_notification_body, insert_notification_feed_row, NewNotificationFeedRow,
        NOTIFICATION_FEED_KIND_CUSTOM, SHARE_LINKS_NOTIFICATION_PROJECT_ID,
        SHARE_LINKS_NOTIFICATION_SESSION_PREFIX,
    },
    server::AppState,
};

/// A link that can't come back.
pub(super) struct LostLink {
    pub(super) share_id: String,
    /// What was shared, when it is known.
    pub(super) title: Option<String>,
    pub(super) page_id: Option<String>,
    pub(super) reason: String,
}

/// BLOCKING (SQLite). One notice per Inbox, however many links it is about. Returns the ids of the
/// links it told about; the others are told at the next start.
pub(super) fn tell(state: &AppState, lost: &[LostLink]) -> Vec<String> {
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return Vec::new();
    };
    let mut by_inbox: BTreeMap<Option<(String, String)>, Vec<&LostLink>> = BTreeMap::new();
    for link in lost {
        let inbox = link
            .page_id
            .as_deref()
            .and_then(|page_id| inbox_of_page(state, &db, page_id));
        by_inbox.entry(inbox).or_default().push(link);
    }
    let mut told = Vec::new();
    for (inbox, links) in by_inbox {
        let (title, detail) = words(&links);
        let written = inbox.is_some_and(|inbox| post_card(state, &db, &inbox, &title, &detail))
            || notify(state, &db, &links[0].share_id, title, &detail);
        if written {
            told.extend(links.iter().map(|link| link.share_id.clone()));
        }
    }
    told
}

fn words(links: &[&LostLink]) -> (String, String) {
    let title = match links.len() {
        1 => "A shared link stopped working".to_string(),
        count => format!("{count} shared links stopped working"),
    };
    let mut reasons: Vec<(&str, Vec<String>)> = Vec::new();
    for link in links {
        let name = match &link.title {
            Some(title) => format!("\u{201c}{title}\u{201d}"),
            None => "A link you shared".to_string(),
        };
        match reasons
            .iter_mut()
            .find(|(reason, _)| *reason == link.reason)
        {
            Some((_, names)) => names.push(name),
            None => reasons.push((&link.reason, vec![name])),
        }
    }
    let detail = reasons
        .into_iter()
        .map(|(reason, names)| format!("{} can't be opened any more. {reason}", names.join(", ")))
        .collect::<Vec<_>>()
        .join("\n\n");
    (title, detail)
}

/// Answers that waited on the relay and that this computer can't take (`answer_box.rs`). The visitor
/// was told they were sent, so the user gets to see them.
pub(super) struct RefusedAnswers {
    pub(super) id: uuid::Uuid,
    /// As the visitor typed it.
    pub(super) name: String,
    pub(super) reason: String,
    pub(super) answers: Value,
}

/// A card holds 3,800 characters (`add_auto_status_note_with_extras`).
const CARD_CHARS: usize = 3_500;

/// BLOCKING (SQLite). One notice for all of them; `true` once the user can see it. What a card has no
/// room for becomes a file beside the chats' attachments, which every client can open; the notice
/// names it.
pub(super) fn tell_refused(
    state: &AppState,
    share_id: &str,
    page_id: &str,
    refused: &[RefusedAnswers],
) -> bool {
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return false;
    };
    let page = crate::visual_pages::page_title(&state.paths.root_dir, page_id);
    let (title, whole) = refused_words(page.as_deref(), refused, true);
    let inbox = inbox_of_page(state, &db, page_id);
    if let Some(inbox) = inbox.as_ref() {
        if whole.chars().count() <= CARD_CHARS && post_card(state, &db, inbox, &title, &whole) {
            return true;
        }
    }
    let Some(first) = refused.first() else {
        return true;
    };
    let dir = state.paths.app_data_dir.join("f");
    let name = format!("answers-{}.txt", first.id);
    if super::links::write_private(&dir, &name, whole.as_bytes()).is_err() {
        return false;
    }
    let (title, short) = refused_words(page.as_deref(), refused, false);
    let short: String = short.chars().take(CARD_CHARS - 500).collect();
    let detail = format!(
        "What they wrote is in {}\n\n{short}",
        dir.join(name).display()
    );
    inbox.is_some_and(|inbox| post_card(state, &db, &inbox, &title, &detail))
        || notify(state, &db, share_id, title, &detail)
}

/// The words of the notice. Names and answers are a stranger's, so none of it may turn into a link.
fn refused_words(
    page: Option<&str>,
    refused: &[RefusedAnswers],
    with_answers: bool,
) -> (String, String) {
    let who = |one: &RefusedAnswers| {
        let name: String = (one.name.chars())
            .filter(|ch| !ch.is_control() && !"<>\"'`[]()*_#|~\\!:/@".contains(*ch))
            .take(60)
            .collect();
        // "Dr. Ada", but no web address.
        let name = name
            .split('.')
            .map(str::trim)
            .collect::<Vec<_>>()
            .join(". ");
        match name.trim() {
            "" => "a visitor without a name".to_string(),
            name => name.to_string(),
        }
    };
    let title = match refused {
        [one] => format!("Answers from {} could not be added", who(one)),
        _ => format!("Answers from {} visitors could not be added", refused.len()),
    };
    let page = match page {
        Some(page) => format!("\u{201c}{page}\u{201d}"),
        None => "a page you shared".to_string(),
    };
    let detail = refused
        .iter()
        .map(|one| {
            let line = format!(
                "{} answered {page} while this computer couldn't be reached, but the answers don't fit the page now. {}",
                who(one),
                one.reason
            );
            if !with_answers {
                return line;
            }
            let text = answers_as_text(&one.answers);
            let longest = text.split(|ch| ch != '`').map(str::len).max().unwrap_or(0);
            let fence = "`".repeat(longest.max(2) + 1);
            format!("{line}\n\n{fence}\n{text}\n{fence}")
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    (title, detail)
}

fn answers_as_text(answers: &Value) -> String {
    let plain = |value: &Value| match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    let Some(all) = answers.as_object() else {
        return plain(answers);
    };
    all.iter()
        .map(|(question, said)| {
            let said = match said {
                Value::Array(picks) => picks.iter().map(plain).collect::<Vec<_>>().join(", "),
                said => plain(said),
            };
            format!("{question}\n{said}")
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn post_card(
    state: &AppState,
    db: &rusqlite::Connection,
    (project_id, session_id): &(String, String),
    title: &str,
    detail: &str,
) -> bool {
    let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
    crate::session_needs_you::add_auto_status_note_with_extras(
        state,
        db,
        &repository,
        project_id,
        session_id,
        title,
        detail,
        "",
        "",
        "",
        crate::session_needs_you::StatusNoteExtras {
            allow_same_title: true,
            ..Default::default()
        },
    )
    .is_some()
}

fn notify(
    state: &AppState,
    db: &rusqlite::Connection,
    share_id: &str,
    title: String,
    detail: &str,
) -> bool {
    let written = insert_notification_feed_row(
        db,
        NewNotificationFeedRow {
            project_id: SHARE_LINKS_NOTIFICATION_PROJECT_ID.to_string(),
            session_id: format!("{SHARE_LINKS_NOTIFICATION_SESSION_PREFIX}{share_id}"),
            kind: NOTIFICATION_FEED_KIND_CUSTOM,
            title,
            subtitle: crate::connected_computers::this_computer_name(),
            body: bounded_notification_body(detail),
            agent_name: None,
            attention_event_id: None,
        },
    )
    .is_ok();
    if written {
        crate::notification_feed::broadcast_notification_feed_changed(state);
    }
    written
}

/// The chat whose Inbox lists the page's cards.
fn inbox_of_page(
    state: &AppState,
    db: &rusqlite::Connection,
    page_id: &str,
) -> Option<(String, String)> {
    let session_ref = crate::visual_pages::page_session_ref(&state.paths.root_dir, page_id)?;
    let mut parts = session_ref.split(':');
    let (server, project, session) = (parts.next()?, parts.next()?, parts.next()?);
    if server != state.metadata.server_id {
        return None;
    }
    let key = (project.to_string(), session.to_string());
    match crate::session_needs_you::coordinator_of(db, &key) {
        Some(thread) => Some((thread.coordinator_project_id, thread.coordinator_session_id)),
        None => Some(key),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_answer_is_shown_whole_and_can_not_pose_as_ghostex() {
        let one = RefusedAnswers {
            id: uuid::Uuid::nil(),
            name: "Dr. Ada [click](https://www.x.test)".into(),
            reason: "An answer is too long.".into(),
            answers: serde_json::json!({ "Which?": ["Oak", "Pine"], "Why?": "```\n[a](https://x.test)" }),
        };
        let (title, detail) = refused_words(Some("Lake"), std::slice::from_ref(&one), true);
        assert_eq!(
            title,
            "Answers from Dr. Ada clickhttpswww. x. test could not be added"
        );
        assert!(detail.contains("An answer is too long."));
        assert!(detail.contains("Which?\nOak, Pine"));
        // The fence is longer than any in the answer, so the answer stays plain text.
        assert!(detail.contains("\n````\n") && detail.ends_with("\n````"));
        let (_, short) = refused_words(None, &[one], false);
        assert!(!short.contains("Oak") && short.contains("a page you shared"));
    }
}
