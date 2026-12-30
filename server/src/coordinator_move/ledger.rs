//! How far each move is, on both computers (`coordinator_moves`, migration 0121).
//!
//! CDXC:Coordinators 2026-12-29 WHY:
//! A coordinator may never run on two computers, whatever breaks. So one key decides, made for one
//! move by the computer it leaves. The other computer can open the coordinator only with that key,
//! and the old one gives it away only in the same write that says it no longer has the coordinator.
//! Every step is one UPDATE that names the state it comes from: a step that comes late, twice or
//! from a second app changes no row, and is answered with what the row says now.
//!
//! On the computer it leaves:
//! - `packed`: stopped and copied, the key still here. Ends by itself ([`end`]) and goes on here.
//! - `released`: the key is out. It never goes on here by itself again.
//! - `closed`: it is open on the other computer and gone from here.
//! - `ended`: never left. `takenBack`: the other computer refused it. `forced`: the user started it
//!   here though the other computer may have it.
//!
//! On the one it goes to: `received`, then `opened`, `refused`, or `forced`: the user started it
//! there without the key.
//!
//! A chat that goes on after `ended`, `takenBack` or `forced` is a copy with a name of its own, in
//! a row of its own (side `copy`, `opened`). Otherwise a computer that was only away for a while,
//! and worked on, would count as the older copy of the one the user started meanwhile, and be put
//! to sleep without a question ([`Lineage::follows`]).
//!
//! `overruled`: this computer's copy lost against another one, and hands over what it was told and
//! did (afterwards.rs).

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde_json::{json, Value};

use super::durable::Step;
use super::{internal, refuse, Key, Result};
use crate::coordinators::{is_unique_constraint_error, now_iso};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    Packed,
    Released,
    Closed,
    Ended,
    TakenBack,
    Forced,
    Received,
    Opened,
    Refused,
    Overruled,
}

impl State {
    const ALL: [Self; 10] = [
        Self::Packed,
        Self::Released,
        Self::Closed,
        Self::Ended,
        Self::TakenBack,
        Self::Forced,
        Self::Received,
        Self::Opened,
        Self::Refused,
        Self::Overruled,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Packed => "packed",
            Self::Released => "released",
            Self::Closed => "closed",
            Self::Ended => "ended",
            Self::TakenBack => "takenBack",
            Self::Forced => "forced",
            Self::Received => "received",
            Self::Opened => "opened",
            Self::Refused => "refused",
            Self::Overruled => "overruled",
        }
    }

    fn of(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|state| state.name() == name)
    }
}

/// The chat on the other computer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) server_id: String,
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    pub(crate) computer: String,
}

impl Place {
    pub(crate) fn to_value(&self) -> Value {
        json!({
            "serverId": self.server_id,
            "projectId": self.project_id,
            "sessionId": self.session_id,
            "computer": self.computer,
        })
    }

    pub(crate) fn of(value: &Value) -> Self {
        let text = |key: &str| {
            let text = value.get(key).and_then(Value::as_str).unwrap_or_default();
            text.trim().to_string()
        };
        Self {
            server_id: text("serverId"),
            project_id: text("projectId"),
            session_id: text("sessionId"),
            computer: text("computer"),
        }
    }

    /// `movedTo` guards nothing when one of the three is missing (joined_chat/moved_away.rs).
    fn is_whole(&self) -> bool {
        ![&self.server_id, &self.project_id, &self.session_id]
            .iter()
            .any(|id| id.is_empty())
    }
}

/// One row of `coordinator_moves`.
#[derive(Clone, Debug)]
pub(crate) struct Move {
    pub(crate) id: String,
    pub(crate) side: String,
    pub(crate) state: State,
    pub(crate) key: Key,
    pub(crate) other: Place,
    /// The key itself, while this computer has it to give or to open with.
    pub(crate) secret: Option<String>,
    pub(crate) secret_hash: String,
    pub(crate) seal: String,
    pub(crate) counts: Value,
    /// Every copy this one comes from, oldest first.
    pub(crate) line: Vec<String>,
    held_by: String,
    hold_until_ms: i64,
    pub(crate) updated_at: String,
}

