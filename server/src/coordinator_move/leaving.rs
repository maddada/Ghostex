//! The computer a coordinator leaves: it packs it, gives its key away, and closes it here.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::durable::{self, Step};
use super::ledger::{self, Lineage, Move, Place, State};
use super::parcel::{self, Parcel};
use super::{
    afterwards, crew, crew_leaving, internal, now_ms, refuse, workers, Key, Result, Shown,
};
use crate::coordinators;
use crate::domain::{DomainRepository, DomainStateError};
use crate::joined_chat::computer::{self, Still};
use crate::joined_chat::handed_over::{self, Before};
use crate::joined_chat::role::Role;
use crate::joined_chat::{open_asks, switch};
use crate::server::AppState;

/// How long a packed coordinator waits for a word of the app that carries it.
pub(super) const HOLD_MS: i64 = 5 * 60 * 1000;
/// How long the copy that lost waits for a send that is under way.
const DOOR_WAITS: Duration = Duration::from_secs(20);
/// How often this computer looks whether that time is up.
const LOOK_EVERY: Duration = Duration::from_secs(15);

/// The chats that stand still for a move. What the disk says decides; this only keeps their sends
/// waiting meanwhile.
fn held() -> std::sync::MutexGuard<'static, HashMap<String, Still>> {
    static HELD: OnceLock<Mutex<HashMap<String, Still>>> = OnceLock::new();
    HELD.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

/// Why this chat isn't one that can be moved as a coordinator.
pub(super) fn not_movable(db: &Connection, session: &Value, key: &Key) -> Result<()> {
    if coordinators::read_coordinator(db, &key.0, &key.1)?.is_none() {
        return Err(refuse("That chat is no coordinator any more."));
    }
    if let Some(reason) = Role::of(db, session).keeps_a_coordinator_here() {
        return Err(refuse(reason));
    }
    if coordinators::on_a_handoff(db, key) {
        return Err(refuse(
            "This coordinator is being handed over. Move it once that is done.",
        ));
    }
    // It runs as soon as nothing works, which a stopped coordinator looks like, and wouldn't go along.
    if coordinators::queued_v2_upgrades(db).contains(key) {
        return Err(refuse(
            "This coordinator waits for its upgrade to version 2. Cancel the upgrade, or move it once that is done.",
        ));
    }
    not_upgraded(db, key)?;
    if let Some(reason) = crew::waits_for_them(db, key)? {
        return Err(refuse(reason));
    }
    if crate::server::compaction_holds(key) {
        return Err(refuse(
            "This coordinator is compacting. Try again in a moment.",
        ));
    }
    computer::not_going_back(key)?;
    if crate::presentation::effective_lifecycle_state(session) == "stopped" {
        return Err(refuse("This coordinator is closed. Open it again first."));
    }
    match switch::keeps_its_agent(db, session) {
        Some(reason) => Err(refuse(reason)),
        None => crate::accounts::apart::leaving::refuse(db, session),
    }
}

/// Its successor of version 2 is here and leads its work.
fn not_upgraded(db: &Connection, key: &Key) -> Result<()> {
    match coordinators::is_converted_backup(db, key) {
        true => Err(refuse(
            "This coordinator was upgraded to version 2. Move the new one instead.",
        )),
        false => Ok(()),
    }
}

/// An earlier move of the chat whose app went silent still holds its sends, which a new one would
/// wait for.
pub(super) async fn end_earlier(state: &Arc<AppState>, key: &Key) -> Result<()> {
    let (worker, wanted) = (state.clone(), key.clone());
    let earlier =
        switch::blocking(move || ledger::open_move(&*switch::open(&worker)?, &wanted)).await?;
    if let Some(earlier) = earlier.filter(|earlier| earlier.is_over(now_ms())) {
        end(state, &earlier.id).await?;
    }
    Ok(())
}

/// Keeps the chat of that move standing still until the move is over.
pub(super) fn hold_still(state: &Arc<AppState>, move_id: &str, still: Still) {
    held().insert(move_id.to_string(), still);
    tokio::spawn(watch(state.clone(), move_id.to_string()));
}

