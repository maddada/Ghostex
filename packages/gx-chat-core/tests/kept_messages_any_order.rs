//! Messages sent from a phone whose computer comes and goes, in thousands of random orders: every
//! message reaches the agent once, in its order, and none is lost, whatever breaks off and whenever
//! the app is closed (`session/computer.rs`, `composer/unsend.rs`, `composer/arrived.rs`).
//!
//! [`World`] plays a phone (its chat core, its storage, its host's habits), the person, the network,
//! the computer with its send ledger (server/src/session_chat_send_requests.rs) and held copies
//! (server/src/server/held_answers.rs), and sometimes another computer that holds messages
//! (server/src/connected_computers/held_sends.rs). Each seed is one story.
//!
//! `KEPT_SEEDS=20000` tries more of them, `KEPT_SEED=17` tells one in full.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use ghostex_gx_chat_core::session::computer::SessionComputer;
use ghostex_gx_chat_core::{
    ChatContext, ChatCore, ChatRpcMethod, ComposerBootRead, Effect, Event, RpcOutcome, StartConfig,
    StorageKey, StorageRecord, TranscriptItem, UserAction,
};
use serde_json::{json, Value};

const T0: f64 = 1_798_700_400_000.0;
const SECOND: f64 = 1_000.0;
/// `SEND_WAIT_MS` in apps/mobile/app/src/chat/rust/computer.ts.
const SEND_WAIT: f64 = 15.0 * SECOND;
const MINUTE: f64 = 60.0 * SECOND;
const HOUR: f64 = 60.0 * MINUTE;
const SESSION_KEY: &str = "remote-pc:project-1:session-1";
/// How long the phone keeps a message (`KEPT_FOR_MS` in `session/computer.rs`).
const KEPT_FOR: f64 = 24.0 * HOUR - 5.0 * MINUTE;
/// How long gxserver remembers an id.
const LEDGER: f64 = 24.0 * HOUR;
/// The person hears that the agent has a message they took back, or may have it.
const TOLD: [&str; 2] = ["may already have this message", "already has this message"];

/// Stories that went wrong once, each for a reason of its own. They go on being told here as long as
/// the world below rolls its dice the same way.
const ONCE_WRONG: [u64; 9] = [2818, 4485, 5789, 7341, 8573, 9512, 10820, 19207, 19736];

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }

    fn between(&mut self, from: f64, to: f64) -> f64 {
        from + (to - from) * ((self.next() % 1_000_000) as f64 / 1_000_000.0)
    }

    fn below(&mut self, count: usize) -> usize {
        (self.next() % count as u64) as usize
    }
}

/// What the person does.
#[derive(Clone, Copy, Debug)]
enum Act {
    Send,
    Stash,
    Cancel,
    Retry,
}

#[derive(Clone, Debug)]
enum What {
    Person(Act),
    /// Enter, a moment after the words of the message were typed.
    Enter(usize),
    /// The words that came back on Cancel are sent again as they are, by the same run of the app.
    Again(u32, usize),
    Timer(u32, u64),
    /// The write at the head of the app's work reached the disk.
    Written(u32),
    Arrive(usize),
    Hear(usize, Box<RpcOutcome>),
    Typed(String, u64),
    CopyOut(String, u64),
    HolderLooks,
    Computer(bool),
    Network(bool),
    /// The app's own look at whether the computer is there, and whether it looks again later.
    Look(u32, bool),
    /// The phone's connection to it was made anew.
    Sign(u32),
    Restart,
    Leave,
    /// The phone is put away for that long, with the app still open.
    Sleep(f64),
    Wake(u32),
    Kill,
    Open,
}

struct Call {
    run: u32,
    request_id: u64,
    method: ChatRpcMethod,
    params: Value,
    heard: bool,
    /// It waits on the phone for a connection.
    waiting: bool,
    answer_lost: bool,
}

enum Waiter {
    Call(usize),
    Held(String),
}

enum Entry {
    Sending {
        epoch: u64,
        waiters: Vec<Waiter>,
        body: Value,
        paused: bool,
    },
    Sent,
    TakenBack,
    /// Cut off by a restart while it was typed.
    Interrupted {
        typed: bool,
    },
}

enum Copy {
    Waiting(u64, Value),
    Sent,
    Dropped(f64),
}

#[derive(Clone, Debug)]
struct Got {
    send_id: Option<String>,
    text: String,
    images: Value,
    paused: bool,
    at: f64,
}

#[derive(Default)]
struct Computer {
    ledger: BTreeMap<String, (Entry, f64)>,
    copies: BTreeMap<String, Copy>,
    agent: Vec<Got>,
    busy_until: f64,
    starting_until: f64,
}

#[derive(Clone)]
struct Held {
    id: String,
    text: String,
    images: Value,
    send_id: Option<String>,
    at: f64,
    sending: bool,
    returned: Option<String>,
}

struct App {
    core: ChatCore,
    computer: SessionComputer,
    events: VecDeque<Event>,
    todo: VecDeque<Effect>,
    answering: Option<u64>,
    writing: bool,
    timer: u64,
    /// The text field, and the draft version it stands under.
    field: String,
    version: (String, i64),
    came_back: Option<CameBack>,
}

/// What came back last and leads the field (`cameBack` in composer.ts on the phone).
struct CameBack {
    text: String,
    on_its_way: bool,
    /// The message that left the field meanwhile.
    sent: Option<String>,
}

struct Message {
    id: String,
    text: String,
    images: Value,
    stashed: bool,
    unsend: bool,
    sent_at: f64,
    /// Cancel was pressed on it.
    cancelled: bool,
    /// The app was closed afterwards, before that was on its record or after it was done with it.
    closed_on_cancel: bool,
    /// It was cancelled and sent again with the same words.
    again: bool,
    /// Its words were handed to the chat box.
    boxed: bool,
    /// The app was closed so soon after Enter that they are still there.
    stayed: bool,
    /// They came back to the chat box, and the person wrote something else there.
    read: bool,
}

/// Something that must not be so, for a look at whether the stories notice it.
#[derive(Clone, Copy, PartialEq)]
enum Fault {
    /// The computer types a message again that comes under the same id.
    TypesAgain,
    /// The phone's record of its messages never reaches the disk.
    NoRecord,
}

struct World {
    rng: Rng,
    fault: Option<Fault>,
    now: f64,
    agenda: Vec<(f64, u64, What)>,
    counter: u64,
    story: Vec<String>,
    computer: Computer,
    holder: Option<Vec<Held>>,
    computer_on: bool,
    /// The copies that were due while the computer was asleep.
    slept_through: Vec<(String, u64)>,
    network: bool,
    app: Option<App>,
    run: u32,
    /// The app is in the background until then, where nothing runs.
    asleep_until: f64,
    disk: BTreeMap<(String, String), String>,
    copy: Option<String>,
    calls: Vec<Call>,
    messages: Vec<Message>,
    toasts: Vec<String>,
    too_late: Vec<String>,
    /// Nothing breaks any more.
    calm: bool,
    unsend: bool,
    restarted: bool,
    /// The computer runs Ghostex 15.2.0, which types an id once as well, but does not refuse a
    /// message that was taken back.
    released: bool,
    ends_at: f64,
}

fn unreachable_error() -> Box<RpcOutcome> {
    refusal("unreachable")
}

fn refusal(code: &str) -> Box<RpcOutcome> {
    Box::new(RpcOutcome::Err {
        code: Some(code.to_string()),
        message: format!("the computer said {code}"),
        endpoint: None,
    })
}

fn ok(result: Value) -> Box<RpcOutcome> {
    Box::new(RpcOutcome::Ok { result })
}