impl Move {
    /// Packed, but nothing holds it any more: another run of gxserver did, or its time is up. Its
    /// key can never leave again ([`may_release`]), so the coordinator goes on here.
    pub(super) fn is_over(&self, now_ms: i64) -> bool {
        self.state == State::Packed && (self.held_by != this_run() || self.hold_until_ms <= now_ms)
    }

    fn and_itself(&self) -> Vec<String> {
        let mut line = self.line.clone();
        line.push(self.id.clone());
        line
    }

    /// It is a coordinator's worker that moves (crew.rs), not the coordinator.
    pub(super) fn is_worker(&self) -> bool {
        self.counts[WORKER] == json!(true)
    }

    /// What moves, for the user.
    pub(super) fn called(&self) -> &'static str {
        match self.is_worker() {
            true => "worker",
            false => "coordinator",
        }
    }
}

/// The mark in `countsJson` of a worker's move, there from its first write.
pub(super) const WORKER: &str = "worker";

/// Says that the move `move_id`, just begun, is a worker's, and what it was stopped in.
pub(super) fn is_a_workers(db: &Step<'_>, move_id: &str, counts: &Value) -> Result<()> {
    db.execute(
        "UPDATE coordinator_moves SET countsJson = ?2 WHERE moveId = ?1 AND state = 'packed'",
        params![move_id, counts.to_string()],
    )
    .map_err(internal)?;
    Ok(())
}

const COLUMNS: &str = "moveId, side, state, projectId, sessionId, otherJson, keyText, keyHash, \
                       seal, countsJson, lineJson, heldBy, holdUntilMs, updatedAt";

fn read(row: &Row<'_>) -> rusqlite::Result<Move> {
    let value = |at: usize| -> rusqlite::Result<Value> {
        Ok(serde_json::from_str(&row.get::<_, String>(at)?).unwrap_or(Value::Null))
    };
    let state: String = row.get(2)?;
    Ok(Move {
        id: row.get(0)?,
        side: row.get(1)?,
        // A state this version doesn't know belongs to a newer one: hold still.
        state: State::of(&state).unwrap_or(State::Released),
        key: (row.get(3)?, row.get(4)?),
        other: Place::of(&value(5)?),
        secret: row.get(6)?,
        secret_hash: row.get(7)?,
        seal: row.get(8)?,
        counts: value(9)?,
        line: serde_json::from_value(value(10)?).unwrap_or_default(),
        held_by: row.get(11)?,
        hold_until_ms: row.get(12)?,
        updated_at: row.get(13)?,
    })
}

pub(crate) fn find(db: &Connection, move_id: &str) -> Result<Option<Move>> {
    db.query_row(
        &format!("SELECT {COLUMNS} FROM coordinator_moves WHERE moveId = ?1"),
        [move_id],
        read,
    )
    .optional()
    .map_err(internal)
}

/// The code for a move this computer has no row of. It is neither a yes nor a no: the pack can
/// still be on its way, or it is sent again.
pub(crate) const NOT_KNOWN_CODE: &str = "moveNotKnown";

pub(super) fn known(db: &Connection, move_id: &str) -> Result<Move> {
    find(db, move_id)?.ok_or_else(|| crate::domain::DomainStateError {
        code: NOT_KNOWN_CODE,
        message: "This computer doesn't know that move.".to_string(),
    })
}

/// The chat's open move, if it is on its way.
pub(crate) fn open_move(db: &Connection, key: &Key) -> Result<Option<Move>> {
    db.query_row(
        &format!(
            "SELECT {COLUMNS} FROM coordinator_moves WHERE projectId = ?1 AND sessionId = ?2 \
             AND state NOT IN ('closed', 'ended', 'takenBack', 'forced', 'opened', 'refused', 'overruled')"
        ),
        params![key.0, key.1],
        read,
    )
    .optional()
    .map_err(internal)
}

