//! The warning chip in the sidebar's top row while this computer is short of memory or free disk,
//! which opens Resources. gxserver reads both (`server/src/computer_load.rs`, where the user's
//! Q5399 pick is quoted); this file asks it every 30 seconds and keeps what the chip says.
//!
//! CDXC:Resources 2026-12-03 DECISION:
//! The chip sits in the sidebar's top row, left of its buttons, and goes by itself once the
//! computer has room again (the options page's recommended pick, Q5900 A; the user's answer may
//! change it). Its tooltip says what is short and what it does to the agents.

use std::sync::Mutex;
use std::time::Duration;

use serde_json::{Value, json};

use crate::app::helpers::*;
use crate::*;

/// How often the reading is asked for.
const POLL: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ComputerLoadWarning {
    /// The chip's words.
    pub(crate) label: &'static str,
    /// Its tooltip.
    pub(crate) detail: String,
}

static CURRENT: Mutex<Option<ComputerLoadWarning>> = Mutex::new(None);

/// What the chip says now, or nothing while the computer has room.
pub(crate) fn current() -> Option<ComputerLoadWarning> {
    CURRENT.lock().ok().and_then(|current| current.clone())
}

fn gigabytes(bytes: u64) -> String {
    let gigabytes = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if gigabytes < 10.0 {
        format!("{gigabytes:.1} GB")
    } else {
        format!("{gigabytes:.0} GB")
    }
}

/// The warning for a `/api/readComputerLoad` reading.
fn warning_from(reading: &Value) -> Option<ComputerLoadWarning> {
    let low_memory = reading["lowMemory"] == true;
    let low_disk = reading["lowDisk"] == true;
    let disk = reading["freeDiskBytes"].as_u64().map(gigabytes);
    let disk_line = disk.map(|free| {
        format!("Only {free} of disk left: agents and worktrees may fail to save files.")
    });
    let memory_line = "This computer is running low on memory, which slows the agents.";
    let (label, lines) = match (low_memory, low_disk) {
        (true, true) => (
            "Memory and disk low",
            vec![memory_line.to_string(), disk_line.unwrap_or_default()],
        ),
        (true, false) => ("Memory low", vec![memory_line.to_string()]),
        (false, true) => ("Disk almost full", vec![disk_line.unwrap_or_default()]),
        (false, false) => return None,
    };
    let mut detail = lines
        .into_iter()
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    detail.push_str(" Click to open Resources.");
    Some(ComputerLoadWarning { label, detail })
}

impl GhostexGpuiApp {
    /// Asks gxserver for the reading now and every 30 seconds, and redraws the sidebar when the
    /// chip changes.
    pub(crate) fn start_computer_load_polling(&mut self, cx: &mut gpui::Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                let reading = cx
                    .background_executor()
                    .spawn(async {
                        gpui_gxserver_rpc_result(
                            "/api/readComputerLoad",
                            &json!({}),
                            Duration::from_secs(3),
                        )
                        .ok()
                    })
                    .await;
                // An older gxserver without the route, or one that is restarting, shows nothing.
                let next = reading.as_ref().and_then(warning_from);
                let changed = CURRENT.lock().is_ok_and(|mut current| {
                    let changed = *current != next;
                    *current = next;
                    changed
                });
                if changed && this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
                cx.background_executor().timer(POLL).await;
            }
        })
        .detach();
    }
}
