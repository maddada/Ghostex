//! Each script extension's console, kept in memory for `ghostex extensions logs <id>`.

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
};

use serde_json::{json, Value};

/// Lines kept per extension; older ones drop off.
const LINES_KEPT: usize = 500;
/// A longer line is cut.
const LINE_MAX_CHARS: usize = 4000;

#[derive(Clone, Default)]
pub(crate) struct LogRing {
    lines: Arc<Mutex<HashMap<String, VecDeque<Value>>>>,
}

impl LogRing {
    pub(crate) fn push(&self, id: &str, level: &str, text: &str) {
        let text = if text.chars().count() > LINE_MAX_CHARS {
            let cut: String = text.chars().take(LINE_MAX_CHARS).collect();
            format!("{cut}…")
        } else {
            text.to_string()
        };
        let Ok(mut lines) = self.lines.lock() else {
            return;
        };
        let ring = lines.entry(id.to_string()).or_default();
        if ring.len() == LINES_KEPT {
            ring.pop_front();
        }
        ring.push_back(json!({
            "at": chrono::Utc::now().to_rfc3339(),
            "level": level,
            "text": text,
        }));
    }

    pub(crate) fn read(&self, id: &str) -> Vec<Value> {
        self.lines
            .lock()
            .ok()
            .and_then(|lines| lines.get(id).map(|ring| ring.iter().cloned().collect()))
            .unwrap_or_default()
    }
}