fn action(value: Value) -> Event {
    let action: UserAction = serde_json::from_value(value).expect("the action parses");
    Event::Action(Box::new(action))
}

impl World {
    fn new(seed: u64, fault: Option<Fault>) -> Self {
        let mut rng = Rng(seed.wrapping_mul(0x2545_F491_4F6C_DD1D) ^ 0x5EED);
        let holder = rng.chance(30).then(Vec::new);
        let unsend = rng.chance(40);
        Self {
            fault,
            now: T0,
            agenda: Vec::new(),
            counter: 0,
            story: Vec::new(),
            computer: Computer::default(),
            holder,
            computer_on: true,
            slept_through: Vec::new(),
            network: true,
            app: None,
            run: 0,
            asleep_until: 0.0,
            disk: BTreeMap::new(),
            copy: None,
            calls: Vec::new(),
            messages: Vec::new(),
            toasts: Vec::new(),
            too_late: Vec::new(),
            calm: false,
            unsend,
            restarted: false,
            released: seed % 3 == 0,
            ends_at: f64::INFINITY,
            rng,
        }
    }

    fn tell(&mut self, line: impl std::fmt::Display) {
        let at = (self.now - T0) / SECOND;
        self.story.push(format!("{at:10.2}  {line}"));
    }

    fn later(&mut self, ms: f64, what: What) {
        self.counter += 1;
        self.agenda.push((self.now + ms, self.counter, what));
    }

    fn soon(&mut self, from: f64, to: f64, what: What) {
        let ms = self.rng.between(from, to);
        self.later(ms, what);
    }

    fn there(&self) -> bool {
        self.computer_on && self.network
    }

    /// Plays the agenda until `until`, or until it is empty.
    fn play(&mut self, until: f64) {
        for _ in 0..200_000 {
            let next = self
                .agenda
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
                .map(|(at, item)| (at, item.0));
            let Some((at, due)) = next else { break };
            if due > until {
                break;
            }
            let (due, order, what) = self.agenda.swap_remove(at);
            self.now = self.now.max(due);
            let of_the_app = matches!(
                what,
                What::Person(_)
                    | What::Enter(_)
                    | What::Timer(..)
                    | What::Written(_)
                    | What::Hear(..)
                    | What::Look(..)
                    | What::Sign(_)
            );
            if of_the_app && self.now < self.asleep_until {
                self.agenda.push((self.asleep_until, order, what));
                continue;
            }
            self.happen(what);
        }
        self.now = self.now.max(until);
    }

    fn happen(&mut self, what: What) {
        match what {
            What::Person(act) => self.person(act),
            What::Enter(message) => self.enter(message),
            What::Again(run, message) => self.again(run, message),
            What::Timer(run, number) => {
                if run == self.run && self.app.as_ref().is_some_and(|app| app.timer == number) {
                    self.drive(Event::Tick);
                }
            }
            What::Written(run) => {
                if run == self.run && self.app.is_some() {
                    self.written();
                }
            }
            What::Arrive(call) => self.arrive(call),
            What::Hear(call, outcome) => self.hear(call, outcome),
            What::Typed(id, epoch) => self.typed(&id, epoch),
            What::CopyOut(id, number) => self.copy_out(&id, number),
            What::HolderLooks => self.holder_looks(),
            What::Computer(on) => {
                self.computer_on = on;
                if on {
                    for (hold, number) in std::mem::take(&mut self.slept_through) {
                        self.soon(0.1 * SECOND, 2.0 * SECOND, What::CopyOut(hold, number));
                    }
                }
                self.tell(format!(
                    "== the computer is {}",
                    if on { "on" } else { "off" }
                ));
                self.connection_changed();
            }
            What::Network(on) => {
                self.network = on;
                self.tell(format!(
                    "== the phone has {} network",
                    if on { "its" } else { "no" }
                ));
                self.connection_changed();
            }
            What::Look(run, again) => {
                if run == self.run && self.app.is_some() {
                    self.look();
                    if again {
                        self.soon(8.0 * SECOND, 45.0 * SECOND, What::Look(run, true));
                    }
                }
            }
            What::Sign(run) => {
                if run == self.run && self.there() {
                    let now = self.now;
                    if let Some(app) = &mut self.app {
                        app.computer.answered_at_ms = Some(now);
                    }
                    self.tell("the phone is connected again");
                    self.tell_computer();
                }
            }
            What::Restart => self.restart(),
            What::Leave => self.leave(),
            What::Sleep(ms) => {
                if self.app.is_some() {
                    self.leave();
                    self.asleep_until = self.now + ms;
                    self.later(ms, What::Wake(self.run));
                }
            }
            What::Wake(run) => {
                if run == self.run && self.app.is_some() {
                    self.tell("== the app is looked at again");
                    self.drive(Event::Visibility { shown: true });
                }
            }
            What::Kill => {
                if self.app.take().is_some() {
                    self.run += 1;
                    self.tell("== the app is closed");
                    // What waited in it for a connection is gone with it.
                    for call in &mut self.calls {
                        call.waiting = false;
                    }
                    let record = self.disk.iter().find(|((store, _), _)| store == "unsend");
                    let record =
                        record.and_then(|(_, kept)| serde_json::from_str::<Value>(kept).ok());
                    let record = record.unwrap_or_default();
                    for message in &mut self.messages {
                        let mut kept = record.as_array().into_iter().flatten();
                        let noted =
                            kept.any(|kept| kept["id"] == message.id && kept["boxed"] == true);
                        message.closed_on_cancel |= message.cancelled && !noted;
                    }
                }
            }
            What::Open => self.open(),
        }
    }

    fn leave(&mut self) {
        if self.app.is_some() && self.now >= self.asleep_until {
            self.tell("== the app goes to the background");
            self.drive(action(json!({ "type": "sendWaitingNow", "appLeft": true })));
            self.drive(Event::Visibility { shown: false });
        }
    }

    fn connection_changed(&mut self) {
        let run = self.run;
        if self.rng.chance(80) || self.calm {
            self.soon(1.0 * SECOND, 60.0 * SECOND, What::Look(run, false));
        }
        if self.there() {
            self.soon(0.2 * SECOND, 4.0 * SECOND, What::Sign(run));
            for call in 0..self.calls.len() {
                if std::mem::take(&mut self.calls[call].waiting) {
                    self.travel(call);
                }
            }
        }
    }

    // ---- the app ---------------------------------------------------------------------------------

    fn open(&mut self) {
        if self.app.is_some() {
            return;
        }
        self.run += 1;
        self.asleep_until = 0.0;
        self.tell("== the app is opened");
        let computer = SessionComputer {
            name: "Windows PC".into(),
            remote: true,
            keeps_sends: true,
            pairing: Some("pairing-1".into()),
            ..Default::default()
        };
        // Only the chat was closed: the app still knows its computer.
        let known = self.rng.chance(40);
        let mut app = App {
            core: ChatCore::new(),
            computer,
            events: VecDeque::new(),
            todo: VecDeque::new(),
            answering: None,
            writing: false,
            timer: 0,
            field: String::new(),
            version: (format!("new-{}", self.run), 1),
            came_back: None,
        };
        if known {
            app.computer.send_wait_ms = Some(SEND_WAIT);
            app.computer.offline = !self.there();
        }
        let computer = app.computer.clone();
        self.app = Some(app);
        self.drive(Event::Start(Box::new(StartConfig {
            client_id: "phone".into(),
            project_id: "project-1".into(),
            session_id: "session-1".into(),
            retained_key: "[\"pc\",\"project-1\",\"session-1\"]".into(),
            touch_composer: true,
            ..Default::default()
        })));
        self.drive(Event::ComputerChanged(Some(computer)));
        let run = self.run;
        self.soon(0.3 * SECOND, 10.0 * SECOND, What::Look(run, true));
    }

