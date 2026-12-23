//! Microphone sink on Windows.
//!
//! Feeds a virtual audio cable's render endpoint via WASAPI shared mode (VB-CABLE, Voicemeeter or
//! Virtual Audio Cable; Ghostex has no driver of its own on Windows); Windows apps then record from
//! the matching capture endpoint. Uses a 30 ms WASAPI buffer and 10 ms
//! frames (`SUBFRAME`) for low latency and stops WASAPI cleanly when no viewer is using the mic.

use super::audio::{com_init, device, render_devices, wave_format};
use crate::jitter::RtRing;
use crate::mic::{SinkControl, SUBFRAME};
use std::sync::Arc;
use std::time::Duration;
use windows::Win32::Media::Audio::{
    IAudioClient, IAudioRenderClient, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
};
use windows::Win32::System::Com::CLSCTX_ALL;

/// Names of virtual cables picked when `--microphone-device` isn't given, in priority order.
const LOOPBACK: &[&str] = &[
    "CABLE Input",
    "VB-Audio",
    "Voicemeeter Input",
    "Virtual Audio",
];

/// Returns `(display_name, endpoint_id)` of the render endpoint to feed, or `None`.
pub fn find_device(name: Option<&str>) -> Option<(String, String)> {
    com_init();
    let devs = render_devices();
    let pick = match name {
        Some(n) => devs
            .iter()
            .find(|(d, id)| d == n || id == n)
            .or_else(|| devs.iter().find(|(d, _)| d.starts_with(n))),
        None => LOOPBACK
            .iter()
            .find_map(|needle| devs.iter().find(|(d, _)| d.contains(needle))),
    };
    pick.cloned()
}

/// Plays into the render endpoint until `control.want_io()` becomes false or WASAPI fails.
fn run_session(
    id: &str,
    ring: &RtRing,
    control: &SinkControl,
    frame: &mut [i16],
) -> Result<(), String> {
    let e = |e: windows::core::Error| e.to_string();
    let start_gen = control.sink_generation();
    unsafe {
        let client: IAudioClient = device(Some(id))?.Activate(CLSCTX_ALL, None).map_err(e)?;
        let fmt = wave_format(1, false);
        // 30 ms shared-mode buffer (300_000 x 100ns units) for low latency.
        client
            .Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                300_000,
                0,
                &fmt,
                None,
            )
            .map_err(e)?;
        let size = client.GetBufferSize().map_err(e)? as usize;
        let render: IAudioRenderClient = client.GetService().map_err(e)?;
        let mut started = false;
        while control.want_io() && control.sink_generation() == start_gen {
            let free = size.saturating_sub(client.GetCurrentPadding().map_err(e)? as usize);
            if free >= SUBFRAME {
                let p = render.GetBuffer(SUBFRAME as u32).map_err(e)?;
                ring.pop_i16(frame);
                std::ptr::copy_nonoverlapping(frame.as_ptr(), p as *mut i16, SUBFRAME);
                render.ReleaseBuffer(SUBFRAME as u32, 0).map_err(e)?;
                continue;
            }
            if !started {
                client.Start().map_err(e)?;
                started = true;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        if started {
            let _ = client.Stop();
        }
        Ok(())
    }
}

/// Supervises the Windows WASAPI virtual microphone sink: idle until a viewer activates the mic.
pub fn run_supervisor(ring: Arc<RtRing>, control: Arc<SinkControl>) {
    com_init();
    let mut frame = vec![0i16; SUBFRAME];
    let mut last_id = String::new();
    loop {
        if !control.want_io() {
            control.wait_while_idle(Duration::from_secs(1));
            continue;
        }
        let Some((name, id)) = find_device(control.preferred().as_deref()) else {
            control.set_device_status(false, None);
            std::thread::sleep(Duration::from_millis(500));
            continue;
        };
        if last_id != id {
            log::info!("microphone: playing into \"{name}\"; apps record from its input");
            last_id = id.clone();
        }
        control.set_device_status(true, Some(name));
        if let Err(e) = run_session(&id, &ring, &control, &mut frame) {
            crate::mic::warn_rarely(format!("WASAPI playback failed ({e}); retrying"));
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}
