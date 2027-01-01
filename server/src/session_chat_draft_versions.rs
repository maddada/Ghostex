//! CDXC:Drafts 2026-09-06 DECISION:
//! User: use durable draft identities, increasing edit revisions, and consumed records so older copies cannot return after sending, while subsequent unsent messages survive.
//! Text comparisons cannot identify a draft after the user deletes or replaces part of it.

use chrono::{SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{domain::DomainStateError, session_chat_queue::SessionChatDraft};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DraftVersion {
    pub draft_id: String,
    pub revision: i64,
}

pub fn parse(params: &Map<String, Value>) -> Result<Option<DraftVersion>, DomainStateError> {
    // The chat core serializes a send with no draft (`/compact`, option commands) as `null`.
    let Some(value) = params.get("draftVersion").filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let version: DraftVersion = serde_json::from_value(value.clone())
        .map_err(|_| DomainStateError::bad_request("Invalid draftVersion."))?;
    if version.draft_id.trim().is_empty()
        || version.draft_id.len() > 128
        || !(1..=9_007_199_254_740_991).contains(&version.revision)
    {
        return Err(DomainStateError::bad_request(
            "Invalid draft identity or revision.",
        ));
    }
    Ok(Some(version))
}

fn sql_error(error: rusqlite::Error) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: error.to_string(),
    }
}

fn draft_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionChatDraft> {
    let id: Option<String> = row.get(3)?;
    Ok(SessionChatDraft {
        parked: row.get(5)?,
        content: row.get(0)?,
        origin_client_id: row.get(1)?,
        updated_at: row.get(2)?,
        version: id
            .map(|draft_id| {
                Ok::<_, rusqlite::Error>(DraftVersion {
                    draft_id,
                    revision: row.get(4)?,
                })
            })
            .transpose()?,
        consumed_drafts: Vec::new(),
        delivered_drafts: Vec::new(),
    })
}

/// CDXC:Drafts 2026-09-11 WHY:
/// Recovery listed every session with three separate queries per session, even for empty drafts.
/// Bulk reads keep receipts and delivery history intact with three queries for the entire draft list.
pub fn read_all(
    db: &Connection,
) -> Result<Vec<(String, String, SessionChatDraft)>, DomainStateError> {
    let mut statement = db.prepare(
        "SELECT content,originClientId,updatedAt,draftId,revision,parked,projectId,sessionId FROM session_chat_drafts ORDER BY updatedAt DESC"
    ).map_err(sql_error)?;
    let mut drafts = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?,
                draft_from_row(row)?,
            ))
        })
        .map_err(sql_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sql_error)?;
    let positions: std::collections::HashMap<_, _> = drafts
        .iter()
        .enumerate()
        .map(|(index, (project, session, _))| ((project.clone(), session.clone()), index))
        .collect();
    let mut statement = db.prepare(
        "SELECT projectId,sessionId,draftId,consumed FROM session_chat_draft_versions WHERE consumed>0 ORDER BY draftId"
    ).map_err(sql_error)?;
    let receipts = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                DraftVersion {
                    draft_id: row.get(2)?,
                    revision: row.get(3)?,
                },
            ))
        })
        .map_err(sql_error)?;
    for receipt in receipts {
        let (project, session, version) = receipt.map_err(sql_error)?;
        if let Some(&index) = positions.get(&(project, session)) {
            drafts[index].2.consumed_drafts.push(version);
        }
    }
    for delivery in crate::session_chat_delivered_drafts::read(db, None)? {
        if let Some(&index) =
            positions.get(&(delivery.project_id.clone(), delivery.session_id.clone()))
        {
            drafts[index].2.delivered_drafts.push(delivery);
        }
    }
    Ok(drafts)
}

pub fn read(
    db: &Connection,
    project: &str,
    session: &str,
) -> Result<Option<SessionChatDraft>, DomainStateError> {
    let mut draft = db.query_row(
        "SELECT content, originClientId, updatedAt, draftId, revision, parked FROM session_chat_drafts WHERE projectId=?1 AND sessionId=?2",
        params![project, session], draft_from_row,
    ).optional().map_err(sql_error)?;
    if let Some(draft) = draft.as_mut() {
        draft.delivered_drafts =
            crate::session_chat_delivered_drafts::read(db, Some((project, session)))?;
        let mut statement = db.prepare("SELECT draftId, consumed FROM session_chat_draft_versions WHERE projectId=?1 AND sessionId=?2 AND consumed>0 ORDER BY draftId").map_err(sql_error)?;
        draft.consumed_drafts = statement
            .query_map(params![project, session], |row| {
                Ok(DraftVersion {
                    draft_id: row.get(0)?,
                    revision: row.get(1)?,
                })
            })
            .map_err(sql_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sql_error)?;
    }
    Ok(draft)
}

