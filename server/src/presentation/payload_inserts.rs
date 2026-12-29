use std::collections::HashMap;

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use crate::domain::DomainStateError;

pub(crate) fn insert_workspace_groups_presentation_payload(
    snapshot: &mut Value,
    db: &Connection,
) -> Result<(), DomainStateError> {
    /*
    CDXC:Sessions 2026-07-12-00:00:
    Mobile and CLI consumers read the GPUI-authored named-group overlay from the
    same presentation snapshot they already poll, so grouped ordering needs no
    extra round trip.
    */
    let groups = crate::workspace_groups::read_workspace_session_groups(db)?;
    if let Some(snapshot) = snapshot.as_object_mut() {
        snapshot.insert("workspaceGroups".to_string(), groups);
    }
    Ok(())
}

pub(crate) fn insert_sidebar_project_collections_presentation_payload(
    snapshot: &mut Value,
    db: &Connection,
) -> Result<(), DomainStateError> {
    /*
    CDXC:Projects 2026-07-18-00:00:
    Mobile and CLI consumers read the colored project-collection overlay from
    the same presentation snapshot they already poll, so grouped project
    rendering needs no extra round trip.
    */
    let collections = crate::sidebar_project_collections::read_sidebar_project_collections(db)?;
    if let Some(snapshot) = snapshot.as_object_mut() {
        snapshot.insert("sidebarProjectCollections".to_string(), collections);
    }
    Ok(())
}

/// CDXC:Workspaces 2026-10-09 WHY:
/// The workspaces document rides the snapshot beside Spaces, so a window can filter its projects
/// and Spaces by workspace from its first frame. While the Workspaces built-in extension is off it
/// is left out (and `capabilities.workspaces` is false), which every client already reads as a
/// daemon without workspaces: no tile, every project in every window.
pub(crate) fn insert_sidebar_workspaces_presentation_payload(
    snapshot: &mut Value,
    db: &Connection,
) -> Result<(), DomainStateError> {
    if !crate::workspaces::workspaces_feature_enabled() {
        return Ok(());
    }
    let workspaces = crate::workspaces::read_sidebar_workspaces(db)?;
    if let Some(snapshot) = snapshot.as_object_mut() {
        snapshot.insert("sidebarWorkspaces".to_string(), workspaces);
    }
    Ok(())
}

pub(crate) fn insert_sidebar_spaces_presentation_payload(
    snapshot: &mut Value,
    db: &Connection,
) -> Result<(), DomainStateError> {
    /*
    CDXC:Spaces 2026-08-27:
    The saved-filter overlay rides the same presentation snapshot every client
    already polls, so a Space row and its filtered project list need no second
    round trip and stay in step with the collections overlay beside it.
    */
    let spaces = crate::sidebar_spaces::read_sidebar_spaces(db)?;
    if let Some(snapshot) = snapshot.as_object_mut() {
        snapshot.insert("sidebarSpaces".to_string(), spaces);
    }
    Ok(())
}

/// The daemon's own Spaces switch beside its Spaces document (`read_sidebar_spaces_enabled`).
pub(crate) fn insert_sidebar_spaces_enabled_presentation_payload(
    snapshot: &mut Value,
    sidebar_spaces_enabled: bool,
) {
    if let Some(snapshot) = snapshot.as_object_mut() {
        snapshot.insert(
            "sidebarSpacesEnabled".to_string(),
            Value::Bool(sidebar_spaces_enabled),
        );
    }
}

/// `capabilities.manualSessionOrder`: this computer's rows are numbered for Manual, so a Session
/// order nobody saved is Manual here (session_order_start.rs). Left out until they are.
pub(crate) fn insert_manual_session_order_presentation_payload(
    snapshot: &mut Value,
    db: &Connection,
) -> Result<(), DomainStateError> {
    if !crate::session_order_start::manual_order_ready(db)? {
        return Ok(());
    }
    if let Some(capabilities) = snapshot
        .get_mut("capabilities")
        .and_then(Value::as_object_mut)
    {
        capabilities.insert("manualSessionOrder".to_string(), Value::Bool(true));
    }
    Ok(())
}

