//! A new chat's first message against its worktree choice, driven as a host drives the core.

use serde_json::{json, Value};

use crate::wire::RpcOutcome;
use crate::{ChatContext, ChatCore, ChatRpcMethod, Effect, Event, StorageKey, UserAction};

struct Host {
    core: ChatCore,
    now_ms: f64,
    turn: u128,
    /// The reads of the worktree choices still out.
    reads: Vec<u64>,
    /// Every start of a worktree, and every message that went to the agent where the chat is.
    starts: Vec<Value>,
    delivered: Vec<Value>,
    returned: Vec<String>,
}

impl Host {
    /// A draft as it is right after it moved to another project: nothing read yet.
    fn moved() -> Self {
        let mut core = ChatCore::new();
        core.state_mut().session.agent = Some("claude".into());
        core.state_mut().session.available_agents = Some(json!([]));
        core.state_mut().core.controller_started = true;
        Self {
            core,
            now_ms: 1_798_300_000_000.0,
            turn: 0,
            reads: Vec::new(),
            starts: Vec::new(),
            delivered: Vec::new(),
            returned: Vec::new(),
        }
    }

    fn drive(&mut self, event: Event) {
        let mut events = vec![event];
        for _ in 0..60 {
            if events.is_empty() {
                return;
            }
            let mut next = Vec::new();
            for event in events {
                self.turn += 1;
                let context = ChatContext {
                    now_ms: self.now_ms,
                    ..Default::default()
                }
                .with_random_ids([0x1000 + self.turn, 0x2000 + self.turn]);
                for effect in self.core.handle(event, context) {
                    next.extend(self.perform(effect));
                }
            }
            events = next;
        }
        panic!("the core never settled");
    }

    fn perform(&mut self, effect: Effect) -> Option<Event> {
        match effect {
            Effect::WriteStorage { key, .. } => Some(Event::StorageWritten { key, error: None }),
            Effect::FlushStorage { store } => Some(Event::StorageWritten {
                key: StorageKey {
                    store,
                    suffix: String::new(),
                },
                error: None,
            }),
            Effect::SendRpc {
                request_id,
                method,
                params,
            } => {
                match method {
                    ChatRpcMethod::DraftWorktree if params["start"].is_object() => {
                        self.starts.push(params["start"].clone());
                        return None;
                    }
                    ChatRpcMethod::DraftWorktree if *params == json!({}) => {
                        self.reads.push(request_id);
                        return None;
                    }
                    ChatRpcMethod::SendSessionChatMessage
                    | ChatRpcMethod::QueueSessionChatPrompt => {
                        self.delivered.push(*params);
                        return None;
                    }
                    // gxserver would send this one by itself, in the project's folder.
                    ChatRpcMethod::HoldSessionChatAnswer if params["op"] == "hold" => {
                        self.delivered.push(params["body"].clone());
                    }
                    _ => {}
                }
                Some(Event::RpcSettled {
                    request_id,
                    outcome: Box::new(RpcOutcome::Ok { result: json!({}) }),
                })
            }
            Effect::HostAction { action, params } => {
                if action == "submissionFailed" {
                    self.returned
                        .push(params["text"].as_str().unwrap_or_default().to_string());
                }
                None
            }
            _ => None,
        }
    }

    fn send(&mut self, text: &str, id: &str, worktree: Value) {
        self.send_with(text, id, worktree, 0);
    }

    fn send_with(&mut self, text: &str, id: &str, worktree: Value, unsend_ms: u64) {
        let mut action = json!({ "type": "send", "text": text, "sendRequestId": id,
            "unsendMs": unsend_ms,
            "draftVersion": { "draftId": format!("draft-{id}"), "revision": 1 } });
        if !worktree.is_null() {
            action["worktree"] = worktree;
        }
        let action: UserAction = serde_json::from_value(action).expect("the action parses");
        self.drive(Event::Action(Box::new(action)));
    }

    fn answer(&mut self, outcome: RpcOutcome) {
        let request_id = self.reads.remove(0);
        self.drive(Event::RpcSettled {
            request_id,
            outcome: Box::new(outcome),
        });
    }

    fn project(&mut self, answer: Value) {
        self.answer(RpcOutcome::Ok { result: answer });
    }

    fn fails(&mut self, code: Option<&str>) {
        self.answer(RpcOutcome::Err {
            code: code.map(str::to_string),
            message: "no".into(),
            endpoint: Some("/api/draftWorktree".into()),
        });
    }

    fn wait(&mut self, ms: f64) {
        self.now_ms += ms;
        self.drive(Event::Tick);
    }