    fn look(&mut self) {
        let there = self.there();
        if let Some(app) = &mut self.app {
            app.computer.offline = !there;
            if there || app.computer.send_wait_ms.is_some() {
                app.computer.send_wait_ms = Some(SEND_WAIT);
            }
        }
        self.tell_computer();
    }

    fn tell_computer(&mut self) {
        if let Some(app) = &self.app {
            let computer = app.computer.clone();
            self.drive(Event::ComputerChanged(Some(computer)));
        }
    }

    fn context(&mut self) -> ChatContext {
        self.counter += 1;
        let turn = u128::from(self.counter);
        ChatContext {
            now_ms: self.now,
            ..Default::default()
        }
        .with_random_ids([(1 << 64) + turn, (2 << 64) + turn])
    }

    /// The host: what came goes to the core together, then what the core asked for is done in its
    /// order, one after the other.
    fn drive(&mut self, event: Event) {
        let Some(app) = &mut self.app else { return };
        app.events.push_back(event);
        self.work();
    }

    fn work(&mut self) {
        for _ in 0..400 {
            let Some(app) = &mut self.app else { return };
            if app.writing {
                return;
            }
            if let Some(effect) = app.todo.pop_front() {
                self.perform(effect);
                continue;
            }
            let Some(event) = app.events.pop_front() else {
                return;
            };
            let context = self.context();
            if let Some(app) = &mut self.app {
                app.answering = match &event {
                    Event::RpcSettled { request_id, .. } => Some(*request_id),
                    _ => None,
                };
                let effects = app.core.handle(event, context);
                app.todo.extend(effects);
            }
        }
        panic!("the app never comes to rest");
    }

    fn answer_app(&mut self, event: Event) {
        if let Some(app) = &mut self.app {
            app.events.push_back(event);
        }
    }

    /// The app can end between any two things it does.
    fn cut_off(&mut self) -> bool {
        let messages = self.messages.iter().any(|known| known.sent_at.is_finite());
        if self.calm || !messages || self.rng.next() % 1_000 >= 2 {
            return false;
        }
        self.happen(What::Kill);
        self.soon(SECOND, 40.0 * SECOND, What::Open);
        true
    }

    fn perform(&mut self, effect: Effect) {
        if self.cut_off() {
            return;
        }
        let run = self.run;
        match effect {
            Effect::WriteStorage { .. } | Effect::WriteStorageBatch { .. } => {
                if let Some(app) = &mut self.app {
                    app.writing = true;
                    app.todo.push_front(effect);
                }
                self.soon(0.2, 8.0, What::Written(run));
            }
            Effect::FlushStorage { store } => self.answer_app(Event::StorageWritten {
                key: StorageKey {
                    store,
                    suffix: String::new(),
                },
                error: None,
            }),
            Effect::ReadStorage { key } => {
                let value = self.stored(&key);
                self.answer_app(Event::StorageLoaded { key, value });
            }
            Effect::ReadStorageBatch { keys } => {
                let records = keys
                    .into_iter()
                    .map(|key| StorageRecord {
                        value: self.stored(&key),
                        key,
                    })
                    .collect();
                self.answer_app(Event::StorageBatchLoaded { records });
            }
            Effect::ReadComposerBoot { .. } => self.boot(),
            Effect::ReadRetainedSnapshot => {
                let value = self.copy.clone();
                self.answer_app(Event::RetainedSnapshotLoaded { value });
            }
            Effect::WriteRetainedSnapshot { value } => self.copy = value,
            Effect::SetTimer { delay_ms } => {
                let Some(app) = &mut self.app else { return };
                app.timer += 1;
                let number = app.timer;
                if let Some(delay) = delay_ms {
                    let late = self.rng.between(0.0, 20.0);
                    self.later(delay as f64 + late, What::Timer(run, number));
                }
            }
            Effect::SetComposerText { mut content, .. } => {
                let back = self.app.as_mut().and_then(|app| app.came_back.as_mut());
                if let Some(back) = back.filter(|back| back.on_its_way) {
                    let sent = back.sent.as_ref().map(|sent| format!("\n{sent}"));
                    let without = sent.and_then(|sent| content.strip_suffix(&sent));
                    let without = without.filter(|_| content != back.text);
                    if let Some(without) = without.filter(|some| back.text.starts_with(*some)) {
                        content = without.to_string();
                    }
                    back.on_its_way = !content.starts_with(&back.text);
                }
                self.note_boxed(&content);
                if let Some(app) = &mut self.app {
                    app.field = content;
                    app.version.1 += 1;
                }
                self.save_field();
            }
            Effect::Toast { message, .. } => {
                self.tell(format!("toast: {message}"));
                if message.contains(TOLD[1]) {
                    let reply = self.app.as_ref().and_then(|app| app.answering);
                    let call = self
                        .calls
                        .iter()
                        .find(|call| call.run == self.run && Some(call.request_id) == reply);
                    if let Some(id) = call.and_then(|call| call.params["sendRequestId"].as_str()) {
                        self.too_late.push(id.to_owned());
                    }
                }
                self.toasts.push(message);
            }
            Effect::HostAction { action, params } => self.host_action(&action, &params),
            Effect::SendRpc {
                request_id,
                method,
                params,
            } => self.call(request_id, method, *params),
            _ => {}
        }
    }

    fn stored(&self, key: &StorageKey) -> Option<String> {
        self.disk
            .get(&(key.store.clone(), key.suffix.clone()))
            .cloned()
    }

    fn written(&mut self) {
        let Some(app) = &mut self.app else { return };
        app.writing = false;
        let writes = match app.todo.pop_front() {
            Some(Effect::WriteStorage { key, value, .. }) => {
                app.events.push_back(Event::StorageWritten {
                    key: key.clone(),
                    error: None,
                });
                vec![(key, value)]
            }
            Some(Effect::WriteStorageBatch { writes }) => {
                app.events.push_back(Event::StorageBatchWritten {
                    keys: writes.iter().map(|write| write.key.clone()).collect(),
                    error: None,
                });
                writes
                    .into_iter()
                    .map(|write| (write.key, write.value))
                    .collect()
            }
            other => panic!("no write was under way: {other:?}"),
        };
        for (key, value) in writes {
            if key.store == "unsend" {
                if self.fault == Some(Fault::NoRecord) {
                    continue;
                }
                let ids: Vec<String> = (value.as_deref())
                    .and_then(|value| serde_json::from_str::<Vec<Value>>(value).ok())
                    .unwrap_or_default()
                    .iter()
                    .map(|kept| {
                        let how = if kept["unsent"]["waits"] == true {
                            "waits"
                        } else if kept["unsent"].is_object() {
                            "not sent"
                        } else if kept["goes"].is_object() {
                            "goes"
                        } else {
                            "only asked about"
                        };
                        format!("{} {how}", kept["text"])
                    })
                    .collect();
                self.tell(format!("on the phone's record: {ids:?}"));
            }
            let key = (key.store, key.suffix);
            match value {
                Some(value) => self.disk.insert(key, value),
                None => self.disk.remove(&key),
            };
        }
        self.work();
    }

