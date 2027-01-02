//! Suggested prompts for Claude Code: Claude's guess at the user's next message after each reply,
//! shown by the Native chat (faint text in the empty chat box on desktop, a pill above the chat box
//! on the phone). Settings > Agents > Claude Code > Chat has the switch, on by default.
//!
//! CDXC:SessionChat 2026-12-03 DECISION:
//! User (Q5936): "yes turn them on in ghostex in settings for claude agent if i have them on then we force them in ghostex basically we don't listen to the user's claude code settings basically". Ghostex's switch decides for the Claude it starts in Native chats, never the account's own `promptSuggestionEnabled`: on, Native Claude starts with `--prompt-suggestions true` and `CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION=1`; off, with the variable at `false` (which Claude Code 2.1.335 reads before its settings) and no flag, and gxserver drops any guess a Claude started while it was on still sends, so the guess goes away at once. The phone's switch (Settings > Chat > Claude Code) and its pill's "Disable suggested prompts" save this same key through `updateSettingsPatch`. Terminal-based Claude is left alone (Q5821 note: "all care about is native chat"). The 2026-12-31 token usage review adds one exception: worker threads and subworkers skip suggested prompts even if the switch is on.
//! SEE-ALSO: server/src/acp/driver_claude/launch.rs (`PROMPT_SUGGESTION_ENV`), server/src/session_chat_options/detection.rs (`promptSuggestion`), apps/desktop/src/app/window/settings_modal/tabs/agents/claude_context.rs (the row), packages/gx-chat-core/src/composer/next_message.rs.

use serde_json::Value;

/// Whether Native Claude chats get Claude's suggested next message.
pub(crate) const PROMPT_SUGGESTIONS_SETTING: &str = "claudePromptSuggestions";

/// The switch as a settings file holds it (`None`: no file); on when it holds none.
pub(crate) fn enabled_in(settings: Option<&Value>) -> bool {
    settings
        .and_then(|settings| settings.get(PROMPT_SUGGESTIONS_SETTING))
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

/// This computer's switch.
pub(crate) fn enabled() -> bool {
    enabled_in(
        crate::session_lifecycle::read_sidebar_settings(&crate::paths::get_gxserver_paths(None))
            .as_ref(),
    )
}
