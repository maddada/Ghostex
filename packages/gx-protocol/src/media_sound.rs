//! Sound in Media Gen as gxserver, the desktop and the web page know it: the three things a model
//! can make, what each model offers (voices, languages, lengths) and what a sound will cost.
//!
//! The price a page shows before the start and the one gxserver holds against the user's limits
//! come from [`SoundFacts::estimate_usd`], so they can't differ.
//! SEE-ALSO: the phone's twin, apps/mobile/app/src/mediaGen/sound.ts.

use serde::{Deserialize, Serialize};

/// What kind of sound is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SoundType {
    /// A text, read aloud.
    Voice,
    Effect,
    Music,
}

impl SoundType {
    pub const ALL: [Self; 3] = [Self::Voice, Self::Effect, Self::Music];

    pub fn id(self) -> &'static str {
        match self {
            Self::Voice => "voice",
            Self::Effect => "effect",
            Self::Music => "music",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Voice => "Voice",
            Self::Effect => "Sound effect",
            Self::Music => "Music",
        }
    }

    pub fn from_str_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "voice" | "speech" | "tts" => Some(Self::Voice),
            "effect" | "effects" | "sfx" | "sound-effect" | "sound-effects" => Some(Self::Effect),
            "music" | "song" => Some(Self::Music),
            _ => None,
        }
    }

    /// The length asked for when nobody says one, so the price is known before the start.
    pub fn usual_seconds(self) -> u32 {
        match self {
            Self::Voice | Self::Effect => 5,
            Self::Music => 30,
        }
    }
}

/// What a price counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SoundPriceUnit {
    /// Each character of the text.
    Character,
    /// Each second the text takes to say, which is only known afterwards.
    SpokenSecond,
    Second,
    /// Each minute that has begun.
    StartedMinute,
    /// Each sound, however long.
    Piece,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundPrice {
    pub unit: SoundPriceUnit,
    pub usd: f64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundVoice {
    /// What the provider calls it.
    pub id: String,
    pub label: String,
    /// How it sounds, in a word or two.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// What to ask gxserver's `readMediaVoiceSample` for, where the provider offers a sample.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundLanguage {
    pub code: String,
    pub label: String,
}

/// The lengths a model makes, in seconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundSeconds {
    pub min: u32,
    pub max: u32,
    /// The model only hears the length as a wish, so a price per second is held at the longest.
    #[serde(default)]
    pub wish: bool,
}

/// What one model offers for sound.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundFacts {
    pub makes: Vec<SoundType>,
    /// The voices it has; empty where there is nothing to choose. The first is the usual one.
    #[serde(default)]
    pub voices: Vec<SoundVoice>,
    /// The languages that can be asked for; empty where the model hears it from the text.
    #[serde(default)]
    pub languages: Vec<SoundLanguage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_characters: Option<u32>,
    /// For effects and music.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<SoundSeconds>,
    /// `None` when a plan includes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price: Option<SoundPrice>,
}

impl SoundFacts {
    pub fn can_make(&self, sound: SoundType) -> bool {
        self.makes.contains(&sound)
    }

    /// The length to ask for: `wanted`, or the usual one moved into what the model makes. `None`
    /// for a voice, which takes as long as its text.
    pub fn seconds_for(&self, sound: SoundType, wanted: Option<u32>) -> Option<u32> {
        if sound == SoundType::Voice {
            return None;
        }
        let range = self.seconds?;
        Some(wanted.unwrap_or(sound.usual_seconds().clamp(range.min, range.max)))
    }

    /// The voice with this name, whichever way it is written.
    pub fn voice(&self, wanted: &str) -> Option<&SoundVoice> {
        let wanted = wanted.trim();
        self.voices.iter().find(|voice| {
            voice.id.eq_ignore_ascii_case(wanted) || voice.label.eq_ignore_ascii_case(wanted)
        })
    }

