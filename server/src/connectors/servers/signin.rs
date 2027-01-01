//! Adding a remote MCP server to a workspace and keeping its browser sign-in: the MCP
//! authorization flow Composio's sign-in already runs (connectors/composio/oauth.rs), for any
//! server, with the token renewed before it runs out and on a refused request.
//!
//! CDXC:Connectors 2026-12-11 WHY:
//! The 2026-07-28 MCP authorization spec prefers a client metadata document (the client id is the https address of a JSON page describing Ghostex) over registering Ghostex with each server, and deprecates registration. That page has to be published on ghostex.dev first, listing gxserver's sign-in return address, so Ghostex uses it only where the server says it takes such documents and the page is live and lists this computer's return address (checked once an hour); everywhere else it registers as before (`application_type: native`, as the spec asks of desktop apps). Servers that allow neither (Slack, GitHub, Figma) are routed elsewhere by the Connect dialog (catalog.rs).

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;
use subtle::ConstantTimeEq;

use crate::paths::GxserverPaths;

use super::super::composio::http::{agent, read_json, send};
use super::super::composio::mcp_client::{self, McpError};
use super::super::composio::oauth::{self, BearerChallenge, ClientInfo, Discovery, OAuthError};
use super::catalog;
use super::connections::{self, lock, Connection, STORE_LOCK};

/// Ghostex's client metadata document. Its content, to publish at this address:
/// `{"client_id":"https://ghostex.dev/oauth/mcp-client.json","client_name":"Ghostex","client_uri":"https://ghostex.dev","logo_uri":"https://ghostex.dev/favicon.png","redirect_uris":["http://127.0.0.1:58744/connectors/servers/oauth","http://localhost:58744/connectors/servers/oauth"],"grant_types":["authorization_code","refresh_token"],"response_types":["code"],"token_endpoint_auth_method":"none","application_type":"native"}`
pub(super) const CLIENT_METADATA_URL: &str = "https://ghostex.dev/oauth/mcp-client.json";
/// Where the user's browser comes back after signing in, on gxserver's local listener.
pub(crate) const OAUTH_REDIRECT_PATH: &str = "/connectors/servers/oauth";
/// How long a started sign-in waits for the redirect.
const SIGN_IN_TTL_MS: i64 = 10 * 60 * 1000;
const PUBLISHED_RECHECK: Duration = Duration::from_secs(60 * 60);

pub(super) fn redirect_uri(redirect_base: &str) -> String {
    format!(
        "{}{OAUTH_REDIRECT_PATH}",
        redirect_base.trim_end_matches('/')
    )
}

fn not_signed_in(connection: &Connection) -> String {
    format!(
        "{} isn't signed in. Sign in again under Needs attention in Settings > Connectors, or run `ghostex connectors reconnect \"{}\"`.",
        connection.display_name(),
        connection.display_name()
    )
}

/// The redirect addresses the published client metadata document lists, read at most hourly.
fn published_redirects() -> Vec<String> {
    static PUBLISHED: Mutex<Option<(Instant, Vec<String>)>> = Mutex::new(None);
    if let Some((at, redirects)) = lock(&PUBLISHED).as_ref() {
        if at.elapsed() < PUBLISHED_RECHECK {
            return redirects.clone();
        }
    }
    let redirects = send(
        agent()
            .get(CLIENT_METADATA_URL)
            .header("Accept", "application/json")
            .config()
            .timeout_global(Some(Duration::from_secs(10)))
            .build()
            .call(),
    )
    .ok()
    .and_then(|response| read_json(response).ok())
    .filter(|document| {
        document.get("client_id").and_then(Value::as_str) == Some(CLIENT_METADATA_URL)
    })
    .and_then(|document| document.get("redirect_uris").cloned())
    .and_then(|uris| serde_json::from_value::<Vec<String>>(uris).ok())
    .unwrap_or_default();
    *lock(&PUBLISHED) = Some((Instant::now(), redirects.clone()));
    redirects
}

