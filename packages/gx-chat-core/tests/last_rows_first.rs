//! A chat that opens with its last rows, and gets the older ones of its window after them
//! (CDXC:SessionChat 2027-01-02 in `session/older_rows.rs`).

use ghostex_gx_chat_core::{
    ActionKind, ChatContext, ChatCore, ChatFrame, ChatSnapshotFrame, Effect, Event, RpcOutcome,
    StartConfig, TranscriptItem, UserAction,
};
use serde_json::{json, Value};

const T0: f64 = 1_798_070_400_000.0;
const FIRST: usize = 40;

/// The computer: a transcript, read the way gxserver reads it (`session_chat_read.rs`,
/// `session_chat_history.rs`). A row's place in the file is a hundred times its number.
#[derive(Clone)]
struct Computer {
    rows: Vec<Value>,
    epoch: i64,
    seq: i64,
    /// The agent is in the middle of the newest turn.
    working: bool,
}

fn is_prompt(row: &Value) -> bool {
    row["role"] == "user"
}

impl Computer {
    /// One turn per entry, oldest first: a prompt and that many rows of work, the last of them the reply.
    fn new(turns: &[usize]) -> Self {
        let mut rows = Vec::new();
        for (turn, work) in turns.iter().enumerate() {
            let mut add = |id: String, role: &str, block: Value| {
                let place = rows.len() * 100 + 100;
                rows.push(json!({
                    "id": id, "role": role, "blocks": [block], "byteOffset": place,
                    "timestamp": T0 as i64 + place as i64, "source": "transcript",
                }));
            };
            add(
                format!("t{turn}"),
                "user",
                json!({"type": "text", "text": format!("Question {turn}")}),
            );
            let prompt = rows.last_mut().unwrap();
            prompt["messageNumber"] = json!(turn + 1);
            prompt["messageRef"] = json!(format!("G1.M{}", turn + 1));
            for step in 1..=*work {
                let id = format!("t{turn}-{step}");
                if step == *work {
                    add(
                        id,
                        "assistant",
                        json!({"type": "text", "text": format!("Answer {turn}")}),
                    );
                } else {
                    let call = json!({"type": "tool-call", "callId": id.clone(), "name": "Bash",
                        "input": {"command": format!("step {step}")}});
                    add(id, "assistant", call);
                }
            }
        }
        Self {
            rows,
            epoch: 7,
            seq: 3,
            working: false,
        }
    }

    /// The computer before it has given the chat's messages their numbers.
    fn without_numbers(&self) -> Self {
        let mut bare = self.clone();
        for row in &mut bare.rows {
            let row = row.as_object_mut().unwrap();
            row.remove("messageNumber");
            row.remove("messageRef");
        }
        bare
    }

    fn is_call(&self, id: &str) -> bool {
        let row = self.rows.iter().find(|row| row["id"] == id);
        row.unwrap_or_else(|| panic!("the computer has no {id}"))["blocks"][0]["type"]
            == "tool-call"
    }

    /// A turn without its work, as a snapshot and a page by turns bring it.
    fn folded(rows: &[Value], before: u64) -> Vec<Value> {
        let mut turn = vec![rows[0].clone()];
        if rows.len() > 1 {
            let held = rows.len() - 2;
            if held > 0 {
                turn[0]["deferredWork"] = json!({"beforeOffset": before, "startId": rows[0]["id"],
                    "endId": rows[rows.len() - 2]["id"], "messageCount": held, "toolCallCount": held});
            }
            turn.push(rows[rows.len() - 1].clone());
        }
        turn
    }

    fn place(row: &Value) -> u64 {
        row["byteOffset"].as_u64().unwrap()
    }

    fn tail(&self, limit: usize) -> Value {
        let start = self.rows.len().saturating_sub(limit);
        let window = &self.rows[start..];
        let newest = window.iter().rposition(is_prompt).unwrap_or(0);
        let mut messages = Vec::new();
        let mut at = window.iter().position(is_prompt).unwrap_or(0).min(newest);
        messages.extend(window[..at].iter().cloned());
        while at < newest {
            let end = at + 1 + window[at + 1..].iter().position(is_prompt).unwrap();
            messages.extend(Self::folded(&window[at..end], Self::place(&window[end])));
            at = end;
        }
        messages.extend(window[newest..].iter().cloned());
        let mut page = self.page(messages, start);
        page["epoch"] = json!(self.epoch);
        page["seq"] = json!(self.seq);
        page["agent"] = json!("claude");
        if self.working {
            page["status"] = json!("working");
            page["working"] = json!(true);
        }
        page
    }

    fn page(&self, messages: Vec<Value>, start: usize) -> Value {
        let before = self.rows.get(start).map_or(0, Self::place);
        json!({"messages": messages, "hasMore": start > 0, "hasMoreExact": true,
            "beforeOffset": if start > 0 { before } else { 0 }, "status": "ready", "epoch": 0, "seq": 0})
    }

