//! A message its person edited or removed while a copy of it could still be on its way: whichever
//! comes first counts, and the copy is never typed after it.
use super::limit_carry_on::{Chat, Host};
use super::limit_hold::all_taken;
use super::*;
use crate::session_chat_send_requests::{
    begin, take_back, was_attempted, Begin, Outcome, SendRequestKey, TakeBack,
};

#[tokio::test]
async fn a_message_is_taken_back_only_before_it_went_out() {
    let chat = Chat::new("claude", json!({}));
    let paths = &chat.state.paths;
    let named = |id: &str| SendRequestKey::new(&chat.project, &chat.session, id);
    let start = |key: &SendRequestKey| begin(paths, key, "/api/sendSessionChatMessage", &[]);
    let sends = |key: &SendRequestKey| match start(key).unwrap() {
        Begin::Send(attempt) => attempt,
        _ => panic!("{} goes out", key.send_request_id),
    };

    let never_came = named("never-came");
    assert_eq!(take_back(paths, &never_came).unwrap(), TakeBack::Done);
    assert!(matches!(start(&never_came), Ok(Begin::TakenBack)));
    // Asked twice, and a late copy that would interrupt the agent first doesn't do that either.
    assert_eq!(take_back(paths, &never_came).unwrap(), TakeBack::Done);
    assert!(was_attempted(paths, &never_came));

    let refused = named("refused");
    sends(&refused).settle(Outcome::Refused);
    assert_eq!(take_back(paths, &refused).unwrap(), TakeBack::Done);
    assert!(matches!(start(&refused), Ok(Begin::TakenBack)));

    let sent = named("sent");
    let attempt = sends(&sent);
    assert_eq!(take_back(paths, &sent).unwrap(), TakeBack::InFlight);
    attempt.settle(Outcome::Sent(json!({ "ok": true })));
    assert_eq!(take_back(paths, &sent).unwrap(), TakeBack::TooLate);
    assert!(matches!(start(&sent), Ok(Begin::Sent(_))));

    // Ghostex stopped while it was typed, so nobody can say that it never arrived.
    let cut_off = named("cut-off");
    drop(sends(&cut_off));
    assert_eq!(take_back(paths, &cut_off).unwrap(), TakeBack::TooLate);
    assert!(matches!(start(&cut_off), Ok(Begin::Interrupted { .. })));
}

/// The whole way: the question an Edit or Remove asks, then the copy that was still on its way.
#[tokio::test(flavor = "multi_thread")]
async fn a_copy_that_comes_after_its_message_was_taken_back_reaches_no_agent() {
    let chat = Chat::new("claude", json!({}));
    let host = Host::open(&chat, None);
    let call = |path: &'static str, mut params: Value| {
        params["projectId"] = json!(chat.project);
        params["sessionId"] = json!(chat.session);
        let request = rpc_request(path, &chat.state.auth_token, json!({ "params": params }));
        let answer = route_http(chat.state.clone(), request, "taken-back".to_string());
        async move { response_json(answer.await.response).await }
    };
    let ask = |id: &str, take_back: bool| {
        let mut params =
            json!({ "op": "check", "holdId": format!("hold-{id}"), "sendRequestId": id });
        if take_back {
            params["takeBack"] = json!(true);
        }
        call("/api/holdSessionChatAnswer", params)
    };
    let send = |id: &str, text: &str| {
        let params = json!({ "text": text, "sendRequestId": id });
        call("/api/sendSessionChatMessage", params)
    };

    // Only asked, as an older app does: the copy still counts.
    let neither = json!({ "waiting": false, "sent": false });
    assert_eq!(ask("asked", false).await["result"], neither);
    let sent = send("asked", "one").await;
    assert_eq!(sent["ok"], true, "{sent}");
    let too_late = json!({ "waiting": false, "sent": true });
    assert_eq!(ask("asked", true).await["result"], too_late);

    let taken_back = json!({ "waiting": false, "sent": false, "takenBack": true });
    assert_eq!(ask("removed", true).await["result"], taken_back);
    let refused = send("removed", "two").await;
    assert_eq!(refused["error"], "sendTakenBack", "{refused}");
    // This computer's own copy still waits for its time: it is dropped.
    let hold = |id: &str| {
        let body = json!({ "text": "own copy", "sendRequestId": id });
        let params = json!({ "op": "hold", "holdId": format!("hold-{id}"), "forMs": 300,
            "method": "sendSessionChatMessage", "body": body });
        call("/api/holdSessionChatAnswer", params)
    };
    assert_eq!(hold("copied").await["ok"], true);
    assert_eq!(ask("copied", false).await["result"]["waiting"], true);
    assert_eq!(ask("copied", true).await["result"], taken_back);
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    // The words under another id are a new message.
    let sent = send("edited", "three").await;
    assert_eq!(sent["ok"], true, "{sent}");
    all_taken(&host, &["one", "three"]).await;
}