/// Ghostex's client metadata document as the client, when the server takes one and the
/// published document lists `redirect_uri`.
fn metadata_document_client(discovery: &Discovery, redirect_uri: &str) -> Option<ClientInfo> {
    let supported = discovery
        .authorization_server_metadata
        .as_ref()?
        .get("client_id_metadata_document_supported")
        .and_then(Value::as_bool)
        == Some(true);
    if !supported || !published_redirects().iter().any(|uri| uri == redirect_uri) {
        return None;
    }
    Some(ClientInfo {
        client_id: CLIENT_METADATA_URL.to_string(),
        client_secret: None,
        token_endpoint_auth_method: Some("none".to_string()),
        redirect_uris: vec![redirect_uri.to_string()],
    })
}

/// A server address as given: https, or http on this computer only.
fn checked_url(url: &str) -> Result<String, String> {
    let parsed = url::Url::parse(url.trim())
        .map_err(|_| format!("\"{}\" isn't a web address.", url.trim()))?;
    let loopback = matches!(
        parsed.host_str(),
        Some("localhost" | "127.0.0.1" | "[::1]" | "::1")
    );
    match parsed.scheme() {
        "https" => Ok(parsed.to_string()),
        "http" if loopback => Ok(parsed.to_string()),
        _ => Err("Use the server's https:// address.".to_string()),
    }
}

/// What `add` was given: a known service (Linear) or a server address.
pub(super) struct NewConnection {
    pub(super) url: String,
    pub(super) service: String,
    pub(super) service_name: String,
}

pub(super) fn resolve_target(target: &str) -> Result<NewConnection, String> {
    let target = target.trim();
    if target.is_empty() {
        return Err("Name a service (like linear) or paste the server's address.".to_string());
    }
    if target.contains("://") {
        let url = checked_url(target)?;
        if let Some(known) = catalog::find_by_url(&url) {
            return Ok(NewConnection {
                url,
                service: known.id.to_string(),
                service_name: known.name.to_string(),
            });
        }
        let host = url::Url::parse(&url)
            .ok()
            .and_then(|url| url.host_str().map(str::to_string))
            .unwrap_or_default();
        let service = super::super::map::server_service(&host, Some(&url), &[]);
        return Ok(NewConnection {
            url,
            service,
            service_name: host,
        });
    }
    let Some(known) = catalog::find(target) else {
        return Err(format!(
            "Ghostex doesn't know a server for \"{target}\". Paste the server's https:// address instead."
        ));
    };
    match (known.path, known.url) {
        (catalog::Path::Server, Some(url)) => Ok(NewConnection {
            url: url.to_string(),
            service: known.id.to_string(),
            service_name: known.name.to_string(),
        }),
        (catalog::Path::Gh, _) => Err(format!(
            "{} connects through the GitHub CLI: run `ghostex connectors gh sign-in`.",
            known.name
        )),
        (catalog::Path::Slack, _) => Err(
            "Slack connects on the user's Claude accounts, in Settings > Connectors > Connect app > Slack, or once for every agent through Composio: run `ghostex connectors connect slack` if the Slack admin approves Composio."
                .to_string(),
        ),
        _ => Err(format!(
            "{} connects through Composio: run `ghostex connectors connect {}`.",
            known.name,
            known.composio_app.unwrap_or(known.id)
        )),
    }
}

fn new_id() -> String {
    let token = oauth::random_token();
    let hex: String = token
        .bytes()
        .take(5)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("srv-{hex}")
}