pub(crate) fn insert_custom_session_tags_presentation_payload(
    snapshot: &mut Value,
    db: &Connection,
) -> Result<(), DomainStateError> {
    /*
    CDXC:Sessions 2026-09-11 WHY:
    Session rows in this same snapshot carry custom tag ids, so the catalog
    that resolves them to a name, icon, and color rides along; a client that
    had to fetch it separately would render "Custom tag" placeholders until the
    second round trip landed.
    */
    let tags = crate::custom_session_tags::read_custom_session_tags(db)?;
    if let Some(snapshot) = snapshot.as_object_mut() {
        snapshot.insert("customSessionTags".to_string(), tags);
    }
    Ok(())
}

/*
CDXC:SessionChat 2026-08-21:
`queuedPromptCount` is the operational total: how many Ghostex-owned
prompts are waiting for this session. It rides the presentation projection for
the same reason Delayed Send's countdown does — the sidebar already renders
every session from this snapshot, so the badge needs no second round trip and
no per-session chat subscription.

The count mirrors `SessionChatQueueSnapshot::queued_count` in
`session_chat_queue.rs`: EVERY row counts, `failed` included. A queue stalled
behind a failed row is the one state that needs the user to act, and hiding it
here made a dead queue indistinguishable from no queue on every surface outside
the chat view. `queuedPromptFailedCount` rides alongside so a consumer that
means "more work is coming" (gpui Auto Sleep) can subtract it rather than guess;
the red dot of a failed send is `sendFailure`'s, not this count's. Both are published as
ABSENT keys at zero, never `0`, so a session that drained its queue clears the
badge through the same whole-object session upsert every other field uses.

Cost: one read of a table that is empty on almost every daemon, mirroring
`read_all_delayed_send_projections`. Never one query per session — presentation
snapshots publish many times a second on a busy sidebar.
*/
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct SessionChatQueuePresentationCounts {
    total: u64,
    failed: u64,
    user: u64,
}

impl SessionChatQueuePresentationCounts {
    /// `held`: a new chat's message that waits for its worktree, which is no queue to look at.
    fn add(&mut self, text: &str, state: &str, held: bool) {
        self.total += 1;
        self.failed +=
            u64::from(state == crate::session_chat_queue::SESSION_CHAT_QUEUE_STATE_FAILED);
        // CDXC:Sidebar 2026-12-20 DECISION: Count only user prompts on the row.
        // A startup send can also be the user's own message, so use the sender
        // envelope and the bare notices emitted by the coordinator runtime.
        let text = text.trim();
        if !held
            && !text.starts_with("Ghostex thread report:")
            && !text.starts_with("Ghostex thread note:")
            && !text.starts_with("Ghostex active pipeline check:")
            && !text.starts_with("Ghostex active trigger:")
            && crate::coordinators::split_agent_message(text).is_none()
        {
            self.user += 1;
        }
    }

    pub(crate) fn insert(self, object: &mut serde_json::Map<String, Value>) {
        if self.total > 0 {
            object.insert("queuedPromptCount".into(), json!(self.total));
        }
        if self.failed > 0 {
            object.insert("queuedPromptFailedCount".into(), json!(self.failed));
        }
        // Zero is explicit: absence means an older server or an unfiltered count.
        if self.user != self.total {
            object.insert("queuedUserPromptCount".into(), json!(self.user));
        }
    }
}

pub(crate) fn read_session_chat_queue_counts(
    db: &Connection,
) -> HashMap<(String, String), SessionChatQueuePresentationCounts> {
    let mut counts = HashMap::new();
    let Ok(mut statement) = db.prepare(
        "SELECT projectId, sessionId, text, state, startupSend = 1 AND paused = 1
         FROM session_chat_queued_prompts",
    ) else {
        return counts;
    };
    let Ok(mut rows) = statement.query([]) else {
        return counts;
    };
    while let Ok(Some(row)) = rows.next() {
        if let (Ok(project), Ok(session), Some(text), Some(state)) = (
            row.get::<_, String>(0),
            row.get::<_, String>(1),
            row.get_ref(2).ok().and_then(|v| v.as_str().ok()),
            row.get_ref(3).ok().and_then(|v| v.as_str().ok()),
        ) {
            counts.entry((project, session)).or_default().add(
                text,
                state,
                row.get(4).unwrap_or(false),
            );
        }
    }
    counts
}

