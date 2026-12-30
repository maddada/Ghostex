//! Settings › Voice Agent with a remote machine picked (GitHub #1740): every voice agent setting
//! of that computer (provider and key, voice, speed, language, call mode, turn words, read-out and
//! memory), read from its `/api/readVoiceAgent` and saved there through `/api/setVoiceAgentKey`,
//! `/api/setVoiceAgentSettings` and `/api/forgetVoiceAgentMemory`.
use super::super::super::fields::{card_inset, settings_segmented};
use super::super::super::palette::SettingsPalette;
use super::super::super::search::TabSearch;
use super::*;

/// The read-out settings: the catalog key, and the field `readOut` uses for it
/// (server/src/voice_agent/read_out.rs).
const READ_OUT_FIELDS: [(&str, &str); 6] = [
    ("voiceAgentReadQuestions", "questions"),
    ("voiceAgentReadDiffs", "diffs"),
    ("voiceAgentReadCommands", "commands"),
    ("voiceAgentReadCode", "code"),
    ("voiceAgentReadPaths", "paths"),
    ("voiceAgentReadLongAnswers", "longAnswers"),
];

/// CDXC:VoiceMode 2026-12-17 DECISION: GitHub #1740 and the user's answer on its Live page ("let me edit all of the settings for voice agent for any of my pcs from any of the connected pcs"): Settings > Voice Agent has Dictation's Machine picker, and with a remote computer picked every voice agent setting shown is that computer's, read and saved through its gxserver; its key or ChatGPT sign-in is sealed there. That is how a computer that runs gxserver only gets its voice key and provider.
impl VoiceAgentTab {
    pub(super) fn remote_voice_agent_blocks(
        &mut self,
        p: &SettingsPalette,
        name: &str,
        own_provider: &str,
        search: &TabSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<PageBlock> {
        // Until that computer answered, its rows are skeletons, laid out for this one's provider.
        let coming = self.unread();
        let (provider_id, status) = if coming {
            let levels: serde_json::Map<String, serde_json::Value> = READ_OUT_FIELDS
                .iter()
                .map(|(_, field)| (field.to_string(), json!("")))
                .collect();
            let likely = json!({
                "voices": { "xai": "", "openai": "" },
                "speed": 1.0,
                "waitForReply": false,
                "readOut": levels,
            });
            (own_provider.to_string(), likely)
        } else {
            (
                self.remote_provider.clone().unwrap_or_default(),
                self.remote_status.clone().unwrap_or_default(),
            )
        };
        let key_provider = if provider_id == "openai" {
            Provider::OpenAi
        } else {
            Provider::Xai
        };
        let mut rows = Vec::new();
        if search.row_visible("provider", PROVIDER)
            && let Some(row) = self.remote_provider_row(p, name, &provider_id, window, cx)
        {
            rows.push(row);
        }
        if search.row_visible("provider", key_provider.row_key())
            || search.row_visible("provider", PROVIDER)
        {
            let description = match key_provider {
                Provider::Xai => ghostex_i18n::tr_args(
                    "Get one at console.x.ai under API Keys. It is kept on {name}, and its Dictation uses it too when that engine is xAI.",
                    &[("name", &name)],
                ),
                Provider::OpenAi if self.chatgpt_signin_available => ghostex_i18n::tr_args(
                    "Get one at platform.openai.com under API keys, or use the ChatGPT sign-in Codex has on {name}. It is kept on {name}, and its Dictation uses it too when that engine is OpenAI.",
                    &[("name", &name)],
                ),
                Provider::OpenAi => ghostex_i18n::tr_args(
                    "Get one at platform.openai.com under API keys. It is kept on {name}, and its Dictation uses it too when that engine is OpenAI.",
                    &[("name", &name)],
                ),
            };
            let hint = KeyHint {
                text: &description,
                longer: None,
                likely: coming,
            };
            if let Some(row) =
                self.key_row(p, key_provider, key_provider.row_key(), hint, window, cx)
            {
                rows.push(row);
            }
        }
        // The chosen provider's voice, as its gxserver lists them.
        let voice_key = match key_provider {
            Provider::Xai => XAI_VOICE,
            Provider::OpenAi => OPENAI_VOICE,
        };
        if search.row_visible("provider", voice_key)
            && let Some(voice) = status["voices"][provider_id.as_str()].as_str()
        {
            let offered: Vec<&str> = status["voiceOptions"][provider_id.as_str()]
                .as_array()
                .map(|voices| {
                    voices
                        .iter()
                        .filter_map(serde_json::Value::as_str)
                        .collect()
                })
                .unwrap_or_default();
            let provider = provider_id.clone();
            if let Some(row) = self.remote_select_row(
                p,
                voice_key,
                true,
                voice,
                Some(&offered),
                move |next| json!({ "provider": provider, "voice": next }),
                window,
                cx,
            ) {
                rows.push(row);
            }
        }
        if search.row_visible("provider", SPEED)
            && let Some(speed) = status["speed"].as_f64()
        {
            // Stored the way Settings stores it: "1", "1.2", … "2".
            let text = format!("{speed:.1}");
            let text = text.strip_suffix(".0").unwrap_or(&text).to_string();
            if let Some(row) = self.remote_select_row(
                p,
                SPEED,
                false,
                &text,
                None,
                |next| json!({ "speed": next.parse::<f64>().unwrap_or(1.0) }),
                window,
                cx,
            ) {
                rows.push(row);
            }
        }
        if search.row_visible("provider", LANGUAGE)
            && let Some(row) = self.call_language_row(p, window, cx)
        {
            let card = self.language_note.clone().map(|error| {
                row_card(
                    "voice-agent-language-error",
                    RowCardTone::Error,
                    "Couldn't save the language",
                )
                .body("Pick the language again to try once more.")
                .detail(Some(error))
                .render(p)
            });
            rows.push(with_row_card(row, card));
        }
        let call_mode = status["callMode"].as_str().unwrap_or("regular").to_string();
        if search.row_visible("provider", CALL_MODE)
            && let Some(row) = self.remote_select_row(
                p,
                CALL_MODE,
                false,
                &call_mode,
                None,
                |next| json!({ "callMode": next }),
                window,
                cx,
            )
        {
            rows.push(row);
        }
        let wait = status["waitForReply"].as_bool();
        if call_mode != "pushToTalk"
            && let Some(wait) = wait
            && search.row_visible("provider", WAIT_FOR_REPLY)
            && let Some((title, subtitle, _)) = Self::catalog_row(WAIT_FOR_REPLY)
        {
            let options = [
                ("When I pause", "false"),
                ("When I say a turn word", "true"),
            ]
            .map(|(label, value)| SettingOption {
                label: label.to_string(),
                value: value.to_string(),
            });
            let control = settings_segmented(
                p,
                "voice-agent-remote-wait",
                &options,
                Some(if wait { "true" } else { "false" }),
                |page: &mut Self, value, _window, cx| {
                    page.save_remote(json!({ "waitForReply": value == "true" }), cx)
                },
                cx,
            );
            rows.push(setting_row(
                p,
                WAIT_FOR_REPLY,
                RowSpec::new(title)
                    .description(subtitle)
                    .dependent()
                    .coming(coming),
                None,
                control,
                cx,
            ));
            if wait
                && search.row_visible("provider", TURN_WORDS)
                && let Some(row) = self.turn_words_row(p, window, cx)
            {
                rows.push(row);
            }
        }
        if let Some(error) = self.remote_note.clone() {
            rows.push(card_inset(
                row_card(
                    "voice-agent-remote-error",
                    RowCardTone::Error,
                    "Couldn't change the setting",
                )
                .body(ghostex_i18n::tr_args(
                    "{name} didn't save it. Change it again to try once more.",
                    &[("name", &name)],
                ))
                .detail(Some(error))
                .render(p),
            ));
        }
        let mut blocks = Vec::new();
        if let Some(section) = settings_section(
            p,
            "Provider and voice",
            Some(
                ghostex_i18n::tr_args(
                    "Calls to the voice agent on {name} use these settings.",
                    &[("name", &name)],
                )
                .into(),
            ),
            None,
            rows,
        ) {
            blocks.push(PageBlock::section("provider", section));
        }
        // What the agent reads out, when that computer's gxserver has the settings.
        let read_out = settings_catalog()
            .extra_tab(SettingsTabId::VoiceAgent.id())
            .and_then(|tab| tab.sections.iter().find(|section| section.id == READ_OUT));
        if let (Some(section), Some(levels)) = (read_out, status["readOut"].as_object()) {
            let mut read_out_rows = Vec::new();
            for row in &section.settings {
                let key: &'static str = row.key.as_str();
                let Some((_, field)) = READ_OUT_FIELDS.iter().find(|(known, _)| *known == key)
                else {
                    continue;
                };
                let field: &'static str = field;
                if search.row_visible(READ_OUT, key)
                    && let Some(level) = levels.get(field).and_then(serde_json::Value::as_str)
                    && let Some(row) = self.remote_select_row(
                        p,
                        key,
                        false,
                        level,
                        None,
                        move |next| json!({ "readOut": { field: next } }),
                        window,
                        cx,
                    )
                {
                    read_out_rows.push(row);
                }
            }
            if let Some(section) =
                settings_section(p, section.title.clone(), None, None, read_out_rows)
            {
                blocks.push(PageBlock::section(READ_OUT, section));
            }
        }
        if search.row_visible("memory", MEMORY)
            && let Some(row) = self.memory_row(p, cx)
            && let Some(section) = settings_section(p, "Memory", None, None, vec![row])
        {
            blocks.push(PageBlock::section("memory", section));
        }
        blocks
    }

    /// Catalog row `key` as a picker of its options (only those in `offered`, when given), showing
    /// `value` and saving `params(next)` on the remote machine.
    #[allow(clippy::too_many_arguments)]
    fn remote_select_row(
        &mut self,
        p: &SettingsPalette,
        key: &'static str,
        dependent: bool,
        value: &str,
        offered: Option<&[&str]>,
        params: impl Fn(String) -> serde_json::Value + Clone + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (title, subtitle, options) = Self::catalog_row(key)?;
        let options: Vec<SettingOption> = options
            .into_iter()
            .filter(|option| offered.is_none_or(|offered| offered.contains(&option.value.as_str())))
            .collect();
        let coming = self.unread();
        let spec = if coming && matches!(key, XAI_VOICE | OPENAI_VOICE) {
            // Its name says which provider it is.
            RowSpec::coming_row(2)
        } else {
            RowSpec::new(title).description(subtitle).coming(coming)
        };
        Some(select_field(
            self,
            p,
            key,
            if dependent { spec.dependent() } else { spec },
            None,
            &options,
            value,
            None,
            move |page: &mut Self, next, _window, cx| page.save_remote(params(next), cx),
            window,
            cx,
        ))
    }

    /// The remote machine's provider picker, saved there (`selectedProvider`); a gxserver without
    /// it shows the provider and says to update.
    fn remote_provider_row(
        &mut self,
        p: &SettingsPalette,
        name: &str,
        provider_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (title, subtitle, options) = Self::catalog_row(PROVIDER)?;
        let coming = self.unread();
        if !self.provider_choice && !coming {
            let label = options
                .iter()
                .find(|option| option.value == provider_id)
                .map(|option| option.label.clone())
                .unwrap_or_else(|| provider_id.to_string());
            let control = div()
                .text_size(px(12.5))
                .text_color(hsla(p.muted))
                .child(label)
                .into_any_element();
            return Some(setting_row(
                p,
                PROVIDER,
                RowSpec::new(title).description(ghostex_i18n::tr_args("Update Ghostex on {name} (Settings > Devices) to change its provider from here.", &[("name", &name)])),
                None,
                control,
                cx,
            ));
        }
        Some(select_field(
            self,
            p,
            PROVIDER,
            RowSpec::new(title).description(subtitle).coming(coming),
            None,
            &options,
            provider_id,
            None,
            move |page: &mut Self, next, _window, cx| {
                if page.remote_provider.as_deref() != Some(next.as_str()) {
                    page.save_remote(json!({ "selectedProvider": next }), cx);
                }
            },
            window,
            cx,
        ))
    }

    /// Saves `params` through the remote machine's `/api/setVoiceAgentSettings`, then reads its
    /// settings again, so the page shows what that computer saved.
    fn save_remote(&mut self, params: serde_json::Value, cx: &mut Context<Self>) {
        if self.remote_busy {
            return;
        }
        let machine = self.keys_machine.clone();
        let target = machine.clone();
        self.remote_busy = true;
        self.remote_note = None;
        let page = cx.entity().downgrade();
        store_machine_gxserver_rpc(
            &self.store,
            target.as_deref(),
            "/api/setVoiceAgentSettings",
            params,
            READ_TIMEOUT,
            move |result, cx| {
                let _ = page.update(cx, |page, cx| {
                    if page.keys_machine != machine {
                        return;
                    }
                    page.remote_busy = false;
                    if let Err(error) = result {
                        page.remote_note = Some(error);
                    }
                    page.read_status(cx);
                    cx.notify();
                });
            },
            cx,
        );
        cx.notify();
    }
}
