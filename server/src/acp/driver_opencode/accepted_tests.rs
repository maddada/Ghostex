//! A stand-in OpenCode server with an inbox and a conversation, as 2.6.5 answers.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;

use super::*;
use crate::acp::AcpApprovalLevel;

#[derive(Default)]
struct Stand {
    inbox: Vec<String>,
    conversation: Vec<String>,
    posted: Vec<String>,
    removed: Vec<String>,
    resumed: usize,
    /// Prompts answered with an id and then lost.
    loses: usize,
    /// What waits in the inbox does not start.
    stuck: bool,
    /// Every look is answered with an error.
    silent: bool,
}

impl Stand {
    fn answer(&mut self, method: &str, path: &str, body: &Value) -> (u16, Value) {
        let last = path.rsplit('/').next().unwrap_or_default().to_string();
        if self.silent && method != "POST" {
            return (503, json!({ "message": "busy" }));
        }
        match (method, path) {
            ("POST", path) if path.ends_with("/prompt") => {
                let id = body["id"].as_str().unwrap_or("msg_one").to_string();
                self.posted.push(id.clone());
                if self.loses > 0 {
                    self.loses -= 1;
                } else if !self.inbox.contains(&id) && !self.conversation.contains(&id) {
                    self.inbox.push(id.clone());
                }
                (200, json!({ "data": { "id": id } }))
            }
            ("POST", path) if path.ends_with("/interrupt?resume=true") => {
                self.resumed += 1;
                if !self.stuck {
                    self.conversation.append(&mut self.inbox);
                }
                (200, json!({ "data": { "interrupted": false } }))
            }
            ("GET", path) if path.ends_with("/inbox") => {
                let items: Vec<Value> = self.inbox.iter().map(|id| json!({ "id": id })).collect();
                (200, json!({ "data": items }))
            }
            ("GET", "/api/session/active") => (200, json!({ "data": {} })),
            ("GET", _) if self.conversation.contains(&last) => (200, json!({ "data": {} })),
            ("GET", _) => (404, json!({ "_tag": "MessageNotFoundError" })),
            ("DELETE", _) => {
                self.inbox.retain(|id| *id != last);
                self.removed.push(last);
                (204, Value::Null)
            }
            _ => (400, Value::Null),
        }
    }
}

fn serve(stand: Stand) -> (OpenCodeHttp, Arc<Mutex<Stand>>, Arc<Mutex<OpenCodeState>>) {
    let stand = Arc::new(Mutex::new(stand));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let served = Arc::clone(&stand);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            reader.read_line(&mut first).unwrap();
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some((name, value)) = line.split_once(':') {
                    if name.eq_ignore_ascii_case("content-length") {
                        length = value.trim().parse().unwrap();
                    }
                }
                if line.trim().is_empty() {
                    break;
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let mut words = first.split_whitespace();
            let (method, path) = (words.next().unwrap(), words.next().unwrap());
            let (status, answer) = served.lock().unwrap().answer(
                method,
                path,
                &serde_json::from_slice(&body).unwrap_or(Value::Null),
            );
            let text = if status == 204 {
                String::new()
            } else {
                answer.to_string()
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                text.len()
            );
        }
    });
    let mut state = OpenCodeState::new(
        AcpApprovalLevel::default(),
        false,
        None,
        PathBuf::from("/"),
        Vec::new(),
        None,
        None,
    );
    state.session_id = Some("ses_one".into());
    (
        OpenCodeHttp::new(url, "secret"),
        stand,
        Arc::new(Mutex::new(state)),
    )
}

fn send(http: &OpenCodeHttp, state: &Arc<Mutex<OpenCodeState>>) -> Result<(), String> {
    deliver(http, state, "ses_one", json!({ "text": "bravo" }))
}

fn has_been_idle(state: &Arc<Mutex<OpenCodeState>>) {
    state.lock().unwrap().accepted.idle_since = Some(Instant::now() - GIVEN_UP_AFTER);
}

