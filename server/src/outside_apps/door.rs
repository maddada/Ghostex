//! The door: the one listener apps outside Ghostex reach, on 127.0.0.1, behind the tunnel or the
//! user's own proxy. It runs only while "Let other apps in" is on.
//!
//! It answers MCP and the sign-in, 404 for everything else, and never passes anything on to
//! gxserver's own port. Behind the tunnel every visitor looks like 127.0.0.1, so nothing here goes
//! by who is calling: what is open to all is counted together, and an app with a good token has a
//! count of its own that strangers can't use up. An app without one always hears so (401,
//! `invalid_grant`), however busy it is here: "too many" would keep it from renewing.

use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use axum::body::{to_bytes, Body};
use axum::http::{header, HeaderMap, HeaderValue, Method, Request, Response, StatusCode};
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::{watch, Semaphore};
use tokio::time::timeout;

use super::oauth::{self, Params, Refusal, SignIn, SignInError};
use super::page::{self, Page};
use super::service::now_ms;
use super::sign_in::{NotBegun, PageAnswer, Picked, Redeemed, SignIns};
use crate::server::AppState;

use super::store::{Closing, NewTokens, OutsideApp, Refreshed, Store, Tokens, ACCESS_MS};

const CONNECTIONS_MAX: usize = 128;
const HEADERS_WITHIN: Duration = Duration::from_secs(10);
const BODY_WITHIN: Duration = Duration::from_secs(20);
const CONNECTION_LIVES: Duration = Duration::from_secs(15 * 60);
const OAUTH_BODY_MAX: usize = 32 * 1024;
const MCP_BODY_MAX: usize = 256 * 1024;

/// What is counted, and how often a minute it may happen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Counted {
    /// Metadata, the sign-in page and anything unknown.
    Open,
    Register,
    Revoke,
    /// Status calls with a secret no page has.
    UnknownPage,
}

impl Counted {
    fn a_minute(self) -> usize {
        match self {
            Self::Open => 240,
            Self::Register => 30,
            Self::Revoke | Self::UnknownPage => 120,
        }
    }
}

/// Calls a minute an app with a good token may make.
const APP_CALLS_A_MINUTE: usize = 240;
/// Times a minute it may renew its tokens: each is a write to the disk.
const APP_RENEWALS_A_MINUTE: usize = 30;

#[derive(Default)]
struct Counts {
    kinds: HashMap<Counted, VecDeque<i64>>,
    apps: HashMap<String, VecDeque<i64>>,
    renewals: HashMap<String, VecDeque<i64>>,
}

/// Notes one more at `now_ms`; false when the last minute already had `max`.
fn one_more(times: &mut VecDeque<i64>, max: usize, now_ms: i64) -> bool {
    while times.front().is_some_and(|at| at + 60_000 <= now_ms) {
        times.pop_front();
    }
    if times.len() >= max {
        return false;
    }
    times.push_back(now_ms);
    true
}

/// What the door tells the rest of gxserver.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Note {
    Connected {
        app_id: String,
        name: String,
    },
    /// An old copy of its sign-in was used: the user has to know.
    CopyUsed {
        app_id: String,
        name: String,
    },
    /// The app signed itself out.
    SignedOut {
        app_id: String,
        name: String,
    },
}

