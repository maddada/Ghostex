use axum::{
    body::Body,
    http::{Request, Response, StatusCode},
};
use serde_json::{json, Map, Value};
use std::{convert::Infallible, net::SocketAddr, sync::Arc, time::Instant};

use crate::{
    domain::{read_domain_rpc_params, DomainRepository, DomainStateError},
    logging::{log_level_from_status, DiagnosticLogScenario, GxserverLogInput},
    protocol::rpc_success_of,
    storage::open_gxserver_database,
};

use super::*;

tokio::task_local! {
    /// The TCP peer of the request being served (`axum`'s `ConnectInfo`), for the routes that
    /// trace where a request came from (`remote_access/tailnet_owner.rs`).
    static CLIENT_ADDRESS: Option<SocketAddr>;
}

/// The TCP peer of the request this task serves, when the listener recorded it.
pub(crate) fn request_client_address() -> Option<SocketAddr> {
    CLIENT_ADDRESS.try_with(|address| *address).ok().flatten()
}

pub(super) async fn handle_http_request(
    state: Arc<AppState>,
    request: Request<Body>,
) -> std::result::Result<Response<Body>, Infallible> {
    let client_address = request
        .extensions()
        .get::<axum::extract::ConnectInfo<SocketAddr>>()
        .map(|info| info.0);
    if let Some(key) = super::request_once::key_of(&request) {
        let serve = CLIENT_ADDRESS.scope(client_address, async move {
            match handle_http_request_inner(state, request).await {
                Ok(response) => response,
                Err(never) => match never {},
            }
        });
        return Ok(super::request_once::answer_once(key, serve).await);
    }
    CLIENT_ADDRESS
        .scope(client_address, handle_http_request_inner(state, request))
        .await
}

#[crate::one_copy]
pub(super) async fn handle_http_request_inner(
    state: Arc<AppState>,
    request: Request<Body>,
) -> std::result::Result<Response<Body>, Infallible> {
    let started_at = Instant::now();
    let _in_flight = super::stall_watch::request_started(request.uri().path());
    let client = request
        .extensions()
        .get::<SocketAddr>()
        .map(|address| address.ip().to_string());
    let headers = request.headers().clone();
    /*
    CDXC:Docs 2026-11-14 DECISION:
    A file link (`/open-file/`) answers with its own cross-origin rule (fonts and, by the user's
    choice Q3119, `.js` and `.mjs` files so module scripts keep loading; file_links/serve.rs), never
    the API's: the API lets the `null` origin read it for the app's own file:// pages, and an HTML
    or Markdown page served from a link runs in a sandbox whose origin is `null` too, so it could
    otherwise read every file of the link's folder.
    */
    let file_link = request
        .uri()
        .path()
        .starts_with(crate::file_links::FILE_LINK_ROUTE_PREFIX);
    // A Live page's link route (visual_pages/linked.rs) answers navigations only, so it gets no
    // cross-origin headers either: with the API's rule (origin `null` allowed) the page's own script
    // could fetch it, follow the redirect and read the linked page, its id and its saved draft.
    let page_link = crate::visual_pages::is_link_route(request.uri().path());
    // A Ghostex App, its icon and its bridge (`/app/<id>…`) answer with their own cross-origin rule
    // (ghostex_apps/bridge.rs allows only the app's own sandboxed page), never the API's: with the
    // API's rule (origin `null` allowed) one app's page could read another app's HTML (review
    // finding 9).
    let app_route = request
        .uri()
        .path()
        .starts_with(crate::ghostex_apps::APP_ROUTE_PREFIX);
    let request_id = request_id(&headers);
    let gzip_wanted = super::link_compression::wants_gzip(&headers)
        && request.method() != axum::http::Method::HEAD
        && !headers.contains_key(axum::http::header::RANGE);
    // Who asked, for the security log (server/src/audit/caller.rs).
    let caller = crate::audit::Caller::from_headers(
        &headers,
        &state.auth_token,
        &state.device_api_tokens,
        &state.security.session_tokens,
    );
    // `route_http` returns its future boxed (route_http/dispatch.rs): moving it through the caller
    // scope by value took over a megabyte of stack in debug builds.
    let mut routed =
        crate::audit::with_caller(caller, route_http(state.clone(), request, request_id)).await;
    if !file_link && !page_link && !app_route {
        apply_cors_headers(&headers, &mut routed.response, &state.config);
    }
    let status = routed.response.status().as_u16();
    let mut details = json!({
        "method": "http",
        "route": routed.endpoint_path,
        "statusCode": status,
    });
    if let Some(size) = routed.response.extensions().get::<BodySizeLimit>() {
        details["requestBytes"] = json!(size.size_bytes);
        details["limitBytes"] = json!(size.limit_bytes);
    }
    if let Some(failure) = routed.response.extensions().get::<BodyReadFailure>() {
        details["errorCode"] = json!(failure.code);
        details["receivedBytes"] = json!(failure.received_bytes);
        details["declaredBytes"] = json!(failure.declared_bytes);
    }
    if let Some(size) = routed.response.extensions().get::<ImageSizeLimit>() {
        details["imageBytes"] = json!(size.size_bytes);
        details["imageLimitBytes"] = json!(size.limit_bytes);
    }
    let _ = state.logger.log_routine(
        DiagnosticLogScenario::ApiRequests,
        GxserverLogInput {
            level: log_level_from_status(status),
            event: "apiRequest".to_string(),
            server_id: Some(state.metadata.server_id.clone()),
            request_id: None,
            client,
            duration_ms: Some(started_at.elapsed().as_millis()),
            // A failed route said only its status code, so a reported 500 could not be traced to its cause.
            error: routed
                .response
                .extensions()
                .get::<crate::session_chat_send_diagnostics::SendFailureReason>()
                .map(|reason| format!("{}: {}", reason.code, reason.message)),
            // The API route under `route`: the log sanitizer redacts every `path` field as a file path,
            // which hid which endpoint was failing.
            details: Some(details),
        },
    );
    let routed_response = super::link_compression::gzip_answer(gzip_wanted, routed.response).await;
    // CDXC:ServerApi 2026-10-23 DECISION:
    // The user chose to stop broadcasting an `apiRequestHandled` frame for every HTTP request served, because no client reads it: the desktop, the web build and `gx-client` dropped it unparsed, nothing in the phone app, the `ghostex` CLI or the extensions reads it, and it was about five frames a second to every open event socket. Clients keep tolerating it (`ServerEvent::ApiRequestHandled`, the `gx-client` peek), because gxservers of older releases still send it.
    Ok(routed_response)
}

