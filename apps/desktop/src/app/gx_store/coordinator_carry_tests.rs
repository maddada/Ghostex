//! Two computers that only remember what they were asked, and lose the answers they are told to.

use std::cell::RefCell;
use std::collections::VecDeque;

use super::*;

#[derive(Default)]
struct Script {
    asked: RefCell<Vec<String>>,
    /// The answers to a step, first to last. The last one stays.
    answers: RefCell<Vec<(String, VecDeque<Result<Value, GxRpcError>>)>>,
}

fn lost() -> Result<Value, GxRpcError> {
    let mut error = GxRpcError::transport("/api/coordinatorMove", "no answer");
    error.unanswered = true;
    Err(error)
}

fn no(code: &str, message: &str) -> Result<Value, GxRpcError> {
    let mut error = GxRpcError::transport("/api/coordinatorMove", message);
    error.unanswered = false;
    error.code = Some(code.to_string());
    Err(error)
}

fn place(server: &str, session: &str) -> Value {
    json!({ "serverId": server, "projectId": "P1", "sessionId": session })
}

impl Script {
    fn new() -> Self {
        let script = Self::default();
        let mut received = place("S2b", "G9");
        received["seal"] = json!("seal");
        received["counts"] = json!({ "workers": 1 });
        let pack = json!({ "from": place("S1a", "G1") });
        for (step, answer) in [
            ("Old look", json!({ "refused": null, "stops": null })),
            (
                "New lookThere",
                json!({ "refused": null, "notReached": [] }),
            ),
            ("Old pack", json!({ "moveId": "m1", "pack": pack })),
            ("Old packAgain", json!({ "moveId": "m1", "pack": pack })),
            ("New receive", received),
            ("Old handOver", json!({ "key": "the key" })),
            ("New open", json!({ "state": "opened" })),
            ("Old mail", json!({ "messages": [] })),
            ("New deliver", json!({ "delivered": "a" })),
            ("Old close", json!({ "closed": true })),
            ("Old cancel", json!({ "ended": true, "state": "ended" })),
            ("New drop", json!({ "refused": true })),
            ("Old takeBack", json!({ "here": true })),
        ] {
            script.answer(step, [Ok(answer)]);
        }
        script
    }

    fn answer(
        &self,
        step: &str,
        answers: impl IntoIterator<Item = Result<Value, GxRpcError>>,
    ) -> &Self {
        let mut all = self.answers.borrow_mut();
        all.retain(|(known, _)| known != step);
        all.push((step.to_string(), answers.into_iter().collect()));
        self
    }

    async fn ask(&self, side: Side, step: Value) -> Result<Value, GxRpcError> {
        let name = format!("{side:?} {}", step["action"].as_str().unwrap_or_default());
        self.asked.borrow_mut().push(name.clone());
        let mut all = self.answers.borrow_mut();
        let Some((_, answers)) = all.iter_mut().find(|(known, _)| *known == name) else {
            return no("badRequest", "not in the script");
        };
        match answers.len() {
            0 | 1 => answers.front().cloned().unwrap_or_else(lost),
            _ => answers.pop_front().unwrap_or_else(lost),
        }
    }

    fn times(&self, step: &str) -> usize {
        self.asked.borrow().iter().filter(|it| *it == step).count()
    }

    /// One worker that can go, on top of a whole move.
    fn with_worker(self) -> Self {
        let look = json!({ "stays": null, "code": { "places": [{ "path": "/old/shop-door" }] } });
        let pack = json!({ "moveId": "w1", "pack": { "from": place("S1a", "G5") } });
        for (step, answer) in [
            ("Old crewLook", look),
            ("New crewThere", json!({ "stays": null, "have": ["a1"] })),
            ("Old crewAhead", json!({ "places": [], "bundles": [] })),
            ("New crewAheadThere", json!({ "have": ["b2"] })),
            ("Old crewPack", pack),
            ("New crewSeen", json!({ "seen": true })),
            ("New crewStays", json!({ "stays": true })),
        ] {
            self.answer(step, [Ok(answer)]);
        }
        self
    }