/// Who saved the unsent text of a chat that moved to another project or computer. An empty box takes
/// it as its own (packages/gx-chat-core/src/composer/draft_sync.rs, `MOVED_DRAFT_CLIENT_ID`); the
/// chat's id is new to every client, so none has it typed there.
pub(crate) const MOVED_DRAFT_CLIENT_ID: &str = "gxserver-chat-move";

/// The chat's unsent text came along with it when it moved to `project` + `session`.
pub(crate) fn moved_with_chat(
    db: &Connection,
    project: &str,
    session: &str,
) -> Result<(), DomainStateError> {
    db.execute(
        "UPDATE session_chat_drafts SET originClientId=?3 WHERE projectId=?1 AND sessionId=?2 AND content<>'' AND parked=0",
        params![project, session, MOVED_DRAFT_CLIENT_ID],
    )
    .map_err(sql_error)?;
    Ok(())
}

/// CDXC:Drafts 2026-09-19 WHY:
/// Draft writes read the current revision before writing. In a deferred transaction that read pins a WAL snapshot, and if any other connection commits before the first write SQLite fails at once with "database is locked" without consulting the busy timeout (all 220 logged failures ended in under 51 ms). The composer showed that text above the input. Every draft write transaction (here, handoffs, the queue, and prompt app data) therefore starts Immediate, which takes the write lock first and waits for it.
pub fn save(
    db: &Connection,
    project: &str,
    session: &str,
    client: &str,
    content: &str,
    version: &DraftVersion,
) -> Result<SessionChatDraft, DomainStateError> {
    if content.len() > crate::zmx::GXSERVER_ZMX_SEND_TEXT_LIMIT_BYTES {
        // The words the send itself uses (send_http.rs): since 11.4.0 they show under the
        // message in the chat, which stays there with Retry, Edit and Remove
        // (packages/gx-chat-core/src/composer/delivery.rs).
        return Err(DomainStateError::bad_request(
            "This message is too long to send at once. Split it into smaller parts, or attach it as a file.",
        ));
    }
    let transaction =
        rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)
            .map_err(sql_error)?;
    let current: Option<(i64, String, i64)> = transaction.query_row(
        "SELECT revision, content, consumed FROM session_chat_draft_versions WHERE projectId=?1 AND sessionId=?2 AND draftId=?3",
        params![project, session, version.draft_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).optional().map_err(sql_error)?;
    // CDXC:Drafts 2026-11-13 WHY: GitHub #587 (Q2792): a draft written with `ghostex
    // set-session-chat-draft` was gone after the user looked at the session and switched away.
    // Leaving blurs the chat box, which saves what it holds: nothing, under the fresh identity it
    // opened with, and that first write replaced the script's draft with "". A composer that never
    // held text under an identity has nothing to clear, so an empty first write of an identity
    // gxserver has never stored leaves another draft in place and answers with it. Clearing text
    // this composer typed or took in is a later revision of an identity stored here, which still
    // writes; so does an empty save when no other text is kept.
    if current.is_none() && content.trim().is_empty() {
        if let Some(kept) =
            read(&transaction, project, session)?.filter(|draft| !draft.content.trim().is_empty())
        {
            transaction.commit().map_err(sql_error)?;
            return Ok(kept);
        }
    }
    if current
        .as_ref()
        .is_some_and(|(revision, previous, consumed)| {
            *revision == version.revision && previous != content && *consumed < version.revision
        })
    {
        use sha2::{Digest, Sha256};
        let identity = format!(
            "conflict-{}",
            hex::encode(Sha256::digest(
                format!("{}:{}:{}", version.draft_id, version.revision, content).as_bytes()
            ))
        );
        crate::session_chat_draft_recovery::record(
            &transaction,
            project,
            session,
            content,
            &DraftVersion {
                draft_id: identity,
                revision: 1,
            },
        )?;
        transaction.commit().map_err(sql_error)?;
        return Err(DomainStateError::bad_request("Two editors changed the same draft revision. Both versions are in Recovered; edit the input to continue syncing."));
    }
    if current
        .as_ref()
        .is_none_or(|(_, _, consumed)| *consumed < version.revision)
    {
        crate::session_chat_draft_recovery::record(
            &transaction,
            project,
            session,
            content,
            version,
        )?;
    }
    let obsolete = current.as_ref().is_some_and(|(revision, _, consumed)| {
        *consumed >= version.revision || *revision > version.revision
    });
    if !obsolete
        && current
            .as_ref()
            .is_none_or(|(revision, _, _)| *revision != version.revision)
    {
        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        transaction.execute(
            "INSERT INTO session_chat_draft_versions(projectId,sessionId,draftId,revision,content,originClientId,updatedAt) VALUES (?1,?2,?3,?4,?5,?6,?7)
             ON CONFLICT(projectId,sessionId,draftId) DO UPDATE SET revision=excluded.revision,content=excluded.content,originClientId=excluded.originClientId,updatedAt=excluded.updatedAt",
            params![project, session, version.draft_id, version.revision, content, client, now],
        ).map_err(sql_error)?;
        transaction.execute(
            "INSERT INTO session_chat_drafts(projectId,sessionId,content,originClientId,updatedAt,draftId,revision) VALUES (?1,?2,?3,?4,?5,?6,?7)
             ON CONFLICT(projectId,sessionId) DO UPDATE SET content=excluded.content,originClientId=excluded.originClientId,updatedAt=excluded.updatedAt,draftId=excluded.draftId,revision=excluded.revision,parked=0",
            params![project, session, content, client, now, version.draft_id, version.revision],
        ).map_err(sql_error)?;
    }
    if client == "gxserver-draft-handoff" && !obsolete {
        transaction.execute("UPDATE session_chat_drafts SET parked=0 WHERE projectId=?1 AND sessionId=?2 AND draftId=?3 AND revision=?4",params![project,session,version.draft_id,version.revision]).map_err(sql_error)?;
    }
    let result = read(&transaction, project, session)?
        .ok_or_else(|| DomainStateError::bad_request("Draft state is missing."))?;
    transaction.commit().map_err(sql_error)?;
    Ok(result)
}