pub(super) fn handle_domain_http<F>(
    state: Arc<AppState>,
    endpoint_path: String,
    request_id: String,
    body: Value,
    handler: F,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = RoutedResponse> + Send>>
where
    F: FnOnce(
            &DomainRepository<'_>,
            &rusqlite::Connection,
            &Map<String, Value>,
            &str,
        ) -> std::result::Result<Value, DomainStateError>
        + Send
        + 'static,
{
    handle_domain_http_as(state, endpoint_path, request_id, body, handler)
}

/// `handle_domain_http` for a handler whose result is not a `Value` (listProjects' cached text).
pub(super) fn handle_domain_http_as<R, F>(
    state: Arc<AppState>,
    endpoint_path: String,
    request_id: String,
    body: Value,
    handler: F,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = RoutedResponse> + Send>>
where
    R: serde::Serialize,
    F: FnOnce(
            &DomainRepository<'_>,
            &rusqlite::Connection,
            &Map<String, Value>,
            &str,
        ) -> std::result::Result<R, DomainStateError>
        + Send
        + 'static,
{
    blocking_section(move || domain_http_as(&state, endpoint_path, request_id, &body, handler))
}

/// Runs a domain RPC handler from a thread that is already off the async worker pool (for
/// example inside `tokio::task::spawn_blocking`), marking it off-worker for `storage::fair_busy`.
pub(super) fn handle_domain_http_blocking<F>(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
    handler: F,
) -> RoutedResponse
where
    F: FnOnce(
        &DomainRepository<'_>,
        &rusqlite::Connection,
        &Map<String, Value>,
        &str,
    ) -> std::result::Result<Value, DomainStateError>,
{
    let _off = OffWorker::mark();
    domain_http_as(state, endpoint_path, request_id, body, handler)
}

/// Runs `work`, which blocks (SQLite, a file read), without holding up the other tasks on this
/// async worker: on gxserver's multi-thread runtime the caller first acquires one of
/// `MAX_BLOCKED_SECTIONS` async semaphore permits (so bursts suspend cleanly on Tokio's async task
/// queue instead of running blocking SQLite work inline on async workers), then dispatches `work`
/// to the dedicated LIFO blocking pool (`blocking_pool::run`) while propagating the Tokio runtime
/// handle and request task-locals (`CLIENT_ADDRESS`, `audit::caller`, `chat_compactions::CAUSE`).
/// Inside, a write that finds the database locked waits its turn (`storage::fair_busy`). On a
/// current-thread runtime (tests), `work` runs inline.
///
/// CDXC:ServerApi 2026-11-18 WHY:
/// GitHub #666 (Windows, about 40 agents): gxserver's runtime heartbeat went quiet for up to 131 s
/// and requests sat unanswered, with "database is locked" in the log: the domain routes
/// (`listSessions`, `findSessions` and some 80 more) ran SQLite on the async workers, each waiting
/// up to 5 s on a locked database, so a burst filled every worker. Taking them off the workers
/// alone (76a9d9f13) sent a whole burst into SQLite's busy wait at once, where writes that used to
/// queue failed; a permit around whole handlers (799beeae8) held it across loopback calls and
/// queued reads behind writes. Both were reverted; the turn is now taken only inside SQLite's busy
/// wait (storage/fair_busy.rs).
///
/// CDXC:Memory 2026-12-28 WHY:
/// Replaced `tokio::task::block_in_place` with the LIFO `blocking_pool` (`blocking_pool.rs`):
/// `block_in_place` handed off the worker core through Tokio's FIFO blocking pool on every call,
/// keeping up to 72 blocking threads permanently alive on Linux (~1.5 GiB retained across per-thread
/// `mimalloc` heaps that never received `on_thread_park`) and 47 threads / 58 MB stacks on macOS.
/// Returns a boxed future so the 100+ `route_*_http` arms that await `handle_domain_http` hold
/// only a pointer instead of duplicating `blocking_pool::run` (`select!` + `Sleep` + `oneshot`)
/// into `route_http`'s stack frame (which otherwise overflows 2 MiB debug test stacks).
pub(crate) fn blocking_section<R, F>(
    work: F,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = R> + Send>>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    blocking_section_with_semaphore(Arc::clone(blocked_section_semaphore()), work)
}

fn blocking_section_with_semaphore<R, F>(
    semaphore: Arc<tokio::sync::Semaphore>,
    work: F,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = R> + Send>>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    Box::pin(async move {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return work();
        };
        if runtime.runtime_flavor() != tokio::runtime::RuntimeFlavor::MultiThread {
            return work();
        }
        // Hold the owned permit inside the blocking closure so cancelling the caller future
        // mid-flight never releases concurrency before the running blocking work completes (and
        // cancelling while still queued drops the closure and releases the permit immediately).
        let permit = semaphore.acquire_owned().await.ok();
        let work = with_request_context(work);
        super::blocking_pool::run(move || {
            let _permit = permit;
            let _enter = runtime.enter();
            let _off = OffWorker::mark();
            work()
        })
        .await
    })
}

/// `work` as the request being served now runs it on another thread: with its client's address, its
/// caller for the security log and what caused its compactions.
pub(super) fn with_request_context<R, F>(work: F) -> impl FnOnce() -> R + Send + 'static
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    let client_address = request_client_address();
    let audit_caller = crate::audit::current_caller();
    let compact_cause = crate::chat_compactions::current_cause();
    move || {
        CLIENT_ADDRESS.sync_scope(client_address, || {
            crate::audit::within_caller_sync(audit_caller, || {
                crate::chat_compactions::within_cause_sync(compact_cause, work)
            })
        })
    }
}

