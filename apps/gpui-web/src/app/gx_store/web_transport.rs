//! The browser's gxserver transport: `fetch` for RPC and one `WebSocket` for the event stream, in place of the native client's `ureq` and `tungstenite` thread (`packages/gx-client`). Everything arrives on the page's one thread, so events go into a channel the GPUI task drains.
use futures::channel::mpsc::UnboundedSender;
use ghostex_gx_chat_core::session::constants::request_timeout;
use serde_json::{Value, json};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{MessageEvent, Request, RequestInit, Response, WebSocket};

const PROTOCOL_VERSION: u64 = 1;

/// Where the daemon is and the token that opens it, as `ghostex web` hands them out.
#[derive(Clone, Debug)]
pub(crate) struct GxserverEndpoint {
    pub(crate) base_url: String,
    pub(crate) auth_token: String,
}

thread_local! {
    static CURRENT_ENDPOINT: std::cell::RefCell<Option<GxserverEndpoint>> = const { std::cell::RefCell::new(None) };
}

/// The daemon the page is connected to, for the shared files that make their own calls.
pub(crate) fn current_endpoint() -> Option<GxserverEndpoint> {
    CURRENT_ENDPOINT.with(|endpoint| endpoint.borrow().clone())
}

pub(crate) enum StreamEvent {
    Open,
    Frame(String),
    Closed,
}

fn js_error(error: JsValue) -> String {
    error
        .as_string()
        .or_else(|| {
            js_sys::JSON::stringify(&error)
                .ok()
                .and_then(|s| s.as_string())
        })
        .unwrap_or_else(|| "unknown JavaScript error".to_string())
}

async fn post_envelope_timed(
    url: &str,
    token: Option<&str>,
    bootstrap_secret: Option<&str>,
    body: &Value,
    timeout: std::time::Duration,
) -> Result<Value, String> {
    use futures::future::{Either, select};
    let controller = web_sys::AbortController::new()
        .map_err(|_| "Unable to start a timed request.".to_string())?;
    let signal = controller.signal();
    let request = std::pin::pin!(post_envelope_with(
        url,
        token,
        bootstrap_secret,
        body,
        Some(&signal),
    ));
    let deadline = std::pin::pin!(sleep_ms(timeout.as_millis().min(i32::MAX as u128) as i32));
    match select(request, deadline).await {
        Either::Left((result, _)) => result,
        Either::Right(_) => {
            controller.abort();
            Err("The request timed out and may have completed. Check the result before trying again.".to_string())
        }
    }
}

async fn post_envelope_with(
    url: &str,
    token: Option<&str>,
    bootstrap_secret: Option<&str>,
    body: &Value,
    signal: Option<&web_sys::AbortSignal>,
) -> Result<Value, String> {
    let init = RequestInit::new();
    if let Some(signal) = signal {
        init.set_signal(Some(signal));
    }
    init.set_method("POST");
    init.set_body(&JsValue::from_str(&body.to_string()));
    let request = Request::new_with_str_and_init(url, &init).map_err(js_error)?;
    let headers = request.headers();
    headers
        .set("content-type", "application/json")
        .map_err(js_error)?;
    headers
        .set("x-gxserver-protocol-version", &PROTOCOL_VERSION.to_string())
        .map_err(js_error)?;
    if let Some(token) = token {
        headers
            .set("authorization", &format!("Bearer {token}"))
            .map_err(js_error)?;
    }
    if let Some(secret) = bootstrap_secret {
        headers
            .set("x-ghostex-web-bootstrap", secret)
            .map_err(js_error)?;
    }
    let window = web_sys::window().ok_or("no window")?;
    // The browser rejects with a TypeError, whose fields `js_error` reads as a bare "{}".
    let response: Response = JsFuture::from(window.fetch_with_request(&request))
        .await
        .map_err(|_| ghostex_gx_chat_core::session::reads::UNREACHABLE_MESSAGE.to_string())?
        .dyn_into()
        .map_err(js_error)?;
    // CDXC:RemoteMachines 2026-11-11 WHY: the desktop's transport says when an answer was cut off
    // or can't be read instead of showing a parse error ("gxserver returned invalid JSON.", which
    // a user on a dropping link saw "all the time"); the page says the same instead of the
    // browser's "TypeError: network error" or serde's "EOF while parsing a value".
    let text = JsFuture::from(response.text().map_err(js_error)?)
        .await
        .map_err(|_| {
            // Only a read is safe to ask again (the desktop's `gxserver_request_is_safe_to_repeat`).
            let read = url.rsplit("/api/").next().is_some_and(|name| {
                ["read", "list", "get"]
                    .iter()
                    .any(|verb| name.starts_with(verb))
            });
            if read {
                "Ghostex's answer was cut off: the connection dropped while it arrived. Try again."
            } else {
                "Ghostex's answer didn't arrive: the connection dropped, so what you asked may or may not have happened. Check, then try again if it didn't."
            }
            .to_string()
        })?
        .as_string()
        .unwrap_or_default();
    serde_json::from_str(&text)
        .map_err(|_| "Ghostex's answer couldn't be read. Try again.".to_string())
}

