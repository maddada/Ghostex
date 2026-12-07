//! Pluggable tunnel provider trait (`TunnelProvider`) and default `OpenTunnelProvider` backed by
//! the embedded `opentunnel` Rust library crate.
//!
//! CDXC:Sharing 2026-11-24 DECISION:
//! User chose OpenTunnel as the default built-in provider behind a pluggable provider trait,
//! supporting custom `OPENTUNNEL_API` URLs now while leaving a clean seam for `cloudflared` and
//! Tailscale Funnel later.

use std::{
    future::Future,
    net::SocketAddr,
    path::PathBuf,
    pin::Pin,
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

use super::config::{sharing_dir, DEFAULT_RELAY_URL};

pub(crate) type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Clone, Debug)]
pub(crate) struct ProviderStatus {
    pub(crate) id: &'static str,
    pub(crate) display_name: &'static str,
    pub(crate) connected: bool,
    pub(crate) hostname: Option<String>,
    pub(crate) last_error: Option<String>,
}

impl ProviderStatus {
    pub(crate) fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "displayName": self.display_name,
            "connected": self.connected,
            "hostname": self.hostname,
            "lastError": self.last_error,
        })
    }
}

/// A route a provider put on its tunnel: the name it is served under (the spare's, when a spare
/// was ready) and its public address, with how long each step took.
pub(crate) struct AddedRoute {
    pub(crate) route_name: String,
    pub(crate) url: String,
    /// The identity check (none while the tunnel runs or was checked lately).
    pub(crate) checked_ms: u128,
    /// Putting the route on the tunnel until the relay served it.
    pub(crate) served_ms: u128,
    /// It took the spare route: no reconnect.
    pub(crate) took_spare: bool,
}

/// Pluggable seam for public tunnel providers (OpenTunnel today; cloudflared / Tailscale Funnel
/// can implement this same trait later).
pub(crate) trait TunnelProvider: Send + Sync {
    fn id(&self) -> &'static str;
    fn display_name(&self) -> &'static str;
    /// Gets the next `add_route` ready ahead of the click: the identity checked (issued the first
    /// time) and the tunnel connected with a spare route.
    fn prepare(&self) -> BoxFuture<'_, Result<(), String>>;
    /// Exposes a route pointing ONLY at `target_addr` (an isolated ephemeral loopback share-proxy,
    /// never gxserver), named `route_name` unless a spare route was ready. Returns the public HTTPS
    /// URL.
    fn add_route(
        &self,
        route_name: String,
        target_addr: SocketAddr,
    ) -> BoxFuture<'_, Result<AddedRoute, String>>;
    /// Removes `route_name` immediately; the tunnel stays up a while for the next link
    /// (`IDLE_LINGER`) and then shuts down.
    fn remove_route(&self, route_name: String) -> BoxFuture<'_, Result<(), String>>;
    /// Tears down all routes and disconnects immediately.
    fn stop_all(&self) -> BoxFuture<'_, Result<(), String>>;
    fn status(&self) -> BoxFuture<'_, ProviderStatus>;
}

/// How long `add_route` waits for the OpenTunnel bridge to report `Connected`.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

/// How long the tunnel stays up once no link is shared, so the next link needs no new connection.
const IDLE_LINGER: Duration = Duration::from_secs(10 * 60);

/// How long an identity check counts while no tunnel runs (a running tunnel checks its own
/// certificate).
const CHECK_FRESH: Duration = Duration::from_secs(10 * 60);

/// A route name connected before anyone asked for a link, pointing at a listener that closes every
/// connection, so a new link only points it at its proxy.
struct SpareRoute {
    name: String,
    addr: SocketAddr,
    listener: tokio::task::JoinHandle<()>,
}

impl Drop for SpareRoute {
    fn drop(&mut self) {
        self.listener.abort();
    }
}

struct OpenTunnelRuntime {
    relay_url: String,
    profile: String,
    hostname: Option<String>,
    routes: opentunnel::Routes,
    tunnel: Option<opentunnel::Tunnel>,
    last_error: Option<String>,
    spare: Option<SpareRoute>,
    /// When the identity was last checked with the relay's API.
    checked_at: Option<Instant>,
    /// Bumped by every change that cancels a scheduled idle shutdown.
    idle_generation: u64,
}

