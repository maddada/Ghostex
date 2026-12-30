//! This computer's half of a phone's connection: when its sign-in was taken, its socket opened and
//! its first list or chat left, under the id the phone gave the connection (`netLink=<id>`).
//!
//! Only a phone that logs its connections sends an id, so every other socket costs nothing here.

use std::{
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use serde_json::{json, Value};

use super::store::{keep_timing, keep_timing_beside, word};
use crate::paths::GxserverPaths;

pub(crate) struct PhoneLinkTimings {
    paths: GxserverPaths,
    device: String,
    link: String,
    stream: &'static str,
    arrived: Instant,
    /// When the phone asked for the chat whose first frame is still owed.
    asked: Mutex<Option<Instant>>,
    listed: OnceLock<()>,
}

impl PhoneLinkTimings {
    pub(crate) fn new(
        paths: &GxserverPaths,
        device: &str,
        link: Option<String>,
        stream: &'static str,
        arrived: Instant,
    ) -> Option<Self> {
        let link = word(&Value::from(link?))?;
        (!device.is_empty()).then(|| Self {
            paths: paths.clone(),
            device: device.to_string(),
            link,
            stream,
            arrived,
            asked: Mutex::new(None),
            listed: OnceLock::new(),
        })
    }

    fn keep(&self, name: &str, ms: u128, attrs: Value) {
        let timing = json!({
            "link": self.link, "stream": self.stream, "name": name, "ms": ms as u64, "attrs": attrs,
        });
        let (paths, device) = (self.paths.clone(), self.device.clone());
        let now_ms = crate::security::now_ms();
        tokio::task::spawn_blocking(move || keep_timing(&paths, &device, timing, now_ms));
    }

    /// The token was taken; `ms` since the request arrived.
    pub(crate) fn signed_in(&self) {
        self.keep(
            "server.signIn",
            self.arrived.elapsed().as_millis(),
            json!({}),
        );
    }

    pub(crate) fn socket_open(&self) {
        let ms = self.arrived.elapsed().as_millis();
        self.keep("server.socketOpen", ms, json!({}));
    }

    /// The phone asked to follow a chat.
    pub(crate) fn chat_asked(&self) {
        if let Ok(mut asked) = self.asked.lock() {
            asked.get_or_insert_with(Instant::now);
        }
    }

    /// A frame was handed to the socket: `bytes` as text, `sent` as it left.
    pub(crate) fn frame_sent(&self, kind: Option<&str>, bytes: usize, sent: usize) {
        let attrs = json!({ "bytes": bytes, "sent": sent });
        match kind {
            Some(crate::server::sessions_list_stream::SUMMARY_FRAME) => {
                if self.listed.set(()).is_ok() {
                    self.keep("server.list", self.arrived.elapsed().as_millis(), attrs);
                }
            }
            Some("sessionChatSnapshot" | "sessionChatResumed") => {
                let asked = self.asked.lock().ok().and_then(|mut asked| asked.take());
                if let Some(asked) = asked {
                    let name = if kind == Some("sessionChatResumed") {
                        "server.chatResumed"
                    } else {
                        "server.chatSnapshot"
                    };
                    self.keep(name, asked.elapsed().as_millis(), attrs);
                }
            }
            _ => {}
        }
    }
}

/// A phone that kept this computer's port asked over the link whether it is still right. The answer
/// takes no time here: when the question arrived is what counts.
pub(crate) fn endpoint_confirmed(paths: &GxserverPaths, device: &str, link: Option<String>) {
    let Some(link) = link.and_then(|link| word(&Value::from(link))) else {
        return;
    };
    let (paths, device) = (paths.clone(), device.to_string());
    let timing = json!({ "link": link, "name": "server.endpointConfirmed", "ms": 0, "attrs": {} });
    let now_ms = crate::security::now_ms();
    tokio::task::spawn_blocking(move || keep_timing(&paths, &device, timing, now_ms));
}

/// `ghostex server endpoint --net-link=<id>` answered a phone's SSH sign-in, which names no paired
/// phone: the id alone joins it to that phone's records.
pub(crate) fn endpoint_printed(paths: &GxserverPaths, link: &str, took: Duration) {
    if let Some(link) = word(&Value::from(link)) {
        let ms = took.as_millis() as u64;
        let timing = json!({ "link": link, "name": "server.endpoint", "ms": ms, "attrs": {} });
        keep_timing_beside(paths, timing, crate::security::now_ms());
    }
}