    fn read(&self, params: &Value) -> Value {
        let limit = params["limit"].as_u64().unwrap() as usize;
        let Some(before) = params["beforeOffset"].as_u64() else {
            return self.tail(limit);
        };
        let end = self
            .rows
            .iter()
            .position(|row| Self::place(row) >= before)
            .unwrap();
        if params["historyMode"] == "detail" {
            let start = end.saturating_sub(limit.min(200));
            return self.page(self.rows[start..end].to_vec(), start);
        }
        assert_eq!(params["historyMode"], "turns");
        let mut messages = Vec::new();
        let (mut last, mut start) = (end, end);
        while start > 0 {
            start -= 1;
            if is_prompt(&self.rows[start]) {
                let cursor = self.rows.get(last).map_or(before, Self::place);
                messages.splice(0..0, Self::folded(&self.rows[start..last], cursor));
                last = start;
                if end - start >= limit {
                    break;
                }
            }
        }
        self.page(messages, start)
    }
}

/// A chat on the phone, and everything it asked its computer for.
struct Phone {
    core: ChatCore,
    now: f64,
    asked: Vec<(u64, Value)>,
    subscribed: Vec<u32>,
    saved: Option<String>,
}

impl Phone {
    fn open(first: Option<u32>, saved: Option<String>) -> Self {
        Self::open_where_left(first, saved, false)
    }

    /// `up`: the screen says at once that the reader left off further up.
    fn open_where_left(first: Option<u32>, saved: Option<String>, up: bool) -> Self {
        let mut phone = Self {
            core: ChatCore::new(),
            now: T0,
            asked: Vec::new(),
            subscribed: Vec::new(),
            saved: saved.clone(),
        };
        let start = StartConfig {
            project_id: "project-1".into(),
            session_id: "session-1".into(),
            retained_key: "[\"local\",\"project-1\",\"session-1\"]".into(),
            last_rows_first: first,
            ..Default::default()
        };
        phone.event(Event::Start(Box::new(start)));
        if up {
            phone.act(json!({"type": "readerPlace", "up": true}));
        }
        phone.event(Event::ComposerBootRead(Box::default()));
        phone.event(Event::RetainedSnapshotLoaded { value: saved });
        phone
    }

    fn event(&mut self, event: Event) {
        let mut pending = vec![event];
        while let Some(event) = pending.pop() {
            let context = ChatContext {
                now_ms: self.now,
                ..Default::default()
            };
            for effect in self.core.handle(event, context) {
                match effect {
                    Effect::ReadStorage { key } => {
                        pending.push(Event::StorageLoaded { key, value: None })
                    }
                    Effect::ReadStorageBatch { keys } => pending.extend(
                        keys.into_iter()
                            .map(|key| Event::StorageLoaded { key, value: None }),
                    ),
                    Effect::WriteRetainedSnapshot { value } => self.saved = value,
                    Effect::Subscribe { limit, .. } => self.subscribed.push(limit),
                    Effect::SendRpc {
                        request_id,
                        method,
                        params,
                    } if serde_json::to_value(&method).unwrap() == "readSessionChat" => {
                        self.asked.push((request_id, *params));
                    }
                    _ => {}
                }
            }
        }
    }

    fn act(&mut self, action: Value) {
        let action: UserAction = serde_json::from_value(action).unwrap();
        self.event(Event::Action(Box::new(action)));
    }

    /// Answers the oldest open read.
    fn answer(&mut self, computer: &Computer) -> Value {
        let (request_id, params) = self.asked.remove(0);
        let result = computer.read(&params);
        self.event(Event::RpcSettled {
            request_id,
            outcome: Box::new(RpcOutcome::Ok { result }),
        });
        params
    }

    fn answer_all(&mut self, computer: &Computer) -> Vec<Value> {
        let mut answered = Vec::new();
        while !self.asked.is_empty() {
            answered.push(self.answer(computer));
            assert!(answered.len() < 40, "it never ends: {answered:?}");
        }
        answered
    }

    fn snapshot(&mut self, computer: &Computer, limit: usize) {
        let mut frame = computer.tail(limit);
        frame["projectId"] = json!("project-1");
        frame["sessionId"] = json!("session-1");
        frame["serverId"] = json!("server-1");
        frame["protocolVersion"] = json!(1);
        let frame: ChatSnapshotFrame = serde_json::from_value(frame).unwrap();
        self.event(Event::Frame(Box::new(ChatFrame::Snapshot(Box::new(frame)))));
    }

    fn wait(&mut self, ms: f64) {
        self.now += ms;
        self.event(Event::Tick);
    }

    fn rows(&self) -> Vec<String> {
        self.core
            .state()
            .messages
            .list
            .iter()
            .map(|row| row.id.clone())
            .collect()
    }

    /// The rows with what each holds back, which tells a folded turn from a whole one.
    fn window(&self) -> Vec<(String, u64)> {
        let held = |row: &ghostex_gx_chat_core::state::ChatRow| {
            row.deferred_work
                .as_ref()
                .map_or(0, |work| work.message_count)
        };
        self.core
            .state()
            .messages
            .list
            .iter()
            .map(|row| (row.id.clone(), held(row)))
            .collect()
    }

