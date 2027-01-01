//! How loud Ghostex plays its own sounds (`notificationSoundVolume`, Settings > Notifications >
//! Sound volume), and what each computer's player takes for it: `afplay -v` on macOS, rodio's gain
//! on Linux and Windows. Both scale the file's amplitude, so one percentage sounds the same on all
//! three, and 100% is the file as it is.

use ghostex_settings_catalog::{J, NOTIFICATION_SOUND_VOLUME_KEY, default_value};
use serde_json::Value;

/// A volume from 0 to 100 percent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SoundVolume {
    percent: f64,
}

impl SoundVolume {
    /// The saved volume.
    pub(crate) fn from_settings() -> Self {
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        Self::from_setting(settings.object().get(NOTIFICATION_SOUND_VOLUME_KEY))
    }

    /// The setting's value held to 0..100; the default when it was never set or is no number.
    pub(crate) fn from_setting(value: Option<&Value>) -> Self {
        let percent = value.and_then(Value::as_f64).unwrap_or_else(|| {
            match default_value(NOTIFICATION_SOUND_VOLUME_KEY) {
                Some(J::Num(percent)) => *percent,
                _ => unreachable!("the settings catalog has a default sound volume"),
            }
        });
        Self {
            percent: percent.clamp(0.0, 100.0),
        }
    }

    pub(crate) fn is_silent(self) -> bool {
        self.percent <= 0.0
    }

    pub(crate) fn percent(self) -> u8 {
        self.percent.round() as u8
    }

    /// rodio's gain: 1.0 is the file's own loudness.
    #[cfg(any(target_os = "linux", target_os = "windows", test))]
    pub(crate) fn rodio_gain(self) -> f32 {
        (self.percent / 100.0) as f32
    }

    /// `afplay -v <gain>`: 1 is the file's own loudness.
    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn afplay_args(self) -> [String; 2] {
        ["-v".to_string(), format!("{:.2}", self.percent / 100.0)]
    }
}

#[cfg(test)]
mod tests {
    use super::SoundVolume;
    use serde_json::json;

    #[test]
    fn unset_or_unreadable_is_thirty_percent() {
        for value in [None, Some(json!(null)), Some(json!("loud"))] {
            let volume = SoundVolume::from_setting(value.as_ref());
            assert_eq!(volume.rodio_gain(), 0.3);
            assert_eq!(volume.afplay_args(), ["-v", "0.30"]);
        }
    }

    #[test]
    fn each_player_gets_the_chosen_volume() {
        for (percent, gain, afplay) in [
            (json!(1), 0.01, "0.01"),
            (json!(55), 0.55, "0.55"),
            (json!(100), 1.0, "1.00"),
        ] {
            let volume = SoundVolume::from_setting(Some(&percent));
            assert!(!volume.is_silent());
            assert_eq!(volume.rodio_gain(), gain);
            assert_eq!(volume.afplay_args(), ["-v", afplay]);
        }
    }

    #[test]
    fn out_of_range_values_are_held_to_the_slider() {
        assert!(SoundVolume::from_setting(Some(&json!(0))).is_silent());
        assert!(SoundVolume::from_setting(Some(&json!(-20))).is_silent());
        assert_eq!(
            SoundVolume::from_setting(Some(&json!(400))).rodio_gain(),
            1.0
        );
    }
}