/// The per-run key `ghostex web` put in the page's address (`#bootstrap=…`). It is kept in this
/// tab's sessionStorage so a reload still connects, and taken out of the address bar.
fn bootstrap_secret() -> Option<String> {
    const KEY: &str = "ghostex-web-bootstrap";
    let window = web_sys::window()?;
    let storage = window.session_storage().ok().flatten();
    let location = window.location();
    let hash = location.hash().unwrap_or_default();
    if let Some(secret) = hash
        .strip_prefix("#bootstrap=")
        .filter(|secret| !secret.is_empty())
    {
        if let Some(storage) = &storage {
            let _ = storage.set_item(KEY, secret);
        }
        let without_key = format!(
            "{}{}",
            location.pathname().unwrap_or_default(),
            location.search().unwrap_or_default()
        );
        // history.replaceState through Reflect: no reload, no history entry, no extra web-sys feature.
        if let Ok(history) = js_sys::Reflect::get(&window, &JsValue::from_str("history"))
            && let Ok(replace) = js_sys::Reflect::get(&history, &JsValue::from_str("replaceState"))
            && let Some(replace) = replace.dyn_ref::<js_sys::Function>()
        {
            let _ = replace.call3(
                &history,
                &JsValue::NULL,
                &JsValue::from_str(""),
                &JsValue::from_str(&without_key),
            );
        }
        return Some(secret.to_string());
    }
    storage?
        .get_item(KEY)
        .ok()
        .flatten()
        .filter(|secret| !secret.is_empty())
}

