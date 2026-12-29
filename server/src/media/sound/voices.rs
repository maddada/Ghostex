//! The providers' own ready-made voices, by the names their APIs take. A voice made from a
//! recording is never among them, and nothing but a name from these lists (or OpenRouter's public
//! list) is ever sent.

use ghostex_gx_protocol::media_sound::{SoundLanguage, SoundVoice};

use super::samples;

/// ElevenLabs' ready-made voices as OpenRouter names them (in small letters), with ElevenLabs' own
/// words for each.
const ELEVENLABS: [(&str, &str); 21] = [
    ("George", "Warm storyteller, British"),
    ("Sarah", "Mature, reassuring"),
    ("Adam", "Dominant, firm"),
    ("Alice", "Clear educator, British"),
    ("Bella", "Professional, bright"),
    ("Bill", "Wise, mature"),
    ("Brian", "Deep, comforting"),
    ("Callum", "Husky trickster"),
    ("Charlie", "Deep, energetic, Australian"),
    ("Chris", "Charming, down-to-earth"),
    ("Daniel", "Steady broadcaster, British"),
    ("Eric", "Smooth, trustworthy"),
    ("Harry", "Fierce warrior"),
    ("Jessica", "Playful, bright"),
    ("Laura", "Enthusiastic, quirky"),
    ("Liam", "Energetic creator"),
    ("Lily", "Velvety actress, British"),
    ("Matilda", "Knowledgeable, professional"),
    ("River", "Relaxed, neutral"),
    ("Roger", "Laid-back, resonant"),
    ("Will", "Relaxed optimist"),
];

/// The ones only fal.ai still has; ElevenLabs no longer offers a sample of them.
const ELEVENLABS_FAL_ONLY: [&str; 3] = ["Rachel", "Aria", "Charlotte"];
/// The ones only OpenRouter has.
const ELEVENLABS_OPENROUTER_ONLY: [&str; 2] = ["Bella", "Harry"];

/// Google's 30 voices, with Google's one word for each.
const GEMINI: [(&str, &str); 30] = [
    ("Kore", "Firm"),
    ("Zephyr", "Bright"),
    ("Puck", "Upbeat"),
    ("Charon", "Informative"),
    ("Fenrir", "Excitable"),
    ("Leda", "Youthful"),
    ("Orus", "Firm"),
    ("Aoede", "Breezy"),
    ("Callirrhoe", "Easy-going"),
    ("Autonoe", "Bright"),
    ("Enceladus", "Breathy"),
    ("Iapetus", "Clear"),
    ("Umbriel", "Easy-going"),
    ("Algieba", "Smooth"),
    ("Despina", "Smooth"),
    ("Erinome", "Clear"),
    ("Algenib", "Gravelly"),
    ("Rasalgethi", "Informative"),
    ("Laomedeia", "Upbeat"),
    ("Achernar", "Soft"),
    ("Alnilam", "Firm"),
    ("Schedar", "Even"),
    ("Gacrux", "Mature"),
    ("Pulcherrima", "Forward"),
    ("Achird", "Friendly"),
    ("Zubenelgenubi", "Casual"),
    ("Vindemiatrix", "Gentle"),
    ("Sadachbia", "Lively"),
    ("Sadaltager", "Knowledgeable"),
    ("Sulafat", "Warm"),
];

/// Kokoro's voices: the first letter is the language it speaks, the second a woman's (f) or a
/// man's (m) voice.
const KOKORO: [&str; 24] = [
    "af_heart",
    "af_bella",
    "af_nicole",
    "af_sarah",
    "af_sky",
    "am_adam",
    "am_michael",
    "am_onyx",
    "bf_emma",
    "bf_isabella",
    "bm_george",
    "bm_lewis",
    "ef_dora",
    "em_alex",
    "ff_siwis",
    "hf_alpha",
    "hm_omega",
    "if_sara",
    "im_nicola",
    "jf_alpha",
    "jm_kumo",
    "pf_dora",
    "pm_alex",
    "zf_xiaoxiao",
];

/// Languages ElevenLabs takes as a choice on fal.ai.
const LANGUAGES: [(&str, &str); 32] = [
    ("en", "English"),
    ("ar", "Arabic"),
    ("bg", "Bulgarian"),
    ("zh", "Chinese"),
    ("hr", "Croatian"),
    ("cs", "Czech"),
    ("da", "Danish"),
    ("nl", "Dutch"),
    ("fil", "Filipino"),
    ("fi", "Finnish"),
    ("fr", "French"),
    ("de", "German"),
    ("el", "Greek"),
    ("hi", "Hindi"),
    ("hu", "Hungarian"),
    ("id", "Indonesian"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("ko", "Korean"),
    ("ms", "Malay"),
    ("no", "Norwegian"),
    ("pl", "Polish"),
    ("pt", "Portuguese"),
    ("ro", "Romanian"),
    ("ru", "Russian"),
    ("sk", "Slovak"),
    ("es", "Spanish"),
    ("sv", "Swedish"),
    ("ta", "Tamil"),
    ("tr", "Turkish"),
    ("uk", "Ukrainian"),
    ("vi", "Vietnamese"),
];

fn voice(id: String, label: String, note: Option<String>, sample: Option<String>) -> SoundVoice {
    SoundVoice {
        id,
        label,
        note,
        sample,
    }
}

pub(super) fn elevenlabs_on_openrouter() -> Vec<SoundVoice> {
    ELEVENLABS
        .iter()
        .map(|(name, note)| {
            voice(
                name.to_ascii_lowercase(),
                name.to_string(),
                Some(note.to_string()),
                Some(samples::elevenlabs_id(name)),
            )
        })
        .collect()
}

pub(super) fn elevenlabs_on_fal() -> Vec<SoundVoice> {
    let shared = ELEVENLABS
        .iter()
        .filter(|(name, _)| !ELEVENLABS_OPENROUTER_ONLY.contains(name))
        .map(|(name, note)| {
            voice(
                name.to_string(),
                name.to_string(),
                Some(note.to_string()),
                Some(samples::elevenlabs_id(name)),
            )
        });
    let own = ELEVENLABS_FAL_ONLY
        .iter()
        .map(|name| voice(name.to_string(), name.to_string(), None, None));
    shared.chain(own).collect()
}

pub(super) fn gemini() -> Vec<SoundVoice> {
    GEMINI
        .iter()
        .map(|(name, note)| {
            voice(
                name.to_string(),
                name.to_string(),
                Some(note.to_string()),
                Some(samples::google_id(name)),
            )
        })
        .collect()
}

pub(super) fn kokoro() -> Vec<SoundVoice> {
    KOKORO
        .iter()
        .map(|id| {
            let (kind, name) = id.split_once('_').unwrap_or(("af", id));
            let language = match kind.as_bytes()[0] {
                b'a' => "American English",
                b'b' => "British English",
                b'e' => "Spanish",
                b'f' => "French",
                b'h' => "Hindi",
                b'i' => "Italian",
                b'j' => "Japanese",
                b'p' => "Portuguese",
                _ => "Chinese",
            };
            let mut letters = name.chars();
            let name: String = letters
                .next()
                .into_iter()
                .flat_map(char::to_uppercase)
                .chain(letters)
                .collect();
            voice(id.to_string(), name, Some(language.to_string()), None)
        })
        .collect()
}

pub(super) fn languages() -> Vec<SoundLanguage> {
    LANGUAGES
        .iter()
        .map(|(code, label)| SoundLanguage {
            code: code.to_string(),
            label: label.to_string(),
        })
        .collect()
}