/// The move after which the coordinator isn't in the chat `key`: it left, it hasn't come yet, or it
/// lost against another copy.
pub(super) fn not_here(db: &Connection, key: &Key) -> Result<Option<Move>> {
    db.query_row(
        &format!(
            "SELECT {COLUMNS} FROM coordinator_moves WHERE projectId = ?1 AND sessionId = ?2 \
             AND state IN ('released', 'closed', 'received', 'refused', 'overruled') \
             ORDER BY rowid DESC LIMIT 1"
        ),
        params![key.0, key.1],
        read,
    )
    .optional()
    .map_err(internal)
}

/// Every open move, and whether one is of a chat in `project_id`.
pub(crate) fn open_moves(db: &Connection) -> Result<Vec<Move>> {
    let mut statement = db
        .prepare_cached(&format!(
            "SELECT {COLUMNS} FROM coordinator_moves WHERE state NOT IN \
             ('closed', 'ended', 'takenBack', 'forced', 'opened', 'refused', 'overruled') \
             ORDER BY createdAt"
        ))
        .map_err(internal)?;
    let rows = statement.query_map([], read).map_err(internal)?;
    rows.collect::<rusqlite::Result<_>>().map_err(internal)
}

/// The moves that ended with the coordinator open here, newest first: the old computer may still
/// have to close its row.
pub(super) fn arrived(db: &Connection) -> Result<Vec<Move>> {
    let mut statement = db
        .prepare_cached(&format!(
            "SELECT {COLUMNS} FROM coordinator_moves AS moves WHERE side = 'new' \
             AND state IN ('opened', 'forced') AND EXISTS (SELECT 1 FROM coordinators AS led \
             WHERE led.projectId = moves.projectId AND led.sessionId = moves.sessionId) \
             ORDER BY moves.rowid DESC LIMIT 100"
        ))
        .map_err(internal)?;
    let rows = statement.query_map([], read).map_err(internal)?;
    rows.collect::<rusqlite::Result<_>>().map_err(internal)
}

/// The chats of this computer whose coordinator is a copy a move made or left. Not one the user
/// deleted or that leads nothing any more: the other copy would be put to sleep for one that is
/// gone, and nothing could start it again.
pub(super) fn copies(db: &Connection) -> Result<Vec<Key>> {
    let mut statement = db
        .prepare_cached(
            "SELECT DISTINCT moves.projectId, moves.sessionId FROM coordinator_moves AS moves \
             JOIN sessions USING (projectId, sessionId) \
             JOIN coordinators USING (projectId, sessionId)",
        )
        .map_err(internal)?;
    let rows = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(internal)?;
    rows.collect::<rusqlite::Result<_>>().map_err(internal)
}

/// This run of gxserver. A hold is only as good as the locks in memory behind it, so a move packed
/// by an earlier run is over.
fn this_run() -> &'static str {
    static RUN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    RUN.get_or_init(|| uuid::Uuid::new_v4().simple().to_string())
}

fn hash(secret: &str) -> String {
    use sha2::Digest as _;
    hex::encode(sha2::Sha256::digest(secret.as_bytes()))
}

fn new_secret() -> String {
    use rand::Rng as _;
    let mut random = [0u8; 32];
    rand::rng().fill_bytes(&mut random);
    hex::encode(random)
}

/// A copy of a coordinator: which one it is, and every one it comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Lineage {
    pub(crate) id: String,
    pub(crate) line: Vec<String>,
}

