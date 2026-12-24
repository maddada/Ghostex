//! Shared Freefall remote state and command wire types used by the desktop app, `gx-core`,
//! and `gxserver` (`server/src/freefall/remote.rs`, `apps/desktop/src/app/freefall/mod.rs`).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const MAX_TEXT_CHARS: usize = 8_000;
pub const MAX_ROWS: usize = 200;
pub const MAX_ROW_TEXT_CHARS: usize = 4_000;
pub const MAX_ERROR_LINES: usize = 20;
pub const MAX_CONFIRM_SUMMARY_CHARS: usize = 1_000;

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        text.chars().take(max_chars).collect()
    }
}

fn trimmed_bounded(raw: Option<String>, max_chars: usize) -> Option<String> {
    raw.map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .map(|v| truncate_chars(&v, max_chars))
}

fn normalize_phase(raw: &str) -> &'static str {
    match raw {
        "off" => "off",
        "checking" => "checking",
        "needsInstall" => "needsInstall",
        "installing" => "installing",
        "starting" => "starting",
        "on" => "on",
        "failed" => "failed",
        _ => "off",
    }
}

fn normalize_input_mode(raw: &str) -> &'static str {
    match raw {
        "dry-run" => "dry-run",
        "background" => "background",
        "drive" => "drive",
        _ => "",
    }
}

