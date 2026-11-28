use crate::json::opt;
use crate::rows::{row, section, Page, Section};

/// Settings › Voice Agent: the voice agent's provider with the key it needs right under it, its
/// voice, speed and call mode, what it reads out, and its memory. Dictation is its own page (dictation.rs).
///
/// CDXC:VoiceMode 2026-11-08 SEE-ALSO: the split from Q1269's single Voice page, Q1710 and Q1711 are in dictation.rs (CDXC:VoiceMode 2026-11-08). The page keeps the `voiceAgent` id, so deep links, `ghostex settings open --tab voiceAgent` and the help catalog keep working.
///
/// CDXC:VoiceMode 2026-10-25 DECISION:
/// User: "voice agent should be an extension so ppl can disable it's button and not see it top of the app if they want". Supersedes the 2026-10-20 "built into the app, not an extension": the voice agent is a built-in extension (official_extensions.rs), on by default. Since the 2026-11-08 split the keys Dictation needs and the Dictation history are on the Dictation page, so this page leaves the rail while the extension is off; its call rows (provider, voices, speed, call mode, memory) are the extension's `settingKeys`.
/// CDXC:VoiceMode 2026-10-20 DECISION:
/// User: "on the voice mode screen, the user should be able to click on Eve to change the voice, and click buttons to change the voice agent's speed, with options 1, 1.2, 1.4, 1.6, 1.8, and 2." `voiceAgentSpeed` (default 1) is that speed; the voice panel's speed menu, the phone's speed buttons and this row save the same setting.
/// CDXC:VoiceMode 2026-10-24 DECISION:
/// User, asked "Should Push-to-talk become the default call mode?", picked "No, keep Regular as the default" ("The voice agent is built for talking while you drive or walk, and that wants hands-free. Push-to-talk stays one tap away in the gear menu"). `voiceAgentCallMode` stays `regular` by default.
/// CDXC:VoiceMode 2026-11-12 SEE-ALSO: `voiceAgentWaitForReply` (default on), the user's decision and Q2747-Q2752 are in server/src/voice_agent/keys.rs and conversation/turn_word.rs.
/// CDXC:VoiceMode 2026-11-25 SEE-ALSO: `voiceAgentLanguage` (default `en`, English; `device` follows the calling device's language) and `voiceAgentTurnWords` (each language's own turn words; English "reply", "over" and "go ahead", German "fertig" and "antworte"): the user's decision is in server/src/voice_agent/call_language.rs. gxserver lists the languages and saves both (`/api/setVoiceAgentSettings`), so these rows carry no options; Settings draws their controls itself.
/// CDXC:VoiceMode 2026-10-20 SEE-ALSO:
/// gxserver reads `voiceAgentProvider` and the two voice keys (server/src/voice_agent/keys.rs, which seals the API keys in its vault), and answers `/api/readVoiceAgent` and `/api/setVoiceAgentKey`; the key rows are UI rows with no stored value. Client contract: docs/2026-10-20/voice-mode/voice-agent-client-contract.md.
pub(crate) fn page() -> Page {
    Page {
        id: "voiceAgent",
        title: "Voice Agent",
        sections: vec![provider(), read_out(), memory()],
    }
}

