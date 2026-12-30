//! The More rows at the end of Settings › Accounts: what people rarely change, each behind a row
//! that says how it stands (CDXC:Settings 2026-12-28 in overview.rs).
use super::super::super::fields::{OpenRow, settings_open_row, settings_section};
use super::super::super::palette::SettingsPalette;
use super::AccountsTab;
use super::data::{AccountsState, HelperTool, PROVIDERS, helper_label, running_words};
use super::overview::AccountsView;
use gpui::{AnyElement, Context, IntoElement as _, SharedString};

impl AccountsTab {
    pub(super) fn render_more_section(
        &mut self,
        p: &SettingsPalette,
        data: Option<&AccountsState>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut rows = Vec::new();
        for view in self.offered_views(cx) {
            // What an answer still brings, in its likely size.
            let (detail, value, coming) = match view {
                // Rules are a row of Which account gets used.
                AccountsView::Overview | AccountsView::Rules => continue,
                AccountsView::Privacy => (
                    "Your sign-ins, and chats from outside Ghostex",
                    self.sign_ins_choice_words(cx).to_string(),
                    false,
                ),
                AccountsView::Tools => (
                    "The helpers that keep your logins apart",
                    match self.helpers_were_read() {
                        true => self.tools_words(),
                        false => "Up to date".to_string(),
                    },
                    !self.helpers_were_read(),
                ),
                AccountsView::Hubs => (
                    "For many accounts on several computers",
                    match data.and_then(AccountsState::hubs) {
                        None => "Off".to_string(),
                        Some(hubs) if hubs.is_empty() => "None".to_string(),
                        Some(hubs) => hubs.len().to_string(),
                    },
                    data.is_none(),
                ),
            };
            rows.push(settings_open_row(
                p,
                SharedString::from(format!("accounts-more-{view:?}")),
                OpenRow {
                    title: view.title().into(),
                    detail: Some(detail.into()),
                    value: Some(value),
                    coming,
                    ..OpenRow::default()
                },
                move |page: &mut Self, _window, cx| page.show_view(view, cx),
                cx,
            ));
        }
        if !self.sign_ins_denied(cx) {
            rows.push(settings_open_row(
                p,
                "accounts-more-guide",
                OpenRow {
                    title: "How accounts work".into(),
                    detail: Some("Several logins side by side, step by step".into()),
                    ..OpenRow::default()
                },
                |page: &mut Self, window, cx| page.open_guide("claude".into(), window, cx),
                cx,
            ));
        }
        settings_section(p, "More", None, None, rows).map(|section| section.into_any_element())
    }

    /// How Claude Swap and Codex Swap stand together: the one that needs something speaks.
    fn tools_words(&self) -> String {
        let tools: Vec<&HelperTool> = PROVIDERS
            .iter()
            .filter_map(|provider| {
                self.helpers
                    .tools
                    .iter()
                    .find(|tool| tool.provider() == *provider)
            })
            .collect();
        if let Some((tool, action)) = tools
            .iter()
            .find_map(|tool| tool.running_action().map(|action| (tool, action)))
        {
            let name = helper_label(&tool.provider());
            return running_words(&action, name);
        }
        let updates = tools
            .iter()
            .filter(|tool| tool.update_available() == Some(true))
            .count();
        match updates {
            1 => ghostex_i18n::tr("1 update").to_string(),
            n if n > 1 => ghostex_i18n::tr_args("{count} updates", &[("count", &n.to_string())]),
            _ if tools.iter().all(|tool| !tool.installed()) => "Not installed".to_string(),
            _ if tools
                .iter()
                .any(|tool| tool.update_available() == Some(false)) =>
            {
                "Up to date".to_string()
            }
            _ => String::new(),
        }
    }
}
