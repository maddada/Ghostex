//! Active share lifecycle manager: owns all active Live page and localhost port shares, each kept
//! on disk until it ends (links.rs) so it comes back after a restart (restore.rs), enforces expiry
//! on a background sweep, and broadcasts `sharingChanged` events.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, OnceLock},
    time::Duration,
};

use rand::TryRng;
use serde_json::{json, Value};
use tokio::sync::{watch, Mutex};

use crate::{
    constants::GXSERVER_PROTOCOL_VERSION,
    server::AppState,
    visual_pages::{online_page, shared_page},
};

use super::{
    answer_box::AnswerBoxes,
    blocklist::check_port_allowed,
    claude_page::ClaudePages,
    config::{
        load_config, save_config, sharing_dir, validate_relay_url, ShareExpiry, SharingConfig,
        DEFAULT_PROVIDER,
    },
    links::{LinkFiles, SavedShare, SavedTarget},
    online::{NewCopy, OnlineCopies, SavedCopy},
    port_program::{port_problem, program_on, PortGuard},
    provider::{AddedRoute, OpenTunnelProvider, TunnelProvider},
    proxy::{spawn_share_proxy, AnswerKey, RunningShareProxy, ShareProxyTarget, ANSWERS_PATH},
};

/// How often expired links are ended and the tunnel is looked after.
pub(super) const SWEEP_INTERVAL: Duration = Duration::from_secs(2);

/// How long a call right after the start waits for the links from before it.
const RESTORE_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub(super) enum ShareKind {
    Page {
        page_id: String,
    },
    Port {
        port: u16,
        guard: Option<Arc<PortGuard>>,
    },
}

pub(super) struct ActiveShare {
    pub(super) share_id: String,
    pub(super) route_name: String,
    pub(super) kind: ShareKind,
    pub(super) title: String,
    url: String,
    provider: String,
    created_at_ms: i64,
    pub(super) expires_at_ms: Option<i64>,
    expiry: ShareExpiry,
    passcode: Option<String>,
    /// None on a link that can't come back.
    proxy: Option<RunningShareProxy>,
    /// Why the link can't come back; it stays listed until the user stops it.
    pub(super) lost: Option<String>,
    /// The user was told so.
    pub(super) told_lost: bool,
    /// The page's copy on GitHub Pages; its address is the link people get.
    copy: Option<SavedCopy>,
}

impl ActiveShare {
    pub(super) fn new(
        saved: &SavedShare,
        provider: &str,
        guard: Option<Arc<PortGuard>>,
        running: Result<RunningShareProxy, String>,
    ) -> Self {
        let (proxy, lost) = match running {
            Ok(proxy) => (Some(proxy), None),
            Err(reason) => (None, Some(reason)),
        };
        Self {
            share_id: saved.share_id.clone(),
            route_name: saved.route_name.clone(),
            kind: match &saved.target {
                SavedTarget::Page { page_id, .. } => ShareKind::Page {
                    page_id: page_id.clone(),
                },
                SavedTarget::Port { port, .. } => ShareKind::Port { port: *port, guard },
            },
            title: saved.title.clone(),
            url: saved.url(),
            provider: provider.to_string(),
            created_at_ms: saved.created_at_ms,
            expires_at_ms: saved.expires_at_ms,
            expiry: saved.expiry,
            passcode: saved.passcode.clone(),
            proxy,
            lost,
            told_lost: saved.told_lost,
            copy: saved.copy.clone(),
        }
    }

    pub(super) fn page_id(&self) -> Option<String> {
        match &self.kind {
            ShareKind::Page { page_id } => Some(page_id.clone()),
            ShareKind::Port { .. } => None,
        }
    }

    /// The page's copy online (online/mod.rs).
    pub(super) fn copy_id(&self) -> Option<String> {
        self.copy.as_ref().map(|copy| copy.id.clone())
    }