    /// What stands in the list, top to bottom: rows with words, a line for the calls between them, and a
    /// finished turn's line with its reply under it.
    fn drawn(&self, computer: &Computer) -> Vec<String> {
        let mut drawn = Vec::new();
        for item in self.core.state().transcript_view.items.iter() {
            match item {
                TranscriptItem::Message { message } => {
                    let id = message["id"].as_str().unwrap();
                    drawn.push(if computer.is_call(id) {
                        "calls".to_string()
                    } else {
                        format!("row {id}")
                    });
                }
                TranscriptItem::CompletedWork { final_message, .. } => {
                    drawn.push("a finished turn's line".to_string());
                    if let Some(reply) = final_message {
                        drawn.push(format!("reply {}", reply["id"].as_str().unwrap()));
                    }
                }
                other => panic!("{other:?}"),
            }
        }
        drawn
    }

    fn owed(&self) -> bool {
        self.core.state().messages.older.owed
    }

    fn fail(&mut self) {
        let (request_id, _) = self.asked.remove(0);
        self.event(Event::RpcSettled {
            request_id,
            outcome: Box::new(RpcOutcome::Err {
                code: Some("unreachable".into()),
                message: "no".into(),
                endpoint: None,
            }),
        });
    }

    /// Everything the app draws, and what `change` changes of it.
    fn changes(&mut self, change: impl FnOnce(&mut Self)) -> Vec<&'static str> {
        // The upper rows are worked in right after the others, whatever comes next.
        while self.core.state().transcript_view.has_pending_backfill() {
            self.event(Event::Tick);
        }
        let drawn = self.core.frame(0).revision;
        // By what they hold: in every app a finished turn is a new item whenever a window comes, with nothing
        // new in it (`FrameParts::item_identities`).
        let items = |phone: &Self| {
            let items = &*phone.core.state().transcript_view.items;
            serde_json::to_value(items).unwrap()
        };
        let list = items(self);
        let document = |phone: &Self| serde_json::to_value(phone.core.document()).unwrap();
        let before = document(self);
        change(self);
        let after = self.core.frame(drawn);
        let mut changed = Vec::new();
        if items(self) != list {
            changed.push("rows");
        }
        if after.minimap.is_some() {
            changed.push("minimap");
        }
        if document(self) != before {
            changed.push("document");
        }
        changed
    }

    /// Whether the message `id` is drawn with Copy reference.
    fn can_be_referred_to(&self, id: &str) -> bool {
        let items = serde_json::to_value(&*self.core.state().transcript_view.items).unwrap();
        fn find<'a>(value: &'a Value, id: &str) -> Option<&'a Value> {
            match value {
                Value::Object(map) if map.get("id").is_some_and(|own| own == id) => Some(value)
                    .filter(|_| map.contains_key("referenceLink"))
                    .or_else(|| map.values().find_map(|inner| find(inner, id))),
                Value::Object(map) => map.values().find_map(|inner| find(inner, id)),
                Value::Array(all) => all.iter().find_map(|inner| find(inner, id)),
                _ => None,
            }
        }
        find(&items, id).is_some()
    }

    /// The numbers the saved copy has, by row.
    fn saved_number(&self, id: &str) -> Value {
        let saved: Value =
            serde_json::from_str(self.saved.as_deref().expect("a saved copy")).unwrap();
        let rows = saved["snapshot"]["messages"].as_array().expect("its rows");
        let row = rows.iter().find(|row| row["id"] == id);
        row.map_or(Value::Null, |row| row["messageNumber"].clone())
    }

    fn saved_rows(&self) -> Vec<String> {
        let saved: Value =
            serde_json::from_str(self.saved.as_deref().expect("a saved copy")).unwrap();
        let rows = saved["snapshot"]["messages"].as_array().expect("its rows");
        rows.iter()
            .map(|row| row["id"].as_str().unwrap().to_string())
            .collect()
    }
}

/// How many rows of the chat a saved copy stands for: a folded turn stands for the ones it holds back.
fn reach(saved: &Option<String>) -> u64 {
    let saved: Value = serde_json::from_str(saved.as_deref().expect("a saved copy")).unwrap();
    let rows = saved["snapshot"]["messages"].as_array().expect("its rows");
    rows.iter()
        .map(|row| 1 + row["deferredWork"]["messageCount"].as_u64().unwrap_or(0))
        .sum()
}

/// The same chat as an app without the switch has it.
fn at_once(computer: &Computer) -> Phone {
    let mut phone = Phone::open(None, None);
    phone.answer(computer);
    phone
}

fn short() -> Phone {
    Phone::open(Some(FIRST as u32), None)
}

const CHATS: [&[usize]; 6] = [
    &[
        5, 8, 3, 12, 6, 9, 30, 4, 7, 22, 15, 3, 60, 10, 5, 90, 20, 8, 6, 12,
    ],
    &[10, 20, 100],
    &[10, 20, 30, 250],
    &[40, 700],
    &[3, 4, 5],
    &[150, 1, 1, 1, 200, 45, 39],
];

#[test]
fn without_the_switch_nothing_is_asked_otherwise() {
    let computer = Computer::new(CHATS[0]);
    let mut phone = Phone::open(None, None);
    assert_eq!(phone.subscribed, [300]);
    assert_eq!(phone.answer(&computer)["limit"], 300);
    assert!(!phone.owed());
    let document = serde_json::to_value(phone.core.document()).unwrap();
    assert!(document.get("olderRowsOwed").is_none());
}