    /// What the sound will cost, never too low: where the provider counts something only the
    /// finished sound tells, this is the most it can be, or a slow reading of the text.
    pub fn estimate_usd(&self, sound: SoundType, text: &str, seconds: Option<u32>) -> f64 {
        let Some(price) = self.price else {
            return 0.0;
        };
        let seconds = match (self.seconds, self.seconds_for(sound, seconds)) {
            (Some(range), _) if range.wish => range.max,
            (_, Some(seconds)) => seconds,
            _ => 0,
        };
        let count = match price.unit {
            SoundPriceUnit::Character => text.chars().count() as f64,
            SoundPriceUnit::SpokenSecond => spoken_seconds(text),
            SoundPriceUnit::Second => f64::from(seconds),
            SoundPriceUnit::StartedMinute => f64::from(seconds.div_ceil(60).max(1)),
            SoundPriceUnit::Piece => 1.0,
        };
        count * price.usd
    }

    /// What a finished sound of this length cost, where the length is what the provider counts.
    pub fn cost_of_seconds(&self, seconds: f64) -> Option<f64> {
        let price = self.price?;
        match price.unit {
            SoundPriceUnit::Second | SoundPriceUnit::SpokenSecond => Some(seconds * price.usd),
            _ => None,
        }
    }
}

/// How long a slow reader takes for a text. Chinese, Japanese and Korean say far more per character.
pub fn spoken_seconds(text: &str) -> f64 {
    let (mut dense, mut plain) = (0u32, 0u32);
    for character in text.chars() {
        if matches!(character as u32, 0x3040..=0x30ff | 0x3400..=0x9fff | 0xac00..=0xd7af | 0x20000..=0x3ffff)
        {
            dense += 1;
        } else {
            plain += 1;
        }
    }
    (f64::from(dense) / 3.5 + f64::from(plain) / 12.0).max(1.0)
}

/// A price as every page writes it: cents where they say enough, more digits where they don't.
pub fn usd_words(usd: f64) -> String {
    if usd <= 0.0 {
        "$0.00".to_string()
    } else if usd < 0.001 {
        // Said after "about", so a smaller price is rounded up.
        "$0.001".to_string()
    } else if usd < 0.1 {
        format!("${usd:.3}")
    } else {
        format!("${usd:.2}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn priced(unit: SoundPriceUnit, usd: f64, seconds: Option<SoundSeconds>) -> SoundFacts {
        SoundFacts {
            makes: SoundType::ALL.to_vec(),
            seconds,
            price: Some(SoundPrice { unit, usd }),
            ..SoundFacts::default()
        }
    }

    /// The user's limits are held against this number, so it must never be too low.
    #[test]
    fn a_sound_is_never_priced_too_low() {
        let near = |got: f64, want: f64| assert!((got - want).abs() < 1e-9, "{got} is not {want}");
        let range = |min, max, wish| Some(SoundSeconds { min, max, wish });

        let letters = priced(SoundPriceUnit::Character, 0.00008, None);
        near(
            letters.estimate_usd(SoundType::Voice, &"é".repeat(1000), None),
            0.08,
        );

        let minutes = priced(SoundPriceUnit::StartedMinute, 0.60, range(3, 600, false));
        near(minutes.estimate_usd(SoundType::Music, "x", None), 0.60);
        near(minutes.estimate_usd(SoundType::Music, "x", Some(60)), 0.60);
        near(minutes.estimate_usd(SoundType::Music, "x", Some(61)), 1.20);

        let seconds = priced(SoundPriceUnit::Second, 0.002, range(1, 22, false));
        near(seconds.estimate_usd(SoundType::Effect, "x", None), 0.01);
        near(
            seconds.estimate_usd(SoundType::Effect, "x", Some(22)),
            0.044,
        );

        // A length it only hears as a wish is held at the longest.
        let wished = priced(SoundPriceUnit::Second, 0.0025, range(1, 120, true));
        near(wished.estimate_usd(SoundType::Effect, "x", Some(5)), 0.30);

        let plan = SoundFacts::default();
        near(plan.estimate_usd(SoundType::Music, "x", Some(180)), 0.0);
    }

    #[test]
    fn a_voice_is_found_however_it_is_written() {
        let facts = SoundFacts {
            voices: vec![SoundVoice {
                id: "george".into(),
                label: "George".into(),
                note: None,
                sample: None,
            }],
            ..SoundFacts::default()
        };
        assert!(facts.voice(" GEORGE ").is_some());
        assert!(facts.voice("JBFqnCBsd6RMkjVDRZzb").is_none());
    }
}
