//! Observe long writer holds without logging inside SQLite or recording statements.
//! The first row change to the commit/rollback hook is a lower bound. In particular,
//! opening a connection or merely waiting for another writer is not a write.

use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};

use crate::logging::{GxserverLogInput, GxserverLogger, LogLevel};

#[derive(Default)]
pub(super) struct WriteTiming {
    active: AtomicBool,
    started: Mutex<Option<(Instant, &'static str)>>,
    longest: Mutex<Option<(Duration, &'static str)>>,
}

impl WriteTiming {
    pub(super) fn changed(&self, table: &str) {
        if self.active.load(Ordering::Relaxed) {
            return;
        }
        let operation = match table {
            "session_chat_send_requests" => "sendLedger",
            "session_chat_queued_prompts" => "chatQueue",
            "chat_compaction_requests" | "chat_compaction_rows" => "compaction",
            "sessions" => "session",
            "coordinator_work_items" | "coordinator_threads" => "coordinator",
            _ => "other",
        };
        *self.started.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), operation));
        self.active.store(true, Ordering::Relaxed);
    }

    pub(super) fn ended(&self) {
        if !self.active.swap(false, Ordering::Relaxed) {
            return;
        }
        let Some((start, operation)) = self
            .started
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        else {
            return;
        };
        let duration = start.elapsed();
        if duration >= Duration::from_secs(1) {
            let mut longest = self.longest.lock().unwrap_or_else(|e| e.into_inner());
            if longest.is_none_or(|(previous, _)| previous < duration) {
                *longest = Some((duration, operation));
            }
        }
    }

    pub(super) fn report(&self, path: &Path) {
        let Some((duration, operation)) = self
            .longest
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        else {
            return;
        };
        let paths = crate::paths::get_gxserver_paths(None);
        if paths.state_db_file != path {
            return;
        }
        let role = if std::env::args_os()
            .nth(1)
            .is_some_and(|arg| arg == "acp-host")
        {
            "acpHost"
        } else {
            match std::env::args_os()
                .next()
                .as_deref()
                .and_then(|arg| Path::new(arg).file_stem())
                .and_then(|name| name.to_str())
            {
                Some(name) if name.eq_ignore_ascii_case("gxserver") => "gxserver",
                Some(name)
                    if name.eq_ignore_ascii_case("ghostex") || name.eq_ignore_ascii_case("gx") =>
                {
                    "cli"
                }
                _ => "other",
            }
        };
        let _ = GxserverLogger::new(paths).log(GxserverLogInput {
            level: LogLevel::Warn,
            event: "slowDatabaseWriter".into(),
            server_id: None,
            request_id: None,
            client: None,
            error: None,
            duration_ms: Some(duration.as_millis()),
            details: Some(serde_json::json!({"operation": operation, "processRole": role})),
        });
    }
}