/// The connected apps, the sign-ins waiting for them and what was counted.
///
/// `sign_ins` is a short lock: nothing is stored, told or waited for while it is held. The store
/// has two of its own, `writing` and then `kept`.
pub(crate) struct Runtime {
    pub(crate) store: Store,
    sign_ins: Mutex<SignIns>,
    counts: Mutex<Counts>,
    tell: Box<dyn Fn(Note) + Send + Sync>,
    pub(super) messages: super::send::Messages,
    pub(super) events: super::events::Log,
    pub(super) visits: super::visits::Visits,
    /// Each app's turn to read something (`turn_to_look`).
    turns: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// The gxserver the tools work in, once it runs.
    state: OnceLock<Weak<AppState>>,
    /// What happens once while the next thing is read for an app.
    #[cfg(test)]
    while_reading: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Runtime {
    pub(crate) fn new(store: Store, tell: Box<dyn Fn(Note) + Send + Sync>) -> Self {
        Self {
            store,
            sign_ins: Mutex::new(SignIns::default()),
            counts: Mutex::new(Counts::default()),
            tell,
            messages: super::send::Messages::default(),
            events: super::events::Log::default(),
            visits: super::visits::Visits::default(),
            turns: Mutex::default(),
            state: OnceLock::new(),
            #[cfg(test)]
            while_reading: Mutex::default(),
        }
    }

    #[cfg(test)]
    pub(super) fn while_reading(&self, happens: impl FnOnce() + Send + 'static) {
        *locked(&self.while_reading) = Some(Box::new(happens));
    }

    /// Whether what `while_reading` was given has happened.
    #[cfg(test)]
    pub(super) fn has_read(&self) -> bool {
        locked(&self.while_reading).is_none()
    }

    #[cfg(test)]
    pub(super) fn begins_to_read(&self) {
        let mut held = locked(&self.while_reading);
        if let Some(happens) = held.take() {
            happens();
        }
    }

    pub(super) fn turn_to_look(&self, app_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        locked(&self.turns)
            .entry(app_id.to_string())
            .or_default()
            .clone()
    }

    pub(crate) fn work_in(&self, state: &Arc<AppState>) {
        let _ = self.state.set(Arc::downgrade(state));
    }

    pub(super) fn state(&self) -> Option<Arc<AppState>> {
        self.state.get().and_then(Weak::upgrade)
    }

    pub(crate) fn sign_ins<T>(&self, with: impl FnOnce(&mut SignIns) -> T) -> T {
        with(&mut locked(&self.sign_ins))
    }

    fn may(&self, counted: Counted, now_ms: i64) -> bool {
        let mut counts = locked(&self.counts);
        let times = counts.kinds.entry(counted).or_default();
        one_more(times, counted.a_minute(), now_ms)
    }

    fn app_may(&self, app_id: &str, now_ms: i64) -> bool {
        let mut counts = locked(&self.counts);
        let times = counts.apps.entry(app_id.to_string()).or_default();
        one_more(times, APP_CALLS_A_MINUTE, now_ms)
    }

    fn app_may_renew(&self, app_id: &str, now_ms: i64) -> bool {
        let mut counts = locked(&self.counts);
        let times = counts.renewals.entry(app_id.to_string()).or_default();
        one_more(times, APP_RENEWALS_A_MINUTE, now_ms)
    }
}

/// The port the door listens on now, 0 while it is closed. It is never shared as a link.
static PORT: AtomicU16 = AtomicU16::new(0);

pub(crate) fn is_door_port(port: u16) -> bool {
    port == super::service::OWN_ADDRESS_PORT || (port != 0 && port == PORT.load(Ordering::Relaxed))
}

/// Dropped with the listener: its port may be shared again.
struct PortFree(u16);

impl Drop for PortFree {
    fn drop(&mut self) {
        let _ = PORT.compare_exchange(self.0, 0, Ordering::Relaxed, Ordering::Relaxed);
    }
}

/// The running listener. Dropped, it ends soon; [`Door::close`] also waits until its port is free.
pub(crate) struct Door {
    pub(crate) address: SocketAddr,
    pub(crate) origin: String,
    open: watch::Sender<()>,
    listening: tokio::task::JoinHandle<()>,
}

impl Door {
    /// Closes every connection and gives the port back.
    pub(crate) async fn close(self) {
        drop(self.open);
        let _ = self.listening.await;
    }
}

pub(crate) async fn bind(port: u16) -> Result<TcpListener, String> {
    TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|error| format!("Couldn't open port {port} for other apps: {error}"))
}

