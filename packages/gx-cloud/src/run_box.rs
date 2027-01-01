//! Boxes `ghostex cloud run` works on: a plain machine that holds one worktree's files and runs its
//! heavy commands, while the agent stays on the user's computer. No Ghostex, no agent and no sign-in
//! goes on it. The session boxes of Cloud Boxes are the other kind (`instabox.rs`, `boat.rs`,
//! `agent37.rs`); these carry [`RUN_MARKER`] instead of `ghostex=1`, so the box list never takes one
//! for a session's box.

use ghostex_gx_protocol::cloud_box::CloudProviderId;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::http::{encode_query, HttpRequest, Method};

/// The label of a run box at the provider.
pub const RUN_MARKER: &str = "ghostex-run";
/// An unused box sleeps after this long: the least Instabox and Agent 37 take.
pub const NAP_SECONDS: u64 = 300;
/// The provider deletes the box by itself after this long, in case this computer never comes back.
pub const DELETE_AFTER_SECONDS: u64 = 24 * 3600;
/// Boat has no idle pause, only a time a box stops at: it gets this much when it starts or wakes, more
/// while a command works, and [`NAP_SECONDS`] once it ended ([`stay_awake_request`]).
pub const BOAT_AWAKE_SECONDS: u64 = 3600;
/// The disk every run box gets where the service lets us choose, in GB.
pub const DISK_GB: u64 = 60;
/// What the services ask for a GB of disk per hour, asleep or awake ($0.08 a month).
pub const DISK_USD_PER_GB_HOUR: f64 = 0.08 / 730.0;

/// The machine a run box is.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunSize {
    pub vcpus: u64,
    pub mem_gib: u64,
    /// While it is awake, without its disk.
    pub usd_per_hour: f64,
    pub disk_gb: u64,
    /// Agent 37's instance type: its shared default has no size above 4 CPUs.
    #[serde(skip)]
    pub kind: Option<&'static str>,
}

impl RunSize {
    pub fn label(&self) -> String {
        // A box without limits, on the user's own server (`agentbox.rs`).
        if self.vcpus == 0 {
            return "no limits".to_string();
        }
        format!("{} CPU · {} GB", self.vcpus, self.mem_gib)
    }
}

/// The sizes to ask `provider` for, best first: a plan that refuses the first gets the next.
///
/// CDXC:CloudBoxes 2026-12-25 WHY: a session box's size (4 CPU · 8 GB) is too small for the work these
/// boxes are for: full builds ran out of memory on it. Prices read from the services' own pages on
/// 2026-12-25.
pub fn run_sizes(provider: &CloudProviderId, free_plan: bool) -> Vec<RunSize> {
    let size = |vcpus, mem_gib, usd_per_hour, disk_gb| RunSize {
        vcpus,
        mem_gib,
        usd_per_hour,
        disk_gb,
        kind: None,
    };
    match provider {
        CloudProviderId::Instabox if free_plan => vec![size(4, 8, 0.034, 20)],
        CloudProviderId::Instabox => vec![size(8, 16, 0.068, DISK_GB), size(4, 8, 0.034, DISK_GB)],
        CloudProviderId::Agent37 => vec![
            RunSize {
                kind: Some("vm"),
                ..size(8, 32, 0.099, DISK_GB)
            },
            // The most disk this shape takes.
            size(4, 16, 0.020, 40),
        ],
        CloudProviderId::Boat => vec![size(8, 16, 0.072, 0), size(4, 8, 0.036, 0)],
        _ => Vec::new(),
    }
}

/// What a create asks for.
pub struct RunBoxSpec<'a> {
    pub name: &'a str,
    pub size: RunSize,
    /// The project's saved image at this provider.
    pub image: Option<&'a str>,
    pub free_plan: bool,
}

/// Makes the box. The answers are each provider's own (`parse_operation`, `parse_machine`,
/// `parse_sandbox`).
pub fn create_request(
    provider: &CloudProviderId,
    key: &str,
    spec: &RunBoxSpec,
) -> Option<HttpRequest> {
    let labels = json!({ RUN_MARKER: "1" });
    let request = match provider {
        CloudProviderId::Instabox => {
            let mut body = json!({
                "name": spec.name,
                "metadata": labels,
                // Nothing of the account's own (its Vault) goes on the box.
                "vault": false,
                "deleteAfterSeconds": DELETE_AFTER_SECONDS,
            });
            if !spec.free_plan {
                body["vcpus"] = json!(spec.size.vcpus);
                body["memMiB"] = json!(spec.size.mem_gib * 1024);
                body["autoSuspendAfterSeconds"] = json!(NAP_SECONDS);
            }
            if let Some(image) = spec.image {
                body["snapshotId"] = json!(image);
            }
            HttpRequest::new(Method::Post, "https://api.instabox.sh/v1/machines")
                .bearer(key)
                .json(body)
        }
        CloudProviderId::Agent37 => {
            let mut body = json!({
                "name": spec.name,
                "metadata": labels,
                "template": spec.image.unwrap_or("agent37-base"),
                "resources": {
                    "cpu": spec.size.vcpus,
                    "memory": spec.size.mem_gib,
                    "disk": spec.size.disk_gb,
                },
                "auto_sleep": true,
                "idle_timeout_seconds": NAP_SECONDS,
                "auto_delete_seconds": DELETE_AFTER_SECONDS,
            });
            if let Some(kind) = spec.size.kind {
                body["type"] = json!(kind);
            }
            HttpRequest::new(Method::Post, "https://api.agent37.com/v1/instances")
                .bearer(key)
                .timeout(300)
                .json(body)
        }
        CloudProviderId::Boat => {
            let mut body = json!({
                "name": spec.name,
                "type": crate::boat::machine_type(&format!("{}x{}", spec.size.vcpus, spec.size.mem_gib)),
                "ttlSeconds": BOAT_AWAKE_SECONDS,
                "labels": labels,
                // Nothing of the account's own (variables, secret files, sign-ins) goes on the box.
                "noEnv": true,
            });
            if let Some(image) = spec.image {
                body["from"] = json!(image);
            }
            HttpRequest::new(Method::Post, crate::boat::url("/sandboxes"))
                .bearer(key)
                .json(body)
        }
        _ => return None,
    };
    Some(request.header("Idempotency-Key", spec.name))
}