/// Step 1. Stops the coordinator and answers everything it is made of.
pub(super) async fn pack(
    state: &Arc<AppState>,
    key: Key,
    names: (String, String),
    may_stop: bool,
) -> Result<Value> {
    end_earlier(state, &key).await?;
    let quiet = computer::quiet(&key).await?;
    computer::settled(&key, &quiet).await;
    let (worker, wanted) = (state.clone(), key.clone());
    let session = switch::blocking(move || {
        let db = switch::open(&worker)?;
        let (_, session) = parcel::row(&db, &worker.metadata.server_id, &wanted)?;
        not_movable(&db, &session, &wanted)?;
        match open_asks::refusal(&worker, &db, &wanted) {
            Some(refusal) => Err(refusal),
            None => Ok(session),
        }
    })
    .await?;
    let before = Before::of(&session).await;
    switch::stop_for_move(state, &session, may_stop).await?;
    // On the disk before the agent stops: from here on nothing starts it again.
    let (worker, wanted, to) = (state.clone(), key.clone(), names.1.clone());
    let found = switch::blocking(move || {
        durable::write(&*switch::open(&worker)?, |step| {
            let now = now_ms();
            let server_id = &worker.metadata.server_id;
            ledger::pack(step, server_id, &wanted, &to, now, now + HOLD_MS)
        })
    })
    .await?;
    let still = match computer::stand_still(state, &key, &session, quiet).await {
        Ok(still) => still,
        Err(error) => {
            end(state, &found.id).await?;
            return Err(error);
        }
    };
    hold_still(state, &found.id, still);
    match wrap(state, &found, names, before).await {
        Ok(parcel) => Ok(json!({ "moveId": found.id, "pack": parcel })),
        Err(error) => {
            end(state, &found.id).await?;
            Err(error)
        }
    }
}

async fn wrap(
    state: &Arc<AppState>,
    found: &Move,
    names: (String, String),
    before: Before,
) -> Result<Parcel> {
    let shown = shown_by_workers(state, &found.key).await?;
    let (worker, found) = (state.clone(), found.clone());
    switch::blocking(move || {
        let db = switch::open(&worker)?;
        computer::bring_back(&worker, &db, &found.key, before)?;
        wrap_with(&worker, &db, &found, names, &shown)
    })
    .await
}

/// What the open workers here of the coordinator `key` show.
pub(super) async fn shown_by_workers(
    state: &Arc<AppState>,
    key: &Key,
) -> Result<HashMap<Key, Shown>> {
    let mut shown: HashMap<Key, Shown> = HashMap::new();
    let (worker, wanted) = (state.clone(), key.clone());
    let open = switch::blocking(move || {
        let db = switch::open(&worker)?;
        coordinators::list_open_threads_for(&db, &wanted.0, &wanted.1)
    })
    .await?;
    for thread in open {
        let key = thread.key();
        let seen = crate::server::shown_elsewhere(state, &key).await;
        shown.insert(key, seen);
    }
    Ok(shown)
}

/// Reads all of the coordinator and keeps it on the disk. `shown` is what its workers here show.
pub(super) fn wrap_with(
    state: &AppState,
    db: &Connection,
    found: &Move,
    (from, to): (String, String),
    shown: &HashMap<Key, Shown>,
) -> Result<Parcel> {
    let names = (from.clone(), to.clone());
    let packed = parcel::pack(state, db, &found.key, names, &found.id, shown)?;
    let here = Place {
        server_id: state.metadata.server_id.clone(),
        project_id: found.key.0.clone(),
        session_id: found.key.1.clone(),
        computer: from,
    };
    let mut parcel = Parcel {
        move_id: found.id.clone(),
        key_hash: found.secret_hash.clone(),
        seal: packed.seal,
        counts: packed.counts,
        queued: packed.queued,
        typed: packed.typed,
        line: found.line.clone(),
        from: here.to_value(),
        to_name: to,
        ..Parcel::default()
    };
    parcel.fill(&packed.contents)?;
    // Kept until the other computer has the coordinator open: it may have to be sent again.
    parcel::save(&parcel::file(state, &found.id)?, &parcel)?;
    durable::write(db, |step| {
        ledger::seal(step, &found.id, &parcel.seal, &parcel.counts)
    })?;
    Ok(parcel)
}

