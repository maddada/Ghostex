use super::*;
use crate::coordinator_move::durable::{self, Step};

const SEAL: &str = "the seal";

struct Computer {
    db: Connection,
    _folder: tempfile::TempDir,
}

fn computer() -> Computer {
    let folder = tempfile::tempdir().expect("folder");
    let mut db = Connection::open(folder.path().join("state.db")).expect("db");
    crate::storage::run_gxserver_migrations(&mut db).expect("migrations");
    Computer {
        db,
        _folder: folder,
    }
}

fn chat(id: &str) -> Key {
    ("P1".to_string(), id.to_string())
}

fn there() -> Place {
    Place {
        server_id: "S2".into(),
        project_id: "P9".into(),
        session_id: "G9".into(),
        computer: "Server".into(),
    }
}

/// Packs a chat at 0, held until `hold_until_ms`.
fn begun(on: &Computer, server_id: &str, id: &str, hold_until_ms: i64) -> Result<Move> {
    durable::write(&on.db, |db| {
        pack(db, server_id, &chat(id), "Server", 0, hold_until_ms)
    })
}

fn packed(old: &Computer) -> Move {
    packed_until(old, 1_000)
}

fn packed_until(old: &Computer, hold_until_ms: i64) -> Move {
    let row = begun(old, "S1", "G1", hold_until_ms).expect("packed");
    durable::write(&old.db, |db| {
        seal(db, &row.id, SEAL, &json!({ "items": 3 }))
    })
    .expect("sealed");
    known(&old.db, &row.id).expect("row")
}

fn let_go(old: &Computer, row: &Move, now_ms: i64) -> Result<String> {
    durable::write(&old.db, |db| release(db, row, &there(), SEAL, SEAL, now_ms))
}

