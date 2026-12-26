//! Tells the user, once, that a share link can't come back: a Finished card in the Inbox of the
//! chat its page belongs to (a thread's: its coordinator's), else a notification.

use std::collections::BTreeMap;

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
            || notify(state, &db, links[0], title, &detail);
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
    link: &LostLink,
    title: String,
    detail: &str,
) -> bool {
    let written = insert_notification_feed_row(
        db,
        NewNotificationFeedRow {
            project_id: SHARE_LINKS_NOTIFICATION_PROJECT_ID.to_string(),
            session_id: format!("{SHARE_LINKS_NOTIFICATION_SESSION_PREFIX}{}", link.share_id),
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