pub(crate) fn provider() -> Section {
    section(
        "provider",
        "Provider and voice",
        vec![
            row("voiceAgentProvider", "Voice provider", "Which realtime voice model you talk to: xAI Grok Voice or OpenAI GPT Realtime. Both are billed by the provider while a conversation is open. It doesn't follow Dictation's engine: dictation can stay on Hex while calls use xAI or OpenAI.").options(&[opt("xAI Grok Voice", "xai"), opt("OpenAI GPT Realtime", "openai")]),
            row("voiceAgentXaiKey", "xAI API key", "Shown under the provider when it is xAI Grok Voice. Dictation uses the same key when its engine is xAI. Kept encrypted on this computer; your phone uses it through this computer and never stores it. With a 1Password account added in Settings > Secrets, paste an op://vault/item/field reference instead and the key is read from 1Password each time."),
            row("voiceAgentOpenaiKey", "OpenAI API key", "Shown under the provider when it is OpenAI GPT Realtime. Dictation uses the same key when its engine is OpenAI. Kept encrypted on this computer and never shown again after you save it. With a 1Password account added in Settings > Secrets, paste an op://vault/item/field reference instead. When Codex is signed in with ChatGPT on this computer, Use my ChatGPT sign-in uses that sign-in instead of a key."),
            row("voiceAgentXaiVoice", "Grok voice", "The voice Grok Voice speaks with.").options(&[
                opt("Eve", "eve"), opt("Ara", "ara"), opt("Rex", "rex"), opt("Sal", "sal"), opt("Leo", "leo"),
                opt("Altair", "altair"), opt("Atlas", "atlas"), opt("Aurora", "aurora"), opt("Carina", "carina"),
                opt("Castor", "castor"), opt("Celeste", "celeste"), opt("Cosmo", "cosmo"), opt("Helios", "helios"),
                opt("Helix", "helix"), opt("Iris", "iris"), opt("Kepler", "kepler"), opt("Liora", "liora"),
                opt("Lumen", "lumen"), opt("Luna", "luna"), opt("Lux", "lux"), opt("Naksh", "naksh"),
                opt("Orion", "orion"), opt("Perseus", "perseus"), opt("Rigel", "rigel"), opt("Sirius", "sirius"),
                opt("Ursa", "ursa"), opt("Zagan", "zagan"), opt("Zenith", "zenith"),
            ]),
            row("voiceAgentOpenaiVoice", "OpenAI voice", "The voice GPT Realtime speaks with. Marin and Cedar sound the most natural.").options(&[
                opt("Marin", "marin"), opt("Cedar", "cedar"), opt("Alloy", "alloy"), opt("Ash", "ash"),
                opt("Ballad", "ballad"), opt("Coral", "coral"), opt("Echo", "echo"), opt("Sage", "sage"),
                opt("Shimmer", "shimmer"), opt("Verse", "verse"),
            ]),
            row("voiceAgentSpeed", "Speaking speed", "How fast the voice agent talks, from normal speed to twice as fast. The voice keeps its pitch, and the speed menu next to the voice in the voice panel changes it too, even mid-sentence.").options(&[
                opt("1×", "1"), opt("1.2×", "1.2"), opt("1.4×", "1.4"), opt("1.6×", "1.6"), opt("1.8×", "1.8"), opt("2×", "2"),
            ]),
            row("voiceAgentLanguage", "Language", "The language the voice agent speaks and listens for, English by default. Same as the calling device follows the language of the phone or computer that starts the call, and English when that language isn't one the agent speaks. A change applies to your next call."),
            row("voiceAgentCallMode", "Call mode", "Regular calls listen hands-free; on Grok they're billed for the whole time the call is connected, quiet and muted time included (about $0.08 a minute). Push-to-talk calls listen only while you hold the talk button next to Mute (or Space, or the Hold to Talk hotkey); on Grok you pay only for the audio you send and the agent's replies. In a muted Regular call, holding it unmutes you for as long as you hold. GPT Realtime bills only audio in both modes. A change applies to your next call; the gear in the voice panel changes it too.").options(&[
                opt("Regular", "regular"), opt("Push-to-talk", "pushToTalk"),
            ]),
            row("voiceAgentWaitForReply", "The agent answers", "When I pause: the voice agent answers when you stop speaking. When I say a turn word: it keeps listening until you end with one of the call language's turn words (English \"reply\", \"over\" or \"go ahead\", German \"fertig\" or \"antworte\", and the English ones for any other language until you set some), then answers, and each Regular call starts with it asking you to say one of them when you finish speaking. Shown while the call mode is Regular: a push-to-talk turn ends when you let go of the talk button. A change applies to your next call."),
            row("voiceAgentTurnWords", "Turn words", "The words that end your turn, separated by commas, for one language at a time: English \"reply\", \"over\" and \"go ahead\", German \"fertig\" and \"antworte\", and the English ones for any other language until you set some. Up to 8, each up to 40 characters. Reset to defaults puts that language's own words back."),
        ],
    )
}

