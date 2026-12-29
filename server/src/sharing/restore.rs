//! The runtime of share links: brings back those the user has not ended when gxserver starts, ends
//! them on time, and keeps the tunnel up under them (CDXC:Sharing 2026-12-26 in links.rs).

use std::{
    collections::HashMap,
    sync::{Arc, OnceLock},
};

use tokio::sync::broadcast;

use crate::server::AppState;

use super::{
    blocklist::check_port_allowed,
    links::SavedTarget,
    manager::{broadcast_sharing_changed, proxy_target, ActiveShare, ShareManager, SWEEP_INTERVAL},
    notice::{tell, LostLink},
    port_program::PortGuard,
    proxy::spawn_share_proxy,
};

impl ShareManager {
    pub(crate) fn start_runtime(state: Arc<AppState>, mut shutdown_rx: broadcast::Receiver<()>) {
        state.share_manager.restored.send_replace(false);
        tokio::spawn(async move {
            let manager = state.share_manager.clone();
            let unreadable = manager.restore(&state).await;
            manager.restored.send_replace(true);
            manager.clone().look_after_copies(state.clone()).await;
            tell_lost(&state, unreadable).await;
            let mut interval = crate::ticks::steady_interval(SWEEP_INTERVAL);
            let mut offline = HashMap::new();
            loop {
                tokio::select! {
                    _ = shutdown_rx.recv() => {
                        manager.close_until_next_start().await;
                        break;
                    }
                    _ = interval.tick() => {
                        let ended = manager.reap_expired_inner().await;
                        let provider = manager.inner.lock().await.provider.clone();
                        provider.keep_up().await;
                        let now_offline = manager.note_offline(&state).await;
                        if ended || now_offline != offline {
                            offline = now_offline;
                            broadcast_sharing_changed(&state);
                        }
                    }
                }
            }
        });
    }

    /// Puts copies online and takes them offline in the background until each one worked
    /// (online/mod.rs), first those whose link ended while Ghostex was closed.
    async fn look_after_copies(self: Arc<Self>, state: Arc<AppState>) {
        let (kept, links): (Vec<String>, Vec<String>) = (self.inner.lock().await.shares.values())
            .filter_map(|share| Some((share.copy_id()?, share.share_id.clone())))
            .unzip();
        let manager = self.clone();
        let _ = tokio::task::spawn_blocking(move || {
            manager.online.keep_only(&kept);
            manager.answer_boxes.keep_only(&links);
        })
        .await;
        tokio::spawn(self.answer_boxes.clone().look_after(state.clone()));
        tokio::spawn(async move {
            loop {
                let manager = self.clone();
                let (changed, next) = tokio::task::spawn_blocking(move || manager.online.work())
                    .await
                    .unwrap_or((false, None));
                if changed {
                    broadcast_sharing_changed(&state);
                }
                let woken = self.online.wake.notified();
                match next {
                    Some(wait) => {
                        let _ = tokio::time::timeout(wait, woken).await;
                    }
                    None => woken.await,
                }
            }
        });
    }

    /// Lists the saved links again and puts them back on the tunnel. Returns what is to be said
    /// about files that hold no link any more.
    async fn restore(&self, state: &Arc<AppState>) -> Vec<LostLink> {
        let links = self.links.clone();
        let Ok((saved, unreadable)) = tokio::task::spawn_blocking(move || links.load()).await
        else {
            return Vec::new();
        };
        if saved.is_empty() && unreadable.is_empty() {
            return Vec::new();
        }
        let (enabled, relay_url, provider) = {
            let guard = self.inner.lock().await;
            (
                guard.config.enabled,
                guard.provider_relay_url.clone(),
                guard.provider.clone(),
            )
        };
        let hostname = provider.saved_hostname().await;
        let now_ms = chrono::Utc::now().timestamp_millis();
        let mut over: Vec<String> = unreadable.clone();
        let mut routes = Vec::new();
        for share in saved {
            // Its time ran out while Ghostex was closed, or an older version turned sharing off.
            if !enabled || share.is_over(now_ms) {
                over.push(share.share_id);
                continue;
            }
            let guard = match &share.target {
                SavedTarget::Port { port, program } => Some(Arc::new(PortGuard::new(
                    *port,
                    self.gxserver_port,
                    program.clone(),
                ))),
                SavedTarget::Page { .. } => None,
            };
            let gone = if share.relay_url != relay_url {
                Some("Its address belongs to another sharing service than the one in Settings > Share Links.".to_string())
            } else if hostname.as_deref() != Some(share.hostname.as_str()) {
                Some("This computer no longer has the key for its address.".to_string())
            } else if let SavedTarget::Port { port, .. } = &share.target {
                check_port_allowed(*port, self.gxserver_port, &Default::default(), None).err()
            } else {
                None
            };
            let running = match gone {
                Some(reason) => Err(format!("{reason} Stop this link and create a new one.")),
                None => {
                    spawn_share_proxy(
                        state.clone(),
                        proxy_target(&share.target, &share.title, guard.clone()),
                        share.expires_at_ms,
                        share.passcode.clone(),
                        share.answer_key().map(|key| Arc::new(OnceLock::from(key))),
                    )
                    .await
                }
            };
            if let Ok(proxy) = &running {
                routes.push((share.route_name.clone(), proxy.listen_addr));
            }
            let active = ActiveShare::new(&share, provider.id(), guard, running);
            let mut inner = self.inner.lock().await;
            inner.shares.insert(active.share_id.clone(), active);
        }
        let links = self.links.clone();
        let _ = tokio::task::spawn_blocking(move || {
            for id in over {
                let _ = links.remove(&id);
            }
        })
        .await;
        provider.restore_routes(routes).await;
        unreadable
            .into_iter()
            .map(|share_id| LostLink {
                share_id,
                title: None,
                page_id: None,
                reason: "What Ghostex kept about it could not be read. Create a new link for it."
                    .to_string(),
            })
            .collect()
    }

    /// The links nobody can reach through the tunnel right now and why, after telling the user, once,
    /// about those that can't come back.
    async fn note_offline(&self, state: &Arc<AppState>) -> HashMap<String, String> {
        let mut offline = HashMap::new();
        let mut to_tell = Vec::new();
        {
            let mut inner = self.inner.lock().await;
            let provider = inner.provider.clone();
            for share in inner.shares.values_mut() {
                let (reason, lost) = match &share.lost {
                    Some(reason) => (reason.clone(), true),
                    None => match provider.route_problem(share.route_name.clone()).await {
                        Some(problem) => (problem.reason, problem.lost),
                        None => continue,
                    },
                };
                if lost && !share.told_lost {
                    share.told_lost = true;
                    to_tell.push(LostLink {
                        share_id: share.share_id.clone(),
                        title: Some(share.title.clone()),
                        page_id: share.page_id(),
                        reason: reason.clone(),
                    });
                }
                offline.insert(share.share_id.clone(), reason);
            }
        }
        tell_lost(state, to_tell).await;
        offline
    }
}

async fn tell_lost(state: &Arc<AppState>, lost: Vec<LostLink>) {
    if lost.is_empty() {
        return;
    }
    let state = state.clone();
    let _ = tokio::task::spawn_blocking(move || {
        for share_id in tell(&state, &lost) {
            state.share_manager.links.mark_told(&share_id);
        }
    })
    .await;
}