    fn bring_crew(&self, titles: &[&str]) -> CrewWent {
        let crew: Vec<Follower> = titles
            .iter()
            .map(|title| Follower {
                project_id: "P1".into(),
                session_id: format!("G-{title}"),
                title: title.to_string(),
                to_project: "P7".into(),
            })
            .collect();
        let lead = Lead {
            project_id: "P1",
            session_id: "G9",
            old_server: "S1a",
        };
        let names = ("the laptop", "the studio");
        futures::executor::block_on(self.between().bring_crew(&lead, &crew, names))
    }

    fn carry(&self, stop: bool) -> Result<Arrived, Stopped> {
        let trip = Trip {
            project_id: "P1".into(),
            session_id: "G1".into(),
            to_project: "P1".into(),
            from_name: "the laptop".into(),
            to_name: "the studio".into(),
            stop,
            crew: Vec::new(),
        };
        futures::executor::block_on(self.between().carry(&trip))
    }

    fn between(
        &self,
    ) -> Between<impl AsyncFn(Side, Value) -> Result<Value, GxRpcError>, impl AsyncFn(Duration)>
    {
        Between {
            ask: async move |side, step| self.ask(side, step).await,
            wait: async |_| {},
        }
    }
}

#[test]
fn a_whole_move_asks_each_step_once_and_in_order() {
    let script = Script::new();
    let arrived = script.carry(false).expect("arrived");
    assert_eq!(arrived.session_id, "G9");
    assert_eq!(arrived.now, "S2b:P1:G9");
    assert_eq!(arrived.before, "S1a:P1:G1");
    assert!(!arrived.left_open);
    let asked = script.asked.borrow();
    let steps = [
        "Old look",
        "New lookThere",
        "Old pack",
        "New receive",
        "Old handOver",
        "New open",
        "Old mail",
        "Old close",
    ];
    assert_eq!(*asked, steps);
}

#[test]
fn a_lost_answer_is_asked_for_again() {
    for step in ["New receive", "Old handOver", "New open", "Old close"] {
        let script = Script::new();
        let answer = futures::executor::block_on(script.ask(
            if step.starts_with("Old") {
                Side::Old
            } else {
                Side::New
            },
            json!({ "action": step.split(' ').nth(1) }),
        ));
        script.answer(step, [lost(), lost(), answer]);
        let arrived = script.carry(false).expect(step);
        assert!(!arrived.left_open, "{step}");
        assert_eq!(script.times(step), 4, "{step}");
    }
}

#[test]
fn nothing_stops_before_the_user_was_asked() {
    let script = Script::new();
    script.answer(
        "Old look",
        [Ok(
            json!({ "refused": null, "stops": "It is still working." }),
        )],
    );
    assert_eq!(
        script.carry(false),
        Err(Stopped::Asks("It is still working.".into()))
    );
    assert_eq!(script.times("Old pack"), 0);
    script.carry(true).expect("arrived");
}

#[test]
fn an_older_ghostex_there_is_named_before_anything_stops() {
    let script = Script::new();
    script.answer(
        "New lookThere",
        [no("notFound", "Unknown endpoint /api/coordinatorMove")],
    );
    assert_eq!(
        script.carry(false),
        Err(Stopped::StaysThere(
            "Update Ghostex on the studio first.".into()
        ))
    );
    assert_eq!(script.times("Old pack"), 0);
}

#[test]
fn it_goes_on_where_it_was_when_it_does_not_arrive() {
    for answer in [lost(), no("invalidState", "Claude could not start.")] {
        let script = Script::new();
        script.answer("New receive", [answer]);
        assert!(matches!(script.carry(false), Err(Stopped::StaysThere(_))));
        assert_eq!(script.times("Old cancel"), 1);
        assert_eq!(script.times("New drop"), 1);
        assert_eq!(script.times("Old handOver"), 0);
    }
}

/// "This computer" is the other one there, so the user reads which one to update.
#[test]
fn a_computer_that_needs_an_update_is_named() {
    for said in [
        "Update Ghostex on this computer first: it doesn't know \"coordinatorNotKnownThere/{}\".",
        "Update Ghostex on this computer first.",
    ] {
        let script = Script::new();
        script.answer("New receive", [no("invalidState", said)]);
        assert_eq!(
            script.carry(false),
            Err(Stopped::StaysThere(
                "Update Ghostex on the studio first.".into()
            ))
        );
        assert_eq!(script.times("Old cancel"), 1);
    }
}