/// CDXC:VoiceMode 2026-11-28 SEE-ALSO: what each level does, the defaults (today's read-out) and why "omit" withholds only an approval's diff or command from the provider are in server/src/voice_agent/read_out.rs, which reads these six keys and checks them for `/api/setVoiceAgentSettings`.
pub(crate) fn read_out() -> Section {
    section(
        "readOut",
        "Read-out",
        vec![
            row("voiceAgentReadQuestions", "Questions and options", "Whole: the agent says a question and every option in plain words, summarizing code, paths, commands and links inside them. Summarize: the gist in a few words. Omit: it only says that a question waits; you answer by the option's number or in the app. The provider still gets the question's text. A question card's fields give it up to 600 characters of the question, 200 of each option and 300 of an option's description; a Ghostex form's or Live page's fields up to 400 of a question, 300 of its detail, 200 of each option and of its detail, and 200 of the form's title. What a session waits on, as the agent lists it, can carry a question's words in full.").options(&[
                opt("Whole", "whole"), opt("Summarize", "summarize"), opt("Omit", "omit"),
            ]),
            row("voiceAgentReadDiffs", "Diffs", "Summarize: the agent says in a few words what an approval would change. Omit: Ghostex doesn't send an approval's change to the voice provider, and the agent says it is hidden. Where the approval can be answered by voice, you can still approve or deny it without hearing it; some approvals can only be answered in the terminal. Chat text still reaches the provider and can contain the change: a session's own messages, which the agent reads when you ask and, in a call about one session, at its start.").options(&[
                opt("Summarize", "summarize"), opt("Omit", "omit"),
            ]),
            row("voiceAgentReadCommands", "Commands", "Summarize: the agent says in a few words what an approval's command does. Omit: Ghostex doesn't send an approval's command to the voice provider, and the agent says it is hidden. Where the approval can be answered by voice, you can still approve or deny it without hearing it; some approvals can only be answered in the terminal. Chat text still reaches the provider and can contain the command: a session's own messages, which the agent reads when you ask and, in a call about one session, at its start.").options(&[
                opt("Summarize", "summarize"), opt("Omit", "omit"),
            ]),
            row("voiceAgentReadCode", "Code", "Summarize: the agent describes code in a few words and never reads it out. Omit: it only says there is code. The provider still gets the text the code is in.").options(&[
                opt("Summarize", "summarize"), opt("Omit", "omit"),
            ]),
            row("voiceAgentReadPaths", "File paths", "Summarize: the agent names files and folders in a few words and never reads a path out. Omit: it leaves them out. The provider still gets the text the paths are in.").options(&[
                opt("Summarize", "summarize"), opt("Omit", "omit"),
            ]),
            row("voiceAgentReadLongAnswers", "Long answers", "Summarize: the agent retells a long message in its own words. Omit: it only says the message is long, and you read it in the app. The provider still gets the message.").options(&[
                opt("Summarize", "summarize"), opt("Omit", "omit"),
            ]),
        ],
    )
}

/// CDXC:VoiceMode 2026-10-20 SEE-ALSO:
/// The remembered last conversation is kept by gxserver (server/src/voice_agent/memory.rs); this UI row shows it and forgets it through `/api/forgetVoiceAgentMemory`, like the voice panel's Forget.
pub(crate) fn memory() -> Section {
    section(
        "memory",
        "Memory",
        vec![
            row("voiceAgentMemory", "Last conversation", "A short summary of your last voice conversation, kept on this computer until the next conversation replaces it. Say \"pick up where we left off\" in a call to carry on from it. Forget deletes it."),
        ],
    )
}