/// Answers on `listener` for `origin`, the public `https://host[:port]` it is reached by.
pub(crate) fn serve(
    runtime: Arc<Runtime>,
    origin: String,
    listener: TcpListener,
) -> Result<Door, String> {
    let address = listener.local_addr().map_err(|error| error.to_string())?;
    PORT.store(address.port(), Ordering::Relaxed);
    let (open, closed) = watch::channel(());
    let served: Arc<str> = origin.as_str().into();
    let port_free = PortFree(address.port());
    let listening = tokio::spawn(async move {
        let _port_free = port_free;
        let places = Arc::new(Semaphore::new(CONNECTIONS_MAX));
        let mut ends = closed.clone();
        loop {
            let next = async {
                let place = places.clone().acquire_owned().await;
                (place, listener.accept().await)
            };
            let (place, stream) = tokio::select! {
                _ = ends.changed() => return,
                next = next => match next {
                    (Ok(place), Ok((stream, _))) => (place, stream),
                    _ => {
                        // Out of file handles, say: not a loop that keeps a core busy.
                        tokio::time::sleep(Duration::from_millis(200)).await;
                        continue;
                    }
                },
            };
            let _ = stream.set_nodelay(true);
            let (runtime, origin, mut ends) = (runtime.clone(), served.clone(), closed.clone());
            tokio::spawn(async move {
                let _place = place;
                let service = service_fn(move |request: Request<hyper::body::Incoming>| {
                    let (runtime, origin) = (runtime.clone(), origin.clone());
                    async move {
                        let request = request.map(Body::new);
                        Ok::<_, std::convert::Infallible>(answer(runtime, origin, request).await)
                    }
                });
                let connection = hyper::server::conn::http1::Builder::new()
                    .timer(TokioTimer::new())
                    .header_read_timeout(HEADERS_WITHIN)
                    .serve_connection(TokioIo::new(stream), service);
                tokio::select! {
                    _ = ends.changed() => {}
                    _ = timeout(CONNECTION_LIVES, connection) => {}
                }
            });
        }
    });
    Ok(Door {
        address,
        origin,
        open,
        listening,
    })
}

/// The request as the routes read it.
pub(super) struct Asked {
    method: Method,
    path: String,
    query: String,
    pub(super) headers: HeaderMap,
    pub(super) body: Vec<u8>,
}

#[cfg(test)]
impl Asked {
    pub(super) fn post(headers: HeaderMap, body: Vec<u8>) -> Self {
        Self {
            method: Method::POST,
            path: oauth::MCP_PATH.into(),
            query: String::new(),
            headers,
            body,
        }
    }
}

async fn answer(runtime: Arc<Runtime>, origin: Arc<str>, request: Request<Body>) -> Response<Body> {
    let (parts, body) = request.into_parts();
    if !is_for(&origin, &parts.headers, parts.uri.host()) {
        return plain(StatusCode::MISDIRECTED_REQUEST, "Not here.");
    }
    if !runtime.store.read(|apps| apps.on) {
        return plain(StatusCode::NOT_FOUND, "Not here.");
    }
    let path = parts.uri.path().to_string();
    let max = if path == oauth::MCP_PATH {
        MCP_BODY_MAX
    } else {
        OAUTH_BODY_MAX
    };
    // Nobody without a good token gets a large body read.
    let app = if path == oauth::MCP_PATH && parts.method == Method::POST {
        match signed_in(&runtime, &origin, &parts.headers) {
            Ok(app) => Some(app),
            Err(refused) => return *refused,
        }
    } else {
        None
    };
    let body = match timeout(BODY_WITHIN, to_bytes(body, max)).await {
        Ok(Ok(bytes)) => bytes.to_vec(),
        Ok(Err(_)) => return plain(StatusCode::PAYLOAD_TOO_LARGE, "Too long."),
        Err(_) => return plain(StatusCode::REQUEST_TIMEOUT, "Too slow."),
    };
    let asked = Asked {
        method: parts.method,
        path,
        query: parts.uri.query().unwrap_or_default().to_string(),
        headers: parts.headers,
        body,
    };
    if let Some(app) = app {
        return super::mcp::answer(&runtime, &app, &asked).await;
    }
    // Everything else is short, but may wait for the disk.
    tokio::task::spawn_blocking(move || route(&runtime, &origin, &asked))
        .await
        .unwrap_or_else(|_| plain(StatusCode::INTERNAL_SERVER_ERROR, "Try again."))
}

