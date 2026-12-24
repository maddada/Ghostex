//! A request sent with a once key (`x-ghostex-request-once`) runs to the end even when its caller
//! stops waiting, and a repeat of the same key from the same caller gets that run's answer instead
//! of running again: it waits for the run still going, or reads the answer kept from it.
//!
//! CDXC:Cli 2026-12-08 WHY:
//! While a rebuild loaded the computer (load average 12), `ghostex coordinator item done`,
//! `needs-you list` and similar calls failed after 15 s with "did not answer … the request may
//! still complete": some updates landed later, some never did (the dropped connection cancelled
//! the handler), so the Inbox showed a finished item as still being built. The user chose to have
//! the CLI keep waiting and retry until gxserver answers ("retry when he's back and available").
//! A write must not apply twice, so the CLI sends one key per command and repeats it on every
//! retry; this answers every repeat from the one run. The CLI repeats a write only against a
//! gxserver that lists [`REQUEST_ONCE_CAPABILITY`] in its health, so older servers never see a
//! write twice. A key is scoped to the caller's credentials and the route, so another caller's
//! key never reads someone else's answer.
//! SEE-ALSO: server/src/ghostex_cli/rpc.rs (`send_gxserver_envelope`, the CLI's retry loop).

use std::{
    collections::HashMap,
    future::Future,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use axum::{
    body::{to_bytes, Body, Bytes},
    http::{HeaderMap, Method, Request, Response, StatusCode},
};
use sha2::{Digest, Sha256};
use tokio::sync::watch;

pub(crate) const REQUEST_ONCE_HEADER: &str = "x-ghostex-request-once";
pub(crate) const REQUEST_ONCE_CAPABILITY: &str = "requestOnce";

/// How long an answer is kept for a repeat of its key; the CLI stops retrying after five minutes.
const KEPT_FOR: Duration = Duration::from_secs(10 * 60);
/// At most this many keys are tracked; past it a new key runs without being kept.
const MAX_KEYS: usize = 1024;
/// The kept answers' bodies together stay under this; the oldest finished ones go first.
const MAX_KEPT_BYTES: usize = 64 * 1024 * 1024;
/// A body larger than this is not buffered for keeping (the CLI reads at most 32 MB).
const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone)]
pub(super) struct KeptAnswer {
    status: StatusCode,
    headers: HeaderMap,
    body: Bytes,
}

enum Entry {
    Running(watch::Receiver<Option<Arc<KeptAnswer>>>),
    Done {
        answer: Arc<KeptAnswer>,
        finished_at: Instant,
    },
}

fn once_entries() -> &'static Mutex<HashMap<[u8; 32], Entry>> {
    static ENTRIES: OnceLock<Mutex<HashMap<[u8; 32], Entry>>> = OnceLock::new();
    ENTRIES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The scoped key of a POST that carries a once key, or `None` to serve it as usual.
pub(super) fn key_of(request: &Request<Body>) -> Option<[u8; 32]> {
    if request.method() != Method::POST {
        return None;
    }
    let headers = request.headers();
    let key = headers
        .get(REQUEST_ONCE_HEADER)?
        .to_str()
        .ok()
        .map(str::trim)
        .filter(|key| !key.is_empty() && key.len() <= 128)?;
    let mut hasher = Sha256::new();
    for part in [
        headers
            .get(axum::http::header::AUTHORIZATION)
            .map(|value| value.as_bytes())
            .unwrap_or_default(),
        headers
            .get(crate::audit::CALLER_SESSION_HEADER)
            .map(|value| value.as_bytes())
            .unwrap_or_default(),
        request.uri().path().as_bytes(),
        key.as_bytes(),
    ] {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    Some(hasher.finalize().into())
}

/// Serves a keyed request: the first one runs `serve` in a task of its own, so it finishes even
/// when its caller hangs up, and every repeat of the key gets the same answer.
pub(super) async fn answer_once<F>(key: [u8; 32], serve: F) -> Response<Body>
where
    F: Future<Output = Response<Body>> + Send + 'static,
{
    let mut serve = Some(serve);
    let waiting = {
        let mut entries = once_entries()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        forget_old(&mut entries);
        match entries.get(&key) {
            Some(Entry::Done { answer, .. }) => return rebuild(answer),
            Some(Entry::Running(receiver)) => Some(receiver.clone()),
            // Too many keys tracked: serve this one as usual, without keeping it.
            None if entries.len() >= MAX_KEYS => None,
            None => {
                let (sender, receiver) = watch::channel(None);
                entries.insert(key, Entry::Running(receiver.clone()));
                let serve = serve.take().expect("served once");
                tokio::spawn(async move {
                    let answer = Arc::new(keep(serve.await).await);
                    {
                        let mut entries = once_entries()
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner());
                        entries.insert(
                            key,
                            Entry::Done {
                                answer: answer.clone(),
                                finished_at: Instant::now(),
                            },
                        );
                        trim_kept_bytes(&mut entries);
                    }
                    let _ = sender.send(Some(answer));
                });
                Some(receiver)
            }
        }
    };
    match (waiting, serve) {
        (Some(receiver), _) => wait_for(key, receiver).await,
        (None, Some(serve)) => serve.await,
        (None, None) => unreachable!("a request is either waited on or served"),
    }
}