/// What was packed, once more: the other computer never got it, or lost it.
pub(super) fn pack_again(state: &AppState, db: &Connection, move_id: &str) -> Result<Value> {
    let row = leaving(db, move_id)?;
    if !matches!(row.state, State::Packed | State::Released) {
        return Err(refuse("This move is over."));
    }
    Ok(json!({ "moveId": move_id, "pack": parcel_of(state, move_id)? }))
}

/// What was packed, from the disk.
fn parcel_of(state: &AppState, move_id: &str) -> Result<Parcel> {
    parcel::load(&parcel::file(state, move_id)?)?.ok_or_else(|| internal("what was packed is gone"))
}

/// At gxserver's start: chats whose key is out go on standing still, and what comes for them waits
/// until an app says what became of the move.
pub(crate) async fn hold_again(state: Arc<AppState>) {
    let worker = state.clone();
    let moves = switch::blocking(move || ledger::open_moves(&*switch::open(&worker)?)).await;
    for row in moves.unwrap_or_default() {
        if row.state != State::Released || held().contains_key(&row.id) {
            continue;
        }
        if hold(&row.id, &row.key).await.is_ok() {
            tokio::spawn(watch(state.clone(), row.id));
        }
    }
}

/// Holds the sends of a chat that is on its way already.
pub(super) async fn hold(move_id: &str, key: &Key) -> Result<()> {
    let still = Still::again(key).await?;
    held().insert(move_id.to_string(), still);
    Ok(())
}

/// The move as this computer's, which the coordinator leaves.
fn leaving(db: &Connection, move_id: &str) -> Result<Move> {
    let row = ledger::known(db, move_id)?;
    match row.side.as_str() {
        "old" => Ok(row),
        _ => Err(refuse(format!(
            "The {} doesn't leave this computer.",
            row.called()
        ))),
    }
}

/// The sends of that move's chat go on. The move is over on the disk.
pub(super) fn sends_go_on(move_id: &str) {
    let still = held().remove(move_id);
    if still.is_some() {
        drop(still);
        crate::session_chat_queue_runtime::kick_session_chat_queue();
    }
}

/// Ends the move by itself once its app was silent for too long, and lets go of its chat however
/// the move ended.
async fn watch(state: Arc<AppState>, move_id: String) {
    loop {
        tokio::time::sleep(LOOK_EVERY).await;
        let (worker, id) = (state.clone(), move_id.clone());
        let row = switch::blocking(move || ledger::known(&*switch::open(&worker)?, &id)).await;
        match row {
            Ok(row) if !matches!(row.state, State::Packed | State::Released) => {
                sends_go_on(&move_id);
                if row.state == State::Ended {
                    forget_file(&state, &move_id);
                }
                return;
            }
            Ok(row) if row.is_over(now_ms()) => {
                let _ = end(&state, &move_id).await;
                return;
            }
            // A failed read says nothing. A start of the chat asks the disk itself.
            _ => {}
        }
    }
}

/// The app is still at it.
pub(super) fn renew(db: &Connection, move_id: &str) -> Result<Value> {
    let now = now_ms();
    let holds = ledger::renew(db, move_id, now, now + HOLD_MS)?;
    Ok(json!({ "holds": holds }))
}

/// The coordinator goes on here, unless its key is out. Answers what became of the move.
pub(super) async fn end(state: &Arc<AppState>, move_id: &str) -> Result<Value> {
    let (worker, id) = (state.clone(), move_id.to_string());
    let (ended, row) = switch::blocking(move || {
        let db = switch::open(&worker)?;
        let ended = durable::write(&db, |step| ledger::end(step, &id))?;
        let row = leaving(&db, &id)?;
        if ended {
            forget_file(&worker, &id);
        }
        Ok((ended, row))
    })
    .await?;
    if ended {
        go_on(state, &row, false).await;
    }
    Ok(json!({ "ended": ended, "state": row.state.name() }))
}

/// Lets the chat go on here, running again when it ran or with `wake`.
async fn go_on(state: &Arc<AppState>, row: &Move, wake: bool) {
    let still = held().remove(&row.id);
    let ran = still.as_ref().is_some_and(Still::was_running);
    drop(still);
    computer::give_back(state, &row.key, ran || wake).await;
    tell_clients(state, row.key.clone()).await;
}