/// Adds a connection (a name the workspace doesn't use yet; a second unnamed one of a service
/// gets a number) and starts its sign-in: the page to open, or `None` when the server needs none.
pub(super) fn add(
    paths: &GxserverPaths,
    workspace: &str,
    target: &str,
    label: Option<&str>,
    redirect_base: &str,
) -> Result<(Connection, Option<String>), String> {
    let new = resolve_target(target)?;
    let connection = {
        let _guard = lock(&STORE_LOCK);
        let mut stored = connections::load(paths, workspace);
        let mut connection = Connection {
            id: new_id(),
            service: new.service,
            service_name: new.service_name,
            label: label.map(str::trim).unwrap_or_default().to_string(),
            url: new.url,
            added_at: oauth::now_ms(),
            ..Connection::default()
        };
        let taken = |connection: &Connection, stored: &connections::Stored| {
            stored.connections.iter().any(|other| {
                other
                    .display_name()
                    .eq_ignore_ascii_case(&connection.display_name())
            })
        };
        if taken(&connection, &stored) {
            if !connection.label.is_empty() {
                return Err(format!(
                    "This workspace already has a connection named {}. Pick another name.",
                    connection.display_name()
                ));
            }
            let mut number = 2;
            while {
                connection.label = number.to_string();
                taken(&connection, &stored)
            } {
                number += 1;
            }
        }
        stored.connections.push(connection.clone());
        connections::save(paths, workspace, &stored)?;
        connection
    };
    connections::notify_changed(workspace);
    match sign_in(paths, workspace, &connection.id, redirect_base) {
        Ok(url) => Ok((
            connections::get(paths, workspace, &connection.id).unwrap_or(connection),
            url,
        )),
        Err(error) => {
            // Nothing to keep: the server couldn't be reached or refused Ghostex.
            remove(paths, workspace, &connection.id);
            Err(error)
        }
    }
}

/// Starts (or starts again) a connection's sign-in: the page to open, or `None` when it is
/// already usable.
pub(super) fn sign_in(
    paths: &GxserverPaths,
    workspace: &str,
    id: &str,
    redirect_base: &str,
) -> Result<Option<String>, String> {
    let redirect = redirect_uri(redirect_base);
    match connect(paths, workspace, id, Some(&redirect), None)? {
        Connected::Yes => {
            super::tools::refresh_soon(paths, workspace, id);
            Ok(None)
        }
        Connected::SignInAt(url) => Ok(Some(url)),
    }
}

/// Forgets a connection, its sign-in and the rules named after its tools.
pub(super) fn remove(paths: &GxserverPaths, workspace: &str, id: &str) -> Option<Connection> {
    let removed = {
        let _guard = lock(&STORE_LOCK);
        let mut stored = connections::load(paths, workspace);
        let index = stored
            .connections
            .iter()
            .position(|connection| connection.id == id)?;
        let removed = stored.connections.remove(index);
        let _ = connections::save(paths, workspace, &stored);
        connections::forget_live(paths, id);
        removed
    };
    super::super::agent::forget_rules_with_prefix(paths, workspace, &format!("mcp:{id}."));
    connections::notify_changed(workspace);
    Some(removed)
}

pub(super) enum Connected {
    Yes,
    SignInAt(String),
}

enum Renewal {
    Renewed,
    Refused,
    Unavailable(String),
}

fn ensure_discovery(
    paths: &GxserverPaths,
    workspace: &str,
    connection: &mut Connection,
    challenge: Option<&BearerChallenge>,
) -> Result<Discovery, String> {
    if let Some(discovery) = &connection.auth.discovery {
        return Ok(discovery.clone());
    }
    let discovery = oauth::discover(
        &connection.service_name,
        &connection.url,
        challenge.and_then(|challenge| challenge.resource_metadata_url.as_deref()),
    )?;
    connection.auth.discovery = Some(discovery.clone());
    save(paths, workspace, connection)?;
    Ok(discovery)
}

fn save(paths: &GxserverPaths, workspace: &str, connection: &Connection) -> Result<(), String> {
    let changed = connection.clone();
    connections::update(paths, workspace, &connection.id, move |stored| {
        *stored = changed
    })?
    .map(|_| ())
    .ok_or_else(|| "This connection was removed.".to_string())
}

