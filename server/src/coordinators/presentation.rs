//! The coordinator fields every client reads from a presentation session.

use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use rusqlite::Connection;
use serde_json::{json, Value};

use super::kept::{KeptCoordinators, KeptThreads};
use super::records::{read_coordinator, read_thread, SessionKey, ThreadRecord};
use super::state::ThreadProgress;
use crate::domain::DomainRepository;
use crate::presentation::now_iso;
use crate::storage::kept_rows::kept;

/// CDXC:Coordinators 2026-09-30 WHY:
/// Clients nest threads under their coordinator and group them by state from these fields alone. Every field is computed from the session's OWN row plus its coordinator link, so the per-row caches in gx-core stay valid and the fields refresh with every delta the session already publishes (a hook flipping it to working republishes its state too). Present-only keys: a session that is neither a coordinator nor a thread carries none of them, exactly like a daemon that predates the feature.
/// SEE-ALSO: packages/gx-protocol/src/presentation.rs (PresentationSession), packages/gx-core/src/sidebar_view/ (nesting).
fn insert_fields(
    session: &mut Value,
    is_coordinator: bool,
    is_chief: bool,
    is_main: bool,
    main_picked_at: Option<String>,
    thread: Option<(&ThreadRecord, Option<&Value>)>,
    generated_at: &str,
) {
    let Some(object) = session.as_object_mut() else {
        return;
    };
    if is_coordinator {
        object.insert("coordinatorRole".to_string(), json!("coordinator"));
    }
    // Its project's main coordinator on this computer (main_coordinator.rs); additive, so older
    // clients ignore it.
    if is_coordinator && is_main {
        object.insert("isMainCoordinator".to_string(), json!(true));
        // Which one leads when the project is on several computers goes by it (joined_main.rs).
        if let Some(at) = main_picked_at {
            object.insert("mainCoordinatorPickedAt".to_string(), json!(at));
        }
    }
    // CDXC:Chief 2026-11-08 DECISION: User (Q1734): Chief is "its own row but under spaces bar", so its session is flagged here for every client to lift it out of its project's list.
    if is_chief {
        object.insert("isChief".to_string(), json!(true));
    }
    if let Some((thread, raw_session)) = thread {
        if !is_coordinator {
            object.insert("coordinatorRole".to_string(), json!("thread"));
        }
        object.insert(
            "coordinatorProjectId".to_string(),
            json!(thread.coordinator_project_id),
        );
        object.insert(
            "coordinatorSessionId".to_string(),
            json!(thread.coordinator_session_id),
        );
        object.insert(
            "coordinatorThreadState".to_string(),
            json!(super::live::classify_thread_live(
                raw_session,
                ThreadProgress::of(thread),
                generated_at,
            )
            .as_str()),
        );
    }
}

