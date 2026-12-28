use crate::rows::{row, section, Page, Section};

/// Settings > Media Gen: configure image, image-edit, video, and sound generation providers (OpenRouter,
/// Google AI Studio, fal.ai, Antigravity worker, Codex worker), main and secondary fallback
/// models, spending guardrails, and the main computer that stores your keys and gallery.
pub(crate) fn page() -> Page {
    Page {
        id: "mediaGen",
        title: "Media Gen",
        sections: vec![main_computer(), providers(), defaults(), spending()],
    }
}

fn main_computer() -> Section {
    section(
        "mediaGenMainComputer",
        "Main computer",
        vec![row(
            "mediaGenMainComputer",
            "Main computer for Media Gen",
            "One computer holds your Media Gen API keys, default models, spending ledger, and gallery. Other computers forward generations there so you only set up once and see all outputs in one gallery.",
        )],
    )
}

fn providers() -> Section {
    section(
        "mediaGenProviders",
        "Providers & API keys",
        vec![
            row(
                "mediaGenOpenrouterKey",
                "OpenRouter API key",
                "Paid per-use key for 50+ image models and async video models (Veo, Kling, Wan, FLUX, Nano Banana, GPT Image), and ElevenLabs, Gemini and Lyria sound. Supports 1Password op:// references.",
            ),
            row(
                "mediaGenGeminiKey",
                "Google AI Studio API key",
                "Nano Banana 3 images/edits, Veo 3.1 video, Gemini voices and Lyria music. Paid personal Google AI Pro/Ultra plans include monthly Cloud credits claimable in AI Studio. Supports 1Password op:// references.",
            ),
            row(
                "mediaGenFalKey",
                "fal.ai API key",
                "Paid per-use key for fast FLUX images, FLUX Kontext edits, Kling / Wan / Veo 3 video, and ElevenLabs voices, sound effects and music. Supports 1Password op:// references.",
            ),
            row(
                "mediaGenAntigravityWorker",
                "Antigravity worker (agy)",
                "Uses the official agy CLI with built-in Nano Banana image generation. Included in your Antigravity plan ($0 direct API spend).",
            ),
            row(
                "mediaGenCodexWorker",
                "Codex worker (codex)",
                "Uses the official codex CLI with built-in GPT Image generation and its Sound plugin. Included in your ChatGPT / Codex plan ($0 direct API spend).",
            ),
        ],
    )
}

fn defaults() -> Section {
    section(
        "mediaGenDefaults",
        "Default models (Main & Secondary)",
        vec![
            row(
                "mediaGenImageModels",
                "Image generation",
                "Main model and optional secondary fallback if the main model fails. Unset defaults prompt you in chat and save your pick.",
            ),
            row(
                "mediaGenEditModels",
                "Image editing",
                "Main model and optional secondary fallback for editing an existing image.",
            ),
            row(
                "mediaGenVideoModels",
                "Video generation",
                "Main and secondary video models, or ask with OpenRouter / fal.ai / Google AI Studio options and prices every time.",
            ),
            row(
                "mediaGenAudioModels",
                "Audio generation",
                "Main model and optional secondary fallback for voices, sound effects and music. If your main model can't make what is asked for, you pick another one that time.",
            ),
        ],
    )
}

fn spending() -> Section {
    section(
        "mediaGenSpending",
        "Spending guardrails & gallery",
        vec![
            row(
                "mediaGenConfirmAbove",
                "Confirm paid calls above ($)",
                "Show a confirmation card in chat before running a paid generation estimated above this amount (default $0.25). Plan-included workers never trip this limit.",
            ),
            row(
                "mediaGenDailyCap",
                "Daily spending cap ($)",
                "Maximum daily paid Media Gen spend before asking for explicit approval (default $5.00).",
            ),
            row(
                "mediaGenOutputDir",
                "Gallery save folder",
                "Where the main computer stores generated images, videos and sounds.",
            ),
        ],
    )
}