fn renew(
    paths: &GxserverPaths,
    workspace: &str,
    connection: &mut Connection,
    challenge: Option<&BearerChallenge>,
) -> Result<Renewal, String> {
    let (Some(refresh_token), Some(client)) = (
        connection
            .auth
            .tokens
            .as_ref()
            .and_then(|tokens| tokens.refresh_token.clone()),
        connection.auth.client.clone(),
    ) else {
        return Ok(Renewal::Refused);
    };
    let discovery = match ensure_discovery(paths, workspace, connection, challenge) {
        Ok(discovery) => discovery,
        Err(error) => return Ok(Renewal::Unavailable(error)),
    };
    let who = connection.service_name.clone();
    let resource = oauth::select_resource(&who, &connection.url, &discovery)?;
    match oauth::refresh_tokens(
        &who,
        &discovery,
        &client,
        &refresh_token,
        resource.as_deref(),
    ) {
        Ok(tokens) => {
            connection.auth.tokens = Some(tokens);
            save(paths, workspace, connection)?;
            Ok(Renewal::Renewed)
        }
        Err(OAuthError::InvalidGrant(_)) => {
            connection.auth.tokens = None;
            save(paths, workspace, connection)?;
            Ok(Renewal::Refused)
        }
        Err(OAuthError::InvalidClient(_)) => {
            connection.auth = Default::default();
            save(paths, workspace, connection)?;
            Ok(Renewal::Refused)
        }
        Err(OAuthError::Other(message)) => Ok(Renewal::Unavailable(message)),
    }
}

fn start_authorization(
    paths: &GxserverPaths,
    workspace: &str,
    connection: &mut Connection,
    challenge: &BearerChallenge,
    redirect_uri: &str,
) -> Result<String, String> {
    let discovery = ensure_discovery(paths, workspace, connection, Some(challenge))?;
    let who = connection.service_name.clone();
    let scope = oauth::resolve_scope(challenge.scope.as_deref(), &discovery);
    let resource = oauth::select_resource(&who, &connection.url, &discovery)?;
    let reusable = connection.auth.client.as_ref().filter(|client| {
        client.redirect_uris.is_empty()
            || client.redirect_uris.iter().any(|uri| uri == redirect_uri)
    });
    let client = match reusable {
        Some(client) => client.clone(),
        None => match metadata_document_client(&discovery, redirect_uri) {
            Some(client) => client,
            None => oauth::register_client(&who, &discovery, redirect_uri, scope.as_deref(), true)?,
        },
    };
    connection.auth.client = Some(client.clone());
    let state = oauth::random_token();
    let (url, verifier) = oauth::authorization_url(
        &who,
        &discovery,
        &client,
        redirect_uri,
        scope.as_deref(),
        &state,
        resource.as_deref(),
    )?;
    connection.auth.verifier = Some(verifier);
    connection.auth.state = Some(state);
    connection.auth.state_issued_at = Some(oauth::now_ms());
    connection.auth.redirect_uri = Some(redirect_uri.to_string());
    save(paths, workspace, connection)?;
    Ok(url)
}

