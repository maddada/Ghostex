use crate::app::{helpers::*, model::*};
use futures::{FutureExt as _, channel::oneshot, future::LocalBoxFuture};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::Duration;

/// Async so the browser build (apps/gpui-web), which has no blocking sockets, can share both call sites; here the body still blocks, on the background thread every caller already runs it on. The chat's own calls come through [`start`], which gives the ones people wait for a thread of their own.
pub(crate) async fn request(
    remote: Option<GpuiRemoteGxserverRequestTarget>,
    endpoint: &str,
    params: &Value,
) -> Result<Value, Value> {
    use crate::app::project_file_trust as trust;
    // The chat's worktree tray making a new worktree of a repository whose project file is not
    // trusted yet: ask, then send again (app/project_file_trust.rs, as gx_store/rpc.rs does).
    if !trust::marks(endpoint, params) {
        return request_once(remote, endpoint, params).await;
    }
    let first = request_once(remote.clone(), endpoint, &trust::marked(params, true)).await;
    let refused = matches!(&first, Err(error) if error["code"] == trust::TRUST_ERROR_CODE);
    let Some(project_id) = trust::project_id(params).filter(|_| refused) else {
        return first;
    };
    let Ok(status) = request_once(
        remote.clone(),
        trust::PROJECT_FILE_PATH,
        &json!({ "projectId": project_id }),
    )
    .await
    else {
        return first;
    };
    let trusted = trust::ask(&status).await
        && request_once(
            remote.clone(),
            trust::PROJECT_FILE_PATH,
            &json!({ "projectId": project_id, "action": "trust" }),
        )
        .await
        .is_ok();
    request_once(remote, endpoint, &trust::marked(params, trusted)).await
}

/// What a person waits for: a chat's messages, what they send into it, and Stop.
fn has_a_thread_of_its_own(endpoint: &str) -> bool {
    matches!(
        endpoint,
        "/api/readSessionChat"
            | "/api/sendSessionChatMessage"
            | "/api/queueSessionChatPrompt"
            | "/api/sendSessionChatQueuedPrompt"
            | "/api/answerSessionChatPrompt"
            | "/api/interruptSessionChat"
            | "/api/rewindSessionChat"
            // Keeps a message for a computer that is away, on this computer's own gxserver.
            | "/api/holdSessionChatSend"
    )
}

/// Starts `call`, a chat's request to `endpoint`, and gives its answer to whoever awaits the result.
/// `before_message`: a message goes out only once this is answered (gx_chat/saves.rs).
///
/// CDXC:SessionChat 2026-12-30 WHY:
/// A call here blocks its thread until it is answered: up to 60 s when a computer is silent, and up
/// to 16 minutes for a message to an agent in the middle of its turn. The background executor has
/// as many threads as the computer has cores on Linux, so a few such calls held them all, and every
/// other chat waited behind them: with 3 threads, 28 chats open and a computer that answered no
/// read, 3 reads went out in a minute. Now those a person waits for hold up nothing and wait for
/// nothing.
pub(super) fn start(
    endpoint: &str,
    before_message: bool,
    background: &gpui::BackgroundExecutor,
    call: impl Future<Output = Result<Value, Value>> + Send + 'static,
) -> LocalBoxFuture<'static, Result<Value, Value>> {
    if !before_message && !has_a_thread_of_its_own(endpoint) {
        return background.spawn(call).boxed_local();
    }
    match on_its_own_thread(call) {
        Ok(answer) => {
            let endpoint = endpoint.to_string();
            async move {
                answer.await.unwrap_or_else(|_| {
                    Err(json!({"message":"The gxserver request was dropped.","endpoint":endpoint}))
                })
            }
            .boxed_local()
        }
        Err(call) => background.spawn(call).boxed_local(),
    }
}