    fn close(&mut self) {
        if let Some(proxy) = self.proxy.take() {
            proxy.stop();
        }
    }

    fn to_json(&self) -> Value {
        let mut obj = json!({
            "id": self.share_id,
            "shareId": self.share_id,
            "kind": match self.kind {
                ShareKind::Page { .. } => "page",
                ShareKind::Port { .. } => "port",
            },
            "title": self.title,
            "url": self.copy.as_ref().map_or(&self.url, |copy| &copy.url),
            "provider": self.provider,
            "createdAtMs": self.created_at_ms,
            "expiresAtMs": self.expires_at_ms,
            "expiry": self.expiry.as_str(),
            "passcodeRequired": self.passcode.is_some(),
        });
        if let Some(code) = &self.passcode {
            obj["passcode"] = json!(code);
        }
        match &self.kind {
            ShareKind::Page { page_id } => {
                obj["pageId"] = json!(page_id);
            }
            ShareKind::Port { port, .. } => {
                obj["port"] = json!(port);
            }
        }
        obj
    }
}

pub(super) struct ManagerInner {
    pub(super) config: SharingConfig,
    pub(super) provider_relay_url: String,
    pub(super) provider: Arc<dyn TunnelProvider>,
    pub(super) shares: HashMap<String, ActiveShare>,
}

pub(crate) struct ShareManager {
    state_dir: PathBuf,
    pub(super) gxserver_port: u16,
    pub(super) inner: Mutex<ManagerInner>,
    pub(super) links: LinkFiles,
    pub(super) online: Arc<OnlineCopies>,
    pub(super) answer_boxes: Arc<AnswerBoxes>,
    pub(super) claude_pages: Arc<ClaudePages>,
    /// False from the runtime's start until the links from before it are listed again.
    pub(super) restored: watch::Sender<bool>,
}

impl ShareManager {
    pub(crate) fn new(state_dir: PathBuf, gxserver_port: u16) -> Self {
        let config = load_config(&state_dir);
        let effective_relay = config.effective_relay_url();
        let provider: Arc<dyn TunnelProvider> = Arc::new(OpenTunnelProvider::new(
            state_dir.clone(),
            effective_relay.clone(),
        ));
        Self {
            links: LinkFiles::new(&state_dir),
            online: Arc::new(OnlineCopies::new(&sharing_dir(&state_dir))),
            answer_boxes: Arc::new(AnswerBoxes::new(&sharing_dir(&state_dir))),
            claude_pages: Arc::new(ClaudePages::new(&state_dir)),
            restored: watch::Sender::new(true),
            state_dir,
            gxserver_port,
            inner: Mutex::new(ManagerInner {
                config,
                provider_relay_url: effective_relay,
                provider,
                shares: HashMap::new(),
            }),
        }
    }

    pub(crate) fn supported() -> bool {
        true
    }

    /// The pages the links here lead to, or `None` while a link is being made or stopped.
    pub(crate) fn shared_page_ids(&self) -> Option<Vec<String>> {
        let inner = self.inner.try_lock().ok()?;
        Some(
            inner
                .shares
                .values()
                .filter_map(ActiveShare::page_id)
                .collect(),
        )
    }

    /// A call that comes before the links from before the start are listed waits for them, so it
    /// neither misses them nor makes a second link for the same page.
    async fn wait_restored(&self) {
        let mut restored = self.restored.subscribe();
        let _ = tokio::time::timeout(RESTORE_TIMEOUT, restored.wait_for(|done| *done)).await;
    }