/// Whether the request names this door's public host. A page in a browser on this computer (also
/// one that rebinds its own name to 127.0.0.1) names another, or none.
fn is_for(origin: &str, headers: &HeaderMap, in_line: Option<&str>) -> bool {
    let own = origin.strip_prefix("https://").unwrap_or(origin);
    let mut hosts = headers.get_all(header::HOST).iter();
    let (Some(host), None) = (hosts.next(), hosts.next()) else {
        return false;
    };
    let Ok(host) = host.to_str() else {
        return false;
    };
    in_line.is_none()
        && host
            .strip_suffix(":443")
            .unwrap_or(host)
            .eq_ignore_ascii_case(own)
}

/// Whether a browser sent this from another site.
fn from_another_site(origin: &str, headers: &HeaderMap) -> bool {
    headers
        .get(header::ORIGIN)
        .is_some_and(|sent| sent.as_bytes() != origin.as_bytes())
}

/// The app whose access token this is; its level, projects and on/off are read again by each tool.
fn signed_in(
    runtime: &Runtime,
    origin: &str,
    headers: &HeaderMap,
) -> Result<OutsideApp, Box<Response<Body>>> {
    let now = now_ms();
    if from_another_site(origin, headers) {
        return Err(Box::new(plain(
            StatusCode::FORBIDDEN,
            "Not from a web page.",
        )));
    }
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, token)| token.trim());
    let app = token.and_then(|token| {
        runtime
            .store
            .read(|apps| apps.by_access_token(token, now).cloned())
    });
    let Some(app) = app else {
        let error = if token.is_some() {
            "error=\"invalid_token\", "
        } else {
            ""
        };
        let mut response = json_answer(
            StatusCode::UNAUTHORIZED,
            &json!({ "error": "invalid_token", "error_description": "Sign in to Ghostex first." }),
        );
        let ask = format!(
            "Bearer {error}resource_metadata=\"{origin}/.well-known/oauth-protected-resource{}\"",
            oauth::MCP_PATH
        );
        set(&mut response, "www-authenticate", &ask);
        return Err(Box::new(response));
    };
    if !runtime.app_may(&app.id, now) {
        return Err(Box::new(too_many()));
    }
    Ok(app)
}

fn route(runtime: &Runtime, origin: &str, asked: &Asked) -> Response<Body> {
    let now = now_ms();
    let get = asked.method == Method::GET;
    let post = asked.method == Method::POST;
    let known = [
        oauth::MCP_PATH,
        oauth::AUTHORIZE_PATH,
        oauth::TOKEN_PATH,
        oauth::REGISTER_PATH,
        oauth::REVOKE_PATH,
        page::STATUS_PATH,
    ];
    match asked.path.as_str() {
        page::STATUS_PATH if post => status(runtime, origin, asked, now),
        oauth::TOKEN_PATH if post => token(runtime, origin, asked, now),
        oauth::REGISTER_PATH if post => {
            if !runtime.may(Counted::Register, now) {
                return too_many();
            }
            register(runtime, asked, now)
        }
        oauth::REVOKE_PATH if post => {
            if !runtime.may(Counted::Revoke, now) {
                return too_many();
            }
            revoke(runtime, asked)
        }
        path => {
            if !runtime.may(Counted::Open, now) {
                return too_many();
            }
            match path {
                "/.well-known/oauth-protected-resource"
                | "/.well-known/oauth-protected-resource/mcp"
                    if get =>
                {
                    json_answer(StatusCode::OK, &oauth::protected_resource(origin))
                }
                "/.well-known/oauth-authorization-server" if get => {
                    json_answer(StatusCode::OK, &oauth::authorization_server(origin))
                }
                oauth::AUTHORIZE_PATH if get => authorize(runtime, origin, asked, now),
                path if known.contains(&path) => {
                    let mut response = plain(StatusCode::METHOD_NOT_ALLOWED, "Not this way.");
                    let allow = if path == oauth::AUTHORIZE_PATH {
                        "GET"
                    } else {
                        "POST"
                    };
                    set(&mut response, "allow", allow);
                    response
                }
                _ => plain(StatusCode::NOT_FOUND, "Not here."),
            }
        }
    }
}