/// Runs `call` on a new thread, once, and to its end even when nobody waits for the answer any
/// more: a message on its way must not depend on its chat staying open. There is no queue it could
/// be left in. `Err` gives the call back, not begun, when the computer has no thread to give.
fn on_its_own_thread<F>(call: F) -> Result<oneshot::Receiver<F::Output>, F>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    fn take<F>(call: &Mutex<Option<F>>) -> Option<F> {
        call.lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
    }
    let (sender, answer) = oneshot::channel();
    // Taken once: by the thread, or by the caller when the thread did not start.
    let call = Arc::new(Mutex::new(Some(call)));
    let given = Arc::clone(&call);
    let started = std::thread::Builder::new()
        .name("ghostex-chat-call".into())
        .spawn(move || {
            if let Some(call) = take(&given) {
                let _ = sender.send(futures::executor::block_on(call));
            }
        });
    match started {
        Ok(_) => Ok(answer),
        Err(_) => take(&call).map_or(Ok(answer), Err),
    }
}

async fn request_once(
    remote: Option<GpuiRemoteGxserverRequestTarget>,
    endpoint: &str,
    params: &Value,
) -> Result<Value, Value> {
    let params = &finish_when_approved(endpoint, params);
    let response = match shared_read_key(remote.as_ref(), endpoint, params) {
        Some(key) => shared_read(key, || transport(remote, endpoint, params)),
        None => transport(remote, endpoint, params),
    }
    .map_err(|message| {
        // Another account holds the port: say so, not the generic "Couldn't reach Ghostex"
        // (ghostex_paths::loopback_owner).
        #[cfg(not(target_family = "wasm"))]
        if ghostex_paths::loopback_owner::is_foreign_listener_message(&message) {
            return json!({
                "code": ghostex_paths::loopback_owner::FOREIGN_LISTENER_CODE,
                "message": message,
                "endpoint": endpoint,
            });
        }
        json!({"message":message,"endpoint":endpoint})
    })?;
    let (status, body) = response;
    let mut envelope: Value = serde_json::from_str(&body).map_err(
        |_| json!({"message":"Ghostex's answer couldn't be read. Try again.","endpoint":endpoint}),
    )?;
    if envelope["ok"] == false {
        return Err(
            json!({"code":envelope["error"],"message":envelope["message"],"endpoint":endpoint}),
        );
    }
    if !(200..300).contains(&status) || envelope["ok"] != true {
        return Err(
            json!({"message":format!("gxserver request failed with HTTP {status}."),"endpoint":endpoint}),
        );
    }
    // The extension API answers its own shape (`{ok, effects}` for a chat extension's action,
    // gx-chat-core extras/chat_extensions.rs), not the `{ok, result}` envelope.
    if endpoint.starts_with("/api/ext/") && envelope.get("result").is_none() {
        return Ok(envelope);
    }
    Ok(envelope["result"].take())
}

/// The user's own Stop and prompt answers ask gxserver to finish them itself if they wait for an
/// approval, and to say so in plain words (a connected computer's gxserver 11.1.0 and 11.1.1; a
/// later gxserver never asks for these and ignores the flag).
fn finish_when_approved(endpoint: &str, params: &Value) -> Value {
    let mut params = params.clone();
    if matches!(
        endpoint,
        "/api/interruptSessionChat" | "/api/answerSessionChatPrompt"
    ) {
        if let Some(object) = params.as_object_mut() {
            object.insert("finishWhenApproved".to_string(), Value::Bool(true));
        }
    }
    params
}

/// CDXC:SessionChat 2026-10-31 WHY:
/// gxserver answers a send once it has typed it, and a send to a mid-turn agent waits up to five minutes for each of its three attempts to show on screen (session_chat_send/busy_input_wait.rs). This call used to give up after 60 s of silence: the message left the thread and went back to the chat box with a socket error while gxserver went on typing it, so the agent could still take a message the user then sent again, and the real answer minutes later had nobody listening (GitHub #374). The wait is the send's; only a daemon that has stopped answering should end it.
const SEND_RPC_TIMEOUT: Duration = Duration::from_secs(16 * 60);
/// CDXC:SessionChat 2026-12-29 WHY:
/// GitHub #3118: rewinding a stopped Native chat runs wake + host rewind in a detached task while
/// the HTTP request waits up to 55 s before returning an in-progress answer; matching the phone's
/// 75 s RPC timeout gives network/proxy overhead room so the desktop receives that answer cleanly.
const REWIND_RPC_TIMEOUT: Duration = Duration::from_secs(75);