/// The client id a restored chat's text is saved under: it goes straight into the chat box, since
/// it is the chat's own and no other device's
/// (`RESTORED_DRAFT_CLIENT_ID` in packages/gx-chat-core/src/composer/draft_sync.rs).
pub(crate) const RESTORED_DRAFT_CLIENT_ID: &str = "gxserver-restore";

/// The unsent text of a closed chat comes along to the row it is restored as, as a draft of its
/// own: the closed row's identities and what they sent stay with it.
pub(crate) fn carry_unsent(
    db: &Connection,
    from: (&str, &str),
    to: (&str, &str),
) -> Result<(), DomainStateError> {
    let Some(draft) = read(db, from.0, from.1)?.filter(|draft| !draft.content.trim().is_empty())
    else {
        return Ok(());
    };
    let version = DraftVersion {
        draft_id: uuid::Uuid::new_v4().to_string(),
        revision: 1,
    };
    save(
        db,
        to.0,
        to.1,
        RESTORED_DRAFT_CLIENT_ID,
        &draft.content,
        &version,
    )?;
    Ok(())
}

pub fn require_saved(
    db: &Connection,
    project: &str,
    session: &str,
    text: &str,
    version: &DraftVersion,
) -> Result<(), DomainStateError> {
    let saved: Option<(i64, String, i64)> = db.query_row(
        "SELECT revision, content, consumed FROM session_chat_draft_versions WHERE projectId=?1 AND sessionId=?2 AND draftId=?3",
        params![project, session, version.draft_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).optional().map_err(sql_error)?;
    let valid = saved.is_some_and(|(revision, content, consumed)| {
        revision == version.revision && consumed < revision && content.trim() == text.trim()
    });
    if !valid {
        return Err(DomainStateError::bad_request(
            "The submitted draft revision is no longer available. Your text has not been sent.",
        ));
    }
    Ok(())
}

pub fn consume(
    db: &Connection,
    project: &str,
    session: &str,
    version: &DraftVersion,
) -> Result<(), DomainStateError> {
    let transaction =
        rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)
            .map_err(sql_error)?;
    consume_in(&transaction, project, session, version)?;
    transaction.commit().map_err(sql_error)?;
    Ok(())
}

pub fn consume_in(
    transaction: &Connection,
    project: &str,
    session: &str,
    version: &DraftVersion,
) -> Result<(), DomainStateError> {
    transaction.execute("UPDATE session_chat_draft_handoffs SET state='consumed' WHERE projectId=?1 AND sessionId=?2 AND draftId=?3 AND revision<=?4",params![project,session,version.draft_id,version.revision]).map_err(sql_error)?;
    transaction.execute(
        "UPDATE session_chat_draft_versions SET consumed=MAX(consumed,?4),content=CASE WHEN revision<=?4 THEN '' ELSE content END WHERE projectId=?1 AND sessionId=?2 AND draftId=?3",
        params![project, session, version.draft_id, version.revision],
    ).map_err(sql_error)?;
    // Consumed revisions can never be offered for recovery again, so retire their records here instead of leaving them to accumulate.
    transaction.execute(
        "DELETE FROM session_chat_draft_recovery WHERE projectId=?1 AND sessionId=?2 AND draftId=?3 AND revision<=?4",
        params![project, session, version.draft_id, version.revision],
    ).map_err(sql_error)?;
    transaction.execute(
        "UPDATE session_chat_drafts SET content='',originClientId='gxserver-chat-send',updatedAt=?4 WHERE projectId=?1 AND sessionId=?2 AND draftId=?3 AND revision<=?5",
        params![project, session, version.draft_id, Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true), version.revision],
    ).map_err(sql_error)?;
    Ok(())
}