pub(crate) fn insert_session_chat_queue_presentation_payload(
    snapshot: &mut Value,
    db: &Connection,
) {
    let counts = read_session_chat_queue_counts(db);
    if counts.is_empty() {
        return;
    }
    let Some(sessions) = snapshot.get_mut("sessions").and_then(Value::as_array_mut) else {
        return;
    };
    for session in sessions {
        let Some(object) = session.as_object_mut() else {
            continue;
        };
        let key = (
            object
                .get("projectId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            object
                .get("sessionId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        );
        if let Some(counts) = counts.get(&key) {
            counts.insert(object);
        }
    }
}

pub(crate) fn insert_session_chat_queue_session_projection(
    session: &mut Value,
    db: &Connection,
    project_id: &str,
    session_id: &str,
) {
    let snapshot = crate::session_chat_queue::read_session_chat_queue_snapshot_with(
        db, project_id, session_id,
    );
    if let Some(object) = session.as_object_mut() {
        let mut counts = SessionChatQueuePresentationCounts::default();
        for prompt in &snapshot.queue {
            let held = prompt.startup_send && prompt.paused;
            counts.add(&prompt.text, &prompt.state, held);
        }
        counts.insert(object);
    }
}

/*
CDXC:SessionNotes 2026-08-24:
`sessionNote` is the sidebar row's whole note input: the hover tooltip line and
the note dot both read it, and the row must show it for SLEEPING sessions too,
so it rides the presentation projection instead of a per-row round trip — same
reasoning as `queuedPromptCount` above.

The join key is the session's `agentSessionId`, not its ghostex id, because the
note follows the provider conversation across close/resume. Notes are published
as an ABSENT key when there is none, never `''`, so clearing a note clears the
dot through the same whole-object session upsert every other field uses.

Cost: one full read of a table with at most one row per noted conversation
(empty on almost every daemon), mirroring the queue counts above. Never one
query per session — presentation snapshots publish many times a second.
*/
pub(crate) fn read_session_agent_notes(db: &Connection) -> HashMap<String, String> {
    let Ok(mut statement) =
        db.prepare("SELECT agentSessionId, note FROM session_agent_notes WHERE note <> ''")
    else {
        return HashMap::new();
    };
    let Ok(rows) = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    }) else {
        return HashMap::new();
    };
    rows.filter_map(Result::ok)
        .filter_map(|(agent_session_id, note)| {
            let note = note.trim().to_string();
            (!agent_session_id.is_empty() && !note.is_empty()).then_some((agent_session_id, note))
        })
        .collect()
}

pub(crate) fn insert_session_agent_note_presentation_payload(
    snapshot: &mut Value,
    db: &Connection,
) {
    let notes = read_session_agent_notes(db);
    if notes.is_empty() {
        return;
    }
    let Some(sessions) = snapshot.get_mut("sessions").and_then(Value::as_array_mut) else {
        return;
    };
    for session in sessions {
        let Some(object) = session.as_object_mut() else {
            continue;
        };
        let Some(agent_session_id) = object.get("agentSessionId").and_then(Value::as_str) else {
            continue;
        };
        if let Some(note) = notes.get(agent_session_id) {
            object.insert("sessionNote".to_string(), json!(note));
        }
    }
}

pub(crate) fn insert_session_agent_note_session_projection(session: &mut Value, db: &Connection) {
    let Some(agent_session_id) = session
        .get("agentSessionId")
        .and_then(Value::as_str)
        .map(str::to_string)
    else {
        return;
    };
    let Ok(Some(note)) = crate::domain::repository::session_notes::read_session_agent_note_text(
        db,
        &agent_session_id,
    ) else {
        return;
    };
    if let Some(object) = session.as_object_mut() {
        object.insert("sessionNote".to_string(), json!(note));
    }
}

#[derive(Clone)]
struct StashedPromptSessionOwner {
    agent_session_id: Option<String>,
    project_id: Option<String>,
    session_id: Option<String>,
}

/*
CDXC:SavedPrompts 2026-08-26:
The terminal action bar badges Saved Prompts with the number filed against the
current agent conversation. Read the bounded stash table once per presentation
snapshot, then match each session using the same union as the chat composer:
the durable provider conversation id, plus the raw project/session ids for
legacy rows created before conversation ownership was recorded. A row that
matches both predicates still counts once because each database row is visited
only once.
*/
fn read_stashed_prompt_session_owners(db: &Connection) -> Vec<StashedPromptSessionOwner> {
    let Ok(mut statement) =
        db.prepare("SELECT projectId, sessionId, agentSessionId FROM stashed_prompts")
    else {
        return Vec::new();
    };
    let Ok(rows) = statement.query_map([], |row| {
        Ok(StashedPromptSessionOwner {
            project_id: row.get(0)?,
            session_id: row.get(1)?,
            agent_session_id: row.get(2)?,
        })
    }) else {
        return Vec::new();
    };
    rows.filter_map(Result::ok).collect()
}

/// Whether no prompt is stashed for the row's chat. The counts leave out what can't be read; here
/// that is an error.
pub(crate) fn no_prompt_is_stashed(db: &Connection, session: &Value) -> rusqlite::Result<bool> {
    let mut statement =
        db.prepare("SELECT projectId, sessionId, agentSessionId FROM stashed_prompts")?;
    let prompts = statement
        .query_map([], |row| {
            Ok(StashedPromptSessionOwner {
                project_id: row.get(0)?,
                session_id: row.get(1)?,
                agent_session_id: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(stashed_prompt_count_for_session(&prompts, session) == 0)
}

fn stashed_prompt_count_for_session(
    prompts: &[StashedPromptSessionOwner],
    session: &Value,
) -> usize {
    let project_id = session.get("projectId").and_then(Value::as_str);
    let session_id = session.get("sessionId").and_then(Value::as_str);
    let agent_session_id = session.get("agentSessionId").and_then(Value::as_str);
    prompts
        .iter()
        .filter(|prompt| {
            agent_session_id.is_some_and(|id| prompt.agent_session_id.as_deref() == Some(id))
                || project_id
                    .zip(session_id)
                    .is_some_and(|(project_id, session_id)| {
                        prompt.project_id.as_deref() == Some(project_id)
                            && prompt.session_id.as_deref() == Some(session_id)
                    })
        })
        .count()
}

/// O(P)-indexed stashed prompt counts, preserving exact union deduplication between
/// `agentSessionId` and `(projectId, sessionId)` (CDXC:SavedPrompts 2026-08-26).
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct StashedPromptsIndex {
    by_agent_session_id: HashMap<String, Vec<usize>>,
    by_session_key: HashMap<(String, String), Vec<usize>>,
}

impl StashedPromptsIndex {
    pub(crate) fn load(db: &Connection) -> Self {
        let prompts = read_stashed_prompt_session_owners(db);
        let mut by_agent_session_id: HashMap<String, Vec<usize>> = HashMap::new();
        let mut by_session_key: HashMap<(String, String), Vec<usize>> = HashMap::new();
        for (idx, prompt) in prompts.into_iter().enumerate() {
            if let Some(agent_id) = prompt.agent_session_id {
                by_agent_session_id.entry(agent_id).or_default().push(idx);
            }
            if let (Some(project_id), Some(session_id)) = (prompt.project_id, prompt.session_id) {
                by_session_key
                    .entry((project_id, session_id))
                    .or_default()
                    .push(idx);
            }
        }
        Self {
            by_agent_session_id,
            by_session_key,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.by_agent_session_id.is_empty() && self.by_session_key.is_empty()
    }

    pub(crate) fn session_keys(&self) -> impl Iterator<Item = &(String, String)> {
        self.by_session_key.keys()
    }

    pub(crate) fn agent_session_ids(&self) -> impl Iterator<Item = &String> {
        self.by_agent_session_id.keys()
    }

    pub(crate) fn count_for_session(&self, session: &Value) -> usize {
        if self.is_empty() {
            return 0;
        }
        let agent_matches = session
            .get("agentSessionId")
            .and_then(Value::as_str)
            .and_then(|id| self.by_agent_session_id.get(id));
        let key_matches = session
            .get("projectId")
            .and_then(Value::as_str)
            .zip(session.get("sessionId").and_then(Value::as_str))
            .and_then(|(pid, sid)| self.by_session_key.get(&(pid.to_string(), sid.to_string())));
        match (agent_matches, key_matches) {
            (None, None) => 0,
            (Some(list), None) | (None, Some(list)) => list.len(),
            (Some(left), Some(right)) => {
                let mut count = left.len();
                for idx in right {
                    if !left.contains(idx) {
                        count += 1;
                    }
                }
                count
            }
        }
    }

    pub(crate) fn apply_to_session(&self, session: &mut Value) {
        let count = self.count_for_session(session);
        if count > 0 {
            if let Some(object) = session.as_object_mut() {
                object.insert("stashedPromptCount".to_string(), json!(count));
            }
        }
    }
}

pub(crate) fn insert_stashed_prompt_counts_presentation_payload(
    snapshot: &mut Value,
    db: &Connection,
) {
    let index = StashedPromptsIndex::load(db);
    if index.is_empty() {
        return;
    }
    let Some(sessions) = snapshot.get_mut("sessions").and_then(Value::as_array_mut) else {
        return;
    };
    for session in sessions {
        index.apply_to_session(session);
    }
}

pub(crate) fn insert_stashed_prompt_count_session_projection(session: &mut Value, db: &Connection) {
    let count = stashed_prompt_count_for_session(&read_stashed_prompt_session_owners(db), session);
    if count > 0 {
        if let Some(object) = session.as_object_mut() {
            object.insert("stashedPromptCount".to_string(), json!(count));
        }
    }
}

/*
CDXC:Drafts 2026-08-28:
A draft's sidebar row shows the first line of the text the user is typing into
it, not "Claude Session". The text lives in the synced `session_chat_drafts`
table rather than in the session row, so — exactly like the queue counts and
session notes above — it rides the presentation projection as a post-projection
overlay instead of a per-row round trip, and `/api/setSessionChatDraft` publishes
a session delta so every client's title follows the typing live.

The durable `title` is deliberately left alone: it is still the agent default.
Once the draft is sent, `project_session_title` shows the same words until the
made title arrives (`first_prompt_display_title` in agents/provisional_title.rs).
Only the DISPLAY title and its tooltip are rewritten, and `titleSource` is set
to `draft` so a client can tell this string apart from a real session title.
*/
fn apply_draft_display_title(session: &mut Value, content: &str) {
    // Only a picture, or a pill, says nothing to call it by.
    let display_title = crate::agents::draft_display_title(content)
        .unwrap_or_else(|| crate::agents::NEW_CHAT_TITLE.to_string());
    let Some(object) = session.as_object_mut() else {
        return;
    };
    if object.get("isDraft").and_then(Value::as_bool) != Some(true) {
        return;
    }
    show_message_words_as_title(object, display_title);
}

/// Shows the words of the user's own message (unsent, or sent and waiting for a made title) as
/// the row's name.
pub(crate) fn show_message_words_as_title(object: &mut Map<String, Value>, words: String) {
    object.insert("displayTitle".to_string(), Value::String(words.clone()));
    object.insert(
        "displayTitleTooltip".to_string(),
        Value::String(words.clone()),
    );
    object.insert("primaryTitle".to_string(), Value::String(words));
    object.insert(
        "titleSource".to_string(),
        Value::String("draft".to_string()),
    );
    object.insert("isTemporaryTitle".to_string(), Value::Bool(false));
    // The string is the user's own text, never something the terminal
    // painted, so clients must not apply their live-terminal-title treatment
    // (or the "(Unsynced title)" marker) to it.
    object.insert(
        "isPrimaryTitleTerminalTitle".to_string(),
        Value::Bool(false),
    );
}

/*
CDXC:Drafts 2026-09-04 DECISION:
User: the sidebar shows a white dot on the top-right of the agent icon when the
session's chat composer holds text, tracking the chat box only (the terminal's
own input line is deliberately not tracked). `hasComposerDraft` is that dot's
whole input. It rides the presentation projection for the same reason
`queuedPromptCount` does: the sidebar renders every session from this snapshot
and holds no per-session chat subscription, and the synced draft is already the
durable cross-client copy, so no client has to report its own typing. The flag
is published as an ABSENT key when there is no draft, never `false`, and
whitespace-only text counts as no draft (`read_non_blank_session_chat_draft_contents`
already trims). It shares the one grouped drafts read with the draft display
title below rather than adding a second query per snapshot.
*/
pub(crate) fn insert_session_chat_draft_presentation_payload(
    snapshot: &mut Value,
    db: &Connection,
) {
    let Some(sessions) = snapshot.get_mut("sessions").and_then(Value::as_array_mut) else {
        return;
    };
    let drafts = crate::session_chat_queue::read_non_blank_session_chat_draft_contents(db);
    if drafts.is_empty() {
        return;
    }
    for session in sessions {
        let key = (
            session
                .get("projectId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            session
                .get("sessionId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        );
        if let Some(content) = drafts.get(&key) {
            apply_composer_draft_flag(session);
            apply_draft_display_title(session, content);
        }
    }
}

pub(crate) fn insert_session_chat_draft_session_projection(
    session: &mut Value,
    db: &Connection,
    project_id: &str,
    session_id: &str,
) {
    // A failed read here only costs this delta its draft flag and title; the
    // next one republishes them. Nothing is destroyed by guessing.
    let Ok(Some(content)) =
        crate::session_chat_queue::read_session_chat_draft_content(db, project_id, session_id)
    else {
        return;
    };
    apply_composer_draft_flag(session);
    apply_draft_display_title(session, &content);
}

pub(crate) fn apply_draft_to_session(session: &mut Value, content: &str) {
    apply_composer_draft_flag(session);
    apply_draft_display_title(session, content);
}

fn apply_composer_draft_flag(session: &mut Value) {
    if let Some(object) = session.as_object_mut() {
        object.insert("hasComposerDraft".to_string(), Value::Bool(true));
    }
}

pub(crate) fn insert_auto_settle_window_presentation_payload(
    snapshot: &mut Value,
    auto_settle_after_days: Option<f64>,
) {
    /*
    CDXC:StateSync 2026-07-29-00:00:
    One sidebar renders rows from several daemons and each daemon reads its OWN
    `sidebarAutoSettleAfterDays`, so a client that applied the local window to
    every machine would park remote sessions the remote daemon still considers
    active (the recorded P2 minor). The key is therefore ALWAYS published — an
    explicit `null` says "this daemon settles nothing", while an ABSENT key can
    only mean a daemon too old to state its window.
    */
    if let Some(snapshot) = snapshot.as_object_mut() {
        snapshot.insert(
            "autoSettleAfterDays".to_string(),
            match auto_settle_after_days {
                Some(days) => auto_settle_window_value(days),
                None => Value::Null,
            },
        );
    }
}

/*
The window is carried as an f64 because the sweep computes with one, but the
setting users actually write is a whole number of days. Publishing `3` rather
than `3.0` round-trips their value byte for byte, which keeps the wire readable
and comparable; a fractional window (a test or a power user's `1.5`) publishes as
the float it is.
*/
pub(crate) fn auto_settle_window_value(days: f64) -> Value {
    if days.fract() == 0.0 && days.abs() < 9_007_199_254_740_992.0 {
        return json!(days as i64);
    }
    json!(days)
}

/// CDXC:Notifications 2026-10-31 WHY:
/// `attention.notificationId` names the Notifications row written for the same attention event, so a client can tie the attention's sound or banner to that row. The lookup key is the session's stored `attentionEventId`, the id the row was written with. It is used only when the published attention carries that same id as its `eventId`: a waiting connector card publishes the card's id, old rows publish `lastChangedAt`, and a session keeps its last attention id after the attention ends, so none of those borrow a stored event's row. The check runs on the attention as it was projected, not on a second read of the card registry, because a card answered between projecting and enriching would otherwise hand the card attention an older event's row. The row is written after the activity update commits and a failed write is only logged, so the id is absent until the row exists and again once the row is dismissed, cleared, pruned or replaced by the session's next unread row; nothing couples the lookup to the activity write.
/// SEE-ALSO: server/src/notification_feed/producer.rs (writes the row), `attention_notification_id` in server/src/notification_feed/store.rs, `attentionNotificationId` in `presentation_capabilities` (server/src/presentation/snapshot.rs).
pub(crate) fn stored_attention_event_id(session: &Value) -> Option<String> {
    let activity = session.pointer("/runtimeSettings/agentActivity")?;
    if activity.get("activity").and_then(Value::as_str) != Some("attention") {
        return None;
    }
    activity
        .get("attentionEventId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|event_id| !event_id.is_empty())
        .map(str::to_string)
}

/// `stored_attention_event_id` of every listed session that has one, by project and session id,
/// read before the snapshot projection consumes the rows.
pub(crate) fn stored_attention_event_ids(sessions: &[Value]) -> HashMap<(String, String), String> {
    sessions
        .iter()
        .filter_map(|session| {
            let event_id = stored_attention_event_id(session)?;
            Some((
                (
                    super::string_field(session, "projectId")?,
                    super::string_field(session, "sessionId")?,
                ),
                event_id,
            ))
        })
        .collect()
}

pub(crate) fn read_attention_notification_ids(
    db: &Connection,
) -> Result<HashMap<(String, String, String), String>, DomainStateError> {
    let mut stmt = db
        .prepare_cached(
            "SELECT projectId,sessionId,attentionEventId,id FROM notification_feed
         WHERE attentionEventId IS NOT NULL ORDER BY createdAt,id",
        )
        .map_err(crate::domain::sql_error)?;
    stmt.query_map([], |r| {
        Ok((
            (
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ),
            r.get::<_, String>(3)?,
        ))
    })
    .map_err(crate::domain::sql_error)?
    .collect::<rusqlite::Result<HashMap<_, _>>>()
    .map_err(crate::domain::sql_error)
}

pub(crate) fn apply_attention_notification_id(
    session: &mut Value,
    raw_attention_event_id: Option<&str>,
    ids: &HashMap<(String, String, String), String>,
) {
    let Some(event) = raw_attention_event_id else {
        return;
    };
    if session.get("attention").is_none()
        || session
            .pointer("/attention/eventId")
            .and_then(Value::as_str)
            != Some(event)
    {
        return;
    }
    let key = (
        super::string_field(session, "projectId").unwrap_or_default(),
        super::string_field(session, "sessionId").unwrap_or_default(),
        event.to_string(),
    );
    if let Some(id) = ids.get(&key) {
        session["attention"]["notificationId"] = Value::String(id.clone());
    }
}

pub(crate) fn insert_attention_notification_ids_presentation_payload(
    snapshot: &mut Value,
    db: &Connection,
    attention_event_ids: &HashMap<(String, String), String>,
) -> Result<(), DomainStateError> {
    if attention_event_ids.is_empty() {
        return Ok(());
    }
    let Some(sessions) = snapshot.get_mut("sessions").and_then(Value::as_array_mut) else {
        return Ok(());
    };
    let ids = read_attention_notification_ids(db)?;
    for session in sessions
        .iter_mut()
        .filter(|session| session.get("attention").is_some())
    {
        let key = (
            super::string_field(session, "projectId").unwrap_or_default(),
            super::string_field(session, "sessionId").unwrap_or_default(),
        );
        apply_attention_notification_id(
            session,
            attention_event_ids.get(&key).map(String::as_str),
            &ids,
        );
    }
    Ok(())
}

/// Adds `notificationId` to a presented `attention` whose `eventId` is its raw row's
/// `stored_attention_event_id`.
pub(crate) fn insert_attention_notification_id(
    presentation_session: &mut Value,
    db: &Connection,
    attention_event_id: Option<&str>,
) -> Result<(), DomainStateError> {
    let Some(attention_event_id) = attention_event_id else {
        return Ok(());
    };
    let published_event_id = presentation_session
        .get("attention")
        .and_then(|attention| attention.get("eventId"))
        .and_then(Value::as_str);
    if published_event_id != Some(attention_event_id) {
        return Ok(());
    }
    let (Some(project_id), Some(session_id)) = (
        super::string_field(presentation_session, "projectId"),
        super::string_field(presentation_session, "sessionId"),
    ) else {
        return Ok(());
    };
    let Some(notification_id) = crate::notification_feed::store::attention_notification_id(
        db,
        &project_id,
        &session_id,
        attention_event_id,
    )?
    else {
        return Ok(());
    };
    if let Some(attention) = presentation_session
        .get_mut("attention")
        .and_then(Value::as_object_mut)
    {
        attention.insert("notificationId".to_string(), Value::String(notification_id));
    }
    Ok(())
}