/// Connects connection `id` with its saved sign-in, renewing a token that ran out (or
/// `failed_token`, one a request was just refused with). With `redirect_uri` a missing or refused
/// sign-in returns the page to sign in at; without one it is an error.
pub(super) fn connect(
    paths: &GxserverPaths,
    workspace: &str,
    id: &str,
    redirect_uri: Option<&str>,
    failed_token: Option<&str>,
) -> Result<Connected, String> {
    let conn_lock = connections::auth_lock(id);
    let _guard = lock(&conn_lock);
    let mut connection = connections::get(paths, workspace, id)
        .ok_or_else(|| "This connection was removed.".to_string())?;
    let renewed_elsewhere = failed_token.is_some_and(|failed| {
        connection
            .auth
            .tokens
            .as_ref()
            .map(|tokens| tokens.access_token.as_str())
            != Some(failed)
    });
    if (failed_token.is_none() || renewed_elsewhere)
        && redirect_uri.is_none()
        && connections::with_live(paths, id, |live| live.session.is_some())
    {
        return Ok(Connected::Yes);
    }
    let mut renewed_once = false;
    let mut unavailable: Option<String> = None;
    let stale = connection.auth.tokens.as_ref().is_some_and(|tokens| {
        tokens.expired(oauth::now_ms()) || Some(tokens.access_token.as_str()) == failed_token
    });
    if stale {
        renewed_once = true;
        if let Renewal::Unavailable(message) = renew(paths, workspace, &mut connection, None)? {
            unavailable = Some(message);
        }
    }
    let who = connection.display_name();
    loop {
        let token = connection
            .auth
            .tokens
            .as_ref()
            .map(|tokens| tokens.access_token.clone());
        match mcp_client::initialize(&who, &connection.url, token.as_deref(), oauth::CLIENT_NAME) {
            Ok(session) => {
                // Re-check under `STORE_LOCK` so a concurrent `remove()` cannot have its wiped
                // live session repopulated after `mcp_client::initialize` finishes.
                let _store_guard = lock(&STORE_LOCK);
                let mut stored = connections::load(paths, workspace);
                let Some(current) = stored.connections.iter_mut().find(|entry| entry.id == id)
                else {
                    return Err("This connection was removed.".to_string());
                };
                if token.is_none() && !current.open {
                    current.open = true;
                    connections::save(paths, workspace, &stored)?;
                }
                connections::with_live(paths, id, |live| live.session = Some(session));
                return Ok(Connected::Yes);
            }
            Err(McpError::Unauthorized(challenge)) => {
                if connection.open {
                    connection.open = false;
                    save(paths, workspace, &connection)?;
                }
                if !renewed_once && connection.auth.tokens.is_some() {
                    renewed_once = true;
                    match renew(paths, workspace, &mut connection, Some(&challenge))? {
                        Renewal::Renewed => continue,
                        Renewal::Refused => {}
                        Renewal::Unavailable(message) => unavailable = Some(message),
                    }
                }
                let Some(redirect_uri) = redirect_uri else {
                    if let Some(message) = unavailable {
                        return Err(format!("Couldn't renew the {who} sign-in: {message}"));
                    }
                    // Refused, and nothing to renew it with: this sign-in is over, and lists
                    // and the chat's Sign in row should say so.
                    let over = connection
                        .auth
                        .tokens
                        .as_ref()
                        .is_some_and(|tokens| tokens.refresh_token.is_none());
                    if over {
                        connection.auth.tokens = None;
                        save(paths, workspace, &connection)?;
                    }
                    return Err(not_signed_in(&connection));
                };
                return start_authorization(
                    paths,
                    workspace,
                    &mut connection,
                    &challenge,
                    redirect_uri,
                )
                .map(Connected::SignInAt);
            }
            Err(error) => return Err(error.message()),
        }
    }
}

/// The redirect brought back the `state` of this connection's sign-in, issued less than 10
/// minutes ago (constant-time compare).
///
/// CDXC:Connectors 2026-12-11 WHY:
/// As with Composio's redirect, the route needs no gxserver token, so only a request carrying the live, unexpired state may change anything.
fn state_matches(connection: &Connection, state: &str) -> bool {
    let expected = connection.auth.state.as_deref().unwrap_or_default();
    let fresh = connection
        .auth
        .state_issued_at
        .is_some_and(|issued| (oauth::now_ms() - issued).abs() <= SIGN_IN_TTL_MS);
    fresh && !expected.is_empty() && bool::from(expected.as_bytes().ct_eq(state.as_bytes()))
}

/// The workspace and connection whose sign-in in progress sent `state`.
pub(super) fn connection_for_state(
    paths: &GxserverPaths,
    workspaces: &[String],
    state: &str,
) -> Option<(String, Connection)> {
    workspaces.iter().find_map(|workspace| {
        connections::list(paths, workspace)
            .into_iter()
            .find(|connection| state_matches(connection, state))
            .map(|connection| (workspace.clone(), connection))
    })
}