/// Asks the page's own server (`ghostex web`, or the dev server proxying to it) for the daemon.
pub(crate) async fn bootstrap() -> Result<GxserverEndpoint, String> {
    // A Ghostex Collab guest has no token of any kind: its calls go to the guest endpoint, which
    // the page carries to the owner's computer (`www/src/collab/tunnel.js`).
    if let Some(guest) = crate::app::collab_guest::guest() {
        let endpoint = GxserverEndpoint {
            base_url: guest.base_url,
            auth_token: "collab-guest".to_string(),
        };
        CURRENT_ENDPOINT.with(|current| *current.borrow_mut() = Some(endpoint.clone()));
        return Ok(endpoint);
    }
    let secret = bootstrap_secret().ok_or(
        "Open Ghostex Web with the link `ghostex web` printed; it carries this run's key.",
    )?;
    let envelope = post_envelope_timed(
        "/api/webBootstrap",
        None,
        Some(&secret),
        &json!({}),
        std::time::Duration::from_secs(30),
    )
    .await?;
    if envelope["ok"] != true {
        return Err(envelope["message"]
            .as_str()
            .or_else(|| envelope["error"].as_str())
            .unwrap_or("Ghostex Web refused this page's key; open the link `ghostex web` printed.")
            .to_string());
    }
    let result = envelope["result"].clone();
    let endpoint = GxserverEndpoint {
        base_url: result["baseUrl"]
            .as_str()
            .ok_or("bootstrap has no baseUrl")?
            .to_string(),
        auth_token: result["authToken"]
            .as_str()
            .ok_or("bootstrap has no authToken")?
            .to_string(),
    };
    CURRENT_ENDPOINT.with(|current| *current.borrow_mut() = Some(endpoint.clone()));
    // The serving computer's name (host_name.rs); an older `ghostex web` sends its host name.
    if let Some(name) = result["machineLabel"].as_str() {
        crate::host_name::set_served_computer_name(name);
    }
    // The short name picked for the serving computer (CDXC:RemoteMachines 2026-12-05 in gx-core
    // computer_short_names.rs), read once per page; an older gxserver answers none.
    if let Ok(answer) = rpc(&endpoint, "/api/computerIcon", json!({})).await {
        let answer = answer.get("result").unwrap_or(&answer);
        super::computer_icons::set_local_picked_short_name(
            answer.get("shortName").and_then(Value::as_str),
        );
        super::computer_icons::note_serving_computer_icon(answer);
        crate::host_name::set_served_system_logo(
            answer.get("logo").and_then(Value::as_str),
            answer.get("platform").and_then(Value::as_str),
        );
    }
    // The built-in features on for this computer; an older `ghostex web` sends none (all off).
    crate::app::read_aloud::set_computer_features(
        result["builtInFeatures"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|id| id.as_str().map(str::to_string))
            .collect(),
    );
    Ok(endpoint)
}

/// One gxserver RPC: `POST {base}{path}` with the `{params, protocolVersion}` envelope.
pub(crate) async fn rpc(
    endpoint: &GxserverEndpoint,
    path: &str,
    params: Value,
) -> Result<Value, String> {
    let envelope = post_envelope_timed(
        &format!("{}{path}", endpoint.base_url),
        Some(&endpoint.auth_token),
        None,
        &json!({"params": params, "protocolVersion": PROTOCOL_VERSION}),
        request_timeout(path),
    )
    .await?;
    if envelope["ok"] == true {
        Ok(envelope["result"].clone())
    } else {
        Err(envelope["message"]
            .as_str()
            .or_else(|| envelope["error"].as_str())
            .unwrap_or("request failed")
            .to_string())
    }
}

/// One gxserver RPC for callers that need the daemon's error CODE as well as its message (the chat composer branches on `composerNotReady` and `sendCancelled`).
pub(crate) async fn rpc_envelope(
    endpoint: &GxserverEndpoint,
    path: &str,
    params: Value,
) -> Result<Value, Value> {
    rpc_envelope_with_timeout(endpoint, path, params, request_timeout(path)).await
}

/// The deadline covers the whole exchange including startup retries and response.text().
pub(crate) async fn rpc_envelope_with_timeout(
    endpoint: &GxserverEndpoint,
    path: &str,
    params: Value,
    timeout: std::time::Duration,
) -> Result<Value, Value> {
    use futures::future::{Either, select};
    let controller = web_sys::AbortController::new()
        .map_err(|_| json!({"message":"Unable to start a timed request."}))?;
    let signal = controller.signal();
    let request = std::pin::pin!(rpc_envelope_inner(endpoint, path, params, Some(&signal)));
    let deadline = std::pin::pin!(sleep_ms(timeout.as_millis().min(i32::MAX as u128) as i32));
    match select(request, deadline).await {
        Either::Left((result, _)) => result,
        Either::Right(_) => {
            controller.abort();
            // Cancelling fetch cannot undo an operation the server already
            // accepted. Only known read-only requests can be retried blindly.
            let message = match path {
                "/api/deviceChecks"
                | "/api/readProjectGitState"
                | "/api/readSidebarHud"
                | "/api/readWorkspaces"
                | "/api/remoteAccessStatus"
                | "/api/remoteScreenMicStatus"
                | "/api/remoteScreenStatus"
                | "/api/tailcatStatus" => "The request timed out. Try again.",
                _ => {
                    "The request timed out and may have completed. Check the result before trying again."
                }
            };
            // As on desktop, keep the original request id after an unanswered send.
            // An editable "Not sent" row could send a second copy while gxserver is typing.
            let code = if matches!(
                path,
                "/api/sendSessionChatMessage" | "/api/queueSessionChatPrompt"
            ) {
                "sendInProgress"
            } else {
                "requestTimeout"
            };
            Err(json!({"code":code,"message":message}))
        }
    }
}