#[test]
fn the_last_rows_show_first_and_the_window_ends_up_as_one_read_of_it() {
    for turns in CHATS {
        let computer = Computer::new(turns);
        let mut phone = short();
        assert_eq!(phone.subscribed, [FIRST as u32]);
        assert_eq!(phone.answer(&computer)["limit"], FIRST);
        let whole_chat = computer.rows.len() <= FIRST;
        assert_eq!(phone.owed(), !whole_chat, "{turns:?}");
        // The newest row stands there before anything older was asked for.
        assert_eq!(
            phone.rows().last(),
            Some(
                &computer.rows.last().unwrap()["id"]
                    .as_str()
                    .unwrap()
                    .to_string()
            )
        );
        phone.act(json!({"type": "loadOlder"}));
        let pages = phone.answer_all(&computer);
        assert!(!phone.owed(), "{turns:?}");
        for page in &pages {
            assert!(page["limit"].as_u64().unwrap() <= 60, "{page}");
        }
        let all = at_once(&computer).window();
        let got = phone.window();
        // A page by turns goes on to the turn's prompt, so there can be a few more rows above.
        let shared = got.iter().position(|row| all.contains(row)).unwrap();
        let first = all.iter().position(|row| *row == got[shared]).unwrap();
        // What one read begins with in the middle of an older turn is that whole turn here.
        assert!(
            all[..first]
                .iter()
                .all(|(id, _)| !id.contains('-') || !computer_has_whole(&all, id)),
            "{turns:?}"
        );
        assert_eq!(got[shared..], all[first..], "{turns:?}");
    }
}

/// Whether the window has the prompt of this row's turn.
fn computer_has_whole(window: &[(String, u64)], id: &str) -> bool {
    let turn = id.split('-').next().unwrap();
    window.iter().any(|(other, _)| other == turn)
}

#[test]
fn nothing_below_moves_while_older_rows_come() {
    let computer = Computer::new(CHATS[3]);
    let mut phone = short();
    phone.answer(&computer);
    phone.act(json!({"type": "loadOlder"}));
    let shown = phone.rows();
    let newest = &shown[shown.len() - FIRST..];
    while !phone.asked.is_empty() {
        phone.answer(&computer);
        let rows = phone.rows();
        assert_eq!(&rows[rows.len() - FIRST..], newest);
        let mut once = rows.clone();
        once.sort();
        once.dedup();
        assert_eq!(once.len(), rows.len(), "a row is there twice");
    }
}

/// The last rows are often the end of a turn. A finished one is a line and its reply, whether what was asked
/// is there yet or not.
#[test]
fn nothing_drawn_moves_while_older_rows_come() {
    for turns in CHATS {
        for working in [false, true] {
            let mut computer = Computer::new(turns);
            computer.working = working;
            let mut phone = short();
            phone.answer(&computer);
            phone.act(json!({"type": "loadOlder"}));
            let mut shown = phone.drawn(&computer);
            assert!(!shown.is_empty(), "{turns:?}");
            let line = phone.core.state().transcript_view.worked_line.is_some();
            assert_eq!(line, !working, "{turns:?}");
            while !phone.asked.is_empty() {
                let page = phone.answer(&computer);
                let now = phone.drawn(&computer);
                assert!(
                    now.ends_with(&shown),
                    "{turns:?}, working {working}, {page}: {shown:#?} became {now:#?}"
                );
                shown = now;
                let still = phone.core.state().transcript_view.worked_line.is_some();
                assert_eq!(still, line, "{turns:?}: the line below the list");
            }
            assert!(!phone.owed(), "{turns:?}");
        }
    }
}

#[test]
fn the_end_of_a_long_turn_is_drawn_as_the_whole_turn_will_be() {
    let mut computer = Computer::new(&[10, 20, 100]);
    let mut phone = short();
    phone.answer(&computer);
    assert_eq!(
        phone.drawn(&computer),
        ["a finished turn's line", "reply t2-100"]
    );
    // While the agent works nothing is folded into a finished turn.
    computer.working = true;
    let mut phone = short();
    phone.answer(&computer);
    assert_eq!(phone.drawn(&computer), ["calls", "row t2-100"]);
}

#[test]
fn what_opens_the_turn_comes_by_itself() {
    let computer = Computer::new(&[10, 20, 100]);
    let mut phone = short();
    phone.answer(&computer);
    let page = phone.answer(&computer);
    assert_eq!(
        (&page["historyMode"], &page["limit"]),
        (&json!("turns"), &json!(1))
    );
    assert!(phone.rows().contains(&"t2".to_string()));
    // And nothing else, until somebody wants it.
    assert!(phone.asked.is_empty() && phone.owed());
}