fn register(runtime: &Runtime, asked: &Asked, now: i64) -> Response<Body> {
    let Ok(body) = serde_json::from_slice::<Value>(&asked.body) else {
        return refused(&oauth::refusal("invalid_client_metadata", "Send JSON."));
    };
    let key = runtime.store.read(|apps| apps.signing_key.clone());
    match oauth::register(&key, &body) {
        Ok(client) => json_answer(
            StatusCode::CREATED,
            &json!({
                "client_id": client.id,
                "client_id_issued_at": now / 1000,
                "client_name": client.name,
                "redirect_uris": client.redirects,
                "grant_types": ["authorization_code", "refresh_token"],
                "response_types": ["code"],
                "token_endpoint_auth_method": "none",
            }),
        ),
        Err(refusal) => refused(&refusal),
    }
}

fn authorize(runtime: &Runtime, origin: &str, asked: &Asked, now: i64) -> Response<Body> {
    // Before anything is read or sent back: anybody can register, and nobody but the user opens
    // the window.
    if !runtime.sign_ins(|all| all.is_open(now)) {
        return html(page::window_closed());
    }
    let Some(params) = Params::parse(&asked.query) else {
        return html(page::message(
            "This sign-in can't be read",
            "Start it again in the app.",
        ));
    };
    let key = runtime.store.read(|apps| apps.signing_key.clone());
    let sign_in = match oauth::check_sign_in(&key, origin, &params) {
        Ok(sign_in) => sign_in,
        Err(SignInError::Page(text)) => {
            return html(page::message("This sign-in won't work", &text))
        }
        Err(SignInError::Back { location }) => {
            let mut response = plain(StatusCode::FOUND, "");
            set(&mut response, "location", &location);
            set(&mut response, "referrer-policy", "no-referrer");
            return response;
        }
    };
    match runtime.sign_ins(|all| all.begin(sign_in, now)) {
        Ok(begun) => html(page::waiting(&begun.code, &begun.page_secret)),
        Err(NotBegun::Closed) => html(page::window_closed()),
        Err(NotBegun::TooMany) => html(page::message(
            "Too many sign-ins at once",
            "Wait a minute, then start it again in the app.",
        )),
    }
}

fn status(runtime: &Runtime, origin: &str, asked: &Asked, now: i64) -> Response<Body> {
    // Our own page sends no referrer, and a browser may then hide its origin as "null". Its secret
    // is what protects this call.
    let hidden = asked
        .headers
        .get(header::ORIGIN)
        .is_some_and(|sent| sent == "null");
    if !hidden && from_another_site(origin, &asked.headers) {
        return plain(StatusCode::FORBIDDEN, "Not from another page.");
    }
    let body: Value = serde_json::from_slice(&asked.body).unwrap_or_default();
    let secret = body["secret"].as_str().unwrap_or_default();
    // Open pages are few and ask often, so only secrets nobody has are counted.
    if !runtime.sign_ins(|all| all.knows_page(secret)) && !runtime.may(Counted::UnknownPage, now) {
        return too_many();
    }
    let answer = match runtime.sign_ins(|all| all.page(secret, now)) {
        PageAnswer::Waiting => json!({ "state": "waiting" }),
        PageAnswer::Go(location) => json!({ "state": "go", "location": location }),
        PageAnswer::Over => json!({ "state": "over" }),
    };
    json_answer(StatusCode::OK, &answer)
}