async fn tell_clients(state: &Arc<AppState>, key: Key) {
    let worker = state.clone();
    let _ = switch::blocking(move || {
        let db = switch::open(&worker)?;
        let repository = DomainRepository::new(&db, &worker.metadata.server_id);
        crate::server::schedule_presentation_session_delta(
            &worker,
            &db,
            &repository,
            &key.0,
            &key.1,
        )
    })
    .await;
}

fn forget_file(state: &AppState, move_id: &str) {
    if let Ok(path) = parcel::file(state, move_id) {
        let _ = std::fs::remove_file(path);
    }
}

/// Step 3. From here on the coordinator is the other computer's, which has all of it: answers the
/// key it opens with.
pub(super) async fn hand_over(
    state: &Arc<AppState>,
    move_id: String,
    to: Place,
    seal_there: String,
) -> Result<Value> {
    let worker = state.clone();
    let (secret, key) = switch::blocking(move || {
        let db = switch::open(&worker)?;
        let stopped = crate::zmx::proven_stopped;
        let secret = let_go(&worker, &db, &move_id, &to, &seal_there, stopped)?;
        Ok((secret, leaving(&db, &move_id)?.key))
    })
    .await?;
    // Its sends go on waiting until the row closes, so what comes now is queued and follows it.
    tell_clients(state, key).await;
    Ok(json!({ "key": secret }))
}

/// Gives the key away, in the same write that says the coordinator isn't here any more. `stopped`
/// looks whether the agent of that terminal session is gone.
pub(super) fn let_go(
    state: &AppState,
    db: &Connection,
    move_id: &str,
    to: &Place,
    seal_there: &str,
    stopped: impl FnOnce(&str) -> bool,
) -> Result<String> {
    let row = leaving(db, move_id)?;
    if let Some(secret) = ledger::key_again(&row, to) {
        return Ok(secret);
    }
    // Before the looks, which take a moment.
    ledger::may_release(&row, now_ms())?;
    let packed = parcel_of(state, move_id)?;
    let load: Option<crew_leaving::Load> = match row.is_worker() {
        true => Some(packed.open()?),
        false => None,
    };
    if let Some(load) = &load {
        crew_leaving::code_is_unchanged(load)?;
    }
    let (_, session) = parcel::row(db, &state.metadata.server_id, &row.key)?;
    if !stopped(&crate::zmx::provider_zmx_session_name(&session)?) {
        return Err(refuse("Its agent still runs. Try again in a moment."));
    }
    durable::write(db, |step| {
        let row = leaving(step, move_id)?;
        if let Some(secret) = ledger::key_again(&row, to) {
            return Ok(secret);
        }
        let now = now_ms();
        ledger::may_release(&row, now)?;
        let queued = Some(packed.queued.as_slice());
        let seal = match &load {
            Some(load) => {
                crew_leaving::remember_what_leaves(step, load)?;
                crew_leaving::seal(state, step, &row.key, queued, &load.places)?
            }
            None => {
                // By an upgrade that ran already while this was being packed.
                not_upgraded(step, &row.key)?;
                parcel::seal(state, step, &row.key, queued)?
            }
        };
        let secret = ledger::release(step, &row, to, seal_there, &seal, now)?;
        mark(step, state, &row.key, &row.id, Some(to))?;
        Ok(secret)
    })
}

/// Says on the chat's row where it is, or that it is here again.
fn mark(
    step: &Step<'_>,
    state: &AppState,
    key: &Key,
    move_id: &str,
    to: Option<&Place>,
) -> Result<()> {
    let server_id = state.metadata.server_id.as_str();
    let (_, session) = parcel::row(step, server_id, key)?;
    let mut runtime = crate::agents::object_field(&session, "runtimeSettings");
    match to {
        Some(to) => runtime.insert(
            computer::MOVED_TO_KEY.to_string(),
            computer::moved_to(move_id, &parcel::elsewhere(to)),
        ),
        None => runtime.remove(computer::MOVED_TO_KEY),
    };
    let mut update = Map::new();
    update.insert("projectId".into(), json!(key.0));
    update.insert("sessionId".into(), json!(key.1));
    update.insert("runtimeSettings".into(), Value::Object(runtime));
    DomainRepository::new(step, server_id).update_session(&update)?;
    Ok(())
}