#[test]
fn a_saved_copy_stays_above_the_last_rows_and_is_confirmed() {
    let mut computer = Computer::new(CHATS[0]);
    let mut before = at_once(&computer);
    before.wait(60_000.0);
    let saved = before.saved.clone();
    let there = before.rows();
    for id in ["new-1", "new-2"] {
        let place = computer.rows.len() * 100 + 100;
        computer.rows.push(
            json!({"id": id, "role": "assistant", "byteOffset": place, "source": "transcript",
            "blocks": [{"type": "text", "text": id}]}),
        );
    }
    let mut phone = Phone::open(Some(FIRST as u32), saved);
    assert_eq!(phone.rows(), there);
    phone.answer(&computer);
    let rows = phone.rows();
    assert_eq!(rows.last().unwrap(), "new-2");
    assert_eq!(rows[0], there[0], "the saved rows above stay");
    assert!(phone.owed(), "they are as old as the copy");
    phone.act(json!({"type": "loadOlder"}));
    phone.answer_all(&computer);
    assert!(!phone.owed());
    phone.wait(60_000.0);
    assert!(reach(&phone.saved) >= reach(&before.saved));
}

#[test]
fn the_saved_copy_never_gets_shorter_by_opening_a_chat() {
    let computer = Computer::new(CHATS[0]);
    let mut before = at_once(&computer);
    before.wait(60_000.0);
    let long = before.saved_rows();
    // So much is new that the last rows don't reach the copy.
    let mut later = Computer::new(CHATS[0]);
    let more = Computer::new(&[10, 30, 90, 20]);
    let offset = later.rows.len() as u64 * 100;
    for mut row in more.rows {
        row["id"] = json!(format!("later-{}", row["id"].as_str().unwrap()));
        row["byteOffset"] = json!(row["byteOffset"].as_u64().unwrap() + offset);
        later.rows.push(row);
    }
    let mut phone = Phone::open(Some(FIRST as u32), before.saved.clone());
    phone.answer(&later);
    phone.wait(60_000.0);
    assert_eq!(
        phone.saved_rows(),
        long,
        "the short window is not written over it"
    );
    phone.act(json!({"type": "loadOlder"}));
    phone.answer_all(&later);
    phone.wait(60_000.0);
    assert!(phone
        .saved_rows()
        .iter()
        .any(|id| id.starts_with("later-t0")));
    assert!(reach(&phone.saved) >= reach(&before.saved));
}

#[test]
fn a_reader_further_up_keeps_the_saved_rows_until_the_others_are_in() {
    let computer = Computer::new(&[12; 30]);
    let mut before = at_once(&computer);
    before.wait(60_000.0);
    let there = before.rows();
    let later = Computer::new(&[12; 36]);
    for (up, at_once) in [(false, false), (true, false), (true, true)] {
        let saved = before.saved.clone();
        let mut phone = Phone::open_where_left(Some(FIRST as u32), saved, at_once);
        if !at_once {
            phone.act(json!({"type": "readerPlace", "up": up}));
        }
        phone.answer(&later);
        assert_eq!(phone.rows().starts_with(&there), up);
        phone.act(json!({"type": "loadOlder"}));
        let place = there[there.len() / 2].clone();
        while !phone.asked.is_empty() {
            phone.answer(&later);
            assert!(
                !up || phone.rows().contains(&place),
                "the row the reader is at is gone"
            );
        }
        let turns: Vec<String> = phone
            .rows()
            .into_iter()
            .filter(|id| !id.contains('-'))
            .collect();
        let first: usize = turns[0][1..].parse().unwrap();
        let all: Vec<String> = (first..36).map(|turn| format!("t{turn}")).collect();
        assert_eq!(turns, all, "no turn is missing in between");
    }
}

#[test]
fn a_later_short_window_throws_nothing_away() {
    let mut computer = Computer::new(CHATS[0]);
    let mut phone = short();
    phone.answer(&computer);
    phone.act(json!({"type": "loadOlder"}));
    phone.answer_all(&computer);
    let all = phone.window();
    // Another app opened the chat: everybody gets the follower's window in a new generation.
    computer.epoch += 1;
    phone.snapshot(&computer, FIRST);
    assert_eq!(phone.window(), all);
    assert!(!phone.owed());
    assert!(phone.asked.is_empty());
}

#[test]
fn a_computer_that_sends_the_whole_window_owes_nothing() {
    let computer = Computer::new(CHATS[3]);
    let mut phone = short();
    phone.snapshot(&computer, 300);
    assert!(!phone.owed());
    assert_eq!(phone.rows().len(), 300);
}

#[test]
fn a_window_that_comes_while_a_page_is_on_its_way_does_not_mix_with_it() {
    let mut computer = Computer::new(CHATS[3]);
    let mut phone = short();
    phone.answer(&computer);
    phone.act(json!({"type": "loadOlder"}));
    phone.answer(&computer);
    phone.answer(&computer);
    computer.epoch += 1;
    phone.snapshot(&computer, FIRST);
    phone.answer_all(&computer);
    phone.act(json!({"type": "loadOlder"}));
    phone.answer_all(&computer);
    assert!(!phone.owed());
    let work: Vec<usize> = phone
        .rows()
        .iter()
        .filter_map(|id| id.strip_prefix("t1-")?.parse().ok())
        .collect();
    assert!(
        work.windows(2).all(|pair| pair[1] == pair[0] + 1),
        "{work:?}"
    );
    assert!(work.len() >= 299);
}

