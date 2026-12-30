//! Settings › Dictation's row for the key a cloud engine needs: the OpenAI or xAI key right under
//! the engine picker, saved on the computer the machine picker shows (GitHub #1740).
//! SEE-ALSO: the Voice Agent page's key row in voice_agent.rs.

use super::super::voice_agent::{KeyHint, Provider};
use super::*;

impl VoiceAgentTab {
    /// The key the picked cloud engine needs, right under the picker (Q1711), on the shown
    /// computer: a remote one's key is pasted here and sealed there.
    pub(super) fn engine_key_row(
        &mut self,
        p: &SettingsPalette,
        visible: &dyn Fn(&str) -> bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let likely = self.dictate.unread();
        let answer = self.dictate.answer.as_ref();
        let (provider, row_key) = match answer.and_then(|a| a["settings"]["engine"].as_str()) {
            Some("openai") => (Provider::OpenAi, OPENAI_KEY),
            Some("xai") => (Provider::Xai, XAI_KEY),
            // Which one is still to come: both rows are as high.
            None if likely => (Provider::Xai, XAI_KEY),
            _ => return None,
        };
        if !visible(row_key) && !visible(ENGINE) {
            return None;
        }
        let description = match provider {
            Provider::OpenAi => {
                "Get one at platform.openai.com under API keys. The Voice Agent uses this key too, on GPT Realtime."
            }
            Provider::Xai => {
                "Get one at console.x.ai under API Keys. The Voice Agent uses this key too, on Grok Voice."
            }
        };
        let hint = KeyHint {
            text: description,
            longer: None,
            likely,
        };
        self.key_row(p, provider, row_key, hint, window, cx)
    }
}
