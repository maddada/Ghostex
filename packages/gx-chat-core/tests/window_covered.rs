//! GitHub #3524: a chat whose window is minimized or fully covered holds the reads that start git
//! (`session::timers::held_while_covered`), and runs what is due once it is seen again, not when it
//! only stops being covered because it was hidden.

use ghostex_gx_chat_core::{ChatContext, ChatCore, ChatRpcMethod, Effect, Event, RpcOutcome};
use serde_json::json;

struct Chat {
    core: ChatCore,
    now: f64,
}

impl Chat {
    /// A started chat whose where line was read once and is due again.
    fn with_a_read_due() -> Self {
        let mut core = ChatCore::new();
        core.state_mut().core.controller_started = true;
        let mut chat = Self {
            core,
            now: 1_800_000_000_000.0,
        };
        let request_id = chat.read(Event::Tick).expect("the first read goes out");
        let result = json!({ "project": "smoke", "git": null });
        let answered = Event::RpcSettled {
            request_id,
            outcome: Box::new(RpcOutcome::Ok { result }),
        };
        assert_eq!(chat.read(answered), None);
        chat
    }

    /// The where line's read `event` sets off, if any.
    fn read(&mut self, event: Event) -> Option<u64> {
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
                    ..
                } => Some(*request_id),
                _ => None,
            })
    }

    fn a_minute_later(&mut self) -> Option<u64> {
        self.now += 60_000.0;
        self.read(Event::Tick)
    }
}

#[test]
fn a_chat_on_screen_reads_again() {
    assert!(Chat::with_a_read_due().a_minute_later().is_some());
}

#[test]
fn a_covered_window_waits_and_reads_once_it_shows() {
    let mut chat = Chat::with_a_read_due();
    assert_eq!(chat.read(Event::WindowCovered { covered: true }), None);
    assert_eq!(chat.a_minute_later(), None);
    assert!(chat.read(Event::WindowCovered { covered: false }).is_some());
}

#[test]
fn hiding_a_covered_chat_reads_nothing_until_it_shows() {
    let mut chat = Chat::with_a_read_due();
    chat.read(Event::WindowCovered { covered: true });
    assert_eq!(chat.a_minute_later(), None);
    // The order `HostCommand::Pause` sends (apps/desktop/src/app/gx_chat/world.rs).
    assert_eq!(chat.read(Event::Visibility { shown: false }), None);
    assert_eq!(chat.read(Event::WindowCovered { covered: false }), None);
    assert_eq!(chat.a_minute_later(), None);
    // Shown again in a window that is still covered.
    assert_eq!(chat.read(Event::WindowCovered { covered: true }), None);
    assert_eq!(chat.read(Event::Visibility { shown: true }), None);
    assert!(chat.read(Event::WindowCovered { covered: false }).is_some());
}