    pub(crate) async fn read_status(&self) -> Value {
        self.wait_restored().await;
        self.reap_expired_inner().await;
        let (config, provider, listed) = {
            let guard = self.inner.lock().await;
            let mut listed: Vec<_> = guard
                .shares
                .values()
                .map(|share| {
                    (
                        share.to_json(),
                        share.route_name.clone(),
                        share.kind.clone(),
                        share.lost.clone(),
                        share.copy.clone(),
                        self.answer_boxes.is_open(&share.share_id),
                    )
                })
                .collect();
            listed.sort_by(|a, b| {
                b.0["createdAtMs"]
                    .as_i64()
                    .cmp(&a.0["createdAtMs"].as_i64())
            });
            (guard.config.clone(), guard.provider.clone(), listed)
        };
        let shares = futures_util::future::join_all(listed.into_iter().map(
            |(mut share, route_name, kind, lost, copy, has_box)| {
                let provider = provider.clone();
                let online = self.online.clone();
                async move {
                    let reason = match lost {
                        Some(reason) => Some(reason),
                        None => offline_reason(provider.as_ref(), route_name, &kind).await,
                    };
                    // A copy online opens without this computer; what is missing then is the way back
                    // for answers, unless they can wait on the relay.
                    if let Some(copy) = copy {
                        share["online"] = online.state(&copy.id);
                        share["online"]["answersWait"] = json!(reason.is_some() && !has_box);
                        share["online"]["answersViaRelay"] = json!(has_box);
                        share["offline"] = json!(false);
                        return share;
                    }
                    share["offline"] = json!(reason.is_some());
                    if let Some(reason) = reason {
                        share["offlineReason"] = json!(reason);
                    }
                    share
                }
            },
        ))
        .await;
        let provider_status = provider.status().await;
        json!({
            "supported": Self::supported(),
            "config": config.to_json(),
            "providerStatus": provider_status.to_json(),
            "providers": [
                {
                    "id": "opentunnel",
                    "name": "OpenTunnel",
                    "description": "Blind end-to-end TLS tunnel (zero signup; self-hostable via relay URL)",
                    "available": true,
                }
            ],
            "shares": shares,
            "copiesLeaving": self.online.leaving(),
        })
    }

    pub(crate) async fn online_account(&self) -> Value {
        let online = self.online.clone();
        tokio::task::spawn_blocking(move || online.account())
            .await
            .unwrap_or_else(|_| json!({ "available": false }))
    }

    /// The Claude account picked last in the Share window.
    pub(super) async fn claude_account(&self) -> Option<String> {
        self.inner.lock().await.config.claude_account.clone()
    }

    pub(super) async fn keep_claude_account(&self, account_id: &str) {
        let mut guard = self.inner.lock().await;
        if guard.config.claude_account.as_deref() == Some(account_id) {
            return;
        }
        guard.config.claude_account = Some(account_id.to_string());
        // Only what the window opens on: nothing is lost when it can't be kept.
        let _ = save_config(&self.state_dir, &guard.config);
    }