impl Lineage {
    /// The copy in the chat `key`. One that never moved is named after its chat.
    pub(super) fn here(db: &Connection, server_id: &str, key: &Key) -> Result<Self> {
        let arrived = db
            .query_row(
                "SELECT moveId, lineJson FROM coordinator_moves \
                 WHERE projectId = ?1 AND sessionId = ?2 AND state = 'opened' \
                 ORDER BY rowid DESC LIMIT 1",
                params![key.0, key.1],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(internal)?;
        Ok(match arrived {
            Some((id, line)) => Self {
                id,
                line: serde_json::from_str(&line).map_err(internal)?,
            },
            None => Self {
                id: format!("{server_id}:{}:{}", key.0, key.1),
                line: Vec::new(),
            },
        })
    }

    /// The chat `key` is still its coordinator's: it didn't leave and wasn't overruled.
    pub(super) fn is_live(db: &Connection, key: &Key) -> Result<bool> {
        Ok(not_here(db, key)?.is_none())
    }

    /// The line of what comes from this copy.
    pub(super) fn and_itself(&self) -> Vec<String> {
        let mut line = self.line.clone();
        line.push(self.id.clone());
        line
    }

    /// This copy was made from `other`, so it is the later one. When neither of two follows from
    /// the other, only the user can say which one goes on. The app asks this of both computers'
    /// answers (apps/desktop gx_store/coordinator_carry.rs).
    #[cfg(test)]
    pub(crate) fn follows(&self, other: &Self) -> bool {
        self.line.contains(&other.id)
    }
}

fn one_changed(changed: usize) -> bool {
    changed == 1
}

/// The chat of `row` goes on as a copy with a name of its own.
fn goes_on(db: &Step<'_>, row: &Move, line: &[String]) -> Result<()> {
    db.execute(
        "INSERT INTO coordinator_moves (moveId, side, state, projectId, sessionId, otherJson, \
         lineJson, createdAt, updatedAt) VALUES (?1, 'copy', 'opened', ?2, ?3, ?4, ?5, ?6, ?6)",
        params![
            uuid::Uuid::new_v4().simple().to_string(),
            row.key.0,
            row.key.1,
            row.other.to_value().to_string(),
            json!(line).to_string(),
            now_iso(),
        ],
    )
    .map_err(internal)?;
    Ok(())
}

/// Moves `move_id` from one state to a last one on `side`, without its key. True when it did.
fn finish(db: &Step<'_>, move_id: &str, side: &str, from: State, to: State) -> Result<bool> {
    db.execute(
        "UPDATE coordinator_moves SET state = ?4, keyText = NULL, updatedAt = ?5 \
         WHERE moveId = ?1 AND side = ?2 AND state = ?3",
        params![move_id, side, from.name(), to.name(), now_iso()],
    )
    .map(one_changed)
    .map_err(internal)
}

/// Step 1: the coordinator is about to be copied, and stops here until `hold_until_ms`.
pub(super) fn pack(
    db: &Step<'_>,
    server_id: &str,
    key: &Key,
    computer: &str,
    now_ms: i64,
    hold_until_ms: i64,
) -> Result<Move> {
    if let Some(earlier) = open_move(db, key)?.filter(|row| row.is_over(now_ms)) {
        end(db, &earlier.id)?;
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    let line = Lineage::here(db, server_id, key)?.and_itself();
    let secret = new_secret();
    let other = Place {
        computer: computer.to_string(),
        ..Place::default()
    };
    let now = now_iso();
    let written = db.execute(
        "INSERT INTO coordinator_moves (moveId, side, state, projectId, sessionId, otherJson, \
         keyText, keyHash, lineJson, heldBy, holdUntilMs, createdAt, updatedAt) \
         VALUES (?1, 'old', 'packed', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)",
        params![
            id,
            key.0,
            key.1,
            other.to_value().to_string(),
            secret,
            hash(&secret),
            json!(line).to_string(),
            this_run(),
            hold_until_ms,
            now,
        ],
    );
    match written {
        Ok(_) => known(db, &id),
        Err(error) if is_unique_constraint_error(&error) => Err(under_way()),
        Err(error) => Err(internal(error)),
    }
}

/// What was read for the move, once it was read. The key is given away only for exactly this, so
/// it is written once: the other computer may have it already.
pub(super) fn seal(db: &Step<'_>, move_id: &str, seal: &str, counts: &Value) -> Result<()> {
    let changed = db
        .execute(
            "UPDATE coordinator_moves SET seal = ?2, countsJson = ?3, updatedAt = ?4 \
             WHERE moveId = ?1 AND state = 'packed' AND heldBy = ?5 AND seal = ''",
            params![move_id, seal, counts.to_string(), now_iso(), this_run()],
        )
        .map_err(internal)?;
    match one_changed(changed) {
        true => Ok(()),
        false => Err(refuse("The move ended meanwhile.")),
    }
}

/// The app is still at it, so the coordinator keeps waiting.
pub(super) fn renew(
    db: &Connection,
    move_id: &str,
    now_ms: i64,
    hold_until_ms: i64,
) -> Result<bool> {
    db.execute(
        "UPDATE coordinator_moves SET holdUntilMs = ?2 \
         WHERE moveId = ?1 AND state = 'packed' AND heldBy = ?3 AND holdUntilMs > ?4",
        params![move_id, hold_until_ms, this_run(), now_ms],
    )
    .map(one_changed)
    .map_err(internal)
}

/// The coordinator goes on here: the move was cancelled, took too long or gxserver restarted. False
/// when the key is out already, and then it may not. Its agent starts only after this.
pub(super) fn end(db: &Step<'_>, move_id: &str) -> Result<bool> {
    let ended = finish(db, move_id, "old", State::Packed, State::Ended)?;
    let row = known(db, move_id)?;
    if ended {
        goes_on(db, &row, &row.line)?;
        super::crew::note_it_stays(db, &row)?;
    }
    Ok(row.state == State::Ended)
}

/// Ends what an earlier run of gxserver packed: nothing holds those chats any more.
pub(super) fn end_of_earlier_runs(db: &Step<'_>) -> Result<usize> {
    let mut ended = 0;
    for row in open_moves(db)? {
        if row.state == State::Packed && row.held_by != this_run() && end(db, &row.id)? {
            ended += 1;
        }
    }
    Ok(ended)
}

/// Whether the key may leave: asked before the coordinator is read again, in the same transaction
/// as [`release`].
pub(super) fn may_release(row: &Move, now_ms: i64) -> Result<()> {
    if row.state != State::Packed || row.is_over(now_ms) {
        return Err(refuse(format!(
            "This move is over. The {} goes on where it was.",
            row.called()
        )));
    }
    Ok(())
}

/// Step 3: from here on the coordinator is `to`'s. Answers the key. The caller writes `movedTo` on
/// the chat in the same transaction, and that transaction waits for the disk (durable.rs).
pub(super) fn release(
    db: &Step<'_>,
    row: &Move,
    to: &Place,
    seal_there: &str,
    seal_now: &str,
    now_ms: i64,
) -> Result<String> {
    may_release(row, now_ms)?;
    if !to.is_whole() {
        return Err(internal("the other computer didn't name its chat"));
    }
    if row.seal.is_empty() || row.seal != seal_there || row.seal != seal_now {
        return Err(changed_meanwhile());
    }
    let secret = row
        .secret
        .clone()
        .ok_or_else(|| internal("the move has no key"))?;
    let changed = db
        .execute(
            "UPDATE coordinator_moves SET state = 'released', otherJson = ?2, updatedAt = ?3 \
             WHERE moveId = ?1 AND state = 'packed' AND heldBy = ?4 AND holdUntilMs > ?5",
            params![
                row.id,
                to.to_value().to_string(),
                now_iso(),
                this_run(),
                now_ms
            ],
        )
        .map_err(internal)?;
    match one_changed(changed) {
        true => Ok(secret),
        false => Err(internal("the move ended meanwhile")),
    }
}

/// The key once more, for an app that didn't hear the answer. Only for the chat it was given to.
pub(super) fn key_again(row: &Move, to: &Place) -> Option<String> {
    let same = row.other.server_id == to.server_id
        && row.other.project_id == to.project_id
        && row.other.session_id == to.session_id;
    (row.state == State::Released && same)
        .then(|| row.secret.clone())
        .flatten()
}

/// The code of a second move of a chat that is on its way: neither a yes nor a no.
pub(crate) const UNDER_WAY_CODE: &str = "moveUnderWay";

pub(super) fn under_way() -> crate::domain::DomainStateError {
    crate::domain::DomainStateError {
        code: UNDER_WAY_CODE,
        message: "This chat is already on its way.".to_string(),
    }
}

/// The code of a hand-over that found something new in the coordinator: it is packed again.
pub(crate) const CHANGED_CODE: &str = "coordinatorChanged";

pub(super) fn changed_meanwhile() -> crate::domain::DomainStateError {
    crate::domain::DomainStateError {
        code: CHANGED_CODE,
        message: "Something changed in it while it was on its way.".to_string(),
    }
}

/// Step 5: it is open there. The key has done its work.
pub(super) fn close(db: &Step<'_>, move_id: &str) -> Result<bool> {
    finish(db, move_id, "old", State::Released, State::Closed)
}

/// The other computer refused it for good, so it goes on here. Never without that answer: no
/// answer, or [`NOT_KNOWN_CODE`], is not a no. The caller removes `movedTo` in the same transaction.
pub(super) fn take_back(db: &Step<'_>, move_id: &str) -> Result<bool> {
    let taken = finish(db, move_id, "old", State::Released, State::TakenBack)?;
    if taken {
        let row = known(db, move_id)?;
        goes_on(db, &row, &row.line)?;
        super::crew::note_it_stays(db, &row)?;
    }
    Ok(taken)
}

/// The user starts the coordinator here though its key is out, because the other computer won't
/// come back. This start follows from that move, so it wins over the copy there. The caller removes
/// `movedTo` in the same transaction.
pub(super) fn force(db: &Step<'_>, move_id: &str) -> Result<bool> {
    let forced = finish(db, move_id, "old", State::Released, State::Forced)?;
    if forced {
        let row = known(db, move_id)?;
        goes_on(db, &row, &row.and_itself())?;
        super::crew::note_it_stays(db, &row)?;
    }
    Ok(forced)
}

/// A move as it comes in on the new computer.
pub(super) struct Incoming<'a> {
    pub(super) id: &'a str,
    pub(super) secret_hash: &'a str,
    pub(super) seal: &'a str,
    pub(super) counts: &'a Value,
    pub(super) line: &'a [String],
    pub(super) from: &'a Place,
}

/// Step 2: claims the move for one chat before anything of it is made. The same move again is
/// answered with the chat it has, whatever has become of it: only while that says
/// [`State::Received`] may anything be written into the chat's folder. This row has to be on the disk before
/// the old computer hears of it (durable.rs): once that one lets go, it is what is left.
pub(super) fn receive(
    db: &Step<'_>,
    incoming: &Incoming<'_>,
    new_chat: impl FnOnce(&Connection) -> Result<Key>,
) -> Result<Move> {
    if let Some(known) = find(db, incoming.id)? {
        // Refused before it came: that stands.
        if known.side == "new" && known.state == State::Refused {
            return Ok(known);
        }
        if known.side != "new"
            || known.secret_hash != incoming.secret_hash
            || known.seal != incoming.seal
        {
            return Err(refuse("Another move has this one's id. Start it again."));
        }
        return Ok(known);
    }
    if incoming.secret_hash.len() != 64 || incoming.seal.is_empty() {
        return Err(internal("the move came without its key's mark"));
    }
    let key = new_chat(db)?;
    // One that comes home gets a new chat too: the one it left stays shut ([`not_here`]).
    let taken: bool = db
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM coordinator_moves WHERE projectId = ?1 AND sessionId = ?2) \
             OR EXISTS (SELECT 1 FROM sessions WHERE projectId = ?1 AND sessionId = ?2)",
            params![key.0, key.1],
            |row| row.get(0),
        )
        .map_err(internal)?;
    if taken {
        return Err(internal("the new chat's id was given out before"));
    }
    let now = now_iso();
    db.execute(
        "INSERT INTO coordinator_moves (moveId, side, state, projectId, sessionId, otherJson, \
         keyHash, seal, countsJson, lineJson, createdAt, updatedAt) \
         VALUES (?1, 'new', 'received', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
        params![
            incoming.id,
            key.0,
            key.1,
            incoming.from.to_value().to_string(),
            incoming.secret_hash,
            incoming.seal,
            incoming.counts.to_string(),
            json!(incoming.line).to_string(),
            now,
        ],
    )
    .map_err(internal)?;
    known(db, incoming.id)
}