fn normalize_row_kind(raw: &str) -> &'static str {
    match raw {
        "you" => "you",
        "freefall" => "freefall",
        "step" => "step",
        _ => "note",
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FreefallRow {
    pub kind: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
}

impl FreefallRow {
    pub fn normalized(self) -> Option<Self> {
        let text = self.text.trim();
        if text.is_empty() {
            return None;
        }
        let kind = normalize_row_kind(&self.kind);
        let ok = if kind == "step" {
            Some(self.ok.unwrap_or(false))
        } else {
            None
        };
        Some(Self {
            kind: kind.to_string(),
            text: truncate_chars(text, MAX_ROW_TEXT_CHARS),
            ok,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FreefallConfirm {
    pub id: String,
    pub summary: String,
}

impl FreefallConfirm {
    pub fn normalized(self) -> Option<Self> {
        let id = self.id.trim();
        let summary = self.summary.trim();
        if id.is_empty() || summary.is_empty() {
            return None;
        }
        Some(Self {
            id: truncate_chars(id, 256),
            summary: truncate_chars(summary, MAX_CONFIRM_SUMMARY_CHARS),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FreefallError {
    pub message: String,
    pub lines: Vec<String>,
}

impl FreefallError {
    pub fn normalized(self) -> Option<Self> {
        let message = self.message.trim();
        if message.is_empty() {
            return None;
        }
        let lines = self
            .lines
            .into_iter()
            .take(MAX_ERROR_LINES)
            .map(|line| truncate_chars(&line, MAX_ROW_TEXT_CHARS))
            .collect();
        Some(Self {
            message: truncate_chars(message, MAX_ROW_TEXT_CHARS),
            lines,
        })
    }
}

/// The notice that this computer's Cua driver is behind (`cuaDriver` in the Freefall state,
/// server/src/freefall/cua_driver.rs); null or missing when there is nothing to say.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FreefallCuaDriver {
    /// `available`, `updating`, `updated` or `failed`.
    pub state: String,
    pub step: Option<String>,
    pub current: Option<String>,
    pub latest: Option<String>,
    pub better_browser_control: bool,
    pub message: Option<String>,
    /// A failed installer's last lines, for behind Details.
    pub lines: Vec<String>,
}

impl FreefallCuaDriver {
    /// Reads `cuaDriver` out of a Freefall state.
    pub fn from_state(state: &Value) -> Option<Self> {
        let notice: Self = serde_json::from_value(state.get("cuaDriver")?.clone()).ok()?;
        matches!(
            notice.state.as_str(),
            "available" | "updating" | "updated" | "failed"
        )
        .then_some(notice)
    }

    pub fn updating(&self) -> bool {
        self.state == "updating"
    }

    /// The words of the notice. The phone keeps a copy (`RemoteScreenVoiceCopy` in
    /// apps/mobile/app/src/copy/remoteScreen.ts).
    pub fn title(&self) -> &'static str {
        match self.state.as_str() {
            "updating" => "Updating the Cua driver",
            "updated" => "Cua driver updated",
            "failed" => "Cua driver wasn't updated",
            _ => "Cua driver is out of date",
        }
    }

    pub fn body(&self) -> String {
        let current = self.current.as_deref().unwrap_or_default();
        let latest = self.latest.as_deref().unwrap_or_default();
        match self.state.as_str() {
            "updating" => format!("{}…", self.step.as_deref().unwrap_or("Getting ready")),
            "updated" => format!("Agents you start now use version {current}."),
            "failed" => self.message.clone().unwrap_or_default(),
            _ if self.better_browser_control => format!(
                "Version {latest} controls browsers much better than your {current}. Updating interrupts agents using it."
            ),
            _ => format!(
                "Version {latest} is out, and you have {current}. Updating interrupts agents using it."
            ),
        }
    }

    /// The button that acts: `None` while it updates and once it is done.
    pub fn update_label(&self) -> Option<&'static str> {
        match self.state.as_str() {
            "available" => Some("Update"),
            "failed" => Some("Try again"),
            _ => None,
        }
    }

    /// The button that puts the notice away.
    pub fn dismiss_label(&self) -> Option<&'static str> {
        match self.state.as_str() {
            "updating" => None,
            "updated" => Some("Done"),
            _ => Some("Not now"),
        }
    }
}

/// Live desktop Freefall state published on `freefallStateChanged` and `/api/freefallCommand`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FreefallDesktopState {
    pub phase: String,
    pub status_text: String,
    pub live: bool,
    pub muted: bool,
    pub listening: bool,
    pub input_mode: String,
    pub allow_drive: bool,
    pub background_available: bool,
    pub live_key_missing: Option<String>,
    pub label: Option<String>,
    pub missing_permissions: Vec<String>,
    pub rows: Vec<FreefallRow>,
    pub partial: Option<FreefallRow>,
    pub confirm: Option<FreefallConfirm>,
    pub error: Option<FreefallError>,
    pub install_version: Option<String>,
    pub install_step: Option<String>,
}

impl Default for FreefallDesktopState {
    fn default() -> Self {
        Self {
            phase: "off".to_string(),
            status_text: String::new(),
            live: false,
            muted: false,
            listening: false,
            input_mode: String::new(),
            allow_drive: false,
            background_available: false,
            live_key_missing: None,
            label: None,
            missing_permissions: Vec::new(),
            rows: Vec::new(),
            partial: None,
            confirm: None,
            error: None,
            install_version: None,
            install_step: None,
        }
    }
}

impl FreefallDesktopState {
    /// Applies wire normalization and length bounds, dropping phase-inconsistent fields.
    pub fn normalized(self) -> Self {
        let phase = normalize_phase(&self.phase);
        let is_on = phase == "on";
        let mut rows: Vec<FreefallRow> = self
            .rows
            .into_iter()
            .filter_map(FreefallRow::normalized)
            .collect();
        if rows.len() > MAX_ROWS {
            rows.drain(..rows.len() - MAX_ROWS);
        }
        let missing_permissions = self
            .missing_permissions
            .into_iter()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .take(8)
            .map(|v| truncate_chars(&v, 64))
            .collect();
        Self {
            phase: phase.to_string(),
            status_text: truncate_chars(self.status_text.trim(), 128),
            live: self.live,
            muted: self.muted,
            listening: self.listening,
            input_mode: normalize_input_mode(&self.input_mode).to_string(),
            allow_drive: self.allow_drive,
            background_available: self.background_available,
            live_key_missing: trimmed_bounded(self.live_key_missing, 256),
            label: trimmed_bounded(self.label, 128),
            missing_permissions,
            rows,
            partial: is_on
                .then(|| self.partial.and_then(FreefallRow::normalized))
                .flatten(),
            confirm: is_on
                .then(|| self.confirm.and_then(FreefallConfirm::normalized))
                .flatten(),
            error: (phase == "failed")
                .then(|| self.error.and_then(FreefallError::normalized))
                .flatten(),
            install_version: (phase == "needsInstall")
                .then(|| trimmed_bounded(self.install_version, 128))
                .flatten(),
            install_step: (phase == "installing")
                .then(|| trimmed_bounded(self.install_step, 128))
                .flatten(),
        }
    }
}

/// Snapshot reported by the desktop app to `/api/reportFreefallState`, carrying per-instance
/// monotonic sequencing so gxserver discards out-of-order reports.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FreefallDesktopReport {
    pub desktop_instance_id: Option<String>,
    pub desktop_seq: u64,
    #[serde(flatten)]
    pub state: FreefallDesktopState,
}

impl FreefallDesktopReport {
    pub fn from_value(value: &Value) -> Option<Self> {
        if !value.is_object() {
            return None;
        }
        let parsed: Self = serde_json::from_value(value.clone()).ok()?;
        Some(Self {
            desktop_instance_id: trimmed_bounded(parsed.desktop_instance_id, 128),
            desktop_seq: parsed.desktop_seq,
            state: parsed.state.normalized(),
        })
    }
}

/// What `/api/freefallCommand` asks this computer's Freefall controller.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum FreefallCommandOp {
    /// Report the live Freefall panel and driver state.
    Status,
    /// Turn Freefall on (with optional initial Live/Ask and input mode overrides).
    #[serde(rename_all = "camelCase")]
    Start {
        #[serde(skip_serializing_if = "Option::is_none")]
        start_in: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        input_mode: Option<String>,
    },
    /// Turn Freefall completely off (stop driver and brain).
    TurnOff,
    /// Stop the current Freefall task while keeping Freefall running.
    Stop,
    /// Send a typed or dictated instruction to Freefall.
    #[serde(rename_all = "camelCase")]
    SendText {
        text: String,
        auto_start: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        start_in: Option<String>,
    },
    /// Switch between Live (always listening) and Ask mode.
    SetLive { live: bool },
    /// Switch input mode (`dry-run`, `background`, `drive`).
    #[serde(rename_all = "camelCase")]
    SetInputMode { input_mode: String },
    /// Mute or unmute Live mode microphone.
    SetMuted { muted: bool },
    /// Hold-to-talk press/release in Ask mode.
    SetTalking { down: bool },
    /// Answer a pending Freefall safety confirmation (`id` must match).
    AnswerConfirm { id: String, approved: bool },
    /// Start installing Freefall when it is missing.
    Install,
    /// Retry Freefall after a failure.
    Retry,
}

impl FreefallCommandOp {
    /// Parses a Freefall command from either `/api/freefallCommand` params (`op_key = "action"`,
    /// `default_op = Some("status")`) or a renderer command payload (`op_key = "op"`, `None`).
    pub fn parse_params(
        params: &Map<String, Value>,
        op_key: &str,
        default_op: Option<&str>,
    ) -> Result<Self, String> {
        let op = params
            .get(op_key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .or(default_op)
            .ok_or_else(|| format!("{op_key} is required."))?;
        let req_bool = |key: &str| {
            params
                .get(key)
                .and_then(Value::as_bool)
                .ok_or_else(|| format!("{key} must be a boolean."))
        };
        let opt_start_in = || -> Result<Option<String>, String> {
            match params.get("startIn") {
                None | Some(Value::Null) => Ok(None),
                Some(v) => match v.as_str().map(str::trim) {
                    Some("live") => Ok(Some("live".to_string())),
                    Some("ask") => Ok(Some("ask".to_string())),
                    _ => Err("startIn must be \"live\" or \"ask\".".to_string()),
                },
            }
        };
        let parse_input_mode = |raw: &str| match raw.trim() {
            "dry-run" => Ok("dry-run".to_string()),
            "background" => Ok("background".to_string()),
            "drive" => Ok("drive".to_string()),
            _ => Err("inputMode must be \"dry-run\", \"background\", or \"drive\".".to_string()),
        };
        let opt_input_mode = || -> Result<Option<String>, String> {
            match params.get("inputMode") {
                None | Some(Value::Null) => Ok(None),
                Some(v) => v
                    .as_str()
                    .ok_or_else(|| {
                        "inputMode must be \"dry-run\", \"background\", or \"drive\".".to_string()
                    })
                    .and_then(parse_input_mode)
                    .map(Some),
            }
        };

        match op {
            "status" => Ok(Self::Status),
            "start" => Ok(Self::Start {
                start_in: opt_start_in()?,
                input_mode: opt_input_mode()?,
            }),
            "turnOff" => Ok(Self::TurnOff),
            "stop" => Ok(Self::Stop),
            "sendText" => {
                let text = params
                    .get("text")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| "text is required.".to_string())?;
                if text.chars().count() > MAX_TEXT_CHARS {
                    return Err(format!("text may be at most {MAX_TEXT_CHARS} characters."));
                }
                let auto_start = params
                    .get("autoStart")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                Ok(Self::SendText {
                    text: text.to_string(),
                    auto_start,
                    start_in: opt_start_in()?,
                })
            }
            "setLive" => Ok(Self::SetLive {
                live: req_bool("live")?,
            }),
            "setInputMode" => {
                let raw = params
                    .get("inputMode")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        "inputMode must be \"dry-run\", \"background\", or \"drive\".".to_string()
                    })?;
                Ok(Self::SetInputMode {
                    input_mode: parse_input_mode(raw)?,
                })
            }
            "setMuted" => Ok(Self::SetMuted {
                muted: req_bool("muted")?,
            }),
            "setTalking" => Ok(Self::SetTalking {
                down: req_bool("down")?,
            }),
            "answerConfirm" => {
                let id = params
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| "id is required.".to_string())?;
                Ok(Self::AnswerConfirm {
                    id: id.to_string(),
                    approved: req_bool("approved")?,
                })
            }
            "install" => Ok(Self::Install),
            "retry" => Ok(Self::Retry),
            other => Err(format!("Unknown Freefall action \"{other}\".")),
        }
    }

    /// Actions that never drive the computer or approve an action, so any paired device may look
    /// at the live state or stop a running Freefall task.
    pub fn action_allowed_without_screen_control(action: &str) -> bool {
        matches!(action, "status" | "stop" | "turnOff")
    }

    /// Serializes this validated command as the renderer command payload (`op` + fields).
    pub fn to_renderer_payload(&self) -> Map<String, Value> {
        match serde_json::to_value(self) {
            Ok(Value::Object(map)) => map,
            _ => Map::new(),
        }
    }
}
