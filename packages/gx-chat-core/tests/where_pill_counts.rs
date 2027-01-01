//! GitHub #3524: the where line's counts start git, so a host that says when somebody looks at its
//! card (`counts_on_look`) gets them read only then (`extras/where_pill.rs`).

use ghostex_gx_chat_core::extras::where_pill;
use ghostex_gx_chat_core::{ChatContext, ChatCore, ChatRpcMethod, Effect, Event, RpcOutcome};
use serde_json::{json, Value};

struct Chat {
    core: ChatCore,
    now: f64,
}

impl Chat {
    fn new(counts_on_look: bool) -> Self {
        let mut core = ChatCore::new();
        let state = core.state_mut();
        state.core.controller_started = true;
        state.core.counts_on_look = counts_on_look;
        state.session.agent_fields_known = true;
        state.session.computer.computer = Some(Default::default());
        Self {
            core,
            now: 1_800_000_000_000.0,
        }
    }

    /// The where line's read `event` sets off: its id, and whether it asks for the counts.
    fn read(&mut self, event: Event) -> Option<(u64, bool)> {
        let context = ChatContext {
            now_ms: self.now,
            ..Default::default()
        };
        self.core
            .handle(event, context)
            .iter()
            .find_map(|effect| match effect {
                Effect::SendRpc {
                    request_id,
                    method: ChatRpcMethod::ReadSessionWhere,
                    params,
                } => Some((*request_id, params["counts"] != false)),
                _ => None,
            })
    }

    fn look(&mut self) -> Option<(u64, bool)> {
        let action = serde_json::from_value(json!({ "type": "wherePill", "do": "look" })).unwrap();
        self.read(Event::Action(Box::new(action)))
    }

    fn answer(&mut self, request_id: u64, git: Value) {
        let result = json!({ "project": "smoke", "folder": "/smoke", "git": git });
        self.read(Event::RpcSettled {
            request_id,
            outcome: Box::new(RpcOutcome::Ok { result }),
        });
    }

    fn fail(&mut self, request_id: u64) {
        self.read(Event::RpcSettled {
            request_id,
            outcome: Box::new(RpcOutcome::Err {
                code: None,
                message: "gxserver did not answer.".into(),
                endpoint: None,
            }),
        });
    }

    fn tick_after(&mut self, ms: f64) -> Option<(u64, bool)> {
        self.now += ms;
        self.read(Event::Tick)
    }

    /// The card's Changes row.
    fn changes(&mut self) -> Option<String> {
        let card = where_pill::document(self.core.state_mut());
        let rows = card["card"]["rows"].as_array()?.clone();
        let row = rows.into_iter().find(|row| row["id"] == "counts")?;
        row["value"].as_str().map(str::to_string)
    }
}

fn light() -> Value {
    json!({ "branch": "main", "countsLeftOut": true })
}

fn whole(files: u64) -> Value {
    json!({ "branch": "main", "changedFiles": files, "ahead": 0, "behind": 0, "fresh": true })
}

fn old(files: u64) -> Value {
    json!({ "branch": "main", "changedFiles": files, "ahead": 0, "behind": 0, "fresh": false })
}

/// What a gxserver from before `look` answers: nothing about how old it is.
fn unsaid(files: u64) -> Value {
    json!({ "branch": "main", "changedFiles": files, "ahead": 0, "behind": 0 })
}

#[test]
fn a_host_that_says_nothing_gets_the_counts_every_time() {
    let mut chat = Chat::new(false);
    let (id, counts) = chat.read(Event::Tick).unwrap();
    assert!(counts);
    chat.answer(id, whole(1));
    assert!(chat.tick_after(60_000.0).unwrap().1);
}

#[test]
fn the_counts_are_read_when_somebody_looks() {
    let mut chat = Chat::new(true);
    let (id, counts) = chat.read(Event::Tick).unwrap();
    assert!(!counts);
    chat.answer(id, light());
    assert_eq!(chat.changes(), None, "nothing is claimed that was not read");

    let (id, counts) = chat.look().unwrap();
    assert!(counts);
    chat.answer(id, whole(3));
    let read = chat.changes().unwrap();
    assert!(read.starts_with("3 files not committed"), "{read}");

    // The next timed read brings no counts, and the card keeps the last ones.
    let (id, counts) = chat.tick_after(60_000.0).unwrap();
    assert!(!counts);
    chat.answer(id, light());
    assert_eq!(chat.changes(), Some(read));
}

