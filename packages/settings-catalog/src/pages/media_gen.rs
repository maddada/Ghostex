use crate::rows::{row, section, Page, Section};

/// Settings > Media Gen: what pictures, videos and sounds cost, which model makes them, the plans and the
/// paid services behind them, and where it all is kept.
pub(crate) fn page() -> Page {
    Page {
        id: "mediaGen",
        title: "Media Gen",
        sections: vec![cost(), models(), plans(), keys(), kept()],
    }
}

fn cost() -> Section {
    section(
        "mediaGenSpending",
        "What it costs",
        vec![
            row(
                "mediaGenDailyCap",
                "Today",
                "What your agents may spend on pictures, videos and sounds in a day, $5 at first. At the limit they ask you before each paid one, until midnight. What your plans make doesn't count.",
            ),
            row(
                "mediaGenConfirmAbove",
                "Ask me before a picture, video or sound costs more than",
                "Your agents ask you in the chat before they make one that costs more than this, $0.25 at first.",
            ),
        ],
    )
}

fn models() -> Section {
    section(
        "mediaGenDefaults",
        "Which model makes it",
        vec![
            row(
                "mediaGenImageModels",
                "Pictures",
                "The model that comes first, and the one that steps in if it fails. A paid one that steps in is held to your limits, and you see what it cost.",
            ),
            row(
                "mediaGenEditModels",
                "Edits",
                "The model that changes a picture you have, and the one that steps in if it fails.",
            ),
            row(
                "mediaGenVideoModels",
                "Videos",
                "The model that makes videos, or Ask me each time: you pick one in the chat, with the price of each.",
            ),
            row(
                "mediaGenAudioModels",
                "Sounds",
                "The model that makes voices, sound effects and music, and the one that steps in if it fails. When neither can make what you ask for, you pick another one that time.",
            ),
        ],
    )
}

fn plans() -> Section {
    section(
        "mediaGenPlans",
        "In your plans",
        vec![
            row(
                "mediaGenAntigravityWorker",
                "Antigravity",
                "Makes pictures and edits with your Antigravity plan. Costs nothing extra, but counts toward the plan's own limits.",
            ),
            row(
                "mediaGenCodexWorker",
                "Codex",
                "Makes pictures, edits and sounds with your ChatGPT plan. Costs nothing extra, but counts toward the plan's own limits.",
            ),
        ],
    )
}

fn keys() -> Section {
    section(
        "mediaGenProviders",
        "Pay per picture, video or sound",
        vec![
            row(
                "mediaGenOpenrouterKey",
                "OpenRouter",
                "One key for more than 50 models that make pictures, edits, videos and sounds, ElevenLabs too. Paste a key, or the 1Password address (op://) it is read from.",
            ),
            row(
                "mediaGenFalKey",
                "fal.ai",
                "Quick FLUX pictures, edits, videos from Kling, Wan and Veo, and ElevenLabs voices, sound effects and music. Paste a key, or the 1Password address (op://) it is read from.",
            ),
            row(
                "mediaGenGeminiKey",
                "Google AI Studio",
                "Nano Banana pictures and edits, Veo videos, Gemini voices and Lyria music. Google AI Pro and Ultra include some credit each month. Paste a key, or the 1Password address (op://) it is read from.",
            ),
        ],
    )
}

fn kept() -> Section {
    section(
        "mediaGenMainComputer",
        "Where everything is kept",
        vec![
            row(
                "mediaGenMainComputer",
                "Computer",
                "One computer keeps your keys, models, limits and pictures. Your other computers use them from there, so you set it up once.",
            ),
            row(
                "mediaGenOutputDir",
                "Folder",
                "The folder on that computer for new pictures, videos and sounds.",
            ),
        ],
    )
}
