//! `ghostex-answer-box`: keeps the answers of a shared Live page while the computer they are for is off
//! (README.md). It holds only what it can't read: a visitor's browser locks the answers with a key that only
//! that computer can open (server/src/sharing/answer_box.rs, server/src/sharing/online/loader.html).
//!
//! CDXC:Sharing 2026-12-29 DECISION:
//! User, on answers that waited in the visitor's browser: "like what if tab sleeps? i dont get that part, i think we can upload the responses easily to somewhere pls think of best place", then picked our own relay (Q3503) over each user's own Cloudflare account and over the visitor sending them by mail.
//!
//! CDXC:Sharing 2026-12-29 WHY:
//! A program of its own beside the share relay and the push relay, so putting it there, restarting it or a flood of answers never touches a shared chat or a phone alert. A box is named by the SHA-256 of the secret that opens it: the visitors know the name and can only put something in, and nothing here has to be kept secret.

mod limits;
mod listen;
mod store;

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq as _;

use limits::{caller, Both, Limiter, Place, Places, Rate};
use listen::Peer;
use store::{is_answer_id, is_box_id, on_disk as on_disk_bytes, Limits, Ms, Refusal, Store};

const USAGE: &str = "usage: ghostex-answer-box --dir <folder> [--listen 127.0.0.1:58820] [--behind-proxy] [--max-total-mb 1024]";
/// Answers coming in at once, each at most `Limits::answer_bytes`, and how many of them from one caller.
const COMING: (usize, usize) = (24, 4);
/// Answers being collected at once. Places of their own: slow collectors must not keep visitors out.
const GOING: (usize, usize) = (16, 4);
/// How long an answer may take to come in or go out. The computer that collects gives up after 20 s.
const TIME: Duration = Duration::from_secs(30);

struct App {
    store: Store,
    limits: Limits,
    behind_proxy: bool,
    coming: Places,
    going: Places,
    /// Every request.
    asks: Limiter,
    /// New boxes.
    boxes: Both,
    /// Bytes put into boxes.
    bytes: Both,
}

type Shared = State<Arc<App>>;

fn now_ms() -> Ms {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as Ms)
}

/// Visitors come from GitHub Pages, so every answer can be read from any site.
fn reply(status: StatusCode, body: Value) -> Response {
    let mut response = (status, Json(body)).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    response
}

fn done() -> Response {
    reply(StatusCode::OK, json!({ "ok": true }))
}

fn no(status: StatusCode, error: &str) -> Response {
    reply(status, json!({ "ok": false, "error": error }))
}

fn slow_down(seconds: u64) -> Response {
    let mut response = no(StatusCode::TOO_MANY_REQUESTS, "rate-limited");
    if let Ok(value) = HeaderValue::from_str(&seconds.to_string()) {
        response.headers_mut().insert(header::RETRY_AFTER, value);
    }
    response
}

fn busy() -> Response {
    no(StatusCode::SERVICE_UNAVAILABLE, "busy")
}

fn refused(refusal: Refusal) -> Response {
    match refusal {
        Refusal::Closed => no(StatusCode::NOT_FOUND, "closed"),
        Refusal::BoxFull => no(StatusCode::INSUFFICIENT_STORAGE, "box-full"),
        Refusal::Full => no(StatusCode::INSUFFICIENT_STORAGE, "full"),
        Refusal::Disk => no(StatusCode::INTERNAL_SERVER_ERROR, "disk"),
    }
}

impl App {
    fn caller(&self, peer: SocketAddr, headers: &HeaderMap) -> IpAddr {
        // The last entry is the one Caddy adds.
        let forwarded = self.behind_proxy.then(|| {
            headers
                .get_all("x-forwarded-for")
                .iter()
                .filter_map(|value| value.to_str().ok())
                .flat_map(|value| value.split(','))
                .next_back()
                .and_then(|entry| entry.trim().parse().ok())
        });
        caller(forwarded.flatten().unwrap_or(peer.ip()))
    }

    fn admit(&self, who: IpAddr) -> Result<(), Response> {
        self.asks.take(who, 1.0, Instant::now()).map_err(slow_down)
    }

    /// Only the box's own computer has the secret its name is the hash of.
    fn owner(&self, id: &str, headers: &HeaderMap) -> Result<(), Response> {
        let secret = headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .filter(|secret| is_box_id(secret))
            .unwrap_or_default();
        let named = hex::encode(Sha256::digest(secret.as_bytes()));
        if is_box_id(id) && bool::from(named.as_bytes().ct_eq(id.as_bytes())) {
            Ok(())
        } else {
            Err(no(StatusCode::FORBIDDEN, "not-yours"))
        }
    }
}