impl OpenTunnelRuntime {
    /// Whether a link (not the spare) is on the tunnel.
    fn has_links(&self) -> bool {
        let spare = self.spare.as_ref().map(|spare| spare.name.as_str());
        self.routes.keys().any(|name| Some(name.as_str()) != spare)
    }
}

/// Embedded OpenTunnel provider using the `opentunnel` crate (blind end-to-end TLS: the relay only
/// inspects TLS SNI and never sees HTTP plaintext, cookies, or private keys).
///
/// CDXC:Sharing 2026-12-07 WHY:
/// A share link took the identity check with the relay's API (0.4 s), and, because OpenTunnel ends
/// its session and connects again whenever the route names change, a new connection (about 1 s; a
/// first identity's certificate took 36 s on a test server, and a slow or flaky relay connection
/// takes up to the 20 s timeout). So the popover's opening prepares the tunnel (`prepare`): the
/// identity is checked or issued and the tunnel connects with a spare route, and Create only points
/// the spare at the link's proxy, which OpenTunnel applies without reconnecting. The tunnel stays
/// up `IDLE_LINGER` after the last link stops. The runtime lock is never held across a network
/// wait, so the popover's status read never waits on a connection.
pub(crate) struct OpenTunnelProvider {
    storage_root: PathBuf,
    runtime: Arc<Mutex<OpenTunnelRuntime>>,
    /// One identity check or route change at a time.
    changing: Mutex<()>,
}

impl OpenTunnelProvider {
    pub(crate) fn new(state_dir: PathBuf, relay_url: String) -> Self {
        let profile = profile_name_for_relay(&relay_url);
        let storage_root = sharing_dir(&state_dir).join("opentunnel");
        Self {
            storage_root,
            runtime: Arc::new(Mutex::new(OpenTunnelRuntime {
                relay_url,
                profile,
                hostname: None,
                routes: opentunnel::Routes::new(),
                tunnel: None,
                last_error: None,
                spare: None,
                checked_at: None,
                idle_generation: 0,
            })),
            changing: Mutex::new(()),
        }
    }

    fn client(&self, relay_url: &str) -> Result<opentunnel::Client, String> {
        let api = reqwest_url(relay_url)?;
        let storage = opentunnel::Storage::at(self.storage_root.clone());
        let ca_cert = std::env::var_os("OPENTUNNEL_CA_CERT")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        Ok(opentunnel::Client::new(opentunnel::ClientOptions {
            api: Some(api),
            storage: Some(storage),
            ca_cert,
        }))
    }

    /// The tunnel's hostname, checking (or, the first time, issuing) the identity unless the tunnel
    /// runs or it was checked lately. Called with `changing` held.
    async fn hostname(&self) -> Result<String, String> {
        let (relay_url, profile) = {
            let rt = self.runtime.lock().await;
            if let (Some(hostname), Some(checked_at)) = (&rt.hostname, rt.checked_at) {
                if rt.tunnel.is_some() || checked_at.elapsed() < CHECK_FRESH {
                    return Ok(hostname.clone());
                }
            }
            (rt.relay_url.clone(), rt.profile.clone())
        };
        let client = self.client(&relay_url)?;
        let result = client.ensure(&profile).await;
        let mut rt = self.runtime.lock().await;
        match result {
            Ok(identity) => {
                rt.hostname = Some(identity.hostname.clone());
                rt.checked_at = Some(Instant::now());
                Ok(identity.hostname)
            }
            Err(error) => {
                let message = format!("Could not set up OpenTunnel: {error}");
                rt.last_error = Some(message.clone());
                Err(message)
            }
        }
    }

