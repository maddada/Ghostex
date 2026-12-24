use crate::json::opt;
use crate::rows::{row, section, Page, Section};

/// Settings › Freefall: the Freefall built-in extension's own page, listed under Extensions while
/// it is on (macOS, and Linux on Hyprland and sway and Windows through Ghostex's fork
/// https://github.com/maddada/freefall). Freefall is a voice and screen agent by Walid Boulanouar
/// and contributors (MIT, https://github.com/walidboulanouar/freefall) that Ghostex installs and runs.
///
/// CDXC:Freefall 2026-12-15 DECISION: User: a settings page under Extensions "for configuring stuff like which model etc"; Q1656 (note): Freefall starts in Live by default and the panel switches to Ask at any time. The model rows are Freefall's own `provider:model` strings, not Ghostex's agent model picker, which lists Claude and Codex models: Freefall calls the model APIs itself.
/// gxserver reads `freefallModel`, `freefallCustomModel`, `freefallDecider`, `freefallLiveModel`, `freefallInputMode`, `freefallAllowDrive`, `freefallTargetApp` and `freefallStartIn` when Freefall starts (server/src/freefall/brain.rs). The key rows and the install row are UI rows with no stored value: keys are sealed by gxserver (server/src/freefall/keys.rs), and the OpenAI key is the Voice agent's.
pub(crate) fn page() -> Page {
    Page {
        id: "freefall",
        title: "Freefall",
        sections: vec![freefall(), keys()],
    }
}

pub(crate) fn freefall() -> Section {
    section(
        "freefall",
        "Freefall",
        vec![
            row("freefallInstall", "Freefall", "Freefall lets you say what you want done on your computer and does it: it watches the screen and clicks and types for you. Ghostex installs a version we checked in its own folder the first time you turn it on; it needs Python 3.11 or uv, git on Linux and Windows, and on a Mac Apple's Command Line Tools. On Linux it runs on Hyprland and sway. Made by Walid Boulanouar and contributors, MIT license."),
            row("freefallStartIn", "Starts in", "Live: Freefall listens and watches the screen the whole time it is on, like a call. Ask: it waits until you hold to talk or type a task in its panel. The panel's menu switches between them at any time.").options(&[
                opt("Live", "live"), opt("Ask", "ask"),
            ]),
            row("freefallLiveModel", "Live model", "The realtime model Freefall talks with in Live. Gemini Live needs a Gemini key, OpenAI Realtime the OpenAI key. Billed by the provider while Live is on.").options(&[
                opt("Gemini Live 1", "gemini-live:gemini-live-1"),
                opt("Gemini 4 Live", "gemini-live:gemini-4-live"),
                opt("OpenAI Realtime 2.1", "openai-realtime:gpt-realtime-2.1"),
                opt("OpenAI Realtime 2.1 mini", "openai-realtime:gpt-realtime-2.1-mini"),
                opt("OpenAI Realtime", "openai-realtime:gpt-realtime"),
            ]),
            row("freefallModel", "Model", "The model that plans and does what you ask in Ask. OpenRouter gives you many models with one key; a local model through Ollama needs no key. Custom takes any provider:model Freefall supports.").options(&[
                opt("OpenRouter: Claude Haiku 5.5", "openrouter:anthropic/claude-haiku-5.5"),
                opt("OpenRouter: Gemini 3.1 Flash Lite", "openrouter:google/gemini-3.1-flash-lite"),
                opt("OpenAI: GPT-6 Luna", "openai:gpt-6-luna"),
                opt("Anthropic: Claude Haiku 5.5", "anthropic:claude-haiku-5-5"),
                opt("Gemini: Gemini 3.1 Flash Lite", "gemini:gemini-3.1-flash-lite"),
                opt("Ollama: Qwen 2.5 VL (on this computer)", "ollama:qwen2.5vl:7b"),
                opt("Custom", "custom"),
            ]),
            row("freefallCustomModel", "Custom model", "Any model Freefall supports, written as provider:model, such as openrouter:anthropic/claude-haiku-5.5 or lmstudio:qwen2.5-vl."),
            row("freefallDecider", "Quick checks", "The model that answers Freefall's quick questions while it works: is this speech for me, is the step done, is this action risky. OpenAI Decisions needs the OpenAI key; Offline needs nothing.").options(&[
                opt("OpenAI Decisions", "openai:gpt-6-luna"),
                opt("Same as the model", "structured"),
                opt("Offline", "local"),
            ]),
            row("freefallInputMode", "Acts by", "Dry run: shows where it would act and changes nothing. Background: works inside the app through Accessibility while your pointer stays put. Drive: uses your real mouse and keyboard, and needs Allow Drive. Sends, deletes and purchases ask you first, and Stop in its panel stops it; on a Mac Esc twice does too. Linux has Dry run and Drive; on Windows Background needs Keep to one app. The panel's menu changes it too.").options(&[
                opt("Dry run", "dry-run"), opt("Background", "background"), opt("Drive", "drive"),
            ]),
            row("freefallAllowDrive", "Allow Drive", "Lets Freefall move your real mouse and type with your keyboard. Moving the mouse or typing takes over again."),
            row("freefallTargetApp", "Keep to one app", "The name of one app Freefall may see and use, such as Safari. Only that app is captured and read. Leave empty to use the whole screen. On Windows write the program's name, such as notepad. Not on Linux yet."),
        ],
    )
}

pub(crate) fn keys() -> Section {
    section(
        "freefallKeys",
        "API keys",
        vec![
            row("freefallOpenaiKey", "OpenAI API key", "The same key as the Voice agent's. Freefall uses it for OpenAI models, OpenAI Realtime, speech-to-text when you hold to talk, and OpenAI Decisions. Kept encrypted on this computer."),
            row("freefallAnthropicKey", "Anthropic API key", "For Anthropic models. Kept encrypted on this computer and never shown again. With a 1Password account added in Settings > Secrets, paste an op://vault/item/field reference instead."),
            row("freefallGeminiKey", "Gemini API key", "For Gemini models and Gemini Live. Kept encrypted on this computer and never shown again. A 1Password op:// reference works too."),
            row("freefallOpenrouterKey", "OpenRouter API key", "One key for many models through OpenRouter. Kept encrypted on this computer and never shown again. A 1Password op:// reference works too."),
        ],
    )
}