async fn wait_for(
    key: [u8; 32],
    mut receiver: watch::Receiver<Option<Arc<KeptAnswer>>>,
) -> Response<Body> {
    match receiver.wait_for(Option::is_some).await {
        Ok(answer) => rebuild(answer.as_ref().expect("waited for an answer")),
        Err(_) => {
            // The run ended without an answer (it panicked): forget the key so a repeat runs again.
            let mut entries = once_entries()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            if matches!(entries.get(&key), Some(Entry::Running(_))) {
                entries.remove(&key);
            }
            super::json_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                serde_json::json!({
                    "error": "internalError",
                    "message": "gxserver failed while answering this request.",
                    "ok": false,
                }),
            )
        }
    }
}

pub(super) async fn keep(response: Response<Body>) -> KeptAnswer {
    let (parts, body) = response.into_parts();
    match to_bytes(body, MAX_BODY_BYTES).await {
        Ok(body) => KeptAnswer {
            status: parts.status,
            headers: parts.headers,
            body,
        },
        Err(_) => KeptAnswer {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            headers: HeaderMap::new(),
            body: Bytes::from_static(
                br#"{"error":"internalError","message":"gxserver's answer was too large to send.","ok":false}"#,
            ),
        },
    }
}

impl KeptAnswer {
    /// An RPC's own result, when it was not a refusal.
    pub(super) fn result(&self) -> Option<serde_json::Value> {
        let mut body: serde_json::Value = serde_json::from_slice(&self.body).ok()?;
        (self.status.is_success() && body["ok"] == true).then(|| body["result"].take())
    }
}

pub(super) fn rebuild(answer: &KeptAnswer) -> Response<Body> {
    let mut response = Response::new(Body::from(answer.body.clone()));
    *response.status_mut() = answer.status;
    *response.headers_mut() = answer.headers.clone();
    response
}

fn forget_old(entries: &mut HashMap<[u8; 32], Entry>) {
    entries.retain(|_, entry| match entry {
        Entry::Running(_) => true,
        Entry::Done { finished_at, .. } => finished_at.elapsed() < KEPT_FOR,
    });
}

fn trim_kept_bytes(entries: &mut HashMap<[u8; 32], Entry>) {
    let mut done: Vec<([u8; 32], Instant, usize)> = entries
        .iter()
        .filter_map(|(key, entry)| match entry {
            Entry::Done {
                answer,
                finished_at,
            } => Some((*key, *finished_at, answer.body.len())),
            Entry::Running(_) => None,
        })
        .collect();
    let mut total: usize = done.iter().map(|(_, _, size)| size).sum();
    if total <= MAX_KEPT_BYTES {
        return;
    }
    done.sort_by_key(|(_, finished_at, _)| *finished_at);
    for (key, _, size) in done {
        if total <= MAX_KEPT_BYTES {
            break;
        }
        entries.remove(&key);
        total -= size;
    }
}
