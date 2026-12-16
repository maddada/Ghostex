//! Settings › Voice Agent with a remote machine picked (GitHub #1740): that computer's provider
//! and the key it needs, read and saved through its gxserver.
use super::*;

/// CDXC:VoiceMode 2026-12-17 DECISION: GitHub #1740 (Machine picker on Settings > Voice Agent, same shape as Dictation's): a computer that runs gxserver only is given its voice agent key or ChatGPT sign-in, and its provider, from here with it picked; the key is sealed on that computer. Its other voice settings stay with the phone's Settings › Voice.
impl VoiceAgentTab {
    pub(super) fn remote_voice_agent_blocks(
        &mut self,
        p: &super::super::super::palette::SettingsPalette,
        name: &str,
        search: &super::super::super::search::TabSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<PageBlock> {
        let mut rows = Vec::new();
        match self.remote_provider.clone() {
            None => {
                let (text, failed) = match &self.read_error {
                    Some(error) => (
                        format!("Couldn't read the voice agent on {name}: {error}"),
                        true,
                    ),
                    None => (format!("Reading the voice agent on {name}…"), false),
                };
                rows.push(
                    div()
                        .px(px(16.0))
                        .py(px(12.0))
                        .text_size(px(12.5))
                        .text_color(hsla(if failed { p.destructive } else { p.muted }))
                        .child(text)
                        .into_any_element(),
                );
            }
            Some(provider_id) => {
                let key_provider = if provider_id == "openai" {
                    Provider::OpenAi
                } else {
                    Provider::Xai
                };
                if search.row_visible("provider", PROVIDER)
                    && let Some(row) = self.remote_provider_row(p, name, &provider_id, window, cx)
                {
                    rows.push(row);
                }
                if search.row_visible("provider", key_provider.row_key())
                    || search.row_visible("provider", PROVIDER)
                {
                    let description = match key_provider {
                        Provider::Xai => format!(
                            "Get one at console.x.ai under API Keys. It is kept on {name}, and its Dictation uses it too when that engine is xAI."
                        ),
                        Provider::OpenAi if self.chatgpt_signin_available => format!(
                            "Get one at platform.openai.com under API keys, or use the ChatGPT sign-in Codex has on {name}. It is kept on {name}, and its Dictation uses it too when that engine is OpenAI."
                        ),
                        Provider::OpenAi => format!(
                            "Get one at platform.openai.com under API keys. It is kept on {name}, and its Dictation uses it too when that engine is OpenAI."
                        ),
                    };
                    if let Some(row) = self.key_row(
                        p,
                        key_provider,
                        key_provider.row_key(),
                        &description,
                        window,
                        cx,
                    ) {
                        rows.push(row);
                    }
                }
            }
        }
        settings_section(
            p,
            "Provider and key",
            Some(format!("Calls to the voice agent on {name} use this provider and key.").into()),
            None,
            rows,
        )
        .map(|section| vec![PageBlock::section("provider", section)])
        .unwrap_or_default()
    }

    /// The remote machine's provider picker, saved there (`selectedProvider`); a gxserver without
    /// it shows the provider and says to update.
    fn remote_provider_row(
        &mut self,
        p: &super::super::super::palette::SettingsPalette,
        name: &str,
        provider_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (title, subtitle, options) = Self::catalog_row(PROVIDER)?;
        if !self.provider_choice {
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
                RowSpec::new(title).description(format!(
                    "Update Ghostex on {name} (Settings > Remote) to change its provider from here."
                )),
                None,
                control,
                cx,
            ));
        }
        let row = select_field(
            self,
            p,
            PROVIDER,
            RowSpec::new(title).description(subtitle),
            None,
            &options,
            provider_id,
            None,
            move |page: &mut Self, next, _window, cx| page.save_remote_provider(next, cx),
            window,
            cx,
        );
        let card = self.provider_note.clone().map(|error| {
            row_card(
                "voice-agent-remote-provider-error",
                RowCardTone::Error,
                "Couldn't change the provider",
            )
            .body("Pick the provider again to try once more.")
            .detail(Some(error))
            .render(p)
        });
        Some(with_row_card(row, card))
    }

    fn save_remote_provider(&mut self, next: String, cx: &mut Context<Self>) {
        if self.provider_busy || self.remote_provider.as_deref() == Some(next.as_str()) {
            return;
        }
        let machine = self.keys_machine.clone();
        let target = machine.clone();
        self.provider_busy = true;
        self.provider_note = None;
        // Shown at once; the read after the save brings the computer's own value.
        self.remote_provider = Some(next.clone());
        let page = cx.entity().downgrade();
        store_machine_gxserver_rpc(
            &self.store,
            target.as_deref(),
            "/api/setVoiceAgentSettings",
            json!({ "selectedProvider": next }),
            READ_TIMEOUT,
            move |result, cx| {
                let _ = page.update(cx, |page, cx| {
                    if page.keys_machine != machine {
                        return;
                    }
                    page.provider_busy = false;
                    if let Err(error) = result {
                        page.provider_note = Some(error);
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