    pub(crate) async fn update_config(
        &self,
        state: &AppState,
        patch: &Value,
    ) -> Result<Value, String> {
        let Some(fields) = patch.as_object() else {
            return Err("Settings patch must be an object.".to_string());
        };
        self.wait_restored().await;
        let mut stop_all_provider: Option<Arc<dyn TunnelProvider>> = None;
        let mut ended: Vec<ActiveShare> = Vec::new();
        {
            let mut guard = self.inner.lock().await;
            let mut next = guard.config.clone();
            if let Some(enabled) = fields.get("enabled").and_then(Value::as_bool) {
                next.enabled = enabled;
            }
            if let Some(provider) = fields.get("provider").and_then(Value::as_str) {
                let provider = provider.trim();
                if provider != DEFAULT_PROVIDER {
                    return Err(format!("Unsupported tunnel provider '{provider}'."));
                }
                next.provider = provider.to_string();
            }
            if let Some(relay_url) = fields.get("relayUrl").and_then(Value::as_str) {
                next.relay_url = validate_relay_url(relay_url)?;
            }
            if let Some(expiry_raw) = fields.get("defaultExpiry").and_then(Value::as_str) {
                let Some(expiry) = ShareExpiry::parse(expiry_raw) else {
                    return Err(
                        "Invalid default expiry. Use 1h, 24h, 7d, or untilStopped.".to_string()
                    );
                };
                next.default_expiry = expiry;
            }
            if let Some(default_passcode) = fields.get("defaultPasscode").and_then(Value::as_bool) {
                next.default_passcode = default_passcode;
            }
            if let Some(place) = fields.get("place").and_then(Value::as_str) {
                if !matches!(place, "computer" | "github" | "claude") {
                    return Err("A link lives on computer, github or claude.".to_string());
                }
                next.place = Some(place.to_string());
            }

            save_config(&self.state_dir, &next)?;
            let new_relay = next.effective_relay_url();
            let relay_changed = new_relay != guard.provider_relay_url;
            let disabled = !next.enabled;
            guard.config = next;

            if disabled || relay_changed {
                stop_all_provider = Some(guard.provider.clone());
                ended.extend(guard.shares.drain().map(|(_, share)| share));
            }
            if relay_changed {
                guard.provider_relay_url = new_relay.clone();
                guard.provider =
                    Arc::new(OpenTunnelProvider::new(self.state_dir.clone(), new_relay));
            }
        }
        let deleted = self.end(ended).await;
        if let Some(provider) = stop_all_provider {
            let _ = provider.stop_all().await;
        }
        deleted?;
        // Turned on: the first identity's certificate (half a minute) is issued now, not on the
        // first link.
        if fields.get("enabled").and_then(Value::as_bool) == Some(true) {
            self.prepare().await;
        }
        broadcast_sharing_changed(state);
        Ok(self.read_status().await)
    }

