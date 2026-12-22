//! Tells gxserver the moment a Native agent's model or effort changed, so an open chat's label
//! follows it at once.
//!
//! CDXC:AgentProviders 2026-12-22 WHY:
//! A Native chat's label comes from gxserver reading the host's state ("state" on the chat
//! channel), and gxserver only read it on its own schedule: right after a send, every second
//! while the agent works, and every 30 s once it is idle. A typed `/model` is confirmed when
//! Claude has checked the model, which on a real account can be later than those reads, so the
//! label waited up to the next idle read (Mac16 at 14.0.0: 3.9, 20.8 and 26.8 s, with the host
//! already on the new model after about 9 s). The host now says so itself
//! (`action: "optionsChanged"` on the chat channel), off the reader thread, and gxserver reads
//! the options again and pushes them to every open chat. A gxserver older than this action
//! answers 400; the notice is dropped and the chat keeps its scheduled reads.
//! SEE-ALSO: server/src/pi_chat_channel.rs (`options_changed`), server/src/acp/driver_claude.rs
//! (the `system/init` and `assistant` arms that call [`notify`]).

use std::sync::{mpsc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use serde_json::json;

use super::host::{now_ms, GxserverEndpoint};

static SENDER: OnceLock<Mutex<mpsc::Sender<()>>> = OnceLock::new();

/// Remembers this host's gxserver endpoint and agent family (one session per `acp-host` process)
/// and starts the thread that posts the notices, so a driver's stream reader never waits on HTTP.
pub(super) fn install(endpoint: &GxserverEndpoint, family: &'static str) {
    let endpoint = endpoint.clone();
    SENDER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<()>();
        thread::spawn(move || {
            while rx.recv().is_ok() {
                // Changes that came while the last notice was posting need one more read, not one each.
                while rx.try_recv().is_ok() {}
                let mut params = json!({
                    "action": "optionsChanged",
                    "sessionRef": endpoint.session_ref,
                    "family": family,
                });
                if let Some(secret) = endpoint.channel_secret.as_deref() {
                    params["channelSecret"] = json!(secret);
                }
                let body = json!({
                    "requestId": format!("acp-options-changed-{}", now_ms()),
                    "params": params,
                });
                let _ = endpoint.post_json("/api/agentChatChannel", body, Duration::from_secs(3));
            }
        });
        Mutex::new(tx)
    });
}

/// The agent's model or effort just changed.
pub(super) fn notify() {
    if let Some(tx) = SENDER.get() {
        let _ = tx.lock().unwrap_or_else(|p| p.into_inner()).send(());
    }
}