fn session_key(session: &Value) -> SessionKey {
    let text = |key: &str| {
        session
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    (text("projectId"), text("sessionId"))
}

/// Max session count where targeted per-session SQLite lookups beat scanning every coordinator and
/// resolved thread row (`onlySessions` reads from remote coordinators).
const TARGETED_COORDINATOR_LOOKUP_LIMIT: usize = 16;

/// Adds the coordinator fields to every session of a presentation snapshot.
pub fn insert_coordinator_presentation_payload(
    snapshot: &mut Value,
    db: &Connection,
    repository: &DomainRepository<'_>,
) {
    insert_coordinator_presentation_payload_with_raw_sessions(snapshot, db, repository, None);
}

/// Pre-loaded coordinator & thread metadata for full and incremental presentation snapshots.
///
/// Uses `KeptCoordinators::keys()` (skipping `memoryJson` parsing), `KeptThreads.by_key` (skipping
/// merge-sorting all resolved threads), hoisted `v2_rollout` silenced keys, and single-query batch
/// reads for `mainCoordinator:*` and `mainCoordinatorPicked:*`.
pub(crate) struct CoordinatorSnapshotData {
    coordinator_keys_ordered: Vec<SessionKey>,
    coordinator_keys: BTreeSet<SessionKey>,
    threads_by_key: HashMap<SessionKey, Arc<ThreadRecord>>,
    chief: Option<SessionKey>,
    mains: BTreeMap<String, String>,
    main_picked_at: HashMap<SessionKey, String>,
    v1_silenced: HashSet<SessionKey>,
    all_work_items: HashMap<SessionKey, Arc<Vec<super::WorkItem>>>,
    remote_threads_by_coordinator: HashMap<SessionKey, Value>,
}

fn read_coordinator_keys_ordered(db: &Connection) -> Option<Vec<SessionKey>> {
    if let Some(kept) = kept::<KeptCoordinators>(db) {
        return Some(kept.keys());
    }
    let mut statement = db
        .prepare_cached("SELECT projectId, sessionId FROM coordinators ORDER BY createdAt, rowid")
        .ok()?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .ok()?
        .collect::<rusqlite::Result<Vec<_>>>()
        .ok()?;
    Some(rows)
}

fn read_threads_by_key(db: &Connection) -> Option<HashMap<SessionKey, Arc<ThreadRecord>>> {
    if let Some(kept) = kept::<KeptThreads>(db) {
        return Some(kept.by_key.clone());
    }
    let all_threads = super::read_all_threads(db).ok()?;
    Some(
        all_threads
            .ordered()
            .into_iter()
            .map(|thread| {
                (
                    (thread.project_id.clone(), thread.session_id.clone()),
                    Arc::new(thread.clone()),
                )
            })
            .collect(),
    )
}

impl CoordinatorSnapshotData {
    pub(crate) fn load<S: Borrow<Value>>(
        db: &Connection,
        repository: &DomainRepository<'_>,
        raw_sessions: Option<&HashMap<SessionKey, S>>,
    ) -> Option<Self> {
        let coordinator_keys_ordered = read_coordinator_keys_ordered(db)?;
        let threads_by_key = read_threads_by_key(db)?;
        let coordinator_keys: BTreeSet<SessionKey> =
            coordinator_keys_ordered.iter().cloned().collect();
        if coordinator_keys.is_empty() && threads_by_key.is_empty() {
            return Some(Self {
                coordinator_keys_ordered,
                coordinator_keys,
                threads_by_key,
                chief: None,
                mains: BTreeMap::new(),
                main_picked_at: HashMap::new(),
                v1_silenced: HashSet::new(),
                all_work_items: HashMap::new(),
                remote_threads_by_coordinator: HashMap::new(),
            });
        }
        let chief = crate::chief::read_record(db).map(|record| record.key());
        let mains = super::main_coordinator::main_coordinators_from_keys(
            db,
            repository,
            &coordinator_keys_ordered,
            chief.as_ref(),
            raw_sessions,
        );
        let main_picked_at = if mains.is_empty() {
            HashMap::new()
        } else {
            super::main_coordinator::all_picked_at(db)
        };
        let v1_silenced = if coordinator_keys.is_empty() {
            HashSet::new()
        } else {
            super::v2_rollout::silenced_coordinator_keys(db)
        };
        let all_work_items = if coordinator_keys.is_empty() {
            HashMap::new()
        } else {
            super::work::list_all_work_items(db)
        };
        let remote_threads_by_coordinator = if coordinator_keys.is_empty() {
            HashMap::new()
        } else {
            super::remote_threads::cached_remote_threads_presentation_by_coordinator(db)
        };
        Some(Self {
            coordinator_keys_ordered,
            coordinator_keys,
            threads_by_key,
            chief,
            mains,
            main_picked_at,
            v1_silenced,
            all_work_items,
            remote_threads_by_coordinator,
        })
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.coordinator_keys.is_empty() && self.threads_by_key.is_empty()
    }

    pub(crate) fn is_coordinator(&self, key: &SessionKey) -> bool {
        self.coordinator_keys.contains(key)
    }

    pub(crate) fn coordinator_keys_in_project<'a>(
        &'a self,
        project_id: &'a str,
    ) -> impl Iterator<Item = &'a SessionKey> + 'a {
        self.coordinator_keys
            .iter()
            .filter(move |key| key.0 == project_id)
    }

    pub(crate) fn involved_keys(&self) -> HashSet<SessionKey> {
        let mut keys: HashSet<SessionKey> = self.coordinator_keys.iter().cloned().collect();
        keys.extend(self.threads_by_key.keys().cloned());
        keys
    }

    pub(crate) fn refresh_mains<S: Borrow<Value>>(
        &mut self,
        db: &Connection,
        repository: &DomainRepository<'_>,
        raw_sessions: Option<&HashMap<SessionKey, S>>,
    ) {
        self.mains = super::main_coordinator::main_coordinators_from_keys(
            db,
            repository,
            &self.coordinator_keys_ordered,
            self.chief.as_ref(),
            raw_sessions,
        );
        self.main_picked_at = if self.mains.is_empty() {
            HashMap::new()
        } else {
            super::main_coordinator::all_picked_at(db)
        };
    }

    /// Applies coordinator and thread fields onto `session`. Returns `(is_coordinator,
    /// clock_dependent)` where `clock_dependent` is true when `lastMessage` (Gx Air) or a
    /// future-snoozed work-item ask depends on wall clock / transcript state.
    pub(crate) fn apply_to_session(
        &self,
        db: &Connection,
        repository: &DomainRepository<'_>,
        session: &mut Value,
        raw_session: Option<&Value>,
        generated_at: &str,
        now_utc: DateTime<Utc>,
    ) -> (bool, bool) {
        if self.is_empty() {
            return (false, false);
        }
        let key = session_key(session);
        let thread = self.threads_by_key.get(&key).map(Arc::as_ref);
        let is_coordinator = self.coordinator_keys.contains(&key);
        if !is_coordinator && thread.is_none() {
            return (false, false);
        }
        let fetched_raw;
        let raw = if thread.is_some()
            || (is_coordinator
                && session.get("lifecycleState").and_then(Value::as_str) == Some("sleeping"))
        {
            match raw_session {
                Some(existing) => Some(existing),
                None => {
                    fetched_raw = repository.get_session(&key.0, &key.1).ok().flatten();
                    fetched_raw.as_ref()
                }
            }
        } else {
            None
        };
        let is_main = super::main_coordinator::is_main_in(&self.mains, session);
        let picked_at = is_main
            .then(|| self.main_picked_at.get(&key).cloned())
            .flatten();
        insert_fields(
            session,
            is_coordinator,
            self.chief.as_ref() == Some(&key),
            is_main,
            picked_at,
            thread.map(|thread| (thread, raw)),
            generated_at,
        );
        let mut clock_dependent = false;
        if is_coordinator {
            if super::gx_air_on() {
                clock_dependent = true;
                super::last_line::insert_last_line(session, repository, &key, raw);
            }
            if let Some(remote_threads) = self.remote_threads_by_coordinator.get(&key) {
                if let Some(object) = session.as_object_mut() {
                    object.insert(
                        "coordinatorRemoteThreads".to_string(),
                        remote_threads.clone(),
                    );
                }
            }
            if self.v1_silenced.contains(&key) {
                silence_presentation_coordinator(session);
            } else {
                let items = self.all_work_items.get(&key).map(|items| items.as_slice());
                let (unsnoozed_asks, has_snoozed_open) = match items {
                    Some(items) => super::waiting_asks::open_unsnoozed_ask_count_for_items(
                        db,
                        &key,
                        items,
                        raw_session.or(raw),
                        now_utc,
                    ),
                    None => (0, false),
                };
                if has_snoozed_open {
                    clock_dependent = true;
                }
                add_coordinator_open_questions(session, unsnoozed_asks, raw);
                set_session_coordinator_turn_needs_you_with_items(session, items);
            }
        }
        (is_coordinator, clock_dependent)
    }
}