/// The sign-in came back with `code` (and maybe `iss`, RFC 9207, checked against the issuer
/// the server named).
pub(super) fn finish(
    paths: &GxserverPaths,
    workspace: &str,
    id: &str,
    code: &str,
    state: &str,
    issuer: Option<&str>,
) -> Result<(), String> {
    {
        let conn_lock = connections::auth_lock(id);
        let _guard = lock(&conn_lock);
        let mut connection = connections::get(paths, workspace, id)
            .ok_or_else(|| "This connection was removed.".to_string())?;
        let who = connection.display_name();
        let (Some(verifier), Some(client), Some(redirect_uri)) = (
            connection.auth.verifier.clone(),
            connection.auth.client.clone(),
            connection.auth.redirect_uri.clone(),
        ) else {
            return Err(format!("No {who} sign-in is in progress. Start it again."));
        };
        if !state_matches(&connection, state) {
            return Err("This sign-in link is out of date. Start a new one.".to_string());
        }
        let discovery = ensure_discovery(paths, workspace, &mut connection, None)?;
        let expected_issuer = discovery
            .authorization_server_metadata
            .as_ref()
            .and_then(|metadata| metadata.get("issuer"))
            .and_then(Value::as_str);
        if let (Some(given), Some(expected)) = (issuer, expected_issuer) {
            if given != expected {
                return Err(format!(
                    "The sign-in came back from a different server than {who}'s. Try again."
                ));
            }
        }
        let resource =
            oauth::select_resource(&connection.service_name, &connection.url, &discovery)?;
        let tokens = oauth::exchange_code(
            &connection.service_name,
            &discovery,
            &client,
            code,
            &verifier,
            &redirect_uri,
            resource.as_deref(),
        )
        .map_err(|error| format!("{who} didn't accept the sign-in: {}", error.message()))?;
        connection.auth.tokens = Some(tokens);
        connection.auth.verifier = None;
        connection.auth.state = None;
        connection.auth.state_issued_at = None;
        save(paths, workspace, &connection)?;
        connections::with_live(paths, id, |live| live.session = None);
    }
    connect(paths, workspace, id, None, None)?;
    super::tools::refresh_soon(paths, workspace, id);
    Ok(())
}

/// The user declined: forget the sign-in in progress when `state` is its own.
pub(super) fn cancel_pending(paths: &GxserverPaths, workspace: &str, id: &str, state: &str) {
    let conn_lock = connections::auth_lock(id);
    let _guard = lock(&conn_lock);
    if let Some(mut connection) = connections::get(paths, workspace, id) {
        if state_matches(&connection, state) {
            connection.auth.verifier = None;
            connection.auth.state = None;
            connection.auth.state_issued_at = None;
            let _ = save(paths, workspace, &connection);
        }
    }
}

/// A request that failed: `NotRun` before it went out, `Unreached` when no connection was made
/// (safe to retry), `Failed` when it may have run.
pub(super) enum RpcFailure {
    NotRun(String),
    Unreached(String),
    Failed(String),
}

impl RpcFailure {
    pub(super) fn message(&self) -> &str {
        match self {
            RpcFailure::NotRun(message)
            | RpcFailure::Unreached(message)
            | RpcFailure::Failed(message) => message,
        }
    }
}

/// One JSON-RPC request to connection `id`, connecting first, renewing the token on a 401 and
/// starting a new session when the server dropped the old one.
pub(super) fn rpc(
    paths: &GxserverPaths,
    workspace: &str,
    id: &str,
    method: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value, RpcFailure> {
    let mut failed_token: Option<String> = None;
    for _ in 0..3 {
        connect(paths, workspace, id, None, failed_token.as_deref()).map_err(RpcFailure::NotRun)?;
        let Some(session) = connections::with_live(paths, id, |live| live.session.clone()) else {
            continue;
        };
        let Some(connection) = connections::get(paths, workspace, id) else {
            return Err(RpcFailure::NotRun(
                "This connection was removed.".to_string(),
            ));
        };
        let token = connection
            .auth
            .tokens
            .as_ref()
            .map(|tokens| tokens.access_token.clone());
        match mcp_client::request(
            &connection.display_name(),
            &connection.url,
            token.as_deref(),
            &session,
            method,
            params.clone(),
            timeout,
        ) {
            Ok(result) => return Ok(result),
            Err(McpError::Unauthorized(_)) => {
                connections::with_live(paths, id, |live| live.session = None);
                failed_token = Some(token.unwrap_or_default());
            }
            Err(McpError::SessionGone) => {
                connections::with_live(paths, id, |live| live.session = None);
                failed_token = None;
            }
            Err(error @ McpError::Unreached(_)) => {
                connections::with_live(paths, id, |live| live.session = None);
                return Err(RpcFailure::Unreached(error.message()));
            }
            Err(error) => return Err(RpcFailure::Failed(error.message())),
        }
    }
    let connection = connections::get(paths, workspace, id).unwrap_or_default();
    Err(RpcFailure::NotRun(not_signed_in(&connection)))
}