/// Gives an Instabox box its larger disk, which it only takes once it exists.
pub fn grow_disk_request(key: &str, machine_id: &str, disk_gb: u64) -> HttpRequest {
    HttpRequest::new(
        Method::Patch,
        format!(
            "https://api.instabox.sh/v1/machines/{}",
            encode_query(machine_id)
        ),
    )
    .bearer(key)
    .header("Idempotency-Key", format!("{machine_id}-disk-{disk_gb}"))
    .timeout(180)
    .json(json!({ "persistentDiskGiB": disk_gb }))
}

/// Keeps a box awake for `minutes` more, or lets it sleep soon again (`None`). A command that works
/// on its own doesn't count as use at Agent 37, nor a quiet one at Instabox, so without this a box
/// sleeps in the middle of it once this computer stops asking. `awake_minutes` is how long the box
/// has been awake. Boat stops a box at its time, whatever works on it.
pub fn stay_awake_request(
    provider: &CloudProviderId,
    key: &str,
    box_id: &str,
    awake_minutes: u64,
    minutes: Option<u64>,
    once: &str,
) -> Option<HttpRequest> {
    let (address, body) = match provider {
        // Its limit counts from when the box woke, and holds with nobody there to end it.
        CloudProviderId::Instabox => (
            "https://api.instabox.sh/v1/machines",
            match minutes {
                Some(minutes) => json!({
                    "autoSuspendAfterSeconds": 0,
                    "maxRunMinutes": awake_minutes + minutes,
                }),
                None => json!({ "autoSuspendAfterSeconds": NAP_SECONDS, "maxRunMinutes": -1 }),
            },
        ),
        CloudProviderId::Agent37 => (
            "https://api.agent37.com/v1/instances",
            json!({ "idle_timeout_seconds": minutes.map_or(NAP_SECONDS, |minutes| (minutes * 60).max(NAP_SECONDS)) }),
        ),
        // The time counts from this call.
        CloudProviderId::Boat => (
            "https://boat.dev/api/v1/sandboxes",
            json!({ "ttlSeconds": minutes.map_or(NAP_SECONDS, |minutes| (minutes * 60).max(NAP_SECONDS)) }),
        ),
        _ => return None,
    };
    Some(
        HttpRequest::new(Method::Patch, format!("{address}/{}", encode_query(box_id)))
            .bearer(key)
            .header("Idempotency-Key", once)
            .json(body),
    )
}

/// Wakes a stopped Boat box, which then gets its time limit back.
pub fn boat_resume_request(key: &str, sandbox_id: &str) -> HttpRequest {
    HttpRequest::new(
        Method::Post,
        crate::boat::url(&format!("/sandboxes/{}/resume", encode_query(sandbox_id))),
    )
    .bearer(key)
    .json(json!({ "ttlSeconds": BOAT_AWAKE_SECONDS, "noEnv": true }))
}

/// Whether a refused create may work with a smaller size: the plan said no or this size has no room
/// (`agent37::read` words both), not the account or the service.
pub fn size_refused(status: u16, message: &str) -> bool {
    let message = message.to_lowercase();
    message.contains("this size")
        || message.contains("smaller size")
        || matches!(status, 400 | 402 | 403 | 422)
            && ["size", "spec", "plan", "type", "resources", "memory"]
                .iter()
                .any(|word| message.contains(word))
}

/// One stretch a box was in use: from, and until when (`None`: still in use), in ms.
pub type Span = (i64, Option<i64>);

/// What a box cost since `since_ms`. Counts the time it stays awake after a use before that has
/// happened, so a limit is reached early and never late.
pub fn cost_usd(
    size: &RunSize,
    created_ms: i64,
    deleted_ms: Option<i64>,
    uses: &[Span],
    since_ms: i64,
    now_ms: i64,
) -> f64 {
    let end = deleted_ms.unwrap_or(now_ms);
    let hours = (end - created_ms.max(since_ms)).max(0) as f64 / 3_600_000.0;
    awake_hours(deleted_ms, uses, since_ms, now_ms) * size.usd_per_hour
        + hours * size.disk_gb as f64 * DISK_USD_PER_GB_HOUR
}

/// How long it was awake since `since_ms`, counted the same way.
pub fn awake_hours(deleted_ms: Option<i64>, uses: &[Span], since_ms: i64, now_ms: i64) -> f64 {
    let tail = (NAP_SECONDS as i64 + 60) * 1000;
    let mut spans: Vec<(i64, i64)> = uses
        .iter()
        .map(|(from, until)| {
            let last = until.unwrap_or(now_ms) + tail;
            (*from, deleted_ms.map_or(last, |deleted| last.min(deleted)))
        })
        .collect();
    spans.sort_unstable();
    let (mut awake, mut covered) = (0_i64, since_ms);
    for (from, until) in spans {
        let from = from.max(covered);
        if until > from {
            awake += until - from;
            covered = until;
        }
    }
    awake as f64 / 3_600_000.0
}