#[test]
fn a_look_that_got_the_old_lines_asks_again_until_they_are_new() {
    let mut chat = Chat::new(true);
    let (id, _) = chat.read(Event::Tick).unwrap();
    chat.answer(id, light());
    let (id, _) = chat.look().unwrap();
    chat.answer(id, old(3));
    let (id, counts) = chat.tick_after(4_000.0).expect("asked again");
    assert!(counts);
    chat.answer(id, old(3));
    let (id, counts) = chat.tick_after(4_000.0).expect("asked again");
    assert!(counts);
    chat.answer(id, whole(5));
    assert!(chat.changes().unwrap().starts_with("5 files"));
    assert_eq!(chat.tick_after(4_000.0), None);
    let (_, counts) = chat.tick_after(30_000.0).unwrap();
    assert!(!counts, "the timer brings no counts");
}

#[test]
fn a_look_whose_lines_stay_old_is_given_up() {
    let mut chat = Chat::new(true);
    let (id, _) = chat.read(Event::Tick).unwrap();
    chat.answer(id, light());
    // The second look starts at zero again.
    for _ in 0..2 {
        let (id, _) = chat.look().unwrap();
        chat.answer(id, old(3));
        let mut repeats = 0;
        while let Some((id, counts)) = chat.tick_after(4_000.0) {
            assert!(counts);
            repeats += 1;
            assert!(repeats <= 3, "it never ends");
            chat.answer(id, old(3));
        }
        assert_eq!(repeats, 3);
        let (id, counts) = chat.tick_after(30_000.0).unwrap();
        assert!(!counts);
        chat.answer(id, light());
    }
}

#[test]
fn a_look_that_failed_is_asked_again_with_its_counts() {
    let mut chat = Chat::new(true);
    let (id, _) = chat.read(Event::Tick).unwrap();
    chat.answer(id, light());
    let (mut id, _) = chat.look().unwrap();
    for with_counts in [true, true, true, false] {
        chat.fail(id);
        assert_eq!(chat.tick_after(30_000.0), None);
        let (next, counts) = chat.tick_after(30_000.0).unwrap();
        assert_eq!(counts, with_counts);
        id = next;
    }
}

#[test]
fn a_first_look_that_takes_too_long_keeps_the_branch_and_asks_again() {
    let mut chat = Chat::new(true);
    let (id, _) = chat.read(Event::Tick).unwrap();
    chat.answer(id, light());
    let (id, _) = chat.look().unwrap();
    chat.answer(
        id,
        json!({ "branch": "main", "countsLeftOut": true, "fresh": false }),
    );
    assert_eq!(chat.changes(), None);
    let (id, counts) = chat.tick_after(4_000.0).expect("asked again");
    assert!(counts);
    chat.answer(id, whole(2));
    assert!(chat.changes().unwrap().starts_with("2 files"));
}

#[test]
fn an_older_server_is_asked_once_more_after_a_look() {
    let mut chat = Chat::new(true);
    let (id, _) = chat.read(Event::Tick).unwrap();
    chat.answer(id, light());
    let (id, _) = chat.look().unwrap();
    chat.answer(id, unsaid(3));
    let (id, counts) = chat.tick_after(4_000.0).expect("asked once more");
    assert!(counts);
    chat.answer(id, unsaid(5));
    assert!(chat.changes().unwrap().starts_with("5 files"));
    assert_eq!(chat.tick_after(4_000.0), None);
}

#[test]
fn a_look_during_a_read_is_answered_after_it() {
    let mut chat = Chat::new(true);
    let (id, _) = chat.read(Event::Tick).unwrap();
    assert_eq!(chat.look(), None);
    chat.answer(id, light());
    let (_, counts) = chat.tick_after(1.0).expect("the look's own read");
    assert!(counts);
}