/// A message that came for the coordinator after it was packed.
pub(super) struct Late {
    pub(super) id: String,
    pub(super) text: String,
    images: Vec<String>,
    /// The user paused it.
    paused: bool,
    /// What the user was writing when a tapped answer took its place in the chat box.
    comes_back: bool,
    /// Nobody knows whether its agent took it (joined_chat/handed_over.rs).
    unsure: bool,
    /// It isn't sent: it is what the box held before this, when it holds something else now.
    instead_of: Option<Option<String>>,
}

impl Late {
    /// What was typed into the box, not a message.
    pub(super) fn is_typed(&self) -> bool {
        self.instead_of.is_some()
    }

    /// Whole, with its pictures.
    pub(super) fn carried(self) -> Value {
        let mut text = self.text;
        let mut images = Vec::new();
        for path in &self.images {
            let name = Path::new(path).file_name().unwrap_or_default();
            let name = name.to_string_lossy();
            match std::fs::read(path) {
                Ok(bytes) => images.push(json!({ "name": name, "base64": BASE64.encode(bytes) })),
                Err(_) => text.push_str(&format!(
                    "\n\n(Its picture {name} could not be read and didn't come along.)"
                )),
            }
        }
        json!({
            "id": self.id, "text": text, "images": images, "unsure": self.unsure,
            // A computer that doesn't know `comesBack` or `unsure` still keeps it paused.
            "paused": self.paused || self.comes_back || self.unsure,
            "comesBack": self.comes_back,
            "typed": self.instead_of.is_some(), "insteadOf": self.instead_of.flatten(),
        })
    }
}

/// What came into its queue here after it was packed, such as an automation's report, and what was
/// typed into its box. The app takes it along before it closes the row.
fn late_messages(state: &AppState, db: &Connection, row: &Move) -> Result<Vec<Late>> {
    let packed = parcel_of(state, &row.id)?;
    waiting(db, &row.key, &packed.queued, packed.typed)
}

/// What waits in the queue and the box of the chat `key` but the messages `queued` and the words
/// `typed`.
pub(super) fn waiting(
    db: &Connection,
    key: &Key,
    queued: &[String],
    typed_before: Option<String>,
) -> Result<Vec<Late>> {
    let (project_id, session_id) = (&key.0, &key.1);
    let queue = crate::session_chat_queue::read_snapshot(db, project_id, session_id)?.queue;
    let late = (queue.into_iter()).filter(|prompt| !queued.contains(&prompt.id));
    let mut late: Vec<Late> = late
        .map(|prompt| Late {
            unsure: handed_over::is_marked(&prompt),
            id: prompt.id,
            text: prompt.text,
            images: prompt.image_paths,
            paused: prompt.paused,
            comes_back: prompt.comes_back,
            instead_of: None,
        })
        .collect();
    let typed =
        crate::session_chat_queue::read_session_chat_draft_content(db, project_id, session_id)?;
    if let Some(text) = typed.filter(|text| typed_before.as_ref() != Some(text)) {
        late.push(Late {
            id: format!("typed:{}", parcel::hash(text.as_bytes())),
            text,
            images: Vec::new(),
            paused: false,
            comes_back: false,
            unsure: false,
            instead_of: Some(typed_before),
        });
    }
    Ok(late)
}

/// The late messages, for the computer the coordinator is on now.
pub(super) fn mail(state: &AppState, db: &Connection, move_id: &str) -> Result<Value> {
    // Or what a copy that lost has to tell the one that goes on.
    if let Some(left) = afterwards::of(db, move_id)? {
        return Ok(json!({ "messages": afterwards::messages(state, db, move_id, &left)? }));
    }
    let row = leaving(db, move_id)?;
    let late = match row.state {
        State::Released => late_messages(state, db, &row)?,
        _ => Vec::new(),
    };
    let messages: Vec<Value> = late.into_iter().map(Late::carried).collect();
    Ok(json!({ "messages": messages }))
}

/// Refuses to go on while a message is here that isn't in `mail`, what the app took along.
fn all_carried(state: &AppState, db: &Connection, row: &Move, mail: &[String]) -> Result<()> {
    let late = late_messages(state, db, row)?;
    if late.iter().all(|late| mail.contains(&late.id)) {
        return Ok(());
    }
    Err(DomainStateError {
        code: MAIL_WAITS_CODE,
        message: format!("New messages for the {} came meanwhile.", row.called()),
    })
}