#[test]
fn a_change_meanwhile_costs_a_second_try_and_no_third() {
    let script = Script::new();
    let changed = || no(CHANGED, "Something changed.");
    script.answer("Old handOver", [changed(), Ok(json!({ "key": "the key" }))]);
    script.carry(false).expect("arrived");
    assert_eq!(script.times("Old pack"), 2);

    let script = Script::new();
    script.answer("Old handOver", [changed()]);
    assert_eq!(
        script.carry(false),
        Err(Stopped::StaysThere("Something changed.".into()))
    );
    assert_eq!(script.times("Old pack"), 2);
    assert_eq!(script.times("New open"), 0);
}

#[test]
fn once_the_key_may_be_out_nobody_takes_it_back_without_a_no() {
    let script = Script::new();
    script.answer("Old handOver", [lost()]);
    assert!(matches!(script.carry(false), Err(Stopped::OnItsWay)));
    assert_eq!(script.times("Old cancel"), 0);

    let script = Script::new();
    script.answer("New open", [lost()]);
    assert!(matches!(script.carry(false), Err(Stopped::OnItsWay)));
    assert_eq!(script.times("New drop") + script.times("Old takeBack"), 0);

    // It fails there, and that computer promises never to open it.
    let script = Script::new();
    script.answer("New open", [no("internalError", "2 of notes left")]);
    assert_eq!(
        script.carry(false),
        Err(Stopped::StaysThere("2 of notes left".into()))
    );
    assert_eq!(script.times("Old takeBack"), 1);

    // It opened after all.
    let script = Script::new();
    script.answer("New open", [no("internalError", "?")]);
    script.answer(
        "New drop",
        [Ok(json!({ "refused": false, "state": "opened" }))],
    );
    assert!(matches!(script.carry(false), Err(Stopped::OnItsWay)));
    assert_eq!(script.times("Old takeBack"), 0);
}

#[test]
fn what_got_lost_there_is_sent_again() {
    let script = Script::new();
    script.answer(
        "New open",
        [no(NOT_KNOWN, "?"), Ok(json!({ "state": "opened" }))],
    );
    script.carry(false).expect("arrived");
    assert_eq!(script.times("Old packAgain"), 1);
    assert_eq!(script.times("New receive"), 2);

    // As another chat it isn't opened: the old computer gave its key for the first one.
    let script = Script::new();
    script.answer("New open", [no(NOT_KNOWN, "?")]);
    let other = Ok(place("S2b", "G10"));
    script.answer("New receive", [Ok(place("S2b", "G9")), other]);
    assert!(matches!(script.carry(false), Err(Stopped::StaysThere(_))));
    assert_eq!(script.times("New open"), 1);
    assert_eq!(script.times("New drop"), 1);
    assert_eq!(script.times("Old takeBack"), 1);
}

#[test]
fn messages_that_came_meanwhile_are_brought_before_it_closes() {
    let script = Script::new();
    let mail = |id: &str| Ok(json!({ "messages": [{ "id": id, "text": "Hello" }] }));
    script.answer("Old mail", [Ok(json!({ "messages": [] })), mail("a")]);
    script.answer(
        "Old close",
        [
            no(MAIL_WAITS, "New messages"),
            Ok(json!({ "closed": true })),
        ],
    );
    assert!(!script.carry(false).expect("arrived").left_open);
    assert_eq!(script.times("New deliver"), 1);

    // It went on to a third computer, which isn't connected now.
    let script = Script::new();
    script.answer("Old mail", [mail("a")]);
    script.answer(
        "New deliver",
        [Ok(json!({ "movedOn": place("S3c", "G4") }))],
    );
    script.answer("At(\"S3c\") deliver", [lost()]);
    assert!(script.carry(false).expect("arrived").left_open);
    assert_eq!(script.times("Old close"), 0);
    script.answer("At(\"S3c\") deliver", [Ok(json!({ "delivered": "a" }))]);
    assert!(!script.carry(false).expect("arrived").left_open);
}