/// Adds the coordinator fields to every session of a presentation snapshot, reusing the raw
/// session rows the caller already hydrated from SQLite (avoiding N+1 `get_session` queries per
/// open thread and sleeping coordinator).
pub(crate) fn insert_coordinator_presentation_payload_with_raw_sessions(
    snapshot: &mut Value,
    db: &Connection,
    repository: &DomainRepository<'_>,
    raw_sessions: Option<&HashMap<SessionKey, Value>>,
) {
    let Some(sessions) = snapshot.get_mut("sessions").and_then(Value::as_array_mut) else {
        return;
    };
    if sessions.is_empty() {
        return;
    }
    if sessions.len() <= TARGETED_COORDINATOR_LOOKUP_LIMIT {
        let generated_at = now_iso();
        let mut chief: Option<Option<SessionKey>> = None;
        // Reuse one main-coordinator selection per project across the entire payload (caching
        // `None` too) so a concurrent `/api/setMainCoordinator` cannot label two rows main in one
        // snapshot.
        let mut mains_by_project: HashMap<String, Option<SessionKey>> = HashMap::new();
        for session in sessions {
            let key = session_key(session);
            let is_coordinator = read_coordinator(db, &key.0, &key.1)
                .ok()
                .flatten()
                .is_some();
            let thread = read_thread(db, &key.0, &key.1).ok().flatten();
            if !is_coordinator && thread.is_none() {
                continue;
            }
            let fetched_raw;
            let raw = if thread.is_some()
                || (is_coordinator
                    && session.get("lifecycleState").and_then(Value::as_str) == Some("sleeping"))
            {
                match raw_sessions.and_then(|map| map.get(&key)) {
                    Some(existing) => Some(existing),
                    None => {
                        fetched_raw = repository.get_session(&key.0, &key.1).ok().flatten();
                        fetched_raw.as_ref()
                    }
                }
            } else {
                None
            };
            let chief_key = chief
                .get_or_insert_with(|| crate::chief::read_record(db).map(|record| record.key()));
            let is_main = is_coordinator
                && mains_by_project
                    .entry(key.0.clone())
                    .or_insert_with(|| {
                        super::main_coordinator::main_coordinator_of(db, repository, &key.0)
                    })
                    .as_ref()
                    .is_some_and(|main| main.1 == key.1);
            insert_fields(
                session,
                is_coordinator,
                chief_key.as_ref() == Some(&key),
                is_main,
                is_main
                    .then(|| super::main_coordinator::picked_at(db, &key))
                    .flatten(),
                thread.as_ref().map(|thread| (thread, raw)),
                &generated_at,
            );
            if is_coordinator {
                super::last_line::insert_last_line(session, repository, &key, raw);
                super::remote_threads::insert_coordinator_remote_threads(session, db, &key);
                if super::v2_rollout::is_v1_silenced(db, &key) {
                    silence_presentation_coordinator(session);
                } else {
                    add_coordinator_open_questions(
                        session,
                        super::open_unsnoozed_ask_count(db, &key),
                        raw,
                    );
                    set_session_coordinator_turn_needs_you(session, db, &key);
                }
            }
        }
        return;
    }
    let Some(data) = CoordinatorSnapshotData::load(db, repository, raw_sessions) else {
        return;
    };
    if data.is_empty() {
        return;
    }
    let generated_at = now_iso();
    let now_utc = Utc::now();
    for session in sessions {
        let key = session_key(session);
        let raw = raw_sessions.and_then(|map| map.get(&key));
        data.apply_to_session(db, repository, session, raw, &generated_at, now_utc);
    }
}

