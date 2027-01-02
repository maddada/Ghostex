//! An account's sign-ins: one line on its page that says whether anything needs the user, and the
//! page its Manage opens: its computers (computers.rs), for Claude its one-year sign-in
//! (long_token.rs), its website, then the account's number and Remove (editor.rs).
//!
//! CDXC:Accounts 2027-01-01 DECISION:
//! User, of the long Sign-ins card with Advanced and Remove under it: "i dont like this area in managing an account too please live page make this way better". Picked "One line until something needs you" (Q4166): one line with Manage, and when a sign-in ended or is about to, that same line says so and has the button. While it asks, it stands right under the account's name. It stays a neutral card with muted words, only its small icon is amber: of an amber box with amber text the user said "i dont like this alert here" (2026-11-18, Q3990 C). Supersedes that card's words and its Reconnect button (Q3991).
use super::super::super::super::native_modal_kit::{modal_rgba, tr_text};
use super::super::super::fields::{
    SizedButtonSize, SizedButtonVariant, settings_icon, settings_section, settings_sized_button,
    settings_small_icon_item, tooltip_text,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::post_store_message;
use super::computers::{OnComputer, Standing};
use super::data::{Account, sign_in_day};
use super::menus::MenuRow;
use super::{AccountsTab, Pane};
use chrono::{DateTime, Utc};
use ghostex_gx_protocol::long_token::LongTokenState;
use ghostex_i18n::{tr, tr_args};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::json;

/// The Sign-ins line. `asks`: it wants something from the user, so it stands first.
pub(super) struct SignInLine {
    pub(super) card: AnyElement,
    pub(super) asks: bool,
}

/// What the line says, and the sign-in its button starts.
struct Said {
    title: String,
    detail: String,
    warn: bool,
    asks: bool,
    button: Option<(&'static str, OnComputer)>,
}

impl Said {
    fn quiet(detail: String) -> Self {
        Self {
            title: tr("Sign-ins").to_string(),
            detail,
            warn: false,
            asks: false,
            button: None,
        }
    }
}

impl AccountsTab {
    pub(super) fn render_sign_in_line(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        cx: &mut Context<Self>,
    ) -> SignInLine {
        let said = self.sign_ins_said(account, cx);
        let id = account.id();
        let busy = self.client.read(cx).off(cx);
        let warn = said.warn;
        let sign_in = said.button.map(|(words, computer)| {
            let id = id.clone();
            settings_sized_button(
                p,
                SharedString::from(format!("account-{id}-sign-in")),
                words,
                None,
                None,
                if warn {
                    SizedButtonVariant::Primary
                } else {
                    SizedButtonVariant::Outline
                },
                SizedButtonSize::Sm,
                busy,
                None,
                move |page: &mut Self, _window, cx| page.sign_in_on(&id, &computer, cx),
                cx,
            )
        });
        let manage = settings_sized_button(
            p,
            SharedString::from(format!("account-{id}-manage-sign-ins")),
            "Manage",
            None,
            Some("modals/settings/chevron-right.svg"),
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            false,
            None,
            move |page: &mut Self, _window, cx| page.select_pane(Pane::SignIns(id.clone()), cx),
            cx,
        );
        let icon = if said.warn {
            settings_icon(
                "modals/settings/alert-triangle.svg",
                18.0,
                modal_rgba(0xfbbf24, 0.95),
            )
        } else {
            settings_icon("titlebar/check.svg", 18.0, p.muted)
        };
        let row = settings_small_icon_item(
            p,
            icon.into_any_element(),
            said.title,
            Some(div().child(said.detail).into_any_element()),
            Some(
                h_flex()
                    .gap(px(8.0))
                    .children(sign_in)
                    .child(manage)
                    .into_any_element(),
            ),
        );
        SignInLine {
            card: settings_section(p, "", None, None, vec![row])
                .map(|section| section.into_any_element())
                .unwrap_or_else(|| div().into_any_element()),
            asks: said.asks,
        }
    }

    fn sign_ins_said(&mut self, account: &Account, cx: &mut Context<Self>) -> Said {
        let computers = self.on_computers(account, cx);
        if account.user_disabled() {
            return Said::quiet(tr("Paused. Its sign-in stays saved.").to_string());
        }
        let Some(here) = computers.iter().find(|computer| computer.here).cloned() else {
            return Said::quiet(String::new());
        };
        let place = here.place();
        let on = [("computer", place.as_str())];
        if account.not_used_here() {
            return Said {
                button: Some(("Sign in", here)),
                ..Said::quiet(tr_args(
                    "Not used on {computer}, so nothing asks you to sign in.",
                    &on,
                ))
            };
        }
        if account.needs_sign_in() {
            let provider = super::data::chat_provider(&account.provider()).unwrap_or("codex");
            // While its helper is missing the setup row at the top owns Install, so the line says
            // so instead of offering a sign-in that can't work (CDXC:AgentProviders 2026-11-17 in
            // helper_tools.rs).
            let missing = self.helper_missing_sentence(provider, cx);
            let (title, detail) = match account.synced_from() {
                // CDXC:SettingsSync 2026-11-07 WHY in gx-core settings_sync/lists.rs: logins stay on each computer.
                Some(from) => (
                    tr_args("Not signed in on {computer} yet", &on),
                    tr_args(
                        "Added from {from}. Sign-ins stay on each computer, so sign in on {computer} once.",
                        &[("from", &from), ("computer", &place)],
                    ),
                ),
                None => (
                    tr_args("Signed out on {computer}", &on),
                    tr("Sign in to use this account again. Your chats and settings stay.")
                        .to_string(),
                ),
            };
            return Said {
                title,
                detail: match &missing {
                    Some(missing) => format!("{detail} {missing}"),
                    None => detail,
                },
                warn: true,
                asks: true,
                button: missing.is_none().then_some(("Sign in", here)),
            };
        }
        if let Some(since) = account.on_token_since() {
            return Said {
                title: tr("Chats go on with the one-year sign-in").to_string(),
                detail: tr_args("The normal one ended {time}.", &[("time", &since)]),
                warn: false,
                asks: true,
                button: Some(("Sign in again", here)),
            };
        }
        if account.sign_in_ends_soon() {
            return Said {
                title: ends_soon_words(account, &place),
                detail: if account.provider() == "claude" {
                    tr("Sign in once more and it lasts about 30 days.").to_string()
                } else {
                    tr("Sign in once more before it ends.").to_string()
                },
                warn: true,
                asks: true,
                button: Some(("Sign in again", here)),
            };
        }
        // Another computer that needs the user keeps the line's place: this one works.
        let others = || computers.iter().filter(|computer| !computer.here);
        let out: Vec<&OnComputer> = others()
            .filter(|computer| computer.standing == Standing::SignedOut)
            .collect();
        if let Some(first) = out.first() {
            return Said {
                title: match out.len() {
                    1 => tr_args("Signed out on {computer}", &[("computer", &first.place())]),
                    count => tr_args(
                        "Signed out on {count} other computers",
                        &[("count", &count.to_string())],
                    ),
                },
                detail: tr("Sign in there to use this account on it again.").to_string(),
                warn: true,
                asks: false,
                button: (out.len() == 1).then(|| ("Sign in there", (*first).clone())),
            };
        }
        let ending = others().find_map(|computer| {
            let there = computer.account.as_ref()?;
            there
                .sign_in_ends_soon()
                .then(|| (computer.clone(), there.clone()))
        });
        if let Some((computer, there)) = ending {
            return Said {
                title: ends_soon_words(&there, &computer.place()),
                detail: tr("Sign in there once more before it ends.").to_string(),
                warn: true,
                asks: false,
                button: Some(("Sign in there", computer)),
            };
        }
        let (until, words) = self.all_fine_words(account, &computers, cx);
        // A month ahead: its day in the title, the new one is made under Manage.
        let year_ends = until.filter(|until| {
            account.year_ends_soon() && account.signed_in_until().is_some_and(|own| *until <= own)
        });
        match year_ends {
            Some(day) => Said {
                title: tr_args("Sign-in ends {day}", &[("day", &sign_in_day(day))]),
                warn: true,
                ..Said::quiet(words)
            },
            None => Said::quiet(words),
        }
    }

    /// "Signed in on 2 computers, nothing to do until 3 Nov 2027", and that day: until the first of
    /// them needs the user.
    fn all_fine_words(
        &mut self,
        account: &Account,
        computers: &[OnComputer],
        cx: &mut Context<Self>,
    ) -> (Option<DateTime<Utc>>, String) {
        // A one-year sign-in that waits to take over on the shown computer.
        let spare = (account.provider() == "claude")
            .then(|| self.long_token(account, cx))
            .flatten()
            .filter(|token| token.state == LongTokenState::Ready && token.night_cover)
            .and_then(|token| chrono::DateTime::parse_from_rfc3339(&token.ends_at?).ok())
            .map(|at| at.to_utc());
        let signed_in = || {
            computers
                .iter()
                .filter(|computer| computer.standing == Standing::SignedIn)
        };
        let until = signed_in()
            .filter_map(|computer| {
                let own = computer.account.as_ref()?.signed_in_until();
                if computer.here { spare.max(own) } else { own }
            })
            .min();
        let reading = computers
            .iter()
            .any(|computer| computer.standing == Standing::Reading);
        let count = signed_in().count().to_string();
        let words = match (until.map(sign_in_day), count.as_str()) {
            // How many isn't known yet.
            (Some(day), _) if reading => tr_args("Nothing to do until {day}", &[("day", &day)]),
            (None, _) if reading => tr("Signed in").to_string(),
            (Some(day), "1") => tr_args(
                "Signed in on 1 computer, nothing to do until {day}",
                &[("day", &day)],
            ),
            (Some(day), count) => tr_args(
                "Signed in on {count} computers, nothing to do until {day}",
                &[("count", count), ("day", &day)],
            ),
            (None, "1") => tr("Signed in on 1 computer").to_string(),
            (None, count) => tr_args("Signed in on {count} computers", &[("count", count)]),
        };
        (until, words)
    }

    /// The page Manage opens.
    pub(super) fn render_sign_ins_pane(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        accounts: &[Account],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let computers = self.computer_rows(p, account, cx);
        let mut also: Vec<AnyElement> = self.year_row(p, account, cx).into_iter().collect();
        if !account.user_disabled() && self.client.read(cx).machine().is_none() {
            also.extend(self.website_row(p, account, cx));
        }
        let lasts = if account.provider() == "claude" {
            "Each computer has its own sign-in. It lasts about 30 days."
        } else {
            "Each computer has its own sign-in."
        };
        let last = self.render_last_rows(p, account, accounts, window, cx);
        v_flex()
            .id(SharedString::from(format!(
                "account-{}-sign-ins",
                account.id()
            )))
            .w_full()
            .pt(px(4.0))
            .gap(px(24.0))
            .children(settings_section(
                p,
                "Your computers",
                Some(tr_text(lasts)),
                None,
                computers,
            ))
            .children(settings_section(p, "Other sign-ins", None, None, also))
            .children(last)
            .into_any_element()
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
            return Some(settings_small_icon_item(
                p,
                website_icon(p),
                tr("ChatGPT website"),
                Some(
                    div()
                        .child(tr("Its own sign-in, separate from this one"))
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
        let standing = match &signin {
            Some(Some(_)) => "Signed in",
            Some(None) => "Not signed in",
            None => "Not checked yet",
        };
        let waiting = super::claude_ai_wait::waiting(&id, signed_in);
        if waiting {
            self.watch_claude_ai_sign_ins(cx);
        }
        let (name, email) = (account.name(), account.email());
        let press_id = id.clone();
        let button = if let Some(Some(as_email)) = &signin {
            let as_email = super::widgets::account_text(as_email, self.hide_emails(cx));
            let rows = vec![
                MenuRow::note(tr_args("Signed in as {email}", &[("email", &as_email)])),
                MenuRow::action("Sign out", move |page: &mut Self, cx| {
                    post_store_message(
                        &page.store,
                        json!({ "type": "signOutClaudeAccountFromClaudeAi", "accountId": press_id }),
                        cx,
                    );
                }),
            ];
            self.render_more_menu(p, "claude-ai", "More", rows, cx)
        } else {
            settings_sized_button(
                p,
                SharedString::from(format!("account-editor-{id}-claude-ai-signin")),
                "Sign in",
                None,
                None,
                SizedButtonVariant::Outline,
                SizedButtonSize::Sm,
                false,
                None,
                move |page: &mut Self, _window, cx| {
                    super::claude_ai_wait::start(&press_id);
                    page.watch_claude_ai_sign_ins(cx);
                    let message = json!({
                        "type": "signInClaudeAccountToClaudeAi",
                        "accountId": press_id,
                        "name": name,
                        "email": email,
                        "machineId": page.store.read(cx).picked_machine(),
                    });
                    post_store_message(&page.store, message, cx);
                },
                cx,
            )
        };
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
        settings_small_icon_item(
            p,
            website_icon(p),
            tr("claude.ai website"),
            Some(
                div()
                    .child(tr(
                        "Only for this account's cloud chats. Your computers don't need it.",
                    ))
                    .into_any_element(),
            ),
            Some(
                h_flex()
                    .gap(px(12.0))
                    .items_center()
                    .children(spinner)
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(gpui::Hsla::from(p.muted))
                            .child(tr_text(standing)),
                    )
                    .child(button)
                    .into_any_element(),
            ),
        )
    }
}

fn website_icon(p: &SettingsPalette) -> AnyElement {
    settings_icon("modals/settings/world.svg", 16.0, p.muted).into_any_element()
}

/// "The sign-in on this computer ends in 3 days".
fn ends_soon_words(account: &Account, place: &str) -> String {
    let days = account
        .signed_in_until()
        .map_or(0, |ends| (ends - chrono::Utc::now()).num_days());
    let on = ("computer", place);
    match days {
        ..=0 => tr_args("The sign-in on {computer} ends within a day", &[on]),
        1 => tr_args("The sign-in on {computer} ends in 1 day", &[on]),
        days => tr_args(
            "The sign-in on {computer} ends in {count} days",
            &[on, ("count", &days.to_string())],
        ),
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