    pub(crate) async fn create_page_share(
        &self,
        state: Arc<AppState>,
        page_id: &str,
        expiry_override: Option<ShareExpiry>,
        passcode_override: Option<bool>,
        keep_online: bool,
        debug_expires_in_ms: Option<i64>,
    ) -> Result<Value, String> {
        self.wait_restored().await;
        let page_id = page_id.trim().to_ascii_lowercase();
        let state_dir = self.state_dir.clone();
        let page_id_clone = page_id.clone();
        let Some(page) =
            tokio::task::spawn_blocking(move || shared_page(&state_dir, &page_id_clone))
                .await
                .ok()
                .flatten()
        else {
            return Err("That Live page could not be found.".to_string());
        };

        let (config, provider, relay_url, existing_share_id) = {
            let guard = self.inner.lock().await;
            if !guard.config.enabled {
                return Err(
                    "Sharing is turned off. Turn it on in Settings > Share Links.".to_string(),
                );
            }
            let existing = guard.shares.values().find_map(|share| match &share.kind {
                ShareKind::Page { page_id: existing } if existing == &page_id => {
                    Some(share.share_id.clone())
                }
                _ => None,
            });
            (
                guard.config.clone(),
                guard.provider.clone(),
                guard.provider_relay_url.clone(),
                existing,
            )
        };

        // If this page already has an active share, replace it cleanly with the new options.
        if let Some(existing_id) = existing_share_id {
            self.stop_share_inner(&existing_id).await?;
        }

        let expiry = expiry_override.unwrap_or(config.default_expiry);
        let require_passcode = passcode_override.unwrap_or(config.default_passcode);
        let passcode = require_passcode.then(generate_passcode);
        let now_ms = chrono::Utc::now().timestamp_millis();
        let expires_at_ms = if cfg!(debug_assertions) && debug_expires_in_ms.is_some() {
            debug_expires_in_ms.map(|ms| now_ms + ms)
        } else {
            expiry.duration_ms().map(|ms| now_ms + ms)
        };
        let share_id = random_hex(12);
        let route_name = random_hex(8);

        let title = page.title.clone();
        let (page, to_copy) = if keep_online {
            let state_dir = self.state_dir.clone();
            let (page, copied) = tokio::task::spawn_blocking(move || {
                let copied = online_page(&state_dir, &page);
                (page, copied)
            })
            .await
            .map_err(|_| "Could not read the page.".to_string())?;
            let copied = copied.ok_or_else(|| "Could not read the page.".to_string())?;
            (page, Some(copied))
        } else {
            (page, None)
        };
        let answerable = page.answerable;
        let target = SavedTarget::Page {
            page_id: page.id,
            html: page.html,
            videos: page.videos,
            answerable: page.answerable,
        };
        let answer_key = to_copy
            .is_some()
            .then(|| Arc::new(OnceLock::<AnswerKey>::new()));
        let proxy = spawn_share_proxy(
            state.clone(),
            proxy_target(&target, &title, None),
            expires_at_ms,
            passcode.clone(),
            answer_key.clone(),
        )
        .await?;

        let listen_addr = proxy.listen_addr;
        let started = std::time::Instant::now();
        let added = match provider.add_route(route_name, listen_addr).await {
            Ok(added) => added,
            Err(error) => {
                proxy.stop();
                return Err(error);
            }
        };
        log_slow_link(&state, started, &added);
        let mut saved = SavedShare {
            share_id,
            route_name: added.route_name,
            hostname: added.hostname,
            relay_url,
            target,
            title,
            created_at_ms: now_ms,
            expires_at_ms,
            expiry,
            passcode,
            told_lost: false,
            copy: None,
        };
        let mut films_left_out = 0;
        if let Some(page) = to_copy {
            films_left_out = page.films_left_out;
            match self
                .add_copy(&saved, page.html, page.pictures, answerable)
                .await
            {
                Ok(copy) => saved.copy = Some(copy),
                Err(error) => {
                    self.answer_boxes.end(std::slice::from_ref(&saved.share_id));
                    proxy.stop();
                    let _ = provider.remove_route(saved.route_name).await;
                    return Err(error);
                }
            }
            if let (Some(cell), Some(key)) = (&answer_key, saved.answer_key()) {
                let _ = cell.set(key);
            }
        }
        let mut made = self
            .list_new_share(&state, provider, saved, None, proxy)
            .await?;
        self.online.wake.notify_one();
        self.answer_boxes.wake.notify_one();
        if films_left_out > 0 {
            made["filmsLeftOut"] = json!(films_left_out);
        }
        Ok(made)
    }

    /// Locks the page and hands it to the background work that puts it online (online/mod.rs).
    async fn add_copy(
        &self,
        share: &SavedShare,
        html: String,
        pictures: Vec<Vec<u8>>,
        answerable: bool,
    ) -> Result<SavedCopy, String> {
        let online = self.online.clone();
        let boxes = self.answer_boxes.clone();
        let share = share.clone();
        tokio::task::spawn_blocking(move || {
            let answer_key = random_hex(32);
            let answers = match &share.target {
                SavedTarget::Page { page_id, .. } if answerable => {
                    let until = share.expires_at_ms;
                    Some(json!({
                        "url": format!("{}{ANSWERS_PATH}", share.url()),
                        "box": boxes.make(&share.share_id, page_id, &answer_key, until)?,
                    }))
                }
                _ => None,
            };
            online.add(&NewCopy {
                share_id: &share.share_id,
                title: &share.title,
                html: &html,
                pictures: &pictures,
                until_ms: share.expires_at_ms,
                passcode: share.passcode.as_deref(),
                answer_key: &answer_key,
                answers,
            })
        })
        .await
        .unwrap_or_else(|_| Err("The copy could not be made.".to_string()))
    }