fn token(runtime: &Runtime, origin: &str, asked: &Asked, now: i64) -> Response<Body> {
    let given = trade(runtime, origin, asked, now);
    match given {
        Ok(tokens) => json_answer(
            StatusCode::OK,
            &json!({
                "access_token": tokens.access,
                "token_type": "Bearer",
                "expires_in": ACCESS_MS / 1000,
                "refresh_token": tokens.refresh,
            }),
        ),
        Err(refusal) if refusal.error == LATER => {
            let mut response =
                json_answer(StatusCode::SERVICE_UNAVAILABLE, &refusal_body(&refusal));
            set(&mut response, "retry-after", "5");
            response
        }
        Err(refusal) => refused(&refusal),
    }
}

const LATER: &str = "temporarily_unavailable";

fn trade(runtime: &Runtime, origin: &str, asked: &Asked, now: i64) -> Result<NewTokens, Refusal> {
    let body = std::str::from_utf8(&asked.body).unwrap_or_default();
    let params = Params::parse(body)
        .ok_or_else(|| oauth::refusal("invalid_request", "A value was sent twice."))?;
    let get = |name: &str| params.get(name).unwrap_or_default();
    if !oauth::resource_matches(origin, params.get("resource")) {
        return Err(oauth::refusal(
            "invalid_target",
            "Not this computer's address.",
        ));
    }
    match get("grant_type") {
        "authorization_code" => {
            let (code, client_id) = (get("code"), get("client_id"));
            let (redirect, verifier) = (params.get("redirect_uri"), get("code_verifier"));
            let id: String = oauth::random_token().chars().take(12).collect();
            let redeemed =
                runtime.sign_ins(|all| all.redeem(code, client_id, redirect, verifier, &id, now));
            match redeemed {
                Redeemed::Good { sign_in, picked } => {
                    let_in(runtime, code, id, sign_in, picked, now)
                }
                Redeemed::Again { app_id } => {
                    copy_used(runtime, app_id, None);
                    Err(no_good())
                }
                Redeemed::Invalid => Err(no_good()),
            }
        }
        "refresh_token" => {
            let (refresh, client_id) = (get("refresh_token"), get("client_id"));
            let holder = runtime
                .store
                .read(|apps| apps.holder_of(refresh).map(|app| app.id.clone()));
            if holder.is_some_and(|id| !runtime.app_may_renew(&id, now)) {
                return Err(later());
            }
            match runtime.store.refresh(refresh, client_id, now) {
                Refreshed::New(tokens) => Ok(tokens),
                Refreshed::Later => Err(later()),
                Refreshed::Unknown => Err(no_good()),
                Refreshed::SignedOut { app_id, name } => {
                    copy_used(runtime, app_id, Some(name));
                    Err(no_good())
                }
            }
        }
        _ => Err(oauth::refusal(
            "unsupported_grant_type",
            "Use authorization_code or refresh_token.",
        )),
    }
}

fn no_good() -> Refusal {
    oauth::refusal("invalid_grant", "Sign in again.")
}

fn later() -> Refusal {
    oauth::refusal(LATER, "Try again in a moment.")
}

