//! Automatic alert sound selection, coalescing, playback, and diagnostic logging.
//!
//! Every automatic agent alert sound (finished, needs-you, stuck, blocked, coordinator ask) goes
//! through this module so simultaneous alerts across local and connected computers play one sound,
//! and every play or skip writes one diagnostic line under the existing Agent activity area
//! (`gxserver.agentActivity`) when Debugging is enabled.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use ghostex_gx_core::MachineId;

use crate::app::helpers::{
    SoundVolume, gpui_normalize_completion_sound, gpui_play_completion_sound_at,
    gpui_play_not_moving_sound_at,
};
use crate::support_logs::{self, GpuiSupportLog};

/// Existing Diagnostic logs area reused for alert sound decisions (`Agent activity`).
const ALERT_SOUND_DIAGNOSTIC_AREA: &str = "gxserver.agentActivity";

/// Several alerts arriving together (one burst, two computers finishing at once, or a red dot
/// alongside an attention transition) play one sound instead of overlapping.
const ALERT_SOUND_COALESCE_WINDOW: Duration = Duration::from_millis(1_500);

static LAST_ALERT_SOUND_AT: Mutex<Option<Instant>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AlertSoundKind {
    Finished,
    NeedsYou,
    Stuck,
    Blocked,
    CoordinatorAsk,
    PageAnswer,
}

impl AlertSoundKind {
    fn wire_name(self) -> &'static str {
        match self {
            Self::Finished => "finished",
            Self::NeedsYou => "needsYou",
            Self::Stuck => "stuck",
            Self::Blocked => "blocked",
            Self::CoordinatorAsk => "coordinatorAsk",
            Self::PageAnswer => "pageAnswer",
        }
    }
}

/// The sound the settings ask for when an attention alerts, or the skip reason when muted:
/// `completionBellEnabled` false (`bellDisabled`), or the chosen sound set to `off` (`soundOff`).
/// When `needs_you` is true, `needsYouSound` picks the sound; `same` (the default) or an absent
/// key follows `completionSound` so nothing changes for existing users.
pub(crate) fn attention_sound_choice(needs_you: bool) -> Result<&'static str, &'static str> {
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    let settings = settings.object();
    if settings.get("completionBellEnabled") == Some(&serde_json::Value::Bool(false)) {
        return Err("bellDisabled");
    }
    let finished = settings
        .get("completionSound")
        .and_then(serde_json::Value::as_str);
    let chosen = if needs_you {
        match settings
            .get("needsYouSound")
            .and_then(serde_json::Value::as_str)
        {
            None | Some("same") => finished,
            Some(other) => Some(other),
        }
    } else {
        finished
    };
    if chosen == Some("off") {
        return Err("soundOff");
    }
    Ok(gpui_normalize_completion_sound(chosen))
}

/// The not-moving sound for stuck or blocked sessions, or the skip reason when all agent sounds
/// are off.
pub(crate) fn not_moving_sound_choice() -> Result<&'static str, &'static str> {
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    let settings = settings.object();
    if settings.get("completionBellEnabled") == Some(&serde_json::Value::Bool(false)) {
        return Err("bellDisabled");
    }
    let finished_off = settings
        .get("completionSound")
        .and_then(serde_json::Value::as_str)
        == Some("off");
    let needs_you_off = match settings
        .get("needsYouSound")
        .and_then(serde_json::Value::as_str)
    {
        None | Some("same") => finished_off,
        Some("off") => true,
        Some(_) => false,
    };
    if finished_off && needs_you_off {
        return Err("soundOff");
    }
    Ok("not-moving")
}

/// Logs an alert sound that was skipped before playback (non-lead window, Alert me for, viewed
/// chat, muted sound, volume 0, or coalesced).
pub(crate) fn log_alert_sound_skipped(
    kind: AlertSoundKind,
    machine: &MachineId,
    reason: &'static str,
    sound: Option<&'static str>,
    volume: u8,
) {
    support_logs::append_for_scenario(
        GpuiSupportLog::SidebarRefresh,
        ALERT_SOUND_DIAGNOSTIC_AREA,
        "gpui.alertSound",
        serde_json::json!({
            "kind": kind.wire_name(),
            "machine": machine_scope(machine),
            "played": false,
            "reason": reason,
            "sound": sound,
            "volume": volume,
        }),
    );
}

/// Plays one automatic alert sound if enabled, audible, and not coalesced with a sound played a
/// moment ago. Always writes one diagnostic line when Debugging + Agent activity are on.
pub(crate) fn play_alert_sound(
    kind: AlertSoundKind,
    machine: &MachineId,
    sound_choice: Result<&'static str, &'static str>,
) -> bool {
    let volume = SoundVolume::from_settings();
    let sound = match sound_choice {
        Ok(sound) => sound,
        Err(reason) => {
            log_alert_sound_skipped(kind, machine, reason, None, volume.percent());
            return false;
        }
    };
    if volume.is_silent() {
        log_alert_sound_skipped(kind, machine, "volumeZero", Some(sound), 0);
        return false;
    }
    if !try_claim_alert_sound_slot() {
        log_alert_sound_skipped(kind, machine, "coalesced", Some(sound), volume.percent());
        return false;
    }
    let result = if sound == "not-moving" {
        gpui_play_not_moving_sound_at(volume)
    } else {
        gpui_play_completion_sound_at(sound, volume)
    };
    match result {
        Ok(()) => {
            support_logs::append_for_scenario(
                GpuiSupportLog::SidebarRefresh,
                ALERT_SOUND_DIAGNOSTIC_AREA,
                "gpui.alertSound",
                serde_json::json!({
                    "kind": kind.wire_name(),
                    "machine": machine_scope(machine),
                    "played": true,
                    "sound": sound,
                    "volume": volume.percent(),
                }),
            );
            true
        }
        Err(error) => {
            support_logs::append_for_scenario(
                GpuiSupportLog::SidebarRefresh,
                ALERT_SOUND_DIAGNOSTIC_AREA,
                "gpui.alertSound.playError",
                serde_json::json!({
                    "kind": kind.wire_name(),
                    "machine": machine_scope(machine),
                    "played": false,
                    "sound": sound,
                    "volume": volume.percent(),
                    "error": error,
                }),
            );
            false
        }
    }
}

fn machine_scope(machine: &MachineId) -> &'static str {
    if machine.is_local() {
        "local"
    } else {
        "remote"
    }
}

fn try_claim_alert_sound_slot() -> bool {
    let mut last = LAST_ALERT_SOUND_AT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let now = Instant::now();
    if last.is_some_and(|previous| now.duration_since(previous) < ALERT_SOUND_COALESCE_WINDOW) {
        return false;
    }
    *last = Some(now);
    true
}