    /// Puts `routes` on the tunnel (connecting it when none runs) and waits until the relay
    /// serves every one of them. Called with `changing` held.
    async fn serve(&self, routes: opentunnel::Routes) -> Result<(), String> {
        let existing = {
            let rt = self.runtime.lock().await;
            rt.tunnel.as_ref().map(|tunnel| {
                tunnel
                    .set_routes(routes.clone())
                    .map(|()| tunnel.status_watch())
                    .map_err(|error| format!("Could not update tunnel route: {error}"))
            })
        };
        if let Some(watch) = existing {
            return wait_until_served(watch?, &routes).await;
        }
        let (relay_url, profile) = {
            let rt = self.runtime.lock().await;
            (rt.relay_url.clone(), rt.profile.clone())
        };
        let tunnel = self
            .client(&relay_url)?
            .connect(&profile, routes.clone())
            .map_err(|error| format!("Could not connect to OpenTunnel: {error}"))?;
        match wait_until_served(tunnel.status_watch(), &routes).await {
            Ok(()) => {
                let mut rt = self.runtime.lock().await;
                // Stopped meanwhile (sharing turned off): this tunnel goes too.
                if rt.routes.is_empty() {
                    drop(rt);
                    let _ = tunnel.close().await;
                    return Err("Sharing stopped.".to_string());
                }
                rt.tunnel = Some(tunnel);
                Ok(())
            }
            Err(message) => {
                let _ = tunnel.close().await;
                Err(message)
            }
        }
    }

    /// Closes the tunnel `IDLE_LINGER` from now unless a link or another change came meanwhile.
    fn close_when_idle(&self, rt: &mut OpenTunnelRuntime) {
        rt.idle_generation += 1;
        let generation = rt.idle_generation;
        let runtime = self.runtime.clone();
        tokio::spawn(async move {
            tokio::time::sleep(IDLE_LINGER).await;
            let mut rt = runtime.lock().await;
            if rt.idle_generation != generation || rt.has_links() {
                return;
            }
            rt.routes.clear();
            rt.spare = None;
            if let Some(tunnel) = rt.tunnel.take() {
                drop(rt);
                let _ = tunnel.close().await;
            }
        });
    }
}

/// Waits until the tunnel is connected and serves every name in `routes`.
async fn wait_until_served(
    mut watch: tokio::sync::watch::Receiver<opentunnel::Status>,
    routes: &opentunnel::Routes,
) -> Result<(), String> {
    let wait = tokio::time::timeout(CONNECT_TIMEOUT, async {
        loop {
            let status = watch.borrow_and_update().clone();
            if status.state == opentunnel::State::Connected
                && routes.keys().all(|name| status.routes.contains_key(name))
            {
                return Ok(());
            }
            if status.state == opentunnel::State::Stopped {
                return Err(status
                    .last_error
                    .unwrap_or_else(|| "Tunnel stopped unexpectedly.".to_string()));
            }
            if watch.changed().await.is_err() {
                return Err("Tunnel closed before connecting.".to_string());
            }
        }
    })
    .await;
    wait.unwrap_or_else(|_| {
        Err("Timed out connecting to OpenTunnel. Check your internet connection.".to_string())
    })
}

/// A loopback listener that closes every connection it takes: where the spare route points.
async fn spare_route() -> Result<SpareRoute, String> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|error| format!("Could not prepare a share link: {error}"))?;
    let addr = listener
        .local_addr()
        .map_err(|error| format!("Could not prepare a share link: {error}"))?;
    let listener = tokio::spawn(async move {
        while let Ok((connection, _)) = listener.accept().await {
            drop(connection);
        }
    });
    Ok(SpareRoute {
        name: super::manager::random_hex(8),
        addr,
        listener,
    })
}

fn reqwest_url(raw: &str) -> Result<url::Url, String> {
    url::Url::parse(raw).map_err(|error| format!("Invalid OpenTunnel relay URL: {error}"))
}

fn profile_name_for_relay(relay_url: &str) -> String {
    let trimmed = relay_url.trim().trim_end_matches('/');
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case(DEFAULT_RELAY_URL) {
        return "default".to_string();
    }
    let digest = Sha256::digest(trimmed.as_bytes());
    let suffix: String = digest.iter().take(6).map(|b| format!("{b:02x}")).collect();
    format!("custom-{suffix}")
}