/// Stores the app whose code was just used, and gives it its first tokens.
pub(super) fn let_in(
    runtime: &Runtime,
    code: &str,
    id: String,
    sign_in: SignIn,
    picked: Picked,
    now: i64,
) -> Result<NewTokens, Refusal> {
    let app = OutsideApp {
        id: id.clone(),
        name: sign_in.client.name.clone(),
        kind: picked.kind,
        return_host: oauth::return_host(&sign_in.redirect),
        client_id: sign_in.client.id,
        level: picked.level,
        projects: picked.projects,
        computers: picked.computers,
        enabled: true,
        connected_at_ms: now,
        last_used_at_ms: None,
        tokens: Tokens::default(),
        later: serde_json::Map::new(),
    };
    let name = app.name.clone();
    let is_on = || runtime.store.read(|apps| apps.on);
    let Ok(added) = runtime.store.change(|apps| apps.add(app, now)) else {
        if !is_on() {
            return Err(no_good());
        }
        runtime.sign_ins(|all| all.give_back(code));
        return Err(later());
    };
    let tokens = added.ok_or_else(no_good)?;
    // Switched off meanwhile: it doesn't come in with the next On. Looked at only now, since an Off
    // that comes while the app is written counts at the end of that.
    if !is_on() {
        let _ = runtime.store.close(Closing::Remove(id));
        return Err(no_good());
    }
    if runtime.sign_ins(|all| all.was_copied(code)) {
        copy_used(runtime, id, Some(name));
        return Err(no_good());
    }
    (runtime.tell)(Note::Connected { app_id: id, name });
    Ok(tokens)
}

/// Signs the app out (again, if the store already did) and tells the user.
fn copy_used(runtime: &Runtime, app_id: String, name: Option<String>) {
    let name = name.or_else(|| {
        runtime
            .store
            .read(|apps| apps.app(&app_id).map(|app| app.name.clone()))
    });
    let _ = runtime.store.close(Closing::SignOut(app_id.clone()));
    if let Some(name) = name {
        (runtime.tell)(Note::CopyUsed { app_id, name });
    }
}

/// An app that signs itself out. The answer is the same for a token nobody has.
fn revoke(runtime: &Runtime, asked: &Asked) -> Response<Body> {
    let body = std::str::from_utf8(&asked.body).unwrap_or_default();
    let holder = Params::parse(body).and_then(|params| {
        let token = params.get("token")?.to_string();
        runtime.store.read(|apps| {
            let app = apps.holder_of(&token)?;
            Some((app.id.clone(), app.name.clone()))
        })
    });
    if let Some((app_id, name)) = holder {
        let _ = runtime.store.close(Closing::SignOut(app_id.clone()));
        (runtime.tell)(Note::SignedOut { app_id, name });
    }
    json_answer(StatusCode::OK, &json!({}))
}

pub(super) fn set(response: &mut Response<Body>, name: &'static str, value: &str) {
    if let Ok(value) = HeaderValue::from_str(value) {
        response.headers_mut().insert(name, value);
    }
}

fn with(status: StatusCode, kind: &str, body: String) -> Response<Body> {
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    set(&mut response, "content-type", kind);
    set(&mut response, "cache-control", "no-store");
    set(&mut response, "x-content-type-options", "nosniff");
    response
}

pub(super) fn plain(status: StatusCode, text: &str) -> Response<Body> {
    with(status, "text/plain; charset=utf-8", text.to_string())
}

pub(super) fn json_answer(status: StatusCode, body: &Value) -> Response<Body> {
    with(status, "application/json", body.to_string())
}

fn refusal_body(refusal: &Refusal) -> Value {
    json!({ "error": refusal.error, "error_description": refusal.description })
}

fn refused(refusal: &Refusal) -> Response<Body> {
    json_answer(StatusCode::BAD_REQUEST, &refusal_body(refusal))
}

fn too_many() -> Response<Body> {
    let mut response = plain(StatusCode::TOO_MANY_REQUESTS, "Too many requests.");
    set(&mut response, "retry-after", "60");
    response
}

fn html(page: Page) -> Response<Body> {
    let mut response = Response::new(Body::from(page.html));
    for (name, value) in page.headers {
        set(&mut response, name, &value);
    }
    response
}

#[cfg(test)]
#[path = "door_tests.rs"]
mod tests;