    /// `readComposerBoot` in apps/mobile/app/src/chat/rust/boot.ts.
    fn boot(&mut self) {
        let fresh = json!({ "draftId": format!("fresh-{}", self.run), "revision": 1 });
        let stored = self
            .stored(&StorageKey {
                store: "drafts".into(),
                suffix: SESSION_KEY.into(),
            })
            .and_then(|stored| serde_json::from_str::<Value>(&stored).ok());
        let entry = match stored {
            Some(mut stored) => {
                if stored["submitted"] == true || stored["parked"] == true {
                    stored["version"] = fresh.clone();
                }
                stored
            }
            None => json!({ "text": "", "version": fresh, "submitted": false, "parked": false }),
        };
        if let Some(app) = &mut self.app {
            if entry["submitted"] == true {
                // Noted as sent, and closed before the box was cleared.
                for message in &mut self.messages {
                    message.stayed &= entry["text"] != message.text.as_str();
                }
            } else {
                app.field = entry["text"].as_str().unwrap_or_default().to_string();
                for message in &mut self.messages {
                    let sent = message.sent_at.is_finite() && !message.boxed;
                    message.stayed |= sent && app.field == message.text;
                }
            }
            let id = entry["version"]["draftId"].as_str().unwrap_or_default();
            let revision = entry["version"]["revision"].as_i64().unwrap_or(1);
            app.version = (id.to_string(), revision);
        }
        self.answer_app(Event::ComposerBootRead(Box::new(ComposerBootRead {
            session_key: SESSION_KEY.into(),
            client_id: "phone".into(),
            entry,
            next_version: fresh,
            ..Default::default()
        })));
    }

    fn host_action(&mut self, name: &str, params: &Value) {
        match name {
            "submissionFailed" => {
                let text = params["text"].as_str().unwrap_or_default().to_string();
                self.tell(format!("back to the chat box: {text:?}"));
                self.note_boxed(&text);
                let Some(app) = &mut self.app else { return };
                // `failed` in apps/mobile/app/src/chat/rust/composer.ts.
                let (mut back, mut current) = (text.clone(), app.field.clone());
                let before = app.came_back.as_ref().filter(|back| back.on_its_way);
                let sent = before.and_then(|back| back.sent.clone());
                if let Some(CameBack {
                    text: before,
                    on_its_way,
                    ..
                }) = &app.came_back
                {
                    let behind = current.strip_prefix(&format!("{before}\n"));
                    let behind = behind.or((current == *before).then_some(""));
                    if *on_its_way || behind.is_some() && *before != text {
                        back = format!("{before}\n{text}");
                        current = behind.map_or(current.clone(), str::to_string);
                    }
                }
                app.came_back = Some(CameBack {
                    text: back.clone(),
                    on_its_way: true,
                    sent,
                });
                self.answer_app(action(
                    json!({ "type": "restoreSubmission", "text": back, "current": current }),
                ));
            }
            "draftSubmitted" if params["method"] == "handoff" => {
                let Some(app) = &mut self.app else { return };
                let version = json!({ "draftId": app.version.0, "revision": app.version.1 });
                if params["version"] == version {
                    for message in &mut self.messages {
                        message.stayed &= message.text != app.field;
                    }
                    app.field.clear();
                    app.version = (format!("after-{}", self.counter), 1);
                    self.tell("the chat box is cleared: its words are on their way");
                }
            }
            "checkComputer" => {
                let run = self.run;
                if self.there() {
                    self.soon(0.2 * SECOND, 2.0 * SECOND, What::Sign(run));
                } else {
                    self.soon(4.0 * SECOND, 5.0 * SECOND, What::Look(run, false));
                }
            }
            "giveUpSend" => {
                for call in 0..self.calls.len() {
                    let it = &self.calls[call];
                    let same = it.params["sendRequestId"] == params["sendRequestId"]
                        || (it.method == ChatRpcMethod::SetSessionChatDraft
                            && it.params["draftVersion"] == params["draftVersion"]);
                    if it.run == self.run && it.waiting && same {
                        self.calls[call].waiting = false;
                        self.later(1.0, What::Hear(call, unreachable_error()));
                    }
                }
            }
            _ => {}
        }
    }

    /// The field changed: its draft is stored, as the phone's chat box does at every edit.
    fn save_field(&mut self) {
        let Some(app) = &self.app else { return };
        let event = action(json!({ "type": "editDraft", "text": app.field,
            "draftVersion": { "draftId": app.version.0, "revision": app.version.1 } }));
        self.answer_app(event);
    }

    fn note_boxed(&mut self, text: &str) {
        for message in &mut self.messages {
            if text.contains(&message.text) {
                message.boxed = true;
            }
        }
    }

    /// The rows of the chat that say something about a message: its words, and what stands there.
    fn rows(&mut self) -> Vec<(String, Value)> {
        let context = self.context();
        let Some(app) = &self.app else {
            return Vec::new();
        };
        ghostex_gx_chat_core::transcript::rows::rows(app.core.state(), &context)
            .into_iter()
            .filter_map(|item| match item {
                TranscriptItem::Message { message } => {
                    let message = serde_json::to_value(&message).unwrap();
                    let shown = message.to_string();
                    let text = (self.messages.iter())
                        .find(|known| shown.contains(&known.text))?
                        .text
                        .clone();
                    Some((text, message["startupDelivery"].clone()))
                }
                _ => None,
            })
            .collect()
    }

    // ---- the person ------------------------------------------------------------------------------

    fn person(&mut self, act: Act) {
        if self.app.is_none() {
            return;
        }
        match act {
            Act::Send | Act::Stash => self.write(matches!(act, Act::Stash)),
            Act::Cancel | Act::Retry => {
                let rows = self.rows();
                let wanted: Vec<&(String, Value)> = rows
                    .iter()
                    .filter(|(_, under)| {
                        let held = under["state"] == "held";
                        let failed = under["state"] == "failed";
                        matches!(act, Act::Cancel) && held || matches!(act, Act::Retry) && failed
                    })
                    .collect();
                if wanted.is_empty() {
                    return;
                }
                let at = self.rng.below(wanted.len());
                let (text, under) = wanted[at].clone();
                let kind = match act {
                    Act::Cancel => "removeQueue",
                    _ => "retryQueue",
                };
                self.tell(format!("== {kind} on {text:?}"));
                if matches!(act, Act::Cancel) {
                    for message in &mut self.messages {
                        message.cancelled |= message.text == text;
                    }
                }
                self.drive(action(
                    json!({ "type": kind, "promptId": under["promptId"] }),
                ));
                if matches!(act, Act::Cancel) && self.rng.chance(50) {
                    let run = self.run;
                    for message in 0..self.messages.len() {
                        if self.messages[message].text == text {
                            let what = What::Again(run, message);
                            self.soon(0.2 * SECOND, 6.0 * SECOND, what);
                        }
                    }
                }
            }
        }
    }

    /// The words of a new message are typed. Whatever came back to the field was read, and goes.
    fn write(&mut self, stashed: bool) {
        let number = self.messages.len();
        // Stash is only there once the chat was read.
        let can_stash = (self.app.as_ref()).is_some_and(|app| {
            let queue = ghostex_gx_chat_core::composer::document::queue(app.core.state());
            queue.capabilities.can_stash
        });
        let stashed = stashed && can_stash;
        let images = if self.rng.chance(20) {
            json!([format!("/pictures/{number}.png")])
        } else {
            Value::Null
        };
        self.messages.push(Message {
            id: format!("id-{number}"),
            text: format!("message {number:03}"),
            images,
            stashed,
            unsend: false,
            sent_at: f64::INFINITY,
            cancelled: false,
            closed_on_cancel: false,
            again: false,
            boxed: false,
            stayed: false,
            read: false,
        });
        let text = self.messages[number].text.clone();
        let Some(app) = &mut self.app else { return };
        for message in &mut self.messages {
            message.read |= message.sent_at.is_finite() && app.field.contains(&message.text);
        }
        app.field = text;
        app.version = (format!("draft-{number}"), 1);
        let event = action(json!({ "type": "editDraft", "text": app.field,
            "draftVersion": { "draftId": app.version.0, "revision": app.version.1 } }));
        self.drive(event);
        self.soon(0.05 * SECOND, 1.5 * SECOND, What::Enter(number));
    }