/// The disk is slow next to the network, so it gets a thread of its own.
async fn on_disk<T: Send + 'static>(
    app: &Arc<App>,
    work: impl FnOnce(&App) -> T + Send + 'static,
) -> Result<T, Response> {
    let app = app.clone();
    tokio::task::spawn_blocking(move || work(&app))
        .await
        .map_err(|_| no(StatusCode::INTERNAL_SERVER_ERROR, "disk"))
}

async fn body_of(request: Request<Body>, most: usize) -> Result<Bytes, Response> {
    match tokio::time::timeout(TIME, axum::body::to_bytes(request.into_body(), most)).await {
        Ok(Ok(bytes)) => Ok(bytes),
        Ok(Err(_)) => Err(no(StatusCode::PAYLOAD_TOO_LARGE, "too-large")),
        Err(_) => Err(no(StatusCode::REQUEST_TIMEOUT, "too-slow")),
    }
}

/// `PUT /answers/v1/<box>` `{"until": <ms>|null}`: takes answers until then.
async fn open(
    State(app): Shared,
    ConnectInfo(Peer(peer)): ConnectInfo<Peer>,
    Path(id): Path<String>,
    request: Request<Body>,
) -> Result<Response, Response> {
    let who = app.caller(peer, request.headers());
    app.admit(who)?;
    app.owner(&id, request.headers())?;
    let body = body_of(request, 1024).await?;
    let until = serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|body| match body.get("until")? {
            Value::Null => Some(None),
            until => until.as_i64().map(Some),
        })
        .ok_or_else(|| no(StatusCode::BAD_REQUEST, "bad-request"))?;
    if !app.store.holds(&id) {
        app.boxes
            .take(who, 1.0, Instant::now())
            .map_err(slow_down)?;
    }
    on_disk(&app, move |app| app.store.open_box(&id, until, now_ms()))
        .await?
        .map_err(refused)?;
    Ok(done())
}