/// A computer where nobody has the chat open sends its last rows up to two times more. The page that is on
/// its way meanwhile counts, and is not loaded a second time.
#[test]
fn the_same_rows_once_more_do_not_send_a_page_back() {
    for turns in CHATS {
        let computer = Computer::new(turns);
        let mut once = short();
        once.answer(&computer);
        once.act(json!({"type": "loadOlder"}));
        let pages = once.answer_all(&computer);

        let mut again = computer.clone();
        (again.epoch, again.seq) = (0, 0);
        let mut phone = short();
        phone.answer(&again);
        phone.act(json!({"type": "loadOlder"}));
        (again.epoch, again.seq) = (7, 1);
        let mut asked = Vec::new();
        while !phone.asked.is_empty() {
            phone.snapshot(&again, FIRST);
            again.seq += 1;
            asked.push(phone.answer(&again));
            assert!(asked.len() < 40, "{turns:?}: it never ends: {asked:?}");
        }
        assert_eq!(asked, pages, "{turns:?}");
        assert_eq!(phone.window(), once.window(), "{turns:?}");
        assert!(!phone.owed(), "{turns:?}");
    }
}

#[test]
fn scrolling_up_says_it_loads_and_gets_the_window_first() {
    let computer = Computer::new(&[12; 60]);
    let mut phone = short();
    phone.answer(&computer);
    phone.act(json!({"type": "loadEarlier"}));
    assert!(phone.core.state().messages.loading_earlier);
    phone.answer_all(&computer);
    assert!(!phone.core.state().messages.loading_earlier);
    assert!(!phone.owed());
    let window = phone.rows().len();
    // From here on it is paged as ever.
    phone.act(json!({"type": "loadEarlier"}));
    assert_eq!(phone.answer(&computer)["limit"], 200);
    assert!(phone.rows().len() > window);
}

#[test]
fn a_page_that_fails_is_asked_again_and_then_rests() {
    let computer = Computer::new(CHATS[3]);
    let mut phone = short();
    phone.answer(&computer);
    phone.answer(&computer);
    phone.act(json!({"type": "loadEarlier"}));
    let mut tries = 0;
    for _ in 0..40 {
        if !phone.asked.is_empty() {
            tries += 1;
            phone.fail();
        }
        phone.wait(2_000.0);
    }
    assert_eq!(tries, 4);
    assert!(
        !phone.core.state().messages.loading_earlier,
        "the spinner ends"
    );
    assert!(phone.owed());
    phone.act(json!({"type": "loadEarlier"}));
    phone.answer_all(&computer);
    assert!(!phone.owed());
    assert_eq!(ActionKind::LoadOlder.as_str(), "loadOlder");
}

#[test]
fn a_reader_who_goes_up_gets_the_rest() {
    let computer = Computer::new(CHATS[0]);
    let mut phone = short();
    phone.answer(&computer);
    phone.answer_all(&computer);
    assert!(phone.owed(), "nobody needed it so far");
    phone.act(json!({"type": "readerPlace", "up": true}));
    phone.answer_all(&computer);
    assert!(!phone.owed());
}

#[test]
fn a_search_looks_through_the_whole_window() {
    let computer = Computer::new(CHATS[0]);
    let mut phone = short();
    // As from the session search: before anything is there.
    phone.act(json!({"type": "searchOpen", "query": "Answer"}));
    phone.answer(&computer);
    phone.answer_all(&computer);
    assert!(!phone.owed());
}

#[test]
fn a_message_from_before_is_found_above_the_last_rows() {
    let mut computer = Computer::new(&[10, 20, 30]);
    let mut before = at_once(&computer);
    before.act(
        json!({"type": "send", "text": "And one more thing", "sendRequestId": "send-1",
        "draftVersion": {"draftId": "draft-1", "revision": 1}}),
    );
    // Long enough for the copy, and not so long that it counts as never recorded.
    before.wait(5_000.0);
    let saved = before.saved.clone().unwrap();
    assert!(
        saved.contains("And one more thing"),
        "the copy keeps the message"
    );
    // It was recorded in the middle of the turn, and much came after it.
    for at in 0..90 {
        let place = computer.rows.len() * 100 + 100;
        let (role, text) = if at == 0 {
            ("user", "And one more thing")
        } else {
            ("assistant", "more")
        };
        computer.rows.push(
            json!({"id": format!("more-{at}"), "role": role, "byteOffset": place,
            "timestamp": T0 as i64 + 60_000 + place as i64, "source": "transcript",
            "blocks": [{"type": "text", "text": text}]}),
        );
    }
    let mut phone = Phone::open(Some(FIRST as u32), Some(saved));
    phone.now += 120_000.0;
    phone.answer(&computer);
    phone.answer_all(&computer);
    let state = phone.core.state();
    assert!(state.pending.sends.is_empty(), "{:?}", state.pending.sends);
}

/// Released computers know no place in a chat that nobody has open, and send its last rows once more
/// (`session/reads.rs`).
#[test]
fn the_same_rows_once_more_change_nothing_on_the_screen() {
    for turns in CHATS {
        let mut computer = Computer::new(turns);
        (computer.epoch, computer.seq) = (0, 0);
        let mut phone = short();
        phone.answer(&computer);
        (computer.epoch, computer.seq) = (7, 1);
        let changed = phone.changes(|phone| phone.snapshot(&computer, FIRST));
        assert!(changed.is_empty(), "{turns:?}: {changed:?}");
        // What was on its way then comes all the same, and the window gets whole.
        phone.answer_all(&computer);
        let newest = turns.len() - 1;
        assert!(phone.rows().contains(&format!("t{newest}")), "{turns:?}");
        phone.act(json!({"type": "loadOlder"}));
        phone.answer_all(&computer);
        assert!(!phone.owed(), "{turns:?}");
        let changed = phone.changes(|phone| phone.snapshot(&computer, FIRST));
        assert!(changed.is_empty(), "{turns:?}: {changed:?}");
    }
}