    fn again(&mut self, run: u32, number: usize) {
        let message = &mut self.messages[number];
        // Whoever read that and sends the same words means a second message.
        let arrived = (self.computer.agent.iter()).any(|got| got.text == message.text);
        if arrived && (self.toasts.iter()).any(|toast| toast.contains(TOLD[1])) {
            return;
        }
        let alone = (self.app.as_ref()).is_some_and(|app| app.field == message.text);
        // Pictures come back in the chat box's own way, and Stash is another button.
        if run != self.run || !alone || !message.images.is_null() || message.stashed {
            return;
        }
        message.id.push_str("-again");
        message.cancelled = false;
        message.boxed = false;
        message.read = false;
        message.again = true;
        self.enter(number);
    }

    fn enter(&mut self, number: usize) {
        let now = self.now;
        let unsend = self.unsend && !self.messages[number].stashed;
        let Some(app) = &mut self.app else { return };
        let message = &mut self.messages[number];
        // Closed in between, or something came back into the field meanwhile.
        if app.field != message.text {
            return;
        }
        let mut send = json!({
            "type": if message.stashed { "queue" } else { "send" },
            "text": message.text,
            "sendRequestId": message.id,
            "draftVersion": { "draftId": app.version.0, "revision": app.version.1 },
        });
        if message.stashed {
            send["paused"] = json!(true);
        }
        if unsend {
            send["unsendMs"] = json!(5_000);
        }
        if !message.images.is_null() {
            send["imagePaths"] = message.images.clone();
        }
        message.unsend = unsend;
        message.sent_at = now;
        if let Some(back) = app.came_back.as_mut().filter(|back| back.on_its_way) {
            back.sent = Some(message.text.clone());
        }
        app.field.clear();
        app.version = (format!("next-{number}"), 1);
        let line = format!(
            "== Enter on {:?}{}{}",
            message.text,
            if message.stashed { ", stashed" } else { "" },
            if unsend { ", with Unsend" } else { "" },
        );
        self.tell(line);
        self.drive(action(send));
    }

    // ---- the way between -------------------------------------------------------------------------

    fn call(&mut self, request_id: u64, method: ChatRpcMethod, params: Value) {
        let call = self.calls.len();
        self.calls.push(Call {
            run: self.run,
            request_id,
            method: method.clone(),
            params,
            heard: false,
            waiting: false,
            answer_lost: false,
        });
        match method {
            ChatRpcMethod::ReadNativeComposer => {
                let field = self.app.as_ref().map(|app| app.field.clone());
                self.answer_app(Event::RpcSettled {
                    request_id,
                    outcome: ok(json!(field)),
                });
                self.calls[call].heard = true;
            }
            ChatRpcMethod::HoldSessionChatSend
            | ChatRpcMethod::ListHeldSessionChatSends
            | ChatRpcMethod::CancelHeldSessionChatSend => {
                if self.holder.is_none() {
                    self.soon(5.0, 300.0, What::Hear(call, refusal("noHoldComputer")));
                } else if self.network && (self.calm || self.rng.chance(92)) {
                    self.calls[call].answer_lost = !self.calm && self.rng.chance(6);
                    self.soon(20.0, 400.0, What::Arrive(call));
                } else {
                    self.soon(SECOND, 20.0 * SECOND, What::Hear(call, unreachable_error()));
                }
            }
            _ => self.travel(call),
        }
    }

    /// A call leaves for the session's computer.
    fn travel(&mut self, call: usize) {
        let matters = matters(&self.calls[call].method);
        let roll = if self.calm { 0 } else { self.rng.next() % 100 };
        if self.there() {
            if matters && (80..88).contains(&roll) {
                // Lost on its way.
                self.soon(200.0, 75.0 * SECOND, What::Hear(call, unreachable_error()));
                return;
            }
            if matters && roll >= 96 {
                // Stuck on a connection that was given up, and there much later all the same.
                self.soon(SECOND, 75.0 * SECOND, What::Hear(call, unreachable_error()));
                self.soon(5.0 * SECOND, 110.0 * SECOND, What::Arrive(call));
                return;
            }
            self.calls[call].answer_lost = matters && (88..96).contains(&roll);
            self.soon(20.0, 400.0, What::Arrive(call));
            return;
        }
        match roll {
            0..50 if matters => {
                self.calls[call].waiting = true;
                self.later(75.0 * SECOND, What::Hear(call, unreachable_error()));
            }
            50..65 if matters => {
                self.soon(
                    5.0 * SECOND,
                    75.0 * SECOND,
                    What::Hear(call, unreachable_error()),
                );
                self.soon(5.0 * SECOND, 110.0 * SECOND, What::Arrive(call));
            }
            _ => self.soon(300.0, 20.0 * SECOND, What::Hear(call, unreachable_error())),
        }
    }

    fn hear(&mut self, call: usize, outcome: Box<RpcOutcome>) {
        let it = &mut self.calls[call];
        if it.heard || it.run != self.run {
            return;
        }
        it.heard = true;
        it.waiting = false;
        let request_id = it.request_id;
        if matters(&it.method) {
            let what = match &*outcome {
                RpcOutcome::Ok { result } => result.to_string(),
                RpcOutcome::Err { code, .. } => code.clone().unwrap_or_default(),
            };
            let line = format!(
                "the app hears of {:?} {}: {what}",
                it.method,
                named(&it.params)
            );
            self.tell(line);
        }
        self.drive(Event::RpcSettled {
            request_id,
            outcome,
        });
    }

    fn reply(&mut self, call: usize, outcome: Box<RpcOutcome>) {
        let by_holder = matches!(
            self.calls[call].method,
            ChatRpcMethod::HoldSessionChatSend
                | ChatRpcMethod::ListHeldSessionChatSends
                | ChatRpcMethod::CancelHeldSessionChatSend
        );
        let open = if by_holder {
            self.network
        } else {
            self.there()
        };
        if self.calls[call].answer_lost || !open {
            self.soon(SECOND, 75.0 * SECOND, What::Hear(call, unreachable_error()));
        } else {
            self.soon(20.0, 300.0, What::Hear(call, outcome));
        }
    }

    // ---- the computer ----------------------------------------------------------------------------

    fn arrive(&mut self, call: usize) {
        let method = self.calls[call].method.clone();
        let params = self.calls[call].params.clone();
        match method {
            ChatRpcMethod::HoldSessionChatSend
            | ChatRpcMethod::ListHeldSessionChatSends
            | ChatRpcMethod::CancelHeldSessionChatSend => {
                let outcome = self.holder_serves(&method, &params);
                self.reply(call, outcome);
                return;
            }
            _ => {}
        }
        if !self.computer_on {
            self.soon(SECOND, 75.0 * SECOND, What::Hear(call, unreachable_error()));
            return;
        }
        if self.now < self.computer.starting_until {
            self.reply(call, refusal("serverStarting"));
            return;
        }
        match method {
            ChatRpcMethod::SendSessionChatMessage | ChatRpcMethod::QueueSessionChatPrompt => {
                if let Some(copy) = params["heldAs"].as_str() {
                    if !matches!(self.computer.copies.get(copy), Some(Copy::Sent)) {
                        let dropped = Copy::Dropped(self.now);
                        self.computer.copies.insert(copy.to_string(), dropped);
                    }
                }
                let id = params["sendRequestId"]
                    .as_str()
                    .expect("every message has its id")
                    .to_string();
                self.tell(format!("the computer gets {id}"));
                self.take_in(&id, params, Waiter::Call(call));
            }
            ChatRpcMethod::HoldSessionChatAnswer => {
                let outcome = self.hold_answer(&params);
                self.reply(call, outcome);
            }
            ChatRpcMethod::ReadSessionChat => {
                let chat = self.chat();
                self.reply(call, ok(chat));
            }
            _ => self.reply(call, ok(json!({}))),
        }
    }