/// Silences sidebar attention badges on a converted v1 coordinator backup while leaving all open
/// asks and pages intact and readable when the user opens that chat.
fn silence_presentation_coordinator(session: &mut Value) {
    if let Some(object) = session.as_object_mut() {
        object.insert("pendingQuestionCount".to_string(), Value::from(0));
        object.insert("coordinatorV1Silenced".to_string(), Value::Bool(true));
        if let Some(attention) = object.get_mut("attention").and_then(Value::as_object_mut) {
            attention.remove("handoverNeedsYou");
        }
    }
}

/// What the row of a sleeping coordinator says waits on the user, in its pink dot and in a voice
/// call alike: the open questions in its chat and its Needs you to-dos.
pub(crate) fn sleeping_asks(session: &Value) -> (usize, usize) {
    (
        crate::session_chat_open_questions::open_question_count(session),
        crate::session_needs_you::open_count(session),
    )
}

/// Adds a running or sleeping coordinator's open unsnoozed work-item asks (and, while sleeping,
/// its open Live pages/forms and Needs you to-dos that `session_projection` zeroes for non-running
/// sessions) to `pendingQuestionCount` so every client (desktop, web, and 11.2.1+ phones) keeps
/// the pink needs-you dot visible on released/sleeping coordinators while stopped/archived
/// coordinators stay at 0 (CDXC:Notifications 2026-12-23, GitHub #2069, Q1127).
fn add_coordinator_open_questions(
    session: &mut Value,
    unsnoozed_asks: usize,
    raw_session: Option<&Value>,
) {
    let lifecycle = session.get("lifecycleState").and_then(Value::as_str);
    let extra = match lifecycle {
        Some("running") => unsnoozed_asks,
        Some("sleeping") => {
            let (questions, needs_you) = raw_session.map_or((0, 0), sleeping_asks);
            unsnoozed_asks.saturating_add(questions + needs_you)
        }
        _ => return,
    };
    if extra == 0 {
        return;
    }
    let Some(object) = session.as_object_mut() else {
        return;
    };
    let current = object
        .get("pendingQuestionCount")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    object.insert(
        "pendingQuestionCount".to_string(),
        Value::from(current.saturating_add(extra as u64)),
    );
}

