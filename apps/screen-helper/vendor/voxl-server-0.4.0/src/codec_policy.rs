//! Live H.264 <-> HEVC codec negotiation and in-place stripe switching.

use super::telemetry;
use super::Stripe;
use crate::encoder::{Encoder, EncoderPreference, VideoCodec};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Sticky flag set if hardware HEVC session creation falls back to H.264 on this host.
pub(super) static HEVC_UNAVAILABLE: AtomicBool = AtomicBool::new(false);

/// Hysteresis before re-upgrading to HEVC after a downgrade (prevents flapping).
pub(super) const CODEC_UPGRADE_HYSTERESIS: Duration = Duration::from_millis(1500);

/// Chooses the target codec for the next frame: HEVC when hardware encoding is active, no `/record`
/// MP4 recorder is running (MP4 muxing requires H.264 `avcC`), and every active video viewer
/// advertises `co,hevc,...`; H.264 otherwise, with downgrade hysteresis to prevent flapping.
pub(super) fn decide_desired_codec(
    can_hw_switch: bool,
    recording_active: bool,
    all_clients_hevc: bool,
    current: VideoCodec,
    downgraded_recently: bool,
) -> VideoCodec {
    if !can_hw_switch || recording_active || !all_clients_hevc {
        return VideoCodec::H264;
    }
    if current == VideoCodec::Hevc || !downgraded_recently {
        VideoCodec::Hevc
    } else {
        VideoCodec::H264
    }
}

/// Switches a stripe encoder in place between H.264 and HEVC without disconnecting viewers.
/// Returns `true` when the encoder switched and the caller must force an IDR frame.
pub(super) fn switch_stripe_codec(i: usize, s: &mut Stripe, want_codec: VideoCodec) -> bool {
    if want_codec == s.enc.codec() || s.cfg.preference == EncoderPreference::X264 {
        return false;
    }
    let prev_codec = s.enc.codec();
    let mut next_cfg = s.cfg.clone();
    next_cfg.codec = want_codec;
    match Encoder::new(&next_cfg) {
        Ok(new_enc) => {
            // Never degrade a running hardware (zero-copy) encoder to software x264 mid-frame.
            if new_enc.codec() != want_codec || (s.enc.is_hardware() && !new_enc.is_hardware()) {
                if want_codec == VideoCodec::Hevc {
                    HEVC_UNAVAILABLE.store(true, Ordering::Relaxed);
                }
                log::warn!(
                    "stripe {i}: requested {} (hw={}) but encoder opened {} (hw={}); keeping current codec",
                    want_codec.name(),
                    s.enc.is_hardware(),
                    new_enc.codec().name(),
                    new_enc.is_hardware()
                );
                false
            } else {
                let backend = new_enc.backend_name();
                let new_codec = new_enc.codec();
                let new_hw = new_enc.is_hardware();
                s.enc = new_enc;
                s.cfg.codec = new_codec;
                s.applied_kbps = 0;
                s.applied_crf = -1.0;
                if i == 0 {
                    telemetry::record_active_encoder(backend, new_codec, new_hw, true);
                    log::info!(
                        "codec switched live: {} -> {} ({backend}, hw={new_hw})",
                        prev_codec.name(),
                        new_codec.name()
                    );
                }
                true
            }
        }
        Err(e) => {
            if want_codec == VideoCodec::Hevc {
                HEVC_UNAVAILABLE.store(true, Ordering::Relaxed);
            }
            log::warn!(
                "stripe {i}: live codec switch to {} failed ({e}); keeping {}",
                want_codec.name(),
                prev_codec.name()
            );
            false
        }
    }
}
