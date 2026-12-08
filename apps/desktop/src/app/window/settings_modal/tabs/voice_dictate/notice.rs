//! Settings › Dictation's rows about the key a cloud engine needs: the OpenAI or xAI key right
//! under the engine picker, and the Engine row's warning card that says where a remote computer's
//! missing key is added.
//! SEE-ALSO: the Voice Agent page's key row in voice_agent.rs.

use super::super::super::fields::row_card_dismiss;
use super::super::voice_agent::Provider;
use super::*;

impl VoiceAgentTab {
    /// A remote computer's OpenAI or xAI engine without a key it can read: the card's title and
    /// its fold key (that machine and the problem, so a new problem on it shows again). The keys
    /// are that computer's own, so this computer can't take one; the Engine row's warning card
    /// says where to add it (it used to be a tooltip on the engine row, so nothing showed).
    pub(super) fn remote_key_problem(&self) -> Option<(String, String)> {
        let machine = self.dictate.machine.as_ref()?;
        let answer = self.dictate.answer.as_ref()?;
        let name = match answer["settings"]["engine"].as_str()? {
            "openai" => "OpenAI",
            "xai" => "xAI",
            _ => return None,
        };
        let code = answer["engine"]["problem"]["code"].as_str()?;
        if !matches!(code, "noKey" | "keyUnreadable") {
            return None;
        }
        let title = if code == "noKey" {
            format!("{name} needs an API key")
        } else {
            format!("{name}'s saved key can't be read")
        };
        Some((title, format!("dictate-remote-key-{machine}-{code}")))
    }

    /// The warning card inside the Engine row for [`Self::remote_key_problem`], with Dismiss.
    pub(super) fn remote_key_card(&self, title: String, key: &str, cx: &Context<Self>) -> RowCard {
        row_card("dictateRemoteKey", RowCardTone::Warning, title)
            .body(
                "API keys stay on the computer that uses them. Add it in Settings › Dictation on that computer.",
            )
            .action(row_card_dismiss(&self.store, key.to_string(), cx))
    }

    /// The key the picked cloud engine needs, right under the picker (Q1711). Keys are this
    /// computer's, so a remote computer's engine says where to add it instead (`engine_row`).
    pub(super) fn engine_key_row(
        &mut self,
        p: &SettingsPalette,
        visible: &dyn Fn(&str) -> bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.dictate.machine.is_some() {
            return None;
        }
        let engine = self.dictate.answer.as_ref()?["settings"]["engine"].clone();
        let (provider, row_key) = match engine.as_str()? {
            "openai" => (Provider::OpenAi, OPENAI_KEY),
            "xai" => (Provider::Xai, XAI_KEY),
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
        self.key_row(p, provider, row_key, description, window, cx)
    }
}