    /// Keeps the new link on disk and lists it. A link that could not be kept is not made: it would
    /// end at the next restart without a word.
    async fn list_new_share(
        &self,
        state: &AppState,
        provider: Arc<dyn TunnelProvider>,
        saved: SavedShare,
        guard: Option<Arc<PortGuard>>,
        proxy: RunningShareProxy,
    ) -> Result<Value, String> {
        let active = ActiveShare::new(&saved, provider.id(), guard, Ok(proxy));
        let share_json = active.to_json();
        let links = self.links.clone();
        let kept = tokio::task::spawn_blocking(move || links.save(&saved))
            .await
            .unwrap_or_else(|_| Err("Could not save the share link.".to_string()));
        let refused = {
            let mut guard = self.inner.lock().await;
            // Sharing was turned off, or moved to another relay, while the link was being made.
            let same_tunnel = Arc::ptr_eq(&guard.provider, &provider);
            match kept {
                Ok(()) if guard.config.enabled && same_tunnel => {
                    guard.shares.insert(active.share_id.clone(), active);
                    None
                }
                Ok(()) => Some((active, "Sharing was turned off.".to_string())),
                Err(error) => Some((active, error)),
            }
        };
        if let Some((active, error)) = refused {
            let route_name = active.route_name.clone();
            let _ = self.end(vec![active]).await;
            let _ = provider.remove_route(route_name).await;
            return Err(error);
        }
        broadcast_sharing_changed(state);
        Ok(json!({
            "share": share_json,
            "status": self.read_status().await,
        }))
    }

    /// Ends links for good: their files go first, so nothing brings them back.
    async fn end(&self, shares: Vec<ActiveShare>) -> Result<(), String> {
        let ids: Vec<String> = shares.iter().map(|share| share.share_id.clone()).collect();
        for mut share in shares {
            share.close();
        }
        let links = self.links.clone();
        let online = self.online.clone();
        let boxes = self.answer_boxes.clone();
        tokio::task::spawn_blocking(move || {
            // Before the files: were Ghostex to end here, the next start finds the copies either way.
            online.take_offline(&ids);
            boxes.end(&ids);
            ids.iter()
                .map(|id| links.remove(id))
                .fold(Ok(()), |all, one| all.and(one))
        })
        .await
        .unwrap_or_else(|_| Err("Could not delete the share link.".to_string()))
    }

    pub(crate) async fn create_port_share(
        &self,
        state: Arc<AppState>,
        port: u16,
        title: Option<String>,
        expiry_override: Option<ShareExpiry>,
        passcode_override: Option<bool>,
    ) -> Result<Value, String> {
        self.wait_restored().await;
        let (config, provider, relay_url, existing_share_id, active_proxy_ports) = {
            let guard = self.inner.lock().await;
            if !guard.config.enabled {
                return Err(
                    "Sharing is turned off. Turn it on in Settings > Share Links.".to_string(),
                );
            }
            let existing = guard.shares.values().find_map(|share| match &share.kind {
                ShareKind::Port { port: existing, .. } if *existing == port => {
                    Some(share.share_id.clone())
                }
                _ => None,
            });
            let proxy_ports: HashSet<u16> = guard
                .shares
                .values()
                .filter_map(|share| Some(share.proxy.as_ref()?.listen_addr.port()))
                .collect();
            (
                guard.config.clone(),
                guard.provider.clone(),
                guard.provider_relay_url.clone(),
                existing,
                proxy_ports,
            )
        };

        // What runs on the port. Not known, it could be a program that must never be shared.
        let (process_name, program) = tokio::task::spawn_blocking(move || {
            let listeners =
                crate::tcp_listeners::listener_discovery::read_all_tcp_listeners().ok()?;
            let name = listeners
                .iter()
                .find(|entry| entry.port == port)
                .and_then(|entry| entry.command.clone());
            Some((name, program_on(&listeners, port)))
        })
        .await
        .ok()
        .flatten()
        .ok_or_else(|| {
            format!("Ghostex can't tell what is running on port {port}. Try again in a moment.")
        })?;

        check_port_allowed(
            port,
            self.gxserver_port,
            &active_proxy_ports,
            process_name.as_deref(),
        )?;

        if let Some(existing_id) = existing_share_id {
            self.stop_share_inner(&existing_id).await?;
        }

        let expiry = expiry_override.unwrap_or(config.default_expiry);
        let require_passcode = passcode_override.unwrap_or(config.default_passcode);
        let passcode = require_passcode.then(generate_passcode);
        let now_ms = chrono::Utc::now().timestamp_millis();
        let expires_at_ms = expiry.duration_ms().map(|ms| now_ms + ms);
        let share_id = random_hex(12);
        let route_name = random_hex(8);
        let label = title
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| format!("localhost:{port}"));