/// `GET /answers/v1/<box>`: what waits, oldest first.
async fn list(
    State(app): Shared,
    ConnectInfo(Peer(peer)): ConnectInfo<Peer>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Response, Response> {
    app.admit(app.caller(peer, &headers))?;
    app.owner(&id, &headers)?;
    let all = on_disk(&app, move |app| app.store.list(&id, now_ms()))
        .await?
        .map_err(refused)?;
    let all: Vec<Value> = all
        .into_iter()
        .map(|(id, answer)| json!({ "id": id, "at": answer.at, "bytes": answer.bytes }))
        .collect();
    Ok(reply(StatusCode::OK, json!({ "ok": true, "answers": all })))
}

/// `DELETE /answers/v1/<box>`: the page is no longer shared.
async fn close(
    State(app): Shared,
    ConnectInfo(Peer(peer)): ConnectInfo<Peer>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Response, Response> {
    app.admit(app.caller(peer, &headers))?;
    app.owner(&id, &headers)?;
    match on_disk(&app, move |app| app.store.close(&id)).await? {
        true => Ok(done()),
        false => Err(refused(Refusal::Disk)),
    }
}

/// `POST /answers/v1/<box>/<answer>`: a visitor's locked answers. No header is needed, so a browser sends it
/// without asking first.
async fn add(
    State(app): Shared,
    ConnectInfo(Peer(peer)): ConnectInfo<Peer>,
    Path((id, answer)): Path<(String, String)>,
    request: Request<Body>,
) -> Result<Response, Response> {
    let who = app.caller(peer, request.headers());
    app.admit(who)?;
    if !is_box_id(&id) || !is_answer_id(&answer) {
        return Err(no(StatusCode::BAD_REQUEST, "bad-request"));
    }
    app.store.room(&id, 1, now_ms()).map_err(refused)?;
    // Kept until it is on disk.
    let place = app.coming.take(who).ok_or_else(busy)?;
    let sealed = body_of(request, app.limits.answer_bytes).await?;
    if sealed.is_empty() {
        return Err(no(StatusCode::BAD_REQUEST, "bad-request"));
    }
    app.bytes
        .take(
            who,
            on_disk_bytes(sealed.len() as u64) as f64,
            Instant::now(),
        )
        .map_err(slow_down)?;
    on_disk(&app, move |app| {
        let _place = place;
        app.store.add(&id, &answer, &sealed, now_ms())
    })
    .await?
    .map_err(refused)?;
    Ok(done())
}

/// An answer on its way out keeps its place until the last byte has left, not only until it was handed on.
struct Going {
    sealed: Vec<u8>,
    _place: Place,
}

impl AsRef<[u8]> for Going {
    fn as_ref(&self) -> &[u8] {
        &self.sealed
    }
}

/// `GET /answers/v1/<box>/<answer>`: the locked bytes.
async fn read(
    State(app): Shared,
    ConnectInfo(Peer(peer)): ConnectInfo<Peer>,
    Path((id, answer)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Response, Response> {
    let who = app.caller(peer, &headers);
    app.admit(who)?;
    app.owner(&id, &headers)?;
    let _place = app.going.take(who).ok_or_else(busy)?;
    let going = on_disk(&app, move |app| {
        let sealed = app.store.read(&id, &answer)?;
        Ok(sealed.map(|sealed| Going { sealed, _place }))
    })
    .await?
    .map_err(refused)?
    .ok_or_else(|| no(StatusCode::NOT_FOUND, "not-here"))?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        Bytes::from_owner(going),
    )
        .into_response())
}

/// `DELETE /answers/v1/<box>/<answer>`: the computer has it.
async fn remove(
    State(app): Shared,
    ConnectInfo(Peer(peer)): ConnectInfo<Peer>,
    Path((id, answer)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Response, Response> {
    app.admit(app.caller(peer, &headers))?;
    app.owner(&id, &headers)?;
    match on_disk(&app, move |app| app.store.remove(&id, &answer)).await? {
        true => Ok(done()),
        false => Err(refused(Refusal::Disk)),
    }
}

async fn health(State(app): Shared) -> Response {
    let (boxes, answers, bytes) = app.store.counts();
    reply(
        StatusCode::OK,
        json!({ "ok": true, "boxes": boxes, "answers": answers, "bytes": bytes, "most": app.limits.all_bytes }),
    )
}

struct Args {
    dir: PathBuf,
    listen: SocketAddr,
    behind_proxy: bool,
    limits: Limits,
}

fn args() -> Result<Args, String> {
    let (mut dir, mut behind_proxy, mut limits) = (None, false, Limits::default());
    let mut listen = SocketAddr::from(([127, 0, 0, 1], 58820));
    let mut rest = std::env::args().skip(1);
    while let Some(name) = rest.next() {
        let mut value = || rest.next().ok_or(format!("{name} needs a value\n{USAGE}"));
        match name.as_str() {
            "--dir" => dir = Some(PathBuf::from(value()?)),
            "--listen" => listen = value()?.parse().map_err(|_| USAGE.to_string())?,
            "--behind-proxy" => behind_proxy = true,
            "--max-total-mb" => {
                let mb: u64 = value()?.parse().map_err(|_| USAGE.to_string())?;
                limits.all_bytes = mb * 1024 * 1024;
            }
            _ => return Err(USAGE.to_string()),
        }
    }
    let dir = dir.ok_or(USAGE.to_string())?;
    Ok(Args {
        dir,
        listen,
        behind_proxy,
        limits,
    })
}

async fn run() -> Result<(), String> {
    let args = args()?;
    let store = Store::open(&args.dir, args.limits)
        .map_err(|error| format!("cannot read {}: {error}", args.dir.display()))?;
    let (boxes, answers, bytes) = store.counts();
    let mb = 1024.0 * 1024.0;
    let app = Arc::new(App {
        store,
        limits: args.limits,
        behind_proxy: args.behind_proxy,
        coming: Places::new(COMING.0, COMING.1),
        going: Places::new(GOING.0, GOING.1),
        asks: Limiter::new(Rate {
            burst: 240.0,
            per_hour: 7200.0,
        }),
        boxes: Both::new(
            Rate {
                burst: 30.0,
                per_hour: 30.0,
            },
            2.0,
        ),
        // Together 1 GiB takes one caller more than ten days.
        bytes: Both::new(
            Rate {
                burst: 20.0 * mb,
                per_hour: 4.0 * mb,
            },
            2.0,
        ),
    });
    let router = Router::new()
        .route("/answers/healthz", get(health))
        .route("/answers/v1/{box}", get(list).put(open).delete(close))
        .route(
            "/answers/v1/{box}/{answer}",
            get(read).post(add).delete(remove),
        )
        .with_state(app.clone());
    tokio::spawn(async move {
        let mut hourly = tokio::time::interval(Duration::from_secs(3600));
        loop {
            hourly.tick().await;
            app.asks.prune(Instant::now());
            app.boxes.prune(Instant::now());
            app.bytes.prune(Instant::now());
            let _ = on_disk(&app, |app| app.store.prune(now_ms())).await;
        }
    });
    let listener = listen::Timed::bind(args.listen, TIME)
        .map_err(|error| format!("cannot listen on {}: {error}", args.listen))?;
    // Nothing else is ever written down: no address, no box, no time.
    println!(
        "listening on {}; {boxes} boxes, {answers} answers, {bytes} bytes",
        args.listen
    );
    let stop = async {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("SIGTERM handler");
        tokio::select! {
            _ = term.recv() => {}
            _ = tokio::signal::ctrl_c() => {}
        }
    };
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<Peer>(),
    )
    .with_graceful_shutdown(stop)
    .await
    .map_err(|error| error.to_string())
}

#[tokio::main]
async fn main() {
    if let Err(error) = run().await {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