impl TunnelProvider for OpenTunnelProvider {
    fn id(&self) -> &'static str {
        "opentunnel"
    }

    fn display_name(&self) -> &'static str {
        "OpenTunnel"
    }

    fn prepare(&self) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let _changing = self.changing.lock().await;
            self.hostname().await?;
            let spare = spare_route().await?;
            let routes = {
                let mut rt = self.runtime.lock().await;
                let connected = rt
                    .tunnel
                    .as_ref()
                    .is_some_and(|tunnel| tunnel.status().state == opentunnel::State::Connected);
                if rt.spare.is_some() && connected {
                    return Ok(());
                }
                if rt.spare.is_none() {
                    rt.routes.insert(
                        spare.name.clone(),
                        opentunnel::Route::from(spare.addr.to_string()),
                    );
                    rt.spare = Some(spare);
                }
                rt.routes.clone()
            };
            let served = self.serve(routes).await;
            let mut rt = self.runtime.lock().await;
            if let Err(message) = &served {
                if let Some(spare) = rt.spare.take() {
                    rt.routes.remove(&spare.name);
                }
                rt.last_error = Some(message.clone());
            } else if !rt.has_links() {
                self.close_when_idle(&mut rt);
            }
            served
        })
    }

    fn add_route(
        &self,
        route_name: String,
        target_addr: SocketAddr,
    ) -> BoxFuture<'_, Result<AddedRoute, String>> {
        Box::pin(async move {
            let _changing = self.changing.lock().await;
            let started = Instant::now();
            let hostname = self.hostname().await?;
            let checked_ms = started.elapsed().as_millis();
            let (name, routes, took_spare) = {
                let mut rt = self.runtime.lock().await;
                let connected = rt
                    .tunnel
                    .as_ref()
                    .is_some_and(|tunnel| tunnel.status().state == opentunnel::State::Connected);
                let spare = connected.then(|| rt.spare.take()).flatten();
                let took_spare = spare.is_some();
                let name = spare.map_or(route_name, |spare| spare.name.clone());
                rt.routes.insert(
                    name.clone(),
                    opentunnel::Route::from(target_addr.to_string()),
                );
                rt.idle_generation += 1;
                (name, rt.routes.clone(), took_spare)
            };
            let served = self.serve(routes).await;
            let mut rt = self.runtime.lock().await;
            if let Err(message) = served {
                rt.routes.remove(&name);
                if let Some(tunnel) = rt.tunnel.as_ref() {
                    let _ = tunnel.set_routes(rt.routes.clone());
                }
                rt.last_error = Some(message.clone());
                return Err(message);
            }
            rt.last_error = None;
            Ok(AddedRoute {
                url: format!("https://{name}.{hostname}"),
                route_name: name,
                checked_ms,
                served_ms: started.elapsed().as_millis() - checked_ms,
                took_spare,
            })
        })
    }

    fn remove_route(&self, route_name: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let mut rt = self.runtime.lock().await;
            rt.routes.remove(&route_name);
            if let Some(tunnel) = rt.tunnel.as_ref() {
                let _ = tunnel.set_routes(rt.routes.clone());
            }
            if !rt.has_links() {
                self.close_when_idle(&mut rt);
            }
            Ok(())
        })
    }

    fn stop_all(&self) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let mut rt = self.runtime.lock().await;
            rt.routes.clear();
            rt.spare = None;
            rt.idle_generation += 1;
            if let Some(tunnel) = rt.tunnel.take() {
                drop(rt);
                let _ = tunnel.close().await;
            }
            Ok(())
        })
    }

    fn status(&self) -> BoxFuture<'_, ProviderStatus> {
        Box::pin(async move {
            let rt = self.runtime.lock().await;
            let (connected, last_error) = match rt.tunnel.as_ref() {
                Some(tunnel) => {
                    let s = tunnel.status();
                    (
                        s.state == opentunnel::State::Connected,
                        s.last_error.or_else(|| rt.last_error.clone()),
                    )
                }
                None => (false, rt.last_error.clone()),
            };
            ProviderStatus {
                id: self.id(),
                display_name: self.display_name(),
                connected,
                hostname: rt.hostname.clone(),
                last_error,
            }
        })
    }
}