#[test]
fn what_was_left_half_done_is_finished_when_both_are_back() {
    let row = |side: &str, state: &str, id: &str, other: &str| {
        json!({
            "moveId": id, "side": side, "state": state, "projectId": "P1", "sessionId": "G1",
            "other": place(other, "G9"), "seal": "seal", "counts": {},
        })
    };
    let list = |server: &str, unfinished: Vec<Value>, copies: Vec<Value>| {
        Ok(json!({ "serverId": server, "unfinished": unfinished, "copies": copies }))
    };
    let finish = |script: &Script| {
        futures::executor::block_on(script.between().finish_what_was_left("the laptop"))
    };

    let script = Script::new();
    script.answer(
        "Old list",
        [list(
            "S1a",
            vec![row("old", "released", "m1", "S2b")],
            vec![],
        )],
    );
    script.answer(
        "New list",
        [list(
            "S2b",
            vec![row("new", "received", "m1", "S1a")],
            vec![],
        )],
    );
    assert!(!finish(&script));
    assert_eq!(script.times("New open"), 1);
    assert_eq!(script.times("Old close"), 1);
    // Not dropped: it is under way.
    assert_eq!(script.times("New drop"), 0);

    // The old one gave up meanwhile.
    let script = Script::new();
    script.answer("Old list", [list("S1a", vec![], vec![])]);
    script.answer(
        "New list",
        [list(
            "S2b",
            vec![row("new", "received", "m1", "S1a")],
            vec![],
        )],
    );
    script.answer(
        "Old cancel",
        [Ok(json!({ "ended": false, "state": "ended" }))],
    );
    assert!(!finish(&script));
    assert_eq!(script.times("New drop"), 1);
    assert_eq!(script.times("New open"), 0);

    // Both go on, and one was made from the other.
    let copy = |id: &str, line: Value| json!({ "id": id, "line": line, "projectId": "P1", "sessionId": "G1" });
    let script = Script::new();
    script.answer(
        "Old list",
        [list("S1a", vec![], vec![copy("a", json!([]))])],
    );
    script.answer(
        "New list",
        [list("S2b", vec![], vec![copy("b", json!(["a"]))])],
    );
    script.answer("Old overrule", [Ok(json!({ "overruled": true }))]);
    script.answer(
        "Old mail",
        [Ok(
            json!({ "messages": [{ "id": "between", "text": "What it did" }] }),
        )],
    );
    script.answer("Old told", [Ok(json!({ "told": true }))]);
    assert!(!finish(&script));
    assert_eq!(script.times("Old overrule"), 1);
    assert_eq!(script.times("New overrule"), 0);
    assert_eq!(script.times("New deliver"), 1);
    assert_eq!(script.times("Old told"), 1);

    // The user deleted the later one just now: the earlier one is the only one left.
    script.answer(
        "New list",
        [
            list("S2b", vec![], vec![copy("b", json!(["a"]))]),
            list("S2b", vec![], vec![]),
        ],
    );
    assert!(!finish(&script));
    assert_eq!(script.times("Old overrule"), 1);
    script.answer(
        "New list",
        [list("S2b", vec![], vec![copy("b", json!(["a"]))])],
    );

    // It sleeps, and what it did couldn't be brought: that is still to do, and is done next time.
    script.answer("New deliver", [lost()]);
    assert!(finish(&script));
    assert_eq!(script.times("Old told"), 1);
    let mut asleep = list("S1a", vec![], vec![]).expect("list");
    asleep["asleep"] = json!([{ "id": "a", "other": { "serverId": "S2b" } }]);
    script.answer("Old list", [Ok(asleep)]);
    script.answer("New deliver", [Ok(json!({ "delivered": "between" }))]);
    // Something more came while that was brought.
    script.answer(
        "Old told",
        [Ok(json!({ "told": false })), Ok(json!({ "told": true }))],
    );
    assert!(!finish(&script));
    assert_eq!(script.times("Old told"), 3);
    // Its agent still runs there: nothing is handed over before it has stopped.
    script.answer(
        "Old mail",
        [no("badRequest", "Its agent is still running here.")],
    );
    assert!(finish(&script));
    assert_eq!(script.times("Old told"), 3);

    // Neither follows the other: the user decides.
    let script = Script::new();
    script.answer(
        "Old list",
        [list("S1a", vec![], vec![copy("a", json!(["0"]))])],
    );
    script.answer(
        "New list",
        [list("S2b", vec![], vec![copy("b", json!(["0"]))])],
    );
    finish(&script);
    assert_eq!(
        script.times("Old overrule") + script.times("New overrule"),
        0
    );
}