/// Somebody opens the chat on the computer: everybody gets its whole window in a new generation.
#[test]
fn the_whole_window_that_comes_meanwhile_moves_nothing_below() {
    for turns in CHATS {
        for (up, pages) in [(false, 0), (true, 0), (true, 2), (false, 40)] {
            let mut computer = Computer::new(turns);
            let mut phone = short();
            phone.answer(&computer);
            phone.act(json!({"type": "readerPlace", "up": up}));
            if pages > 0 {
                phone.act(json!({"type": "loadOlder"}));
            }
            for _ in 0..pages {
                if !phone.asked.is_empty() {
                    phone.answer(&computer);
                }
            }
            let shown = phone.window();
            // The end of an older turn is folded into it, whoever brings it.
            let first = shown
                .iter()
                .position(|(id, _)| !id.contains('-'))
                .unwrap_or(0);
            // The app of today, with the chat as whole as it gets.
            let mut without = at_once(&computer);
            without.answer_all(&computer);
            computer.epoch += 1;
            for phone in [&mut phone, &mut without] {
                phone.snapshot(&computer, 300);
            }
            assert!(!phone.owed(), "{turns:?}");
            let now = phone.window();
            assert_eq!(now, without.window(), "{turns:?} {up} {pages}");
            // Both apps fill up the turn this window begins in once more. All below it stays as it is.
            let turn = |(id, _): &(String, u64)| -> usize {
                id[1..].split('-').next().unwrap().parse().unwrap()
            };
            let begins = now[0].0.contains('-').then(|| turn(&now[0]));
            // The newest one is shown row for row: its first row only counts the steps that are still to come.
            let newest = format!("t{}", turns.len() - 1);
            let uncounted = |rows: &[(String, u64)]| -> Vec<(String, u64)> {
                let count = |(id, held): &(String, u64)| if *id == newest { 0 } else { *held };
                rows.iter().map(|row| (row.0.clone(), count(row))).collect()
            };
            let (shown, now) = (uncounted(&shown), uncounted(&now));
            let prompt = shown.iter().position(|(id, _)| *id == newest);
            let end = match begins {
                // This window begins in the newest turn, without its first row.
                Some(begins) if begins == turns.len() - 1 => {
                    let at = shown.iter().position(|row| *row == now[0]);
                    at.unwrap_or(prompt.map_or(0, |at| at + 1))
                }
                _ => {
                    let below = |row| begins.is_none_or(|begins| turn(row) > begins);
                    let at = shown[first..].iter().position(below);
                    let at = first + at.expect("a turn below");
                    // Down to what was asked last. What is missing below it comes in between.
                    let above = &shown[at..prompt.map_or(at, |at| at + 1)];
                    assert!(
                        above.is_empty() || now.windows(above.len()).any(|rows| rows == above),
                        "{turns:?} {up} {pages}: {above:?} became {now:?}"
                    );
                    at + above.len()
                }
            };
            assert!(
                end < shown.len() && now.ends_with(&shown[end..]),
                "{turns:?} {up} {pages}: {shown:?} became {now:?}"
            );
            // Nothing that was on its way for the short window is mixed in: only what that app gets too, the
            // start of the turn its window begins in.
            phone.answer_all(&computer);
            without.answer_all(&computer);
            assert_eq!(phone.window(), without.window(), "{turns:?} {up} {pages}");
        }
    }
}

/// A coordinator's turn of hours: its end shows, and its start is there for whoever goes up.
#[test]
fn a_newest_turn_longer_than_the_window_is_there_from_end_to_start() {
    let computer = Computer::new(&[10, 20, 700]);
    let up = |phone: &mut Phone| {
        for _ in 0..40 {
            phone.answer_all(&computer);
            if !phone.core.document().has_more {
                break;
            }
            phone.act(json!({"type": "loadEarlier"}));
        }
    };
    let mut phone = short();
    phone.answer(&computer);
    assert_eq!(phone.rows().last().unwrap(), "t2-700");
    phone.answer(&computer);
    assert_eq!(phone.rows()[0], "t2", "what was asked stands above its end");
    let mut before = at_once(&computer);
    up(&mut phone);
    up(&mut before);
    let all = phone.rows();
    for id in ["t0", "t1", "t2", "t2-1", "t2-350", "t2-700"] {
        assert_eq!(
            all.contains(&id.to_string()),
            before.rows().contains(&id.to_string()),
            "{id}"
        );
    }
    assert!(all.contains(&"t2".to_string()));
    let mut once = all.clone();
    once.sort();
    once.dedup();
    assert_eq!(once.len(), all.len(), "a row is there twice");
}