    fn chat(&self) -> Value {
        let messages: Vec<Value> = (self.computer.agent.iter().enumerate())
            .filter(|(_, got)| !got.paused)
            .map(|(at, got)| {
                json!({ "id": format!("turn-{at}"), "role": "user", "source": "transcript",
                    "timestamp": got.at as i64, "byteOffset": at,
                    "blocks": [{ "type": "text", "text": got.text }] })
            })
            .collect();
        json!({
            "projectId": "project-1", "sessionId": "session-1", "serverId": "server-1",
            "protocolVersion": 1, "epoch": 1, "seq": self.computer.agent.len(), "status": "ready",
            "agent": "claude", "agentSessionId": "agent-1", "messages": messages,
            "hasMore": false, "beforeOffset": 0, "queuePaused": true, "queue": [],
        })
    }

    fn forget_old(&mut self) {
        let now = self.now;
        (self.computer.ledger)
            .retain(|_, (entry, at)| matches!(entry, Entry::Sending { .. }) || now - *at < LEDGER);
        (self.computer.copies)
            .retain(|_, copy| !matches!(copy, Copy::Dropped(at) if now - *at > MINUTE));
    }

    /// The send ledger: each id is typed at most once.
    fn take_in(&mut self, id: &str, body: Value, waiter: Waiter) {
        self.forget_old();
        let now = self.now;
        if self.fault == Some(Fault::TypesAgain) {
            self.computer.ledger.remove(id);
        }
        if let Some((Entry::Sending { waiters, .. }, _)) = self.computer.ledger.get_mut(id) {
            waiters.push(waiter);
            return;
        }
        let known = self.computer.ledger.get(id).map(|(entry, _)| match entry {
            Entry::Sent => 's',
            Entry::TakenBack => 't',
            Entry::Interrupted { typed: true } => 'y',
            Entry::Interrupted { typed: false } => 'n',
            Entry::Sending { .. } => unreachable!("answered above"),
        });
        let duplicate = json!({ "queued": true, "duplicate": true });
        match known {
            Some('s') => return self.settle(waiter, ok(duplicate)),
            Some('t') => return self.settle(waiter, refusal("sendTakenBack")),
            // The transcript says it, or it can't be told.
            Some(typed) if self.rng.chance(40) => {
                let _ = typed;
                return self.settle(waiter, refusal("sendOutcomeUnknown"));
            }
            Some('y') => {
                self.computer
                    .ledger
                    .insert(id.to_string(), (Entry::Sent, now));
                return self.settle(waiter, ok(duplicate));
            }
            _ => {}
        }
        if !self.calm && self.rng.chance(4) {
            return self.settle(waiter, refusal("accountRecoveryNotReady"));
        }
        self.counter += 1;
        let epoch = self.counter;
        let paused = body["paused"] == true;
        let entry = Entry::Sending {
            epoch,
            waiters: vec![waiter],
            body,
            paused,
        };
        self.computer.ledger.insert(id.to_string(), (entry, now));
        let takes = self.rng.between(0.3 * SECOND, 1.6 * SECOND);
        let done = self.computer.busy_until.max(now) + takes;
        self.computer.busy_until = done;
        self.later(done - now, What::Typed(id.to_string(), epoch));
    }

    fn give_agent(&mut self, body: &Value, paused: bool) {
        let got = Got {
            send_id: body["sendRequestId"].as_str().map(str::to_owned),
            text: body["text"].as_str().unwrap_or_default().to_string(),
            images: body["imagePaths"].clone(),
            paused,
            at: self.now,
        };
        let line = if paused { "the queue" } else { "the agent" };
        self.tell(format!("** {line} has {:?}", got.text));
        let twice = (self.computer.agent.iter()).any(|known| known.text == got.text);
        self.computer.agent.push(got.clone());
        assert!(!twice, "TWICE: the agent got {:?} twice", got.text);
    }

    fn typed(&mut self, id: &str, now_epoch: u64) {
        let now = self.now;
        let Some((entry, at)) = self.computer.ledger.get_mut(id) else {
            return;
        };
        if !matches!(entry, Entry::Sending { epoch, .. } if *epoch == now_epoch) {
            return;
        }
        *at = now;
        let Entry::Sending {
            waiters,
            body,
            paused,
            ..
        } = std::mem::replace(entry, Entry::Sent)
        else {
            return;
        };
        self.give_agent(&body, paused);
        for waiter in waiters {
            self.settle(waiter, ok(json!({ "queued": true })));
        }
    }

    fn settle(&mut self, waiter: Waiter, outcome: Box<RpcOutcome>) {
        match waiter {
            Waiter::Call(call) => self.reply(call, outcome),
            Waiter::Held(id) => {
                let Some(held) = &mut self.holder else { return };
                let Some(at) = held.iter().position(|held| held.id == id) else {
                    return;
                };
                held[at].sending = false;
                match &*outcome {
                    RpcOutcome::Ok { .. } => {
                        held.remove(at);
                    }
                    RpcOutcome::Err { code, .. } => {
                        if matches!(
                            code.as_deref(),
                            Some("sendOutcomeUnknown" | "sendTakenBack")
                        ) {
                            held[at].returned = Some(code.clone().unwrap_or_default());
                        }
                    }
                }
            }
        }
    }

    /// gxserver restarts: what it was typing is cut off, and its copies were in memory.
    fn restart(&mut self) {
        if !self.computer_on {
            return;
        }
        self.restarted = true;
        self.tell("== Ghostex on the computer is restarted");
        self.computer.starting_until = self.now + 3.0 * SECOND;
        self.computer.busy_until = self.now;
        self.computer.copies.clear();
        let ids: Vec<String> = self.computer.ledger.keys().cloned().collect();
        for id in ids {
            let typed = self.rng.chance(50);
            let now = self.now;
            let Some((entry, at)) = self.computer.ledger.get_mut(&id) else {
                continue;
            };
            if !matches!(entry, Entry::Sending { .. }) {
                continue;
            }
            *at = now;
            let Entry::Sending {
                waiters,
                body,
                paused,
                ..
            } = std::mem::replace(entry, Entry::Interrupted { typed })
            else {
                continue;
            };
            if typed {
                self.give_agent(&body, paused);
            }
            for waiter in waiters {
                self.settle(waiter, unreachable_error());
            }
        }
    }