/// One step in its transaction, on the disk.
fn step(on: &Computer, work: fn(&Step<'_>, &str) -> Result<bool>, row: &Move) -> bool {
    durable::write(&on.db, |db| work(db, &row.id)).expect("a step")
}

fn incoming<'a>(row: &'a Move, from: &'a Place) -> Incoming<'a> {
    Incoming {
        id: &row.id,
        secret_hash: &row.secret_hash,
        seal: &row.seal,
        counts: &row.counts,
        line: &row.line,
        from,
    }
}

fn received(new: &Computer, row: &Move) -> Move {
    let from = Place::default();
    durable::write(&new.db, |db| {
        receive(db, &incoming(row, &from), |_| Ok(chat("G9")))
    })
    .expect("received")
}

fn opened(new: &Computer, row: &Move, with: &With<'_>) -> Result<bool> {
    durable::write(&new.db, |db| {
        let row = known(db, &row.id)?;
        open(db, &row, with, &json!({ "items": 3 }))
    })
}

fn state(on: &Computer, row: &Move) -> State {
    known(&on.db, &row.id).expect("row").state
}

#[test]
fn a_whole_move_opens_it_once_and_closes_it_here() {
    let (old, new) = (computer(), computer());
    let row = packed(&old);
    assert_eq!(received(&new, &row).key, chat("G9"));
    // The same pack again has the same chat, not a second one.
    let from = Place::default();
    let again = durable::write(&new.db, |db| {
        receive(db, &incoming(&row, &from), |_| {
            panic!("it has a chat already")
        })
    });
    assert_eq!(again.expect("known").key, chat("G9"));

    let secret = let_go(&old, &row, 10).expect("the key");
    assert_eq!(state(&old, &row), State::Released);
    let now = known(&old.db, &row.id).expect("row");
    assert_eq!(key_again(&now, &there()), Some(secret.clone()));
    let elsewhere = Place {
        session_id: "G8".into(),
        ..there()
    };
    assert_eq!(key_again(&now, &elsewhere), None);

    assert!(opened(&new, &row, &With::Secret("wrong")).is_err());
    assert!(opened(&new, &row, &With::Secret(&secret)).expect("opened"));
    assert!(!opened(&new, &row, &With::Secret(&secret)).expect("open already"));
    assert!(step(&old, close, &row));
    assert_eq!(known(&old.db, &row.id).expect("row").secret, None);
    assert!(!Lineage::is_live(&old.db, &chat("G1")).expect("live"));
    assert!(Lineage::is_live(&new.db, &chat("G9")).expect("live"));
}

#[test]
fn a_late_hand_over_gets_no_key() {
    let old = computer();
    // Its time is up.
    let row = packed(&old);
    assert!(let_go(&old, &row, 1_000).is_err());
    // It goes on here.
    assert!(step(&old, end, &row));
    let row = known(&old.db, &row.id).expect("row");
    assert_eq!(row.secret, None);
    assert!(let_go(&old, &row, 10).is_err());
    // It was packed again: the old move stays over, the new one isn't touched by it.
    let second = packed(&old);
    assert!(let_go(&old, &row, 10).is_err());
    assert_eq!(state(&old, &second), State::Packed);
    assert!(let_go(&old, &second, 10).is_ok());
    // Nothing takes a coordinator back whose key is out, except the other computer's no.
    assert!(!step(&old, end, &second));
    assert_eq!(state(&old, &second), State::Released);
}

#[test]
fn a_stale_read_of_the_row_gets_no_key() {
    let old = computer();
    let before = packed(&old);
    assert!(step(&old, end, &before));
    // `before` still says packed, with the key in it.
    assert!(let_go(&old, &before, 10).is_err());
    assert_eq!(state(&old, &before), State::Ended);
}

#[test]
fn an_earlier_run_of_gxserver_holds_nothing() {
    let old = computer();
    let row = packed(&old);
    old.db
        .execute("UPDATE coordinator_moves SET heldBy = 'earlier'", [])
        .expect("another run");
    let row = known(&old.db, &row.id).expect("row");
    assert!(let_go(&old, &row, 10).is_err());
    assert!(!renew(&old.db, &row.id, 10, 2_000).expect("asked"));
    assert_eq!(
        durable::write(&old.db, end_of_earlier_runs).expect("settled"),
        1
    );
    assert_eq!(state(&old, &row), State::Ended);
    // A key that is out stays out over a restart.
    let row = packed(&old);
    let_go(&old, &row, 10).expect("the key");
    old.db
        .execute("UPDATE coordinator_moves SET heldBy = 'earlier'", [])
        .expect("another run");
    assert_eq!(
        durable::write(&old.db, end_of_earlier_runs).expect("settled"),
        0
    );
    assert_eq!(state(&old, &row), State::Released);
}

#[test]
fn a_change_meanwhile_or_a_nameless_chat_keeps_the_key_here() {
    let old = computer();
    let row = packed(&old);
    for (there_seal, now_seal) in [("other", SEAL), (SEAL, "other"), ("", "")] {
        let answer = durable::write(&old.db, |db| {
            release(db, &row, &there(), there_seal, now_seal, 10)
        });
        assert_eq!(answer.expect_err("no key").code, CHANGED_CODE);
    }
    let nameless = Place {
        project_id: String::new(),
        ..there()
    };
    let answer = durable::write(&old.db, |db| release(db, &row, &nameless, SEAL, SEAL, 10));
    assert!(answer.is_err());
    assert_eq!(state(&old, &row), State::Packed);
}

#[test]
fn the_app_keeps_a_move_waiting_only_while_it_waits() {
    let old = computer();
    let row = packed(&old);
    assert!(renew(&old.db, &row.id, 900, 2_000).expect("renewed"));
    assert!(!renew(&old.db, &row.id, 2_000, 3_000).expect("too late"));
    let row = known(&old.db, &row.id).expect("row");
    assert!(let_go(&old, &row, 1_500).is_ok());
}

#[test]
fn one_chat_is_on_one_move() {
    let old = computer();
    let row = packed(&old);
    assert!(begun(&old, "S1", "G1", 1_000).is_err());
    let_go(&old, &row, 10).expect("the key");
    assert!(begun(&old, "S1", "G1", 1_000).is_err());
    assert!(begun(&old, "S1", "G2", 1_000).is_ok());
}

#[test]
fn a_refused_move_never_opens() {
    let (old, new) = (computer(), computer());
    let row = packed(&old);
    received(&new, &row);
    let secret = let_go(&old, &row, 10).expect("the key");
    assert!(durable::write(&new.db, |db| refuse_for_good(db, &row.id)).expect("refused"));
    assert!(opened(&new, &row, &With::Secret(&secret)).is_err());
    assert_eq!(received(&new, &row).state, State::Refused);
    assert!(step(&old, take_back, &row));
    let now = known(&old.db, &row.id).expect("row");
    assert_eq!(key_again(&now, &there()), None);
    assert!(Lineage::is_live(&old.db, &chat("G1")).expect("live"));
    assert!(begun(&old, "S1", "G1", 1_000).is_ok());

    // Refused before it came.
    let row = packed(&computer());
    assert!(durable::write(&new.db, |db| refuse_for_good(db, &row.id)).expect("refused"));
    assert_eq!(received(&new, &row).state, State::Refused);
}

#[test]
fn an_open_coordinator_is_not_refused_any_more() {
    let (old, new) = (computer(), computer());
    let row = packed(&old);
    received(&new, &row);
    let secret = let_go(&old, &row, 10).expect("the key");
    opened(&new, &row, &With::Secret(&secret)).expect("opened");
    assert!(!durable::write(&new.db, |db| refuse_for_good(db, &row.id)).expect("asked"));
    assert_eq!(state(&new, &row), State::Opened);
}

#[test]
fn a_start_by_the_user_wins_over_the_copy_it_replaces() {
    let (old, new) = (computer(), computer());
    let row = packed(&old);
    received(&new, &row);
    let secret = let_go(&old, &row, 10).expect("the key");
    assert!(step(&old, force, &row));
    assert!(!step(&old, close, &row));
    assert!(opened(&new, &row, &With::Secret(&secret)).expect("opened"));

    let mine = Lineage::here(&old.db, "S1", &chat("G1")).expect("copy");
    let theirs = Lineage::here(&new.db, "S2", &chat("G9")).expect("copy");
    assert!(mine.follows(&theirs));
    assert!(!theirs.follows(&mine));

    let place = Place {
        server_id: "S1".into(),
        project_id: "P1".into(),
        session_id: "G1".into(),
        computer: "Laptop".into(),
    };
    durable::write(&new.db, |db| overrule(db, &chat("G9"), &mine, &place)).expect("overruled");
    assert!(!Lineage::is_live(&new.db, &chat("G9")).expect("live"));
    assert!(Lineage::is_live(&old.db, &chat("G1")).expect("live"));
}

#[test]
fn a_third_computer_and_a_start_by_the_user_are_equal() {
    let (old, new, third) = (computer(), computer(), computer());
    let row = packed(&old);
    received(&new, &row);
    let secret = let_go(&old, &row, 10).expect("the key");
    opened(&new, &row, &With::Secret(&secret)).expect("opened");
    // New goes on to a third computer while the user starts it on the old one.
    let onward = begun(&new, "S2", "G9", 1_000).expect("packed");
    durable::write(&new.db, |db| seal(db, &onward.id, SEAL, &json!({}))).expect("sealed");
    let onward = known(&new.db, &onward.id).expect("row");
    received(&third, &onward);
    let secret = let_go(&new, &onward, 10).expect("the key");
    opened(&third, &onward, &With::Secret(&secret)).expect("opened");
    assert!(step(&old, force, &row));

    let mine = Lineage::here(&old.db, "S1", &chat("G1")).expect("copy");
    let theirs = Lineage::here(&third.db, "S3", &chat("G9")).expect("copy");
    assert!(!mine.follows(&theirs) && !theirs.follows(&mine));
}

#[test]
fn a_computer_that_was_only_away_is_not_put_to_sleep_without_a_question() {
    let (old, new) = (computer(), computer());
    let row = packed(&old);
    received(&new, &row);
    // The old one is away, and the user starts it on the new one without the key.
    assert!(opened(&new, &row, &With::TheUsersWord).expect("opened"));
    assert_eq!(state(&new, &row), State::Forced);
    assert!(!opened(&new, &row, &With::TheUsersWord).expect("open already"));
    assert!(!durable::write(&new.db, |db| refuse_for_good(db, &row.id)).expect("asked"));
    // The old one never let go, came back and worked on.
    assert!(step(&old, end, &row));
    let mine = Lineage::here(&old.db, "S1", &chat("G1")).expect("copy");
    let theirs = Lineage::here(&new.db, "S2", &chat("G9")).expect("copy");
    assert!(!mine.follows(&theirs) && !theirs.follows(&mine));
    assert_eq!(mine.line, ["S1:P1:G1"]);
}

#[test]
fn a_start_without_the_key_is_the_later_copy_when_the_old_one_let_go() {
    let (old, new) = (computer(), computer());
    let row = packed(&old);
    received(&new, &row);
    // The key went out, and its answer was lost with the old computer.
    let_go(&old, &row, 10).expect("the key");
    assert!(opened(&new, &row, &With::TheUsersWord).expect("opened"));
    assert!(!Lineage::is_live(&old.db, &chat("G1")).expect("live"));
    assert!(Lineage::is_live(&new.db, &chat("G9")).expect("live"));
    assert!(step(&old, close, &row));
}

#[test]
fn a_move_nobody_here_knows_is_neither_a_yes_nor_a_no() {
    let new = computer();
    assert_eq!(
        known(&new.db, "nothing").expect_err("not known").code,
        NOT_KNOWN_CODE
    );
}

#[test]
fn a_move_that_nothing_holds_any_more_blocks_nothing() {
    use crate::coordinator_move::{check_removal, start_refusal};
    let old = computer();
    // Its time is up, and nobody ended it.
    let row = packed(&old);
    assert!(check_removal(&old.db, "P1", Some("G1")).is_ok());
    assert_eq!(start_refusal(&old.db, &chat("G1")).expect("asked"), None);
    assert_eq!(state(&old, &row), State::Ended);
    assert!(let_go(&old, &row, 10).is_err());
    // A new move ends an earlier one the same way.
    let row = packed(&old);
    let next = durable::write(&old.db, |db| {
        pack(db, "S1", &chat("G1"), "Laptop", 1_000, 2_000)
    });
    assert!(next.is_ok());
    assert_eq!(state(&old, &row), State::Ended);
}

#[test]
fn what_was_read_is_written_down_once() {
    let old = computer();
    let row = packed(&old);
    let again = durable::write(&old.db, |db| seal(db, &row.id, "another", &json!({})));
    assert!(again.is_err());
    assert_eq!(known(&old.db, &row.id).expect("row").seal, SEAL);
}

#[test]
fn nothing_deletes_a_chat_or_project_on_its_way() {
    use crate::coordinator_move::{check_removal, start_refusal};
    let (old, new) = (computer(), computer());
    let refused = |on: &Computer, id: &str| {
        (
            check_removal(&on.db, "P1", Some(id)).is_err(),
            check_removal(&on.db, "P1", None).is_err(),
            start_refusal(&on.db, &chat(id)).expect("asked").is_some(),
        )
    };
    let row = packed_until(&old, i64::MAX);
    assert_eq!(refused(&old, "G1"), (true, true, true));
    assert_eq!(refused(&old, "G2"), (false, true, false));
    received(&new, &row);
    assert_eq!(refused(&new, "G9"), (true, true, true));
    let secret = let_go(&old, &row, 10).expect("the key");
    assert_eq!(refused(&old, "G1"), (true, true, true));
    opened(&new, &row, &With::Secret(&secret)).expect("opened");
    assert!(step(&old, close, &row));
    // It may be deleted, but never starts here again, whatever its row says.
    assert_eq!(refused(&old, "G1"), (false, false, true));
    assert_eq!(refused(&new, "G9"), (false, false, false));
}