#[test]
fn a_prompt_parked_behind_a_stopped_turn_is_started_and_never_posted_twice() {
    let (http, stand, state) = serve(Stand::default());
    send(&http, &state).unwrap();
    assert_eq!(state.lock().unwrap().accepted.count(), 1);
    assert!(settle(&http, &state));
    assert!(!settle(&http, &state));
    let stand = stand.lock().unwrap();
    assert_eq!(stand.conversation, ["msg_one"]);
    assert_eq!((stand.posted.len(), stand.resumed), (1, 1));
}

#[test]
fn a_prompt_opencode_lost_goes_again_under_its_own_id_or_is_refused() {
    let (http, stand, state) = serve(Stand {
        loses: 1,
        ..Stand::default()
    });
    send(&http, &state).unwrap();
    assert_eq!(stand.lock().unwrap().posted, ["msg_one", "msg_one"]);
    assert_eq!(stand.lock().unwrap().inbox, ["msg_one"]);

    let (http, stand, state) = serve(Stand {
        loses: 2,
        ..Stand::default()
    });
    assert_eq!(send(&http, &state), Err(NOT_KEPT.to_string()));
    assert_eq!(stand.lock().unwrap().posted.len(), 2);
    assert_eq!(state.lock().unwrap().accepted.count(), 0);
}

#[test]
fn a_prompt_given_up_on_is_taken_out_of_the_inbox_before_it_is_forgotten() {
    let (http, stand, state) = serve(Stand {
        stuck: true,
        ..Stand::default()
    });
    send(&http, &state).unwrap();
    assert!(settle(&http, &state));
    assert!(settle(&http, &state));
    assert!(stand.lock().unwrap().removed.is_empty());
    has_been_idle(&state);
    assert!(!settle(&http, &state));
    assert_eq!(stand.lock().unwrap().removed, ["msg_one"]);
    assert_eq!(stand.lock().unwrap().posted.len(), 1);
}

#[test]
fn a_prompt_opencode_says_nothing_about_stays_followed() {
    let (http, stand, state) = serve(Stand::default());
    send(&http, &state).unwrap();
    stand.lock().unwrap().silent = true;
    state.lock().unwrap().accepted.waiting[0].started_again = true;
    has_been_idle(&state);
    assert!(settle(&http, &state));
    assert_eq!(state.lock().unwrap().accepted.count(), 1);
    assert_eq!(stand.lock().unwrap().posted.len(), 1);
}

/// GitHub #3633: a picked model jumped back to the one the last reply ran on.
#[test]
fn a_picked_model_stays_until_a_newer_reply_names_another() {
    let reply = |id: &str, model: &str| serde_json::json!({"id": id, "type": "assistant", "model": {"providerID": "one", "id": model}});
    let mut state = OpenCodeState::new(
        AcpApprovalLevel::default(),
        false,
        None,
        PathBuf::from("/"),
        Vec::new(),
        None,
        None,
    );
    state.messages = vec![reply("msg_1", "old")];
    state.follow_reported_model(0);
    assert_eq!(state.current_model.as_deref(), Some("one/old"));

    state.note_model_pick("one/new".into(), None);
    // An answer read before the pick, and one after it with no newer reply.
    state.follow_reported_model(0);
    state.follow_reported_model(1);
    assert_eq!(state.current_model.as_deref(), Some("one/new"));

    state.messages.push(reply("msg_2", "third"));
    state.follow_reported_model(1);
    assert_eq!(state.current_model.as_deref(), Some("one/third"));

    // What the session itself names always counts.
    state.note_model_pick("one/new".into(), None);
    state.session_info = serde_json::json!({"model": {"providerID": "one", "id": "fourth"}});
    state.follow_reported_model(2);
    assert_eq!(state.current_model.as_deref(), Some("one/fourth"));
}
