//! A chat whose computer does not answer has one read open at a time, uses an answer that comes
//! late, and asks further apart each time (CDXC:SessionChat 2026-12-29 at `READ_ENDS_MS`).

use ghostex_gx_chat_core::{
    ChatContext, ChatCore, ChatRpcMethod, Effect, Event, RpcOutcome, StartConfig,
};
use serde_json::{json, Value};

const T0: f64 = 1_798_070_400_000.0;
/// When the desktop ends a request that nothing answers.
const HOST_GIVES_UP_MS: f64 = 60_000.0;

/// One chat and the requests its app has open for it.
struct Host {
    core: ChatCore,
    now: f64,
    open: Vec<(u64, f64)>,
    asked_at: Vec<f64>,
    most_open: usize,
}

impl Host {
    fn open(session_id: &str, light: bool) -> Self {
        let mut host = Self {
            core: ChatCore::new(),
            now: 0.0,
            open: Vec::new(),
            asked_at: Vec::new(),
            most_open: 0,
        };
        host.event(Event::Start(Box::new(StartConfig {
            project_id: "project-1".into(),
            session_id: session_id.into(),
            light_seed: light,
            ..Default::default()
        })));
        host.event(Event::ComposerBootRead(Box::default()));
        host
    }

    fn event(&mut self, event: Event) {
        let context = ChatContext {
            now_ms: T0 + self.now,
            ..Default::default()
        };
        let mut pending = self.core.handle(event, context.clone());
        while let Some(effect) = pending.pop() {
            let keys = match effect {
                Effect::ReadStorage { key } => vec![key],
                Effect::ReadStorageBatch { keys } => keys,
                Effect::SendRpc {
                    request_id,
                    method: ChatRpcMethod::ReadSessionChat,
                    ..
                } => {
                    self.open.push((request_id, self.now));
                    self.asked_at.push(self.now);
                    self.most_open = self.most_open.max(self.open.len());
                    continue;
                }
                _ => continue,
            };
            for key in keys {
                pending.extend(
                    self.core
                        .handle(Event::StorageLoaded { key, value: None }, context.clone()),
                );
            }
        }
    }

    fn settle(&mut self, request_id: u64, outcome: RpcOutcome) {
        self.open.retain(|(id, _)| *id != request_id);
        self.event(Event::RpcSettled {
            request_id,
            outcome: Box::new(outcome),
        });
    }

    /// Runs the chat until `until`, its computer silent all the time.
    fn silent_until(&mut self, until: f64) {
        loop {
            let wake = self
                .core
                .next_wake_ms()
                .map(|delay| self.now + delay as f64);
            let given_up = self
                .open
                .first()
                .map(|(id, at)| (*id, at + HOST_GIVES_UP_MS));
            let next = wake
                .into_iter()
                .chain(given_up.map(|(_, at)| at))
                .fold(until, f64::min);
            if next >= until {
                self.now = until;
                return;
            }
            self.now = next.max(self.now);
            match given_up {
                Some((id, at)) if at <= self.now => {
                    let outcome: RpcOutcome = RpcOutcome::Err {
                        code: None,
                        message: "no answer".into(),
                        endpoint: None,
                    };
                    self.settle(id, outcome);
                }
                _ => {
                    // The least a real clock moves between two wakes.
                    self.now += 1.0;
                    self.event(Event::Tick);
                }
            }
        }
    }
}

fn rows(epoch: u64) -> Value {
    json!({
        "projectId": "project-1", "sessionId": "session-1", "serverId": "server-1",
        "protocolVersion": 1, "epoch": epoch, "seq": 0, "status": "ready", "agent": "claude",
        "agentSessionId": "agent-1", "hasMore": false, "beforeOffset": 0,
        "messages": [{"id": "m1", "role": "user", "source": "transcript",
            "blocks": [{"type": "text", "text": "Hello"}]}],
    })
}

#[test]
fn an_answer_after_forty_seconds_fills_the_chat() {
    let mut host = Host::open("session-1", false);
    host.silent_until(40_000.0);
    assert_eq!(host.asked_at.len(), 1, "one read, still open");
    assert!(host.core.state().messages.unreachable_since_ms.is_some());

    let (id, _) = host.open[0];
    host.settle(id, RpcOutcome::Ok { result: rows(1) });
    assert_eq!(host.core.state().messages.list.len(), 1);
    assert_eq!(host.core.state().messages.unreachable_since_ms, None);
}

#[test]
fn the_full_read_waits_for_the_light_one() {
    let mut host = Host::open("session-1", true);
    host.silent_until(20_000.0);
    assert_eq!(host.asked_at.len(), 1);

    let (id, _) = host.open[0];
    host.settle(id, RpcOutcome::Ok { result: rows(0) });
    host.silent_until(23_000.0);
    assert_eq!(host.asked_at.len(), 2, "the light read has no rows to show");
}

/// The Ghostex PM: "20 or more panes against a silent server, requests per second counted".
#[test]
fn many_chats_do_not_load_a_silent_computer() {
    const MINUTES: usize = 15;
    let mut per_second = vec![0usize; MINUTES * 60 + 1];
    for chat in 0..28 {
        let mut host = Host::open(&format!("G{chat}x{}", chat * 7 % 10), chat % 2 == 0);
        host.silent_until(MINUTES as f64 * 60_000.0);
        assert_eq!(host.most_open, 1, "one read per chat at a time");
        for at in &host.asked_at {
            per_second[(at / 1_000.0) as usize] += 1;
        }
        let pauses: Vec<f64> = host
            .asked_at
            .windows(2)
            .map(|two| two[1] - two[0])
            .collect();
        let last = *pauses.last().unwrap();
        assert!(
            (HOST_GIVES_UP_MS + 22_000.0..=HOST_GIVES_UP_MS + 30_100.0).contains(&last),
            "the last pause was {last} ms"
        );
    }
    println!("requests in each second: {per_second:?}");
    assert_eq!(per_second[0], 28, "each chat asks once when it opens");
    let again = per_second[1..].iter().max().unwrap();
    assert!(*again <= 14, "{again} chats asked again in the same second");
    let last_five: usize = per_second[(MINUTES - 5) * 60..].iter().sum();
    let average = last_five as f64 / 300.0;
    let most = per_second[(MINUTES - 5) * 60..].iter().max().unwrap();
    println!("last five minutes: {average:.2} a second, at most {most} in one second");
    assert!(average < 0.5);
    assert!(*most <= 7, "the chats are spread, not {most} at once");
}