/// How the new computer may open a move.
pub(super) enum With<'a> {
    /// The key, which only a computer that let go gives away.
    Secret(&'a str),
    /// The user says the old computer won't come back.
    TheUsersWord,
}

/// Step 4, in the transaction that makes the chat. True when it is this call that opens it, false
/// when it was open already.
pub(super) fn open(db: &Step<'_>, row: &Move, with: &With<'_>, counts: &Value) -> Result<bool> {
    match row.state {
        State::Opened | State::Forced => return Ok(false),
        State::Received => {}
        _ => {
            return Err(refuse(
                "This move is over. The coordinator isn't on this computer.",
            ))
        }
    }
    let to = match with {
        With::Secret(secret) if hash(secret) != row.secret_hash => {
            return Err(refuse("That isn't this move's key."));
        }
        With::Secret(_) => State::Opened,
        With::TheUsersWord => State::Forced,
    };
    if !finish(db, &row.id, "new", State::Received, to)? {
        return Err(internal("the move changed meanwhile"));
    }
    db.execute(
        "UPDATE coordinator_moves SET countsJson = ?2 WHERE moveId = ?1",
        params![row.id, counts.to_string()],
    )
    .map_err(internal)?;
    if to == State::Forced {
        goes_on(db, row, &row.and_itself())?;
    }
    Ok(true)
}