const MAX_BLOCKED_SECTIONS: usize = super::blocking_pool::MAX_POOL_THREADS;

fn blocked_section_semaphore() -> &'static Arc<tokio::sync::Semaphore> {
    static SEMAPHORE: std::sync::OnceLock<Arc<tokio::sync::Semaphore>> = std::sync::OnceLock::new();
    SEMAPHORE.get_or_init(|| Arc::new(tokio::sync::Semaphore::new(MAX_BLOCKED_SECTIONS)))
}

/// Marks this thread as off its worker for the section, so its busy waits queue; put back after.
pub(crate) struct OffWorker(bool);

pub(crate) fn mark_off_worker() -> OffWorker {
    OffWorker::mark()
}

impl OffWorker {
    fn mark() -> Self {
        OffWorker(crate::storage::set_off_worker(true))
    }
}

impl Drop for OffWorker {
    fn drop(&mut self) {
        crate::storage::set_off_worker(self.0);
    }
}

fn domain_http_as<R, F>(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
    handler: F,
) -> RoutedResponse
where
    R: serde::Serialize,
    F: FnOnce(
        &DomainRepository<'_>,
        &rusqlite::Connection,
        &Map<String, Value>,
        &str,
    ) -> std::result::Result<R, DomainStateError>,
{
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let db = match open_gxserver_database(&state.paths) {
        Ok(db) => db,
        Err(error) => {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: format!("SQLite gxserver state error: {error}"),
                },
            );
        }
    };
    let server_id = state.metadata.server_id.as_str();
    let repository = DomainRepository::new(&db, server_id);
    // Names the endpoint in any `sessionIdentity.changed` line its handler causes.
    let identity_source =
        crate::session_identity_log::identity_write_source(format!("endpoint:{endpoint_path}"));
    let outcome = handler(&repository, &db, &params, server_id);
    drop(identity_source);
    match outcome {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success_of(request_id, result),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn cancelled_blocking_section_holds_permit_until_running_work_finishes() {
        let sem = Arc::new(tokio::sync::Semaphore::new(1));
        let (started_tx, started_rx) = tokio::sync::oneshot::channel::<()>();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();

        let task = tokio::spawn(blocking_section_with_semaphore(
            Arc::clone(&sem),
            move || {
                let _ = started_tx.send(());
                let _ = release_rx.recv();
            },
        ));
        started_rx.await.unwrap();
        assert_eq!(sem.available_permits(), 0);

        // Cancel the async caller while the blocking closure is still running: the owned permit
        // must stay held by the running closure rather than dropping early on the async task.
        task.abort();
        let _ = task.await;
        tokio::time::sleep(Duration::from_millis(25)).await;
        assert_eq!(
            sem.available_permits(),
            0,
            "permit must stay held until running blocking work finishes"
        );

        let _ = release_tx.send(());
        let deadline = Instant::now() + Duration::from_secs(5);
        while sem.available_permits() != 1 {
            assert!(
                Instant::now() < deadline,
                "permit was not released after running blocking work finished"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}