/// Whether the coordinator turn behind `attention` (a finished attention, timed by its
/// `workingStartedAt`) put a new ask, Needs you item or Blocked item on its board
/// (`raised_for_user_since`). An attention with no stint start raised nothing.
pub(crate) fn turn_raised_for_user(db: &Connection, key: &SessionKey, attention: &Value) -> bool {
    let Some(since) = attention
        .get("workingStartedAt")
        .and_then(Value::as_str)
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
    else {
        return false;
    };
    super::list_work_items(db, key)
        .is_ok_and(|items| super::raised_for_user_since(&items, since.with_timezone(&chrono::Utc)))
}

/// For a coordinator, `attention.handoverNeedsYou` (what the alert rule reads for its finished
/// turn, gx-core `alert_rule`) comes from its board, not its handover's text: the turn alerts only
/// when it raised something new for the user.
pub(crate) fn set_coordinator_turn_needs_you(
    attention: &mut Value,
    db: &Connection,
    key: &SessionKey,
) {
    if attention.get("kind").and_then(Value::as_str) != Some("finished") {
        return;
    }
    let raised = turn_raised_for_user(db, key, attention);
    if let Some(object) = attention.as_object_mut() {
        if raised {
            object.insert("handoverNeedsYou".to_string(), json!(true));
        } else {
            object.remove("handoverNeedsYou");
        }
    }
}

fn set_session_coordinator_turn_needs_you(session: &mut Value, db: &Connection, key: &SessionKey) {
    if let Some(attention) = session
        .get_mut("attention")
        .filter(|value| value.is_object())
    {
        set_coordinator_turn_needs_you(attention, db, key);
    }
}

fn set_session_coordinator_turn_needs_you_with_items(
    session: &mut Value,
    items: Option<&[super::WorkItem]>,
) {
    let Some(attention) = session
        .get_mut("attention")
        .filter(|value| value.is_object())
    else {
        return;
    };
    if attention.get("kind").and_then(Value::as_str) != Some("finished") {
        return;
    }
    let raised = attention
        .get("workingStartedAt")
        .and_then(Value::as_str)
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .zip(items)
        .is_some_and(|(since, items)| {
            super::raised_for_user_since(items, since.with_timezone(&chrono::Utc))
        });
    if let Some(object) = attention.as_object_mut() {
        if raised {
            object.insert("handoverNeedsYou".to_string(), json!(true));
        } else {
            object.remove("handoverNeedsYou");
        }
    }
}

/// The same fields on one presentation session (a delta), from its raw row.
pub fn insert_coordinator_session_projection(
    presentation_session: &mut Value,
    db: &Connection,
    repository: &DomainRepository<'_>,
    raw_session: &Value,
) {
    let (project_id, session_id) = session_key(presentation_session);
    let is_coordinator = read_coordinator(db, &project_id, &session_id)
        .ok()
        .flatten()
        .is_some();
    let thread = read_thread(db, &project_id, &session_id).ok().flatten();
    if !is_coordinator && thread.is_none() {
        return;
    }
    let is_chief = crate::chief::read_record(db)
        .is_some_and(|record| record.key() == (project_id.clone(), session_id.clone()));
    let is_main = is_coordinator
        && super::main_coordinator::main_coordinator_of(db, repository, &project_id)
            .is_some_and(|main| main.1 == session_id);
    insert_fields(
        presentation_session,
        is_coordinator,
        is_chief,
        is_main,
        is_main
            .then(|| {
                let key = (project_id.clone(), session_id.clone());
                super::main_coordinator::picked_at(db, &key)
            })
            .flatten(),
        thread.as_ref().map(|thread| (thread, Some(raw_session))),
        &now_iso(),
    );
    if is_coordinator {
        let key = (project_id, session_id);
        super::last_line::insert_last_line(
            presentation_session,
            repository,
            &key,
            Some(raw_session),
        );
        super::remote_threads::insert_coordinator_remote_threads(presentation_session, db, &key);
        if super::v2_rollout::is_v1_silenced(db, &key) {
            silence_presentation_coordinator(presentation_session);
        } else {
            add_coordinator_open_questions(
                presentation_session,
                super::open_unsnoozed_ask_count(db, &key),
                Some(raw_session),
            );
            set_session_coordinator_turn_needs_you(presentation_session, db, &key);
        }
    }
}