    fn hold_answer(&mut self, params: &Value) -> Box<RpcOutcome> {
        self.forget_old();
        let hold = params["holdId"].as_str().unwrap_or_default().to_string();
        let now = self.now;
        match params["op"].as_str().unwrap_or_default() {
            "hold" => {
                if !self.computer.copies.contains_key(&hold) {
                    self.counter += 1;
                    let number = self.counter;
                    let copy = Copy::Waiting(number, params["body"].clone());
                    self.computer.copies.insert(hold.clone(), copy);
                    let wait = params["forMs"].as_f64().unwrap_or(0.0);
                    self.later(wait, What::CopyOut(hold, number));
                }
                ok(json!({ "held": true }))
            }
            "cancel" => {
                let sent = matches!(self.computer.copies.get(&hold), Some(Copy::Sent));
                if !sent {
                    self.computer.copies.insert(hold, Copy::Dropped(now));
                }
                ok(json!({ "cancelled": !sent, "sent": sent }))
            }
            "check" => {
                let id = params["sendRequestId"].as_str().unwrap_or_default();
                let mut held = matches!(self.computer.copies.get(&hold), Some(Copy::Waiting(..)));
                let takes_back = params["takeBack"] == true && !self.released;
                if held && takes_back {
                    self.computer
                        .copies
                        .insert(hold.clone(), Copy::Dropped(now));
                    held = false;
                }
                let (sending, sent, unknown) = match self.computer.ledger.get(id) {
                    Some((Entry::Sending { .. }, _)) => (true, false, false),
                    Some((Entry::Sent, _)) => (false, true, false),
                    Some((Entry::Interrupted { .. }, _)) => (false, false, true),
                    _ => (false, false, false),
                };
                if held || sending {
                    return ok(json!({ "waiting": true, "sent": false }));
                }
                let mut answer = json!({ "waiting": false, "sent": sent });
                if unknown && !self.released {
                    answer["unknown"] = json!(true);
                }
                if takes_back && !sent && !unknown {
                    answer["takenBack"] = json!(true);
                    let taken = (Entry::TakenBack, now);
                    self.computer.ledger.insert(id.to_string(), taken);
                }
                if !sent {
                    self.computer.copies.insert(hold, Copy::Dropped(now));
                }
                ok(answer)
            }
            op => panic!("no such op: {op}"),
        }
    }

    fn copy_out(&mut self, hold: &str, now_number: u64) {
        let due = matches!(self.computer.copies.get(hold),
            Some(Copy::Waiting(number, ..)) if *number == now_number);
        if !due {
            return;
        }
        if !self.computer_on {
            self.slept_through.push((hold.to_string(), now_number));
            return;
        }
        let Some(Copy::Waiting(_, body)) =
            (self.computer.copies).insert(hold.to_string(), Copy::Sent)
        else {
            return;
        };
        let id = body["sendRequestId"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        self.tell(format!("the computer's own copy of {id} goes"));
        // Nobody waits for its answer.
        self.take_in(&id, body, Waiter::Held(String::new()));
    }

    // ---- another computer that holds messages ----------------------------------------------------

    fn holder_serves(&mut self, method: &ChatRpcMethod, params: &Value) -> Box<RpcOutcome> {
        self.counter += 1;
        let id = format!("held-{}", self.counter);
        let now = self.now;
        let Some(held) = &mut self.holder else {
            return refusal("noHoldComputer");
        };
        let shown = |held: &Held| {
            let mut row = json!({ "id": held.id, "text": held.text, "heldAtMs": held.at as i64,
                "sending": held.sending, "sendRequestId": held.send_id });
            if !held.images.is_null() {
                row["imagePaths"] = held.images.clone();
            }
            if let Some(reason) = &held.returned {
                row["returned"] = json!(reason);
            }
            row
        };
        match method {
            ChatRpcMethod::HoldSessionChatSend => {
                let send_id = params["sendRequestId"].as_str().map(str::to_string);
                let known = held
                    .iter()
                    .find(|held| held.returned.is_none() && held.send_id == send_id);
                if let Some(known) = known {
                    return ok(json!({ "held": shown(known) }));
                }
                let new = Held {
                    id,
                    text: params["text"].as_str().unwrap_or_default().to_string(),
                    images: params["imagePaths"].clone(),
                    send_id,
                    at: now,
                    sending: false,
                    returned: None,
                };
                let answer = json!({ "held": shown(&new) });
                held.push(new);
                ok(answer)
            }
            ChatRpcMethod::ListHeldSessionChatSends => {
                let rows: Vec<Value> = held.iter().map(shown).collect();
                ok(json!({ "sends": rows }))
            }
            _ => {
                let Some(at) = held.iter().position(|held| params["id"] == held.id) else {
                    return ok(json!({ "cancelled": false }));
                };
                if held[at].sending {
                    return refusal("heldSendInProgress");
                }
                let taken = held.remove(at);
                ok(json!({ "cancelled": true, "text": taken.text }))
            }
        }
    }

    fn holder_looks(&mut self) {
        self.later(15.0 * SECOND, What::HolderLooks);
        let now = self.now;
        let there = self.computer_on && now >= self.computer.starting_until;
        let Some(held) = &mut self.holder else { return };
        let mut go = None;
        for held in held.iter_mut() {
            if held.returned.is_none() && !held.sending && now - held.at >= LEDGER {
                held.returned = Some("Windows PC was offline for a day.".into());
            }
        }
        // One after the other, in their order.
        if there && !held.iter().any(|held| held.sending) {
            if let Some(first) = held.iter_mut().find(|held| held.returned.is_none()) {
                first.sending = true;
                go = Some(first.clone());
            }
        }
        if let Some(held) = go {
            let id = held.send_id.clone().unwrap_or_default();
            self.tell(format!("the other computer sends {id}"));
            let mut body = json!({ "text": held.text });
            if !held.images.is_null() {
                body["imagePaths"] = held.images.clone();
            }
            self.take_in(&id, body, Waiter::Held(held.id));
        }
    }

    // ---- a story ---------------------------------------------------------------------------------

    /// Something happens every few seconds; once in a while hours pass.
    fn plan(&mut self) {
        if self.released {
            self.tell("== the computer runs 15.2.0");
        }
        self.later(0.0, What::Open);
        if self.holder.is_some() {
            self.later(5.0 * SECOND, What::HolderLooks);
        }
        let mut at = self.rng.between(0.5 * SECOND, 15.0 * SECOND);
        if self.rng.chance(30) {
            self.later(0.0, What::Computer(false));
        }
        let long = self.rng.chance(15);
        for _ in 0..4 + self.rng.below(14) {
            match self.rng.next() % 100 {
                0..38 => self.later(at, What::Person(Act::Send)),
                38..42 => self.later(at, What::Person(Act::Stash)),
                42..47 => self.later(at, What::Person(Act::Cancel)),
                47..49 => self.later(at, What::Person(Act::Retry)),
                49..57 => self.later(at, What::Computer(false)),
                57..65 => self.later(at, What::Computer(true)),
                65..72 => self.later(at, What::Network(false)),
                72..79 => self.later(at, What::Network(true)),
                79..82 => self.later(at, What::Restart),
                82..92 => {
                    if self.rng.chance(50) {
                        self.later(at, What::Leave);
                    }
                    let closed = at + self.rng.between(0.0, 3.0 * SECOND);
                    self.later(closed, What::Kill);
                    let away = if self.rng.chance(70) {
                        self.rng.between(SECOND, 30.0 * SECOND)
                    } else {
                        self.rng.between(MINUTE, 10.0 * MINUTE)
                    };
                    self.later(closed + away, What::Open);
                }
                _ => {
                    if long {
                        let hours = self.rng.between(0.5 * HOUR, 20.0 * HOUR);
                        if self.rng.chance(90) {
                            self.later(at, What::Sleep(hours));
                        }
                        at += hours;
                    }
                }
            }
            at += if self.rng.chance(50) {
                self.rng.between(10.0, 1.5 * SECOND)
            } else {
                self.rng.between(SECOND, 90.0 * SECOND)
            };
        }
        self.ends_at = T0 + at;
    }

    fn run(&mut self) {
        self.plan();
        let end = self.ends_at;
        self.play(end);
        self.tell("== from here on nothing breaks");
        self.calm = true;
        self.later(0.0, What::Computer(true));
        self.later(0.0, What::Network(true));
        self.later(SECOND, What::Open);
        self.play(end + 10.0 * MINUTE);
        self.judge();
    }

    fn judge(&mut self) {
        let rows = self.rows();
        let field = (self.app.as_ref()).map_or_else(String::new, |app| app.field.clone());
        let agent = self.computer.agent.clone();
        let told = (self.toasts.iter()).any(|toast| TOLD.iter().any(|word| toast.contains(word)));
        self.tell(format!("at the end the chat box holds {field:?}"));
        let mut last: Option<(usize, &Message)> = None;
        for message in &self.messages {
            if message.sent_at.is_infinite() {
                continue;
            }
            let text = &message.text;
            let at = agent.iter().position(|got| got.text == *text);
            let waits: Vec<&Value> = (rows.iter())
                .filter(|(shown, under)| shown == text && !under.is_null())
                .map(|(_, under)| under)
                .collect();
            let shown = !waits.is_empty();
            // A restart cut it off while it was typed, and nobody can say what became of it.
            let unknown = self.restarted;
            let old = self.now - message.sent_at >= KEPT_FOR;
            match at {
                None => {
                    assert!(
                        field.contains(text) || shown || message.read,
                        "LOST: {text:?} is neither with the agent nor anywhere on the phone"
                    );
                    assert!(
                        message.cancelled
                            || unknown
                            || old
                            || message.stayed
                            // Given to another computer under an id the chat's own refuses by then.
                            || message.again && self.holder.is_some(),
                        "HANDED BACK: {text:?} did not go by itself, {waits:?}"
                    );
                }
                Some(at) => {
                    // Cancel puts the draft back. A second Enter can be cut off before its
                    // first write, leaving that draft intact. If the original had already
                    // arrived before the second tap, the phone must say it was too late.
                    // give_agent still rejects a second delivery unconditionally.
                    if message.stayed && message.again && agent[at].at < message.sent_at {
                        assert!(
                            agent[at]
                                .send_id
                                .as_ref()
                                .is_some_and(|id| self.too_late.contains(id)),
                            "IN BOTH: {text:?} arrived before the retry without a warning"
                        );
                    } else {
                        assert!(
                            !message.stayed,
                            "IN BOTH: the agent has {text:?}, and it still stands in the chat box"
                        );
                    }
                    assert!(
                        !shown || unknown,
                        "SHOWN AS WAITING: the agent has {text:?}, {waits:?}"
                    );
                    assert!(
                        !message.boxed
                            || message.closed_on_cancel
                            // That one can't say that a restart cut the message off.
                            || unknown && self.released
                            || (message.cancelled || unknown || old) && told,
                        "IN BOTH: the agent has {text:?}, and it was handed back without a word"
                    );
                    assert_eq!(agent[at].images, message.images, "PICTURES: of {text:?}");
                    assert!(
                        !message.stashed || agent[at].paused,
                        "NOT PAUSED: {text:?} was stashed"
                    );
                    // Handed back, or cut off and typed again: its place is another one. And the
                    // computer's own copies go by their own clocks.
                    let own_clock = message.unsend || message.again;
                    if message.cancelled || message.boxed || unknown || old || own_clock {
                        continue;
                    }
                    if let Some((before, earlier)) = last {
                        assert!(
                            before < at,
                            "ORDER: {text:?} reached the agent before {:?}",
                            earlier.text
                        );
                    }
                    last = Some((at, message));
                }
            }
        }
    }
}

/// The calls a message depends on; the others only fill the chat.
fn matters(method: &ChatRpcMethod) -> bool {
    matches!(
        method,
        ChatRpcMethod::SetSessionChatDraft
            | ChatRpcMethod::SendSessionChatMessage
            | ChatRpcMethod::QueueSessionChatPrompt
            | ChatRpcMethod::HoldSessionChatAnswer
            | ChatRpcMethod::HoldSessionChatSend
            | ChatRpcMethod::CancelHeldSessionChatSend
    )
}

fn named(params: &Value) -> String {
    let op = params["op"].as_str().unwrap_or_default();
    let id = (params["sendRequestId"].as_str())
        .or(params["holdId"].as_str())
        .or(params["draftVersion"]["draftId"].as_str())
        .or(params["id"].as_str())
        .unwrap_or_default();
    format!("{op} {id}").trim().to_string()
}

/// What went wrong in the story of `seed`, and the story.
fn tell(seed: u64, fault: Option<Fault>) -> Result<usize, (String, Vec<String>)> {
    let world = Mutex::new(World::new(seed, fault));
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        world.lock().unwrap().run();
    }));
    let world = match world.into_inner() {
        Ok(world) => world,
        Err(poisoned) => poisoned.into_inner(),
    };
    match outcome {
        Ok(()) => Ok(world.messages.len()),
        Err(panic) => {
            let words = (panic.downcast_ref::<String>().cloned())
                .or_else(|| panic.downcast_ref::<&str>().map(|words| words.to_string()))
                .unwrap_or_else(|| "it broke".to_string());
            Err((words, world.story))
        }
    }
}