    fn nothing_went(&self) -> bool {
        self.starts.is_empty() && self.delivered.is_empty() && self.returned.is_empty()
    }
}

fn git(remembered: &str) -> Value {
    json!({
        "available": true,
        "movable": true,
        "currentBranch": "main",
        "branches": [{"name": "main", "current": true}, {"name": "develop"}],
        "worktrees": [{"name": "old", "branch": "old", "worktreeKey": "k-old"}],
        "remembered": { "mode": remembered },
        "move": null,
    })
}

#[test]
fn a_moved_drafts_new_worktree_waits_for_the_project_and_starts_there() {
    for unsend_ms in [0, 5_000] {
        let mut host = Host::moved();
        host.send_with("bake", "s1", json!({ "mode": "newWorktree" }), unsend_ms);
        host.wait(6_000.0);
        assert!(host.nothing_went(), "unsend {unsend_ms}");
        // The project remembers its own folder: what the user picked wins.
        host.project(git("folder"));
        assert_eq!(host.starts.len(), 1, "unsend {unsend_ms}");
        assert_eq!(host.starts[0]["mode"], "newWorktree");
        assert_eq!(host.starts[0]["baseBranch"], "main");
        assert_eq!(host.starts[0]["text"], "bake");
        assert!(host.delivered.is_empty(), "unsend {unsend_ms}");
    }
}

#[test]
fn a_branch_or_an_existing_worktree_of_the_project_goes_along() {
    let mut host = Host::moved();
    host.send(
        "bake",
        "s1",
        json!({ "mode": "newWorktree", "baseBranch": "develop" }),
    );
    host.project(git("folder"));
    assert_eq!(host.starts[0]["baseBranch"], "develop");

    let mut host = Host::moved();
    host.send(
        "bake",
        "s1",
        json!({ "mode": "existingWorktree", "worktreeKey": "k-old" }),
    );
    host.project(git("folder"));
    assert_eq!(host.starts[0]["worktreeKey"], "k-old");
}

#[test]
fn a_worktree_that_is_gone_brings_the_message_back() {
    let mut host = Host::moved();
    host.send(
        "bake",
        "s1",
        json!({ "mode": "existingWorktree", "worktreeKey": "k-gone" }),
    );
    host.project(git("folder"));
    assert_eq!(host.returned, vec!["bake"]);
    assert!(host.starts.is_empty() && host.delivered.is_empty());
}

#[test]
fn nothing_picked_follows_the_projects_own_choice() {
    let mut host = Host::moved();
    host.send("bake", "s1", json!({}));
    assert!(host.nothing_went());
    host.project(git("newWorktree"));
    assert_eq!(host.starts.len(), 1);

    let mut host = Host::moved();
    host.send("bake", "s1", json!({}));
    host.project(git("folder"));
    assert_eq!(host.delivered.len(), 1);
}

#[test]
fn this_folder_does_not_wait() {
    let mut host = Host::moved();
    host.send("bake", "s1", json!({ "mode": "folder" }));
    assert_eq!(host.delivered.len(), 1);
}

#[test]
fn a_project_without_git_brings_the_message_back_and_the_next_send_goes() {
    let mut host = Host::moved();
    host.send("bake", "s1", json!({ "mode": "newWorktree" }));
    host.project(json!({ "available": false, "movable": true, "projectName": "Notes" }));
    assert_eq!(host.returned, vec!["bake"]);
    assert!(host.starts.is_empty() && host.delivered.is_empty());
    let tray = crate::menus::draft_worktree::tray(host.core.state()).expect("tray");
    assert_eq!(tray["status"]["state"], "failed");

    host.send("bake", "s2", Value::Null);
    assert_eq!(host.delivered.len(), 1);
}

#[test]
fn a_read_that_fails_never_starts_in_the_folder() {
    // Nobody answered: it asks again by itself.
    let mut host = Host::moved();
    host.send("bake", "s1", json!({ "mode": "newWorktree" }));
    host.fails(None);
    assert!(host.nothing_went());
    host.wait(2_500.0);
    host.project(git("folder"));
    assert_eq!(host.starts.len(), 1);

    // Refused: the message comes back, and the next Send reads again.
    let mut host = Host::moved();
    host.send("bake", "s1", json!({ "mode": "newWorktree" }));
    host.fails(Some("internalError"));
    assert_eq!(host.returned, vec!["bake"]);
    host.send("bake", "s2", Value::Null);
    assert!(host.delivered.is_empty());
    host.project(git("folder"));
    assert_eq!(host.starts.len(), 1);
    assert!(host.delivered.is_empty());
}