fn request_timeout(endpoint: &str) -> Duration {
    match endpoint {
        "/api/sendSessionChatMessage" => SEND_RPC_TIMEOUT,
        "/api/rewindSessionChat" => REWIND_RPC_TIMEOUT,
        _ => Duration::from_secs(60),
    }
}

/// CDXC:SessionChat 2026-11-05 WHY: how long a chat call rides out a gxserver restart (a closed
/// port, or a connection it dropped while stopping) before its error shows. 5 s covered an
/// in-place `start-server`, but a rebuild's restart and gxserver's own startup gate take longer,
/// and every miss put a socket error on the chat; past this the chat says it couldn't reach
/// Ghostex and offers Retry.
const RESTART_WAIT: Duration = Duration::from_secs(20);

fn transport(
    remote: Option<GpuiRemoteGxserverRequestTarget>,
    endpoint: &str,
    params: &Value,
) -> Result<(u16, String), String> {
    let timeout = request_timeout(endpoint);
    match remote {
        Some(target) => {
            gpui_remote_gxserver_post_typed_operation(&target, endpoint, params, timeout)
        }
        None => {
            gxserver_post_typed_operation_across_restart(endpoint, params, timeout, RESTART_WAIT)
        }
    }
}

/// CDXC:SessionChat 2026-10-31 WHY:
/// The chat core gives a read 30 s before it settles it as unanswered and asks again, but the
/// request underneath keeps going until its socket has been silent for 60 s. Over a slow link to
/// a remote machine (GitHub #361) a transcript window can take longer than 30 s to arrive, so the
/// retry started a second download of the same window beside the first, then a third, each one
/// slowing the others: measured through a 1 Mbps, ~1 s, 8% loss link, three chats opening at once
/// never loaded that way. A remote read asked for again with the same parameters while the first
/// is still on the wire now waits for that one and gets its answer. Only remote `readSessionChat`
/// is shared, and only while it is in flight: a read asked for after one finished always goes out
/// fresh, so a resync never gets an answer older than its request needed.
fn shared_read_key(
    remote: Option<&GpuiRemoteGxserverRequestTarget>,
    endpoint: &str,
    params: &Value,
) -> Option<String> {
    let remote = remote?;
    (endpoint == "/api/readSessionChat").then(|| {
        format!(
            "{}|{}|{endpoint}|{params}",
            remote.machine_id, remote.local_port
        )
    })
}

type TransportResult = Result<(u16, String), String>;

#[derive(Default)]
struct SharedRead {
    result: Mutex<Option<TransportResult>>,
    done: Condvar,
}