#[test]
fn a_connection_that_drops_before_the_older_rows_leaves_no_gap() {
    let computer = Computer::new(&[12; 30]);
    // More than the last rows came while it was away.
    let later = Computer::new(&[12; 36]);
    for (up, pages) in [(false, 0), (true, 0), (false, 1), (true, 1)] {
        let mut phone = short();
        phone.answer(&computer);
        phone.act(json!({"type": "readerPlace", "up": up}));
        phone.act(json!({"type": "loadOlder"}));
        for _ in 0..pages {
            phone.answer(&computer);
        }
        phone.fail();
        let mut back = later.clone();
        back.epoch += 1;
        phone.snapshot(&back, FIRST);
        phone.act(json!({"type": "loadOlder"}));
        phone.answer_all(&back);
        assert!(!phone.owed(), "{up} {pages}");
        let turns: Vec<usize> = phone
            .rows()
            .iter()
            .filter_map(|id| id.strip_prefix('t')?.parse().ok())
            .collect();
        assert_eq!(turns.last(), Some(&35));
        assert!(
            turns.windows(2).all(|pair| pair[1] == pair[0] + 1),
            "{up} {pages}: {turns:?}"
        );
        assert!(turns.len() >= 20, "{up} {pages}: {turns:?}");
    }
}

/// A chat never opened before whose newest turn is longer than the first rows, over a line on which the rest
/// isn't asked for: what opens the turn is there, and the computer is still giving out the numbers.
fn opened_before_the_numbers(computer: &Computer) -> Phone {
    let bare = computer.without_numbers();
    let mut phone = short();
    phone.answer(&bare);
    phone.answer(&bare);
    assert!(phone.rows().contains(&"t2".to_string()) && phone.owed());
    phone
}

#[test]
fn a_page_without_its_numbers_gets_them_by_itself() {
    let computer = Computer::new(&[10, 20, 100]);
    // The window of the last rows comes once more with the numbers, or not at all: none of its rows has one.
    for once_more in [true, false] {
        let mut phone = opened_before_the_numbers(&computer);
        if once_more {
            phone.snapshot(&computer, FIRST);
        }
        assert!(!phone.can_be_referred_to("t2") && phone.asked.is_empty());
        let (rows, drawn) = (phone.window(), phone.drawn(&computer));
        phone.wait(2_000.0);
        let page = phone.answer(&computer);
        assert_eq!(
            (&page["historyMode"], &page["limit"]),
            (&json!("turns"), &json!(1))
        );
        assert!(phone.can_be_referred_to("t2"), "once more: {once_more}");
        assert_eq!((phone.window(), phone.drawn(&computer)), (rows, drawn));
        // And that was all of it.
        phone.wait(60_000.0);
        assert!(phone.asked.is_empty() && phone.owed());
    }
}

#[test]
fn a_chat_from_before_the_numbers_asks_for_one_page_more() {
    let bare = Computer::new(CHATS[0]).without_numbers();
    let mut phone = short();
    phone.act(json!({"type": "loadOlder"}));
    phone.answer_all(&bare);
    phone.act(json!({"type": "loadOlder"}));
    phone.answer_all(&bare);
    assert!(!phone.owed());
    let mut more = 0;
    for _ in 0..30 {
        phone.wait(2_000.0);
        more += phone.answer_all(&bare).len();
    }
    assert_eq!(more, 1);
}

#[test]
fn every_page_that_came_too_early_gets_its_numbers() {
    let computer = Computer::new(CHATS[0]);
    let bare = computer.without_numbers();
    let mut phone = short();
    phone.answer(&bare);
    phone.act(json!({"type": "loadOlder"}));
    phone.answer_all(&bare);
    assert!(!phone.owed());
    phone.snapshot(&computer, FIRST);
    let missing = |phone: &Phone| {
        let list = &phone.core.state().messages.list;
        let prompts = list.iter().filter(|row| !row.id.contains('-'));
        prompts.filter(|row| row.message_number.is_none()).count()
    };
    assert!(missing(&phone) > 0);
    phone.wait(2_000.0);
    phone.answer_all(&computer);
    assert_eq!(missing(&phone), 0);
    phone.wait(60_000.0);
    assert!(phone.asked.is_empty());
    let oldest = phone.rows().into_iter().find(|id| !id.contains('-'));
    assert!(phone.saved_number(&oldest.unwrap()).is_u64());
}

#[test]
fn numbers_that_came_with_a_later_page_are_not_asked_for() {
    let computer = Computer::new(&[10, 20, 100]);
    let mut phone = opened_before_the_numbers(&computer);
    phone.act(json!({"type": "loadOlder"}));
    phone.answer_all(&computer);
    assert!(!phone.owed() && phone.can_be_referred_to("t2"));
    phone.wait(60_000.0);
    assert!(phone.asked.is_empty());
}

#[test]
fn a_read_for_the_numbers_that_fails_is_tried_a_few_times() {
    let computer = Computer::new(&[10, 20, 100]);
    let mut phone = opened_before_the_numbers(&computer);
    let mut tries = 0;
    for _ in 0..60 {
        phone.wait(2_000.0);
        if !phone.asked.is_empty() {
            tries += 1;
            phone.fail();
        }
    }
    assert_eq!(tries, 3);
    assert!(phone.rows().contains(&"t2".to_string()) && phone.owed());
}