        let target = SavedTarget::Port { port, program };
        let guard = Arc::new(PortGuard::of_new_link(port, self.gxserver_port));
        let proxy = spawn_share_proxy(
            state.clone(),
            proxy_target(&target, &label, Some(guard.clone())),
            expires_at_ms,
            passcode.clone(),
            None,
        )
        .await?;

        let listen_addr = proxy.listen_addr;
        let started = std::time::Instant::now();
        let added = match provider.add_route(route_name, listen_addr).await {
            Ok(added) => added,
            Err(error) => {
                proxy.stop();
                return Err(error);
            }
        };
        log_slow_link(&state, started, &added);
        let saved = SavedShare {
            share_id,
            route_name: added.route_name,
            hostname: added.hostname,
            relay_url,
            target,
            title: label,
            created_at_ms: now_ms,
            expires_at_ms,
            expiry,
            passcode,
            told_lost: false,
            copy: None,
        };
        self.list_new_share(&state, provider, saved, Some(guard), proxy)
            .await
    }

    /// Gets the tunnel ready for the next link while sharing is on (the Share link popover opened,
    /// or sharing was turned on), off the caller's path (CDXC:Sharing 2026-12-07 WHY on
    /// `OpenTunnelProvider`).
    pub(crate) async fn prepare(&self) {
        let provider = {
            let guard = self.inner.lock().await;
            if !guard.config.enabled {
                return;
            }
            guard.provider.clone()
        };
        tokio::spawn(async move {
            let _ = provider.prepare().await;
        });
    }

    pub(crate) async fn stop_share(
        &self,
        state: &AppState,
        share_id: &str,
    ) -> Result<Value, String> {
        self.wait_restored().await;
        let removed = self.stop_share_inner(share_id).await?;
        if removed {
            broadcast_sharing_changed(state);
        }
        Ok(self.read_status().await)
    }

    async fn stop_share_inner(&self, share_id: &str) -> Result<bool, String> {
        let removed = {
            let mut guard = self.inner.lock().await;
            guard
                .shares
                .remove(share_id)
                .map(|share| (share, guard.provider.clone()))
        };
        let Some((share, provider)) = removed else {
            return Ok(false);
        };
        let route_name = share.route_name.clone();
        let deleted = self.end(vec![share]).await;
        let _ = provider.remove_route(route_name).await;
        deleted.map(|()| true)
    }

    /// The user's Stop all: every link ends for good.
    pub(crate) async fn stop_all(&self, state: &AppState) -> Result<Value, String> {
        self.wait_restored().await;
        let (provider, ended) = {
            let mut guard = self.inner.lock().await;
            let ended: Vec<ActiveShare> = guard.shares.drain().map(|(_, share)| share).collect();
            (guard.provider.clone(), ended)
        };
        let deleted = self.end(ended).await;
        let _ = provider.stop_all().await;
        broadcast_sharing_changed(state);
        deleted?;
        Ok(self.read_status().await)
    }

    /// gxserver is stopping: visitors are let go, and every link stays on disk to come back.
    pub(super) async fn close_until_next_start(&self) {
        let (provider, closed) = {
            let mut guard = self.inner.lock().await;
            let closed: Vec<ActiveShare> = guard.shares.drain().map(|(_, share)| share).collect();
            (guard.provider.clone(), closed)
        };
        for mut share in closed {
            share.close();
        }
        let _ = provider.stop_all().await;
    }

    pub(super) async fn reap_expired_inner(&self) -> bool {
        let now_ms = chrono::Utc::now().timestamp_millis();
        let expired: Vec<(ActiveShare, Arc<dyn TunnelProvider>)> = {
            let mut guard = self.inner.lock().await;
            let expired_ids: Vec<String> = guard
                .shares
                .iter()
                .filter(|(_, share)| share.expires_at_ms.is_some_and(|expires| now_ms >= expires))
                .map(|(id, _)| id.clone())
                .collect();
            let provider = guard.provider.clone();
            expired_ids
                .into_iter()
                .filter_map(|id| guard.shares.remove(&id).map(|s| (s, provider.clone())))
                .collect()
        };
        if expired.is_empty() {
            return false;
        }
        for (share, provider) in expired {
            let route_name = share.route_name.clone();
            // A file that can't be deleted is over all the same: its time is in it.
            let _ = self.end(vec![share]).await;
            let _ = provider.remove_route(route_name).await;
        }
        true
    }
}