async fn rpc_envelope_inner(
    endpoint: &GxserverEndpoint,
    path: &str,
    params: Value,
    signal: Option<&web_sys::AbortSignal>,
) -> Result<Value, Value> {
    let fail = |message: String| json!({"message": message, "endpoint": path});
    let body = json!({"params": params, "protocolVersion": PROTOCOL_VERSION});
    let started_ms = js_sys::Date::now();
    let mut envelope = loop {
        let envelope = post_envelope_with(
            &format!("{}{path}", endpoint.base_url),
            Some(&endpoint.auth_token),
            None,
            &body,
            signal,
        )
        .await
        .map_err(fail)?;
        // A gxserver still starting is waited out, as a request in its listen backlog used to be
        // (packages/gx-protocol/src/starting.rs), up to the desktop's `gx_rpc` limit.
        match ghostex_gx_protocol::server_starting_retry_after_value(&envelope) {
            Some(delay)
                if js_sys::Date::now() - started_ms + (delay.as_millis() as f64)
                    < STARTING_WAIT_LIMIT_MS =>
            {
                sleep_ms(delay.as_millis() as i32).await
            }
            _ => break envelope,
        }
    };
    if envelope["ok"] != true {
        return Err(
            json!({"code": envelope["error"], "message": envelope["message"], "endpoint": path, "approval": envelope["approval"]}),
        );
    }
    // The extension API answers its own shape (`{ok, effects}` for a chat extension's action,
    // gx-chat-core extras/chat_extensions.rs), not the `{ok, result}` envelope.
    if path.starts_with("/api/ext/") && envelope.get("result").is_none() {
        return Ok(envelope);
    }
    Ok(envelope["result"].take())
}

/// How long a request waits for a gxserver that is still starting: the desktop's `gx_rpc` limit.
const STARTING_WAIT_LIMIT_MS: f64 = 60_000.0;

/// Resolves after `ms` milliseconds on the page's own timer.
async fn sleep_ms(ms: i32) {
    let promise = js_sys::Promise::new(&mut |resolve, _reject| {
        if let Some(window) = web_sys::window() {
            let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
        }
    });
    let _ = JsFuture::from(promise).await;
}

/// Opens `/api/events`. Browsers cannot set headers on a WebSocket, so the token rides the query string. The returned socket must be kept alive by the caller.
pub(crate) fn open_events(
    endpoint: &GxserverEndpoint,
    events: UnboundedSender<StreamEvent>,
) -> Result<WebSocket, String> {
    let base = endpoint.base_url.replacen("http", "ws", 1);
    let url = format!(
        "{base}/api/events?authToken={}&protocolVersion={PROTOCOL_VERSION}",
        js_sys::encode_uri_component(&endpoint.auth_token)
    );
    let socket = WebSocket::new(&url).map_err(js_error)?;

    let sender = events.clone();
    let on_open = Closure::<dyn FnMut()>::new(move || {
        let _ = sender.unbounded_send(StreamEvent::Open);
    });
    socket.set_onopen(Some(on_open.as_ref().unchecked_ref()));
    on_open.forget();

    let sender = events.clone();
    let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        if let Some(text) = event.data().as_string() {
            let _ = sender.unbounded_send(StreamEvent::Frame(text));
        }
    });
    socket.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    on_message.forget();

    let on_close = Closure::<dyn FnMut()>::new(move || {
        let _ = events.unbounded_send(StreamEvent::Closed);
    });
    socket.set_onclose(Some(on_close.as_ref().unchecked_ref()));
    on_close.forget();

    Ok(socket)
}