/// The code of a close that found messages the new computer doesn't have yet.
pub(super) const MAIL_WAITS_CODE: &str = "moveMailWaits";

/// The chats whose rows are being closed because they left: that close isn't refused
/// (limits.rs).
fn closing() -> std::sync::MutexGuard<'static, HashSet<Key>> {
    static CLOSING: OnceLock<Mutex<HashSet<Key>>> = OnceLock::new();
    CLOSING
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

pub(super) fn is_closing(key: &Key) -> bool {
    closing().contains(key)
}

struct Closing(Key);

impl Closing {
    fn begin(key: &Key) -> Self {
        closing().insert(key.clone());
        Self(key.clone())
    }
}

impl Drop for Closing {
    fn drop(&mut self) {
        closing().remove(&self.0);
    }
}

/// Step 5: the coordinator is open there, with everything that was packed and the messages `mail`.
/// Its workers here report to it there, and its row here closes. Each part twice is the same as
/// once, and the move counts as closed only after all of them.
pub(super) async fn close(
    state: &Arc<AppState>,
    move_id: String,
    there: Place,
    counts: Value,
    mail: Vec<String>,
) -> Result<Value> {
    let (worker, id) = (state.clone(), move_id.clone());
    let row = switch::blocking(move || {
        leave(
            &worker,
            &*switch::open(&worker)?,
            &id,
            &there,
            &counts,
            &mail,
        )
    })
    .await?;
    let Some(row) = row else {
        return Ok(json!({ "closed": true }));
    };
    close_row(state, &row.key).await?;
    let worker = state.clone();
    switch::blocking(move || closed(&worker, &*switch::open(&worker)?, &row)).await?;
    drop(held().remove(&move_id));
    crate::session_chat_queue_runtime::kick_session_chat_queue();
    Ok(json!({ "closed": true }))
}

/// Closes the row of a coordinator that is on the other computer now. The same twice as once.
pub(super) async fn close_row(state: &Arc<AppState>, key: &Key) -> Result<()> {
    let _closing = Closing::begin(key);
    switch::lifecycle(state, "/api/killSession", &key.0, &key.1)
        .await
        .map_err(|error| refuse(format!("Its old row could not be closed: {error}")))?;
    Ok(())
}

/// Everything of a close but its row, which is still to be closed; `None` when all was done
/// before. In one transaction, so nothing can come into the queue between the look and its end;
/// and before the row closes, because closing a coordinator closes the workers it still has.
pub(super) fn leave(
    state: &AppState,
    db: &Connection,
    move_id: &str,
    there: &Place,
    counts: &Value,
    mail: &[String],
) -> Result<Option<Move>> {
    let row = leaving(db, move_id)?;
    if row.state == State::Closed {
        return Ok(None);
    }
    let ids =
        |place: &Place| [&place.server_id, &place.project_id, &place.session_id].map(String::clone);
    if row.state != State::Released || ids(there) != ids(&row.other) {
        return Err(refuse(format!(
            "The {} isn't open there for this move.",
            row.called()
        )));
    }
    if row.counts != *counts {
        return Err(internal("something of it didn't arrive"));
    }
    durable::write(db, |step| {
        all_carried(state, step, &row, mail)?;
        gone(state, step, &row.key, &row.id, &row.other)
    })?;
    Ok(Some(row))
}

/// The coordinator of the chat `key` goes on at `other`, which has all of it: what its row here
/// still holds or shows ends, and what is addressed to it goes there. In the same write that finds
/// nothing more to bring: what comes later waits in its queue again and is brought too. A message
/// that is still in the queue when the row closes counts as not sent, and an agent that sent it is
/// told so and sends it again.
pub(super) fn gone(
    state: &AppState,
    step: &Step<'_>,
    key: &Key,
    move_id: &str,
    other: &Place,
) -> Result<()> {
    let server_id = state.metadata.server_id.as_str();
    computer::leave_row(state, step, key, move_id, &parcel::elsewhere(other))?;
    // What was typed here is there now.
    let typed = crate::session_chat_queue::read_session_chat_draft_content(step, &key.0, &key.1)?;
    if typed.is_some() {
        crate::session_chat_queue::put_moved_draft(step, &key.0, &key.1, "")?;
    }
    coordinators::main_import_confirm::forget_pending(step, key)?;
    workers::let_go(step, server_id, key, other)?;
    coordinators::repoint_roles_for_handoff(
        step,
        server_id,
        key,
        &other.server_id,
        &(other.project_id.clone(), other.session_id.clone()),
        Some(move_id),
        None,
    )?;
    Ok(())
}

