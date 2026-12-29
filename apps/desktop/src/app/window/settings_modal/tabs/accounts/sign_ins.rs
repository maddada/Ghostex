//! An account's Sign-ins: where it is signed in, one row each. Its computers (computers.rs), its
//! website, and for Claude its one-year sign-in (long_token.rs), which opens its own page.
use super::super::super::fields::{
    SizedButtonSize, SizedButtonVariant, settings_list_item, settings_section,
    settings_sized_button, tooltip_text,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::post_store_message;
use super::AccountsTab;
use super::data::Account;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::h_flex;
use serde_json::json;

impl AccountsTab {
    /// Whether every row of Sign-ins is known. What stands under them waits for that.
    pub(super) fn sign_ins_known(&mut self, account: &Account, cx: &mut Context<Self>) -> bool {
        let computers = self.computers_known(cx);
        self.year_row_known(account, cx) && computers
    }

    /// Sign-ins until then.
    pub(super) fn render_sign_ins_waiting(&self, p: &SettingsPalette) -> Option<AnyElement> {
        let row = settings_list_item(p, None, None, "Checking…", None, None);
        settings_section(p, "Sign-ins", None, None, vec![row])
            .map(|section| section.into_any_element())
    }

    pub(super) fn render_sign_ins(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut rows = self.computer_rows(p, account, cx);
        if !account.user_disabled() && self.client.read(cx).machine().is_none() {
            rows.extend(self.website_row(p, account, cx));
        }
        rows.extend(self.year_row(p, account, cx));
        settings_section(p, "Sign-ins", None, None, rows).map(|section| section.into_any_element())
    }

    /// Sign in again before a sign-in ends. While one is missing, or the one-year one stands in,
    /// the card at the top of the page has the button.
    pub(super) fn sign_in_again_button(
        &self,
        p: &SettingsPalette,
        account: &Account,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if account.user_disabled() || account.needs_sign_in() || account.on_token_since().is_some()
        {
            return None;
        }
        let login = account.clone();
        Some(settings_sized_button(
            p,
            "account-reauth",
            "Sign in again",
            None,
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            self.client.read(cx).busy,
            None,
            move |page: &mut Self, _, cx| page.start_reconnect(&login, cx),
            cx,
        ))
    }

    fn website_row(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if account.provider() == "claude" {
            return (!cfg!(target_arch = "wasm32")).then(|| self.claude_ai_row(p, account, cx));
        }
        #[cfg(not(ghostex_web))]
        if account.provider() == "codex" && crate::app::claude_web::WebPlace::Codex.enabled() {
            let id = account.id();
            let open = settings_sized_button(
                p,
                "account-open-chatgpt",
                "Open ChatGPT",
                None,
                None,
                SizedButtonVariant::Outline,
                SizedButtonSize::Sm,
                false,
                None,
                move |page: &mut Self, window, cx| {
                    post_store_message(
                        &page.store,
                        json!({ "type": "openCodexAccountWebsite", "accountId": id }),
                        cx,
                    );
                    page.return_to_work(window, cx);
                },
                cx,
            );
            return Some(settings_list_item(
                p,
                None,
                None,
                "ChatGPT website",
                Some(
                    div()
                        .child("Its own sign-in, separate from this one")
                        .into_any_element(),
                ),
                Some(open),
            ));
        }
        None
    }

    /// The claude.ai website: whether this account's own Browser profile is signed in there, with
    /// Sign in or Sign out (CDXC:ClaudeCloud in app/claude_cloud_page.rs). Ghostex learns it from
    /// the account's claude.ai pages.
    fn claude_ai_row(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = account.id();
        let signin = claude_ai_signin(&id);
        let signed_in = matches!(signin, Some(Some(_)));
        let detail = match &signin {
            Some(Some(email)) => {
                let email = super::widgets::account_text(email, self.hide_emails(cx));
                format!("Signed in as {email}. Its cloud chats open here.")
            }
            Some(None) => "Not signed in. Needed for its cloud chats.".to_string(),
            None => "Not checked yet. Needed for its cloud chats.".to_string(),
        };
        let waiting = super::claude_ai_wait::waiting(&id, signed_in);
        if waiting {
            self.watch_claude_ai_sign_ins(cx);
        }
        let (name, email) = (account.name(), account.email());
        let press_id = id.clone();
        let button = settings_sized_button(
            p,
            SharedString::from(format!(
                "account-editor-{id}-claude-ai-{}",
                if signed_in { "signout" } else { "signin" }
            )),
            if signed_in { "Sign out" } else { "Sign in" },
            None,
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            false,
            None,
            move |page: &mut Self, _window, cx| {
                let message = if signed_in {
                    json!({ "type": "signOutClaudeAccountFromClaudeAi", "accountId": press_id })
                } else {
                    super::claude_ai_wait::start(&press_id);
                    page.watch_claude_ai_sign_ins(cx);
                    json!({
                        "type": "signInClaudeAccountToClaudeAi",
                        "accountId": press_id,
                        "name": name,
                        "email": email,
                        "machineId": page.store.read(cx).picked_machine(),
                    })
                };
                post_store_message(&page.store, message, cx);
            },
            cx,
        );
        let spinner = waiting.then(|| {
            div()
                .id(SharedString::from(format!(
                    "account-editor-{id}-claude-ai-waiting"
                )))
                .flex()
                .tooltip(tooltip_text(super::claude_ai_wait::WAITING_TOOLTIP))
                .child(super::connect::spinner(
                    format!("account-editor-{id}-claude-ai-spinner"),
                    p.muted,
                ))
        });
        settings_list_item(
            p,
            None,
            None,
            "claude.ai website",
            Some(div().child(detail).into_any_element()),
            Some(
                h_flex()
                    .gap(px(8.0))
                    .items_center()
                    .children(spinner)
                    .child(button)
                    .into_any_element(),
            ),
        )
    }
}

/// What the app last saw of a Claude account's claude.ai sign-in (`claude-cloud-signins.json`,
/// written by app/claude_cloud_page.rs): `Some(Some(email))` signed in, `Some(None)` signed out,
/// `None` not seen yet. Read again only when the file changes.
fn claude_ai_signin(account_id: &str) -> Option<Option<String>> {
    thread_local! {
        static CACHE: std::cell::RefCell<(Option<std::time::SystemTime>, serde_json::Value)> =
            std::cell::RefCell::new((None, serde_json::Value::Null));
    }
    let path = ghostex_paths::GhostexPaths::resolve()
        .state_dir
        .join("claude-cloud-signins.json");
    let modified = std::fs::metadata(&path)
        .and_then(|meta| meta.modified())
        .ok();
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.0 != modified {
            cache.1 = std::fs::read_to_string(&path)
                .ok()
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or(serde_json::Value::Null);
            cache.0 = modified;
        }
        cache.1.get(account_id).map(|entry| {
            entry
                .get("email")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        })
    })
}