static SHARED_READS: LazyLock<Mutex<HashMap<String, Arc<SharedRead>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Runs `run` for `key` unless the same request is already in flight, in which case it waits for
/// that one's answer.
fn shared_read(key: String, run: impl FnOnce() -> TransportResult) -> TransportResult {
    let (shared, leader) = {
        let mut reads = SHARED_READS
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        match reads.get(&key) {
            Some(shared) => (shared.clone(), false),
            None => {
                let shared = Arc::new(SharedRead::default());
                reads.insert(key.clone(), shared.clone());
                (shared, true)
            }
        }
    };
    if leader {
        let result = run();
        SHARED_READS
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(&key);
        *shared
            .result
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(result.clone());
        shared.done.notify_all();
        return result;
    }
    let mut result = shared
        .result
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    while result.is_none() {
        result = shared
            .done
            .wait(result)
            .unwrap_or_else(|poison| poison.into_inner());
    }
    result
        .clone()
        .unwrap_or_else(|| Err("The gxserver request was dropped.".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;

    #[test]
    fn a_read_asked_for_again_while_on_the_wire_shares_the_first_answer() {
        let runs = Arc::new(AtomicUsize::new(0));
        let key = "test-share|/api/readSessionChat|{}".to_string();
        let first = {
            let (runs, key) = (runs.clone(), key.clone());
            thread::spawn(move || {
                shared_read(key, || {
                    runs.fetch_add(1, Ordering::SeqCst);
                    thread::sleep(Duration::from_millis(300));
                    Ok((200, "first".to_string()))
                })
            })
        };
        thread::sleep(Duration::from_millis(100));
        let again = shared_read(key.clone(), || {
            runs.fetch_add(1, Ordering::SeqCst);
            Ok((200, "second".to_string()))
        });
        assert_eq!(again, Ok((200, "first".to_string())));
        assert_eq!(first.join().unwrap(), Ok((200, "first".to_string())));
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        // Once it finished, the next read goes out fresh.
        let later = shared_read(key, || {
            runs.fetch_add(1, Ordering::SeqCst);
            Ok((200, "fresh".to_string()))
        });
        assert_eq!(later, Ok((200, "fresh".to_string())));
        assert_eq!(runs.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_call_goes_out_once_whatever_else_waits_and_whoever_still_listens() {
        let (open, gate) = std::sync::mpsc::channel::<()>();
        let gate = Arc::new(Mutex::new(gate));
        let made = Arc::new(AtomicUsize::new(0));
        let call = || {
            let (gate, made) = (gate.clone(), made.clone());
            on_its_own_thread(async move {
                made.fetch_add(1, Ordering::SeqCst);
                let _ = gate.lock().unwrap().recv();
            })
            .ok()
            .expect("a thread")
        };
        // More than a computer has cores, and none is answered yet.
        let waiting: Vec<_> = (0..40).map(|_| call()).collect();
        // The chat of this one is closed: its message goes out all the same.
        drop(call());
        // Another message is sent and answered while all of those wait.
        let another = on_its_own_thread(async { "sent" }).ok().expect("a thread");
        assert_eq!(futures::executor::block_on(another), Ok("sent"));

        drop(open);
        for call in waiting {
            assert_eq!(futures::executor::block_on(call), Ok(()));
        }
        for _ in 0..200 {
            if made.load(Ordering::SeqCst) == 41 {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(made.load(Ordering::SeqCst), 41);
    }

    #[test]
    fn what_may_take_longer_than_a_minute_has_a_thread_of_its_own() {
        for endpoint in ["/api/sendSessionChatMessage", "/api/rewindSessionChat"] {
            assert!(request_timeout(endpoint) > Duration::from_secs(60));
            assert!(has_a_thread_of_its_own(endpoint));
        }
        assert!(!has_a_thread_of_its_own("/api/setSessionChatDraft"));
    }

    #[test]
    fn only_remote_transcript_reads_are_shared() {
        let target = GpuiRemoteGxserverRequestTarget {
            capabilities: GpuiRemoteGxserverCapabilities::default(),
            code_server_component_platform: None,
            execution_target: GpuiRemoteExecutionTarget::PosixHost,
            local_port: 43_210,
            token: "t".into(),
            machine_id: "m".into(),
        };
        let params = json!({"projectId":"p","sessionId":"s","limit":300});
        assert!(shared_read_key(Some(&target), "/api/readSessionChat", &params).is_some());
        assert!(shared_read_key(None, "/api/readSessionChat", &params).is_none());
        assert!(shared_read_key(Some(&target), "/api/sendSessionChatMessage", &params).is_none());
        let mut first = target.clone();
        first.local_port = 0;
        first.machine_id = "remote-link-S01".into();
        let mut second = first.clone();
        second.machine_id = "remote-link-S90".into();
        assert_ne!(
            shared_read_key(Some(&first), "/api/readSessionChat", &params),
            shared_read_key(Some(&second), "/api/readSessionChat", &params)
        );
        // A page of older history asks with other parameters, so it never waits on the window.
        let page = json!({"projectId":"p","sessionId":"s","limit":200,"beforeOffset":9});
        assert_ne!(
            shared_read_key(Some(&target), "/api/readSessionChat", &params),
            shared_read_key(Some(&target), "/api/readSessionChat", &page)
        );
    }
}