#[test]
fn a_worker_sends_its_code_ahead_and_only_then_it_stops() {
    let script = Script::new().with_worker();
    let went = script.bring_crew(&["Paint"]);
    assert_eq!(went.came, ["Paint"]);
    assert!(went.stayed.is_empty() && !went.left);
    let steps = [
        "New crewSeen",
        "Old crewLook",
        "New crewThere",
        "Old crewAhead",
        "New crewAheadThere",
        "Old crewPack",
        "New receive",
        "Old handOver",
        "New open",
        "Old mail",
        "Old close",
    ];
    assert_eq!(*script.asked.borrow(), steps);
}

#[test]
fn a_worker_that_cannot_go_is_named_and_the_others_go_on() {
    let script = Script::new().with_worker();
    let look = json!({ "stays": null, "code": { "places": [] } });
    script.answer(
        "Old crewLook",
        [
            Ok(json!({ "stays": "a rebase is open in shop-door" })),
            Ok(look),
        ],
    );
    let went = script.bring_crew(&["Paint", "Glue"]);
    assert_eq!(went.came, ["Glue"]);
    let why = "a rebase is open in shop-door".to_string();
    assert_eq!(went.stayed, [("Paint".to_string(), why)]);
    assert_eq!(script.times("New crewStays"), 1);
    assert_eq!(script.times("Old crewPack"), 1);
    // Without a folder of its own there is nothing to send ahead.
    assert_eq!(script.times("Old crewAhead"), 0);
}

#[test]
fn a_worker_the_new_computer_cannot_take_in_goes_on_where_it_was() {
    let script = Script::new().with_worker();
    script.answer("New receive", [no("invalidState", "its disk is full")]);
    let went = script.bring_crew(&["Paint"]);
    assert_eq!(went.stayed[0].1, "its disk is full");
    assert_eq!(script.times("Old cancel"), 1);
    assert_eq!(script.times("New drop"), 1);
    assert_eq!(script.times("Old handOver"), 0);
}

#[test]
fn a_worker_whose_answer_is_lost_is_neither_here_nor_said_to_stay() {
    for (step, packs) in [("Old crewLook", 0), ("Old handOver", 1), ("New open", 1)] {
        let script = Script::new().with_worker();
        script.answer(step, [lost()]);
        let went = script.bring_crew(&["Paint"]);
        assert!(went.left, "{step}");
        assert!(went.came.is_empty() && went.stayed.is_empty(), "{step}");
        assert_eq!(script.times("New crewStays"), 0, "{step}");
        assert_eq!(script.times("Old crewPack"), packs, "{step}");
    }
}

#[test]
fn a_change_in_the_last_moment_costs_a_worker_a_second_try() {
    let script = Script::new().with_worker();
    script.answer(
        "Old handOver",
        [no(CHANGED, "Something changed."), Ok(json!({ "key": "k" }))],
    );
    assert_eq!(script.bring_crew(&["Paint"]).came, ["Paint"]);
    assert_eq!(script.times("Old crewPack"), 2);
}

#[test]
fn workers_that_still_have_to_follow_are_brought_when_both_are_connected_again() {
    let script = Script::new().with_worker();
    let crew = |workers: Value| {
        json!({
            "serverId": "S2b", "computer": "the studio", "unfinished": [], "copies": [],
            "crews": [{
                "projectId": "P1", "sessionId": "G9", "serverId": "S1a", "workers": workers,
            }],
        })
    };
    let waits =
        json!([{ "projectId": "P1", "sessionId": "G5", "title": "Paint", "toProject": "P7" }]);
    let old =
        json!({ "serverId": "S1a", "computer": "the laptop", "unfinished": [], "copies": [] });
    script.answer("New list", [Ok(crew(waits))]);
    script.answer("Old list", [Ok(old)]);
    let left = futures::executor::block_on(script.between().finish_what_was_left("the laptop"));
    assert!(!left);
    assert_eq!(script.times("Old crewPack"), 1);
    assert_eq!(script.times("Old close"), 1);
}

#[test]
fn a_worker_another_app_is_bringing_is_not_said_to_stay() {
    for step in ["Old crewLook", "Old crewPack"] {
        let script = Script::new().with_worker();
        script.answer(step, [no(UNDER_WAY, "It is on its way.")]);
        let went = script.bring_crew(&["Paint"]);
        assert!(went.left && went.stayed.is_empty(), "{step}");
        assert_eq!(script.times("New crewStays"), 0, "{step}");
    }
}