/// This computer will never open it. False when it did already. A move it never heard of is
/// refused too, so that one still on its way here finds that when it comes.
pub(super) fn refuse_for_good(db: &Step<'_>, move_id: &str) -> Result<bool> {
    let now = now_iso();
    db.execute(
        "INSERT INTO coordinator_moves (moveId, side, state, projectId, sessionId, createdAt, \
         updatedAt) VALUES (?1, 'new', 'refused', '', '', ?2, ?2) \
         ON CONFLICT(moveId) DO UPDATE SET state = 'refused', updatedAt = ?2 \
         WHERE side = 'new' AND state = 'received'",
        params![move_id, now],
    )
    .map_err(internal)?;
    let row = known(db, move_id)?;
    Ok(row.side == "new" && row.state == State::Refused)
}

/// The copy in the chat `key` lost against `winner`, which is at `place`: it stays here, asleep.
pub(super) fn overrule(db: &Step<'_>, key: &Key, winner: &Lineage, place: &Place) -> Result<()> {
    if !place.is_whole() {
        return Err(internal("the other computer didn't name its chat"));
    }
    let now = now_iso();
    db.execute(
        "UPDATE coordinator_moves SET state = 'overruled', keyText = NULL, updatedAt = ?3 \
         WHERE projectId = ?1 AND sessionId = ?2 AND state IN ('opened', 'packed', 'released')",
        params![key.0, key.1, now],
    )
    .map_err(internal)?;
    db.execute(
        "INSERT INTO coordinator_moves (moveId, side, state, projectId, sessionId, otherJson, \
         lineJson, createdAt, updatedAt) VALUES (?1, 'old', 'overruled', ?2, ?3, ?4, ?5, ?6, ?6) \
         ON CONFLICT(moveId) DO UPDATE SET state = 'overruled', otherJson = ?4, updatedAt = ?6",
        params![
            winner.id,
            key.0,
            key.1,
            place.to_value().to_string(),
            json!(winner.line).to_string(),
            now,
        ],
    )
    .map_err(internal)?;
    Ok(())
}

#[cfg(test)]
#[path = "ledger_tests.rs"]
mod tests;