#[test]
fn every_message_reaches_the_agent_once_and_in_its_order_whatever_breaks_off() {
    let number = |name: &str| {
        std::env::var(name)
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
    };
    if let Some(seed) = number("KEPT_SEED") {
        let (words, story) = match tell(seed, None) {
            Ok(messages) => (format!("all {messages} messages are right"), Vec::new()),
            Err(wrong) => wrong,
        };
        println!("{}\n{words}", story.join("\n"));
        assert!(story.is_empty(), "{words}");
        return;
    }
    let seeds = number("KEPT_SEEDS").unwrap_or(60);
    let next = AtomicU64::new(0);
    let messages = AtomicU64::new(0);
    let wrong: Mutex<BTreeMap<String, Vec<(u64, String, Vec<String>)>>> = Mutex::default();
    let threads = std::thread::available_parallelism().map_or(2, |count| count.get().min(8));
    let quiet = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let at = next.fetch_add(1, Ordering::Relaxed);
                let Some(seed) = (at < seeds)
                    .then_some(at)
                    .or_else(|| ONCE_WRONG.get((at - seeds) as usize).copied())
                else {
                    return;
                };
                match tell(seed, None) {
                    Ok(count) => {
                        messages.fetch_add(count as u64, Ordering::Relaxed);
                    }
                    Err((words, story)) => {
                        let kind = words.split(':').next().unwrap_or_default().to_string();
                        let mut wrong = wrong.lock().unwrap();
                        wrong.entry(kind).or_default().push((seed, words, story));
                    }
                }
            });
        }
    });
    std::panic::set_hook(quiet);
    let wrong = wrong.into_inner().unwrap();
    println!(
        "{seeds} stories with {} messages; wrong: {:?}",
        messages.load(Ordering::Relaxed),
        wrong
            .iter()
            .map(|(kind, all)| (kind, all.len()))
            .collect::<Vec<_>>()
    );
    for (kind, mut all) in wrong.clone() {
        // The shortest ones say it best.
        all.sort_by_key(|(_, _, story)| story.len());
        for (seed, words, story) in all.into_iter().take(2) {
            println!("\n---- {kind}, seed {seed}\n{}\n{words}", story.join("\n"));
        }
    }
    assert!(wrong.is_empty(), "see the stories above");
}

/// The stories would notice: with a computer that types an id twice a message comes twice, and with
/// a phone that writes nothing down one is lost.
#[test]
fn the_stories_notice_a_doubled_and_a_lost_message() {
    for (fault, kind) in [(Fault::TypesAgain, "TWICE"), (Fault::NoRecord, "LOST")] {
        let noticed = (0..200)
            .any(|seed| tell(seed, Some(fault)).is_err_and(|(words, _)| words.starts_with(kind)));
        assert!(noticed, "no story says {kind}");
    }
}