/// What the link's proxy serves.
pub(super) fn proxy_target(
    target: &SavedTarget,
    title: &str,
    guard: Option<Arc<PortGuard>>,
) -> ShareProxyTarget {
    match target {
        SavedTarget::Page {
            page_id,
            html,
            videos,
            answerable,
        } => ShareProxyTarget::Page {
            page_id: page_id.clone(),
            title: title.to_string(),
            html: Arc::new(html.clone()),
            videos: videos.clone(),
            answerable: *answerable,
        },
        SavedTarget::Port { port, .. } => ShareProxyTarget::Port {
            port: *port,
            title: title.to_string(),
            guard,
        },
    }
}

/// Why a visitor can't open the link right now.
async fn offline_reason(
    provider: &dyn TunnelProvider,
    route_name: String,
    kind: &ShareKind,
) -> Option<String> {
    if let Some(problem) = provider.route_problem(route_name).await {
        return Some(problem.reason);
    }
    match kind {
        ShareKind::Page { .. } => None,
        ShareKind::Port { port, guard } => {
            if let Some(guard) = guard {
                if let Some(problem) = guard.problem().await {
                    return Some(problem);
                }
            }
            port_problem(*port).await
        }
    }
}

pub(super) fn broadcast_sharing_changed(state: &AppState) {
    state.event_hub.broadcast(json!({
        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
        "serverId": state.metadata.server_id.clone(),
        "type": "sharingChanged",
    }));
}

pub(super) fn random_hex(num_bytes: usize) -> String {
    let mut bytes = vec![0u8; num_bytes];
    rand::rngs::SysRng
        .try_fill_bytes(&mut bytes)
        .expect("OS RNG failed");
    hex::encode(bytes)
}

fn generate_passcode() -> String {
    let mut bytes = [0u8; 4];
    rand::rngs::SysRng
        .try_fill_bytes(&mut bytes)
        .expect("OS RNG failed");
    let value = u32::from_be_bytes(bytes) % 1_000_000;
    format!("{value:06}")
}

/// A link that took over 5 seconds says where the time went, so a slow relay, a certificate issued
/// again, or a reconnect can be told apart from the logs.
fn log_slow_link(state: &AppState, started: std::time::Instant, added: &AddedRoute) {
    let total_ms = started.elapsed().as_millis();
    if total_ms < 5_000 {
        return;
    }
    let _ = state.logger.log(crate::logging::GxserverLogInput {
        level: crate::logging::LogLevel::Warn,
        event: "sharing.slowLink".to_string(),
        server_id: None,
        request_id: None,
        client: None,
        duration_ms: Some(total_ms),
        error: None,
        details: Some(json!({
            "identityCheckMs": added.checked_ms,
            "servedMs": added.served_ms,
            "tookSpareRoute": added.took_spare,
        })),
    });
}