/// The row is closed, so the move is. Not while a message is here that came since.
pub(super) fn closed(state: &AppState, db: &Connection, row: &Move) -> Result<()> {
    durable::write(db, |step| {
        all_carried(state, step, row, &[])?;
        ledger::close(step, &row.id)
    })?;
    forget_file(state, &row.id);
    Ok(())
}

/// The key is out, but the coordinator goes on here: the other computer said it will never open
/// it, or (`forced`) the user said that computer won't come back.
pub(super) async fn take_back(
    state: &Arc<AppState>,
    move_id: String,
    forced: bool,
) -> Result<Value> {
    let (worker, id) = (state.clone(), move_id);
    let row = switch::blocking(move || {
        let db = switch::open(&worker)?;
        let row = leaving(&db, &id)?;
        let here = durable::write(&db, |step| {
            let here = match forced {
                true => ledger::force(step, &id)?,
                false => ledger::take_back(step, &id)?,
            };
            if here {
                mark(step, &worker, &row.key, &row.id, None)?;
            }
            Ok(here)
        })?;
        if here && !forced {
            forget_file(&worker, &id);
        }
        Ok(here.then_some(row))
    })
    .await?;
    let Some(row) = row else {
        return Err(refuse("Nothing waits for that computer in this move."));
    };
    go_on(state, &row, true).await;
    Ok(json!({ "here": true }))
}

/// The part of [`overrule`] that is on the disk. `shown` is what its workers here show. Answers the
/// move this copy was on.
pub(super) fn put_to_sleep(
    state: &AppState,
    db: &Connection,
    key: &Key,
    winner: &Lineage,
    place: &Place,
    shown: &HashMap<Key, Shown>,
) -> Result<Option<String>> {
    let server_id = state.metadata.server_id.as_str();
    parcel::row(db, server_id, key)?;
    durable::write(db, |step| {
        let going = ledger::open_move(step, key)?.map(|row| row.id);
        afterwards::keep(step, server_id, key, place, shown)?;
        ledger::overrule(step, key, winner, place)?;
        mark(step, state, key, &winner.id, Some(place))?;
        // Its open pages and reminders are the other one's, so a page can come back with it.
        open_asks::let_go(state, step, key, &parcel::elsewhere(place));
        Ok(going)
    })
}

/// Another copy of this coordinator goes on instead, the later one or the one the user picked:
/// this one sleeps, and its workers here report there.
pub(super) async fn overrule(
    state: &Arc<AppState>,
    key: Key,
    winner: Lineage,
    place: Place,
) -> Result<Value> {
    let door = close_door(state, &key).await?;
    let shown = shown_by_workers(state, &key).await?;
    let (worker, wanted) = (state.clone(), key.clone());
    let going = switch::blocking(move || {
        let db = switch::open(&worker)?;
        put_to_sleep(&worker, &db, &wanted, &winner, &place, &shown)
    })
    .await?;
    if let Some(going) = going {
        sends_go_on(&going);
    }
    // From here on it can't start again, so this may be late.
    let _ = switch::lifecycle(state, "/api/sleepSession", &key.0, &key.1).await;
    drop(door);
    tell_clients(state, key).await;
    Ok(json!({ "overruled": true }))
}

/// Before a copy is stopped: what comes from here on waits in its queue, and its agent had a moment
/// for the last message. None when its own move holds its sends already, and when a send takes too
/// long: two that both go on are worse.
async fn close_door(state: &Arc<AppState>, key: &Key) -> Result<Option<computer::Quiet>> {
    let (worker, wanted) = (state.clone(), key.clone());
    let going =
        switch::blocking(move || ledger::open_move(&*switch::open(&worker)?, &wanted)).await?;
    if going.is_some_and(|going| held().contains_key(&going.id)) {
        return Ok(None);
    }
    let closed = tokio::time::timeout(DOOR_WAITS, async {
        let quiet = computer::quiet(key).await.ok()?;
        computer::settled(key, &quiet).await;
        Some(quiet)
    });
    Ok(closed.await.ok().flatten())
}
