//! Account detail. The header opens the name and session badge fields immediately below it.
//! Status, usage, preferences and management follow the account identity.
//!
//! CDXC:AgentProviders 2026-10-01 DECISION:
//! User: drop the Save changes button and apply edits right away. The name and indicator save when
//! their field loses focus or takes Enter (and when the pane closes), automatic switching saves
//! when it is flipped, so Cancel, which only discarded unsaved edits, is gone too. Removing an
//! account and swapping slots still ask for their own confirmation click. Every button here is the
//! filled Settings button (CDXC:AppModal 2026-10-14 on `neutral_button_fills`).
//!
//! CDXC:AgentProviders 2026-10-14 DECISION:
//! User picked "Hide the account number (Swap slots) under Advanced" and "Hide the session badge (Account indicator) under Advanced, with its preview inline", and asked to "align the controls to the right side and text to the left in most cases (like we do in the General page of Settings)". The pane's rows are General-page rows with every text field and menu the same width; the badge's preview sits beside its field, so the separate Session icon preview row is gone.
use super::super::super::super::native_modal_kit::*;
use super::super::super::catalog::SettingOption;
use super::super::super::fields::{
    ButtonVariant, FieldStates, RowSpec, SizedButtonSize, SizedButtonVariant, setting_row,
    settings_button, settings_icon, settings_list_item, settings_section, settings_select,
    settings_sized_button, settings_text_input, switch_control, tooltip_text,
};
use super::super::super::palette::SettingsPalette;
use super::data::{Account, helper_label, normalize_account_indicator_input};
use super::widgets::{TagTone, account_badge, account_mark, account_text, status_tag};
use super::{AccountsTab, Pane};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{h_flex, v_flex};
use serde_json::json;

/// The width of every text field and menu in the detail pane.
pub(crate) const DETAIL_CONTROL_WIDTH: f32 = 184.0;
/// The detail pane's side padding; its rows use it as their inset.
pub(crate) const DETAIL_INSET: f32 = 16.0;

/// The pane's own state (its React `useState`s).
#[derive(Clone, Debug)]
pub(crate) struct EditorDraft {
    pub(crate) name: String,
    /// The saved name this draft was seeded from (or last resynced to), so a background refresh
    /// that updates the account's name doesn't make an unedited draft look edited on commit.
    pub(crate) saved_name: String,
    pub(crate) indicator: String,
    pub(crate) remove: bool,
    pub(crate) advanced: bool,
    pub(super) editing: bool,
    pub(super) confirm_reset: Option<String>,
    pub(super) reset_busy: bool,
    pub(super) reset_notice: Option<String>,
    pub(crate) swap_target: String,
}

impl AccountsTab {
    pub(crate) fn editor_draft(&mut self, account: &Account) -> EditorDraft {
        let current = account.name();
        let draft = self
            .editors
            .entry(account.id())
            .or_insert_with(|| EditorDraft {
                name: current.clone(),
                saved_name: current.clone(),
                indicator: account.indicator(),
                remove: false,
                advanced: false,
                editing: false,
                confirm_reset: None,
                reset_busy: false,
                reset_notice: None,
                swap_target: String::new(),
            });
        if draft.saved_name != current {
            if draft.name.trim() == draft.saved_name.trim() {
                draft.name = current.clone();
            }
            draft.saved_name = current;
        }
        draft.clone()
    }

    pub(crate) fn update_editor(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
        apply: impl FnOnce(&mut EditorDraft),
    ) {
        if let Some(draft) = self.editors.get_mut(id) {
            apply(draft);
            cx.notify();
        }
    }

    /// Saves the pane's name and badge when they differ from the saved
    /// account. A blank name goes back to the saved one instead.
    pub(crate) fn commit_editor(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(draft) = self.editors.get(id).cloned() else {
            return;
        };
        let Some(account) = self.client.read(cx).data.as_ref().and_then(|data| {
            data.accounts()
                .into_iter()
                .find(|account| account.id() == id)
        }) else {
            return;
        };
        let current_name = account.name();
        let name_edited = draft.name.trim() != draft.saved_name.trim();
        if name_edited && draft.name.trim().is_empty() {
            self.update_editor(id, cx, |draft| {
                draft.name = current_name.clone();
                draft.saved_name = current_name;
            });
            return;
        }
        let name_changed = name_edited && draft.name.trim() != current_name;
        if !name_changed && draft.indicator == account.indicator() {
            return;
        }
        let committed_name = if name_changed {
            draft.name.trim().to_string()
        } else {
            current_name
        };
        self.account_request(
            json!({
                "operation": "update",
                "id": id,
                "name": committed_name,
                "color": account.color(),
                "eligible": account.eligible(),
                "indicator": draft.indicator,
            }),
            None,
            cx,
        );
    }

    /// Saves the pane when `input` loses focus or takes Enter (subscribed once per input).
    pub(crate) fn commit_on_blur(
        &mut self,
        input_id: &SharedString,
        input: &Entity<InputState>,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.commit_inputs.insert(input_id.clone()) {
            return;
        }
        let id = id.to_string();
        let subscription = cx.subscribe_in(
            input,
            window,
            move |page: &mut Self, _input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    page.commit_editor(&id, cx);
                }
            },
        );
        self.fields.subscriptions.push(subscription);
    }

    /// `setTitlebar`, then `accountTitlebarChanged` for the sidebar's usage strip.
    pub(crate) fn set_sidebar_usage(
        &mut self,
        account: &Account,
        shown: bool,
        cx: &mut Context<Self>,
    ) {
        self.account_request(
            json!({ "operation": "setTitlebar", "id": account.id(), "shown": shown }),
            None,
            cx,
        );
    }

    pub(crate) fn render_account_detail(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        accounts: &[Account],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hide = self.hide_emails(cx);
        let busy = self.client.read(cx).busy;
        let id = account.id();
        let provider: &'static str = if account.provider() == "claude" {
            "claude"
        } else {
            "codex"
        };
        let draft = self.editor_draft(account);
        let flow_key = format!("reconnect:{id}");
        let flow_started = self.flow_started(&flow_key);
        let connected = self
            .connected
            .as_ref()
            .is_some_and(|(shown, _)| *shown == id);
        let name_id = SharedString::from(format!("account-editor-{id}-name"));
        let name_input = FieldStates::text_state(
            self,
            &name_id,
            &draft.name,
            None,
            {
                let id = id.clone();
                move |page: &mut Self, text, _window, cx| {
                    let text: String = text.chars().take(80).collect();
                    page.update_editor(&id, cx, |draft| draft.name = text)
                }
            },
            window,
            cx,
        );
        self.commit_on_blur(&name_id, &name_input, &id, window, cx);
        super::widgets::sync_masked(
            &mut self.masked_inputs,
            &name_id,
            &name_input,
            hide && draft.name.contains('@'),
            window,
            cx,
        );
        let edit_id = id.clone();
        let focus_name = name_input.clone();
        let more = settings_sized_button(
            p,
            "account-profile-edit",
            if draft.editing {
                "Done"
            } else {
                "Edit name & badge"
            },
            Some(if draft.editing {
                "modals/settings/check.svg"
            } else {
                "modals/settings/pencil.svg"
            }),
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            busy,
            None,
            move |page: &mut Self, window, cx| {
                if draft.editing {
                    page.commit_editor(&edit_id, cx);
                } else {
                    focus_name.update(cx, |input, cx| {
                        input.focus(window, cx);
                        input.select_all(window, cx);
                    });
                }
                page.update_editor(&edit_id, cx, |d| d.editing = !d.editing);
            },
            cx,
        );
        let mut blocks: Vec<AnyElement> =
            vec![self.render_detail_header(p, account, &draft, connected, hide, more, cx)];
        if draft.editing {
            let name = setting_row(
                p,
                SharedString::from(format!("account-editor-{id}-name-row")),
                RowSpec::new("Name").description("Saves when you press Enter or click away."),
                None,
                settings_text_input(
                    p,
                    &name_input,
                    Some(DETAIL_CONTROL_WIDTH),
                    false,
                    window,
                    cx,
                ),
                cx,
            );
            let badge = self.render_badge_row(p, account, &draft, window, cx);
            blocks.extend(
                settings_section(p, "", None, None, vec![name, badge])
                    .map(IntoElement::into_any_element),
            );
        }
        if account.user_disabled() {
            blocks.push(
                div()
                    .p(px(12.0))
                    .rounded(px(MODAL_RADIUS_CONTROL))
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .bg(hsla(p.foreground_alpha(0.03)))
                    .text_size(px(12.5))
                    .line_height(px(17.0))
                    .text_color(hsla(p.muted))
                    .child("Hidden from the sidebar. New chats, switches and usage checks skip this account. Your login stays saved and open chats keep running.")
                    .into_any_element(),
            );
        } else if flow_started {
            let flow = self.render_connect_flow(
                p,
                flow_key,
                provider,
                Some(account.clone()),
                None,
                false,
                false,
                window,
                cx,
            );
            if !connected {
                return super::overview::focused_stage(
                    p,
                    "accounts-reconnect",
                    super::widgets::account_logo(p, provider, 26.),
                    format!("Reconnect {}", account_text(&account.shown_name(), hide)),
                    Some("Your chat history and preferences stay in place.".into()),
                    vec![flow],
                    vec![],
                );
            }
        } else if account.needs_sign_in() || account.on_token_since().is_some() {
            let reconnect_account = account.clone();
            let on_token = account.on_token_since();
            // While its helper is missing the setup row at the top owns Install, so this box says
            // so instead of offering a sign-in that can't work (CDXC:AgentProviders 2026-11-17 in
            // helper_tools.rs).
            let helper_missing = self.helper_missing_sentence(provider, cx);
            let reason = match account.synced_from().filter(|_| on_token.is_none()) {
                // CDXC:SettingsSync 2026-11-07 WHY in gx-core settings_sync/lists.rs: logins stay on each computer.
                Some(from) => self.here_or_there(&format!("Added from {from}. Logins stay on each computer, so sign in on this one once to use it here."), |name| format!("Added from {from}. Logins stay on each computer, so sign in on {name} once to use it there."), cx),
                None if on_token.is_some() => format!(
                    "Its sign-in ended. Chats run on the long-lasting token since {} until you sign in again.",
                    on_token.as_deref().unwrap_or_default()
                ),
                None => "Its login stopped working. Reconnect to see its usage and use it again."
                    .to_string(),
            };
            let reason = match &helper_missing {
                Some(missing) => format!("{reason} {missing}"),
                None => reason,
            };
            // CDXC:Accounts 2026-11-18 DECISION:
            // User, of the amber box with amber text and the accent Reconnect button that repeated
            // the header's session count: "i dont like this alert here". They picked a neutral card
            // where the usage goes (Q3990 C): the usage card's hairline and wash, one muted sentence
            // ("Its login stopped working. Reconnect to see its usage and use it again.", Q3991) and
            // the neutral Settings button on its right. The list row keeps its amber dot and "Sign in
            // needed" (Q3992). Supersedes the amber box (finding 12 in list.rs kept it as the pane's
            // one Reconnect).
            blocks.push(
                h_flex()
                    .gap(px(12.0))
                    .p(px(12.0))
                    .items_center()
                    .rounded(px(MODAL_RADIUS_CONTROL))
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .bg(hsla(p.foreground_alpha(0.025)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.5))
                            .line_height(px(17.0))
                            .text_color(hsla(p.muted))
                            .child(reason),
                    )
                    .when(helper_missing.is_none(), |this| {
                        this.child(h_flex().flex_shrink_0().child(settings_sized_button(
                            p,
                            SharedString::from(format!("account-{id}-reconnect")),
                            if on_token.is_some() {
                                "Sign in again".to_string()
                            } else if account.synced_from().is_some() {
                                self.here_or_there(
                                    "Sign in on this computer",
                                    |name| {
                                        ghostex_i18n::tr_args(
                                            "Sign in on {computer}",
                                            &[("computer", name)],
                                        )
                                    },
                                    cx,
                                )
                            } else {
                                "Reconnect".to_string()
                            },
                            None,
                            None,
                            SizedButtonVariant::Default,
                            SizedButtonSize::Default,
                            false,
                            None,
                            move |page: &mut Self, _window, cx| {
                                page.start_reconnect(&reconnect_account, cx)
                            },
                            cx,
                        )))
                    })
                    .into_any_element(),
            );
        } else if connected {
            blocks.push(
                div()
                    .px(px(DETAIL_INSET))
                    .child(status_tag(
                        p,
                        "Connected. Usage is up to date.",
                        TagTone::Success,
                    ))
                    .into_any_element(),
            );
        }
        blocks.extend(self.detail_usage(p, account, window, cx));
        blocks.extend(self.render_computers_section(p, account, cx));
        blocks.extend(self.render_long_token_section(p, account, window, cx));
        blocks.push(self.render_detail_rows(p, account, accounts, &draft, busy, hide, window, cx));
        v_flex()
            .id(SharedString::from(format!("account-{id}-detail")))
            .w_full()
            .pt(px(DETAIL_INSET))
            .gap(px(14.0))
            .children(blocks)
            .into_any_element()
    }

    /// The badge, name, email, sessions and the account's tag.
    fn render_detail_header(
        &self,
        p: &SettingsPalette,
        account: &Account,
        draft: &EditorDraft,
        connected: bool,
        hide: bool,
        more: AnyElement,
        cx: &gpui::App,
    ) -> AnyElement {
        let id = account.id();
        let badge = if draft.indicator.is_empty() {
            account_badge(account)
        } else {
            draft.indicator.clone()
        };
        let subtitle = {
            let email = account.email();
            let label = super::data::provider_label(&account.provider());
            if email.is_empty() || email == account.name() {
                label.to_string()
            } else {
                format!("{label} · {}", account_text(&email, hide))
            }
        };
        // CDXC:AgentProviders 2026-10-14 DECISION: User picked an "Auto-switch on/off" tag instead of the Automatic or Manual label with its info icon (supersedes the 2026-09-09 label). The tag's tooltip explains it.
        let tag = if account.user_disabled() {
            status_tag(p, "Paused", TagTone::Warning)
        } else if connected && !account.needs_sign_in() {
            status_tag(p, "Connected", TagTone::Success)
        } else if account.needs_sign_in() {
            // Neutral: the card under the header already asks for the sign-in (finding 12).
            status_tag(p, "Signed out", TagTone::Off)
        } else if account.eligible() {
            status_tag(p, "Auto-switch on", TagTone::On)
        } else {
            status_tag(p, "Auto-switch off", TagTone::Off)
        };
        let tag_tip = if account.user_disabled() {
            "You paused this account. Set Use this account to Automatically or Manual to use it again.".to_string()
        } else if account.synced_from().is_some() {
            self.here_or_there(
                "Sign in on this computer to use this account here.",
                |name| {
                    ghostex_i18n::tr_args(
                        "Sign in on {computer} to use this account there.",
                        &[("computer", name)],
                    )
                },
                cx,
            )
        } else if account.needs_sign_in() {
            "Reconnect this account to read its usage and use it again.".to_string()
        } else if account.eligible() {
            "Ghostex can move a session to this account when another account hits its limit."
                .to_string()
        } else {
            "Ghostex uses this account only when you pick it. Automatic switching skips it."
                .to_string()
        };
        // CDXC:AgentProviders 2026-10-08 DECISION: User: show why gxserver set an account to Manual, as a short line under its Automatic/Manual status ("Subscription access disabled"), with the full reason in its tooltip. Since 2026-10-14 the line sits under the Auto-switch off tag.
        let disabled = account.disabled_reason().filter(|_| !account.eligible() && !account.user_disabled()).map(|reason| {
            div()
                .id(SharedString::from(format!("account-{id}-disabled-reason")))
                .text_size(px(11.5))
                .text_color(hsla(p.destructive))
                .tooltip(tooltip_text(format!(
                    "{reason} Ghostex turned Auto-switch off for this account. Set Use this account back to Automatically, reconnect it, or pick it for a session when its access works again."
                )))
                .child(ghostex_i18n::tr("Subscription access disabled"))
        });
        h_flex()
            .gap(px(12.0))
            .items_center()
            .child(
                div()
                    .h(px(42.0))
                    .min_w(px(42.0))
                    .px(px(8.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .bg(hsla(p.foreground_alpha(0.03)))
                    .when(account.needs_sign_in(), |this| this.opacity(0.6))
                    .child(account_mark(p, &account.provider(), &badge, 1.5)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(21.0))
                            .line_height(px(26.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(p.foreground))
                            .child(account_text(&account.shown_name(), hide)),
                    )
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(12.5))
                            .line_height(px(17.0))
                            .text_color(hsla(p.muted))
                            .child(subtitle),
                    ),
            )
            .child(
                v_flex()
                    .flex_shrink_0()
                    .items_end()
                    .gap(px(4.0))
                    .child(
                        div()
                            .id(SharedString::from(format!("account-{id}-status")))
                            .tooltip(tooltip_text(tag_tip))
                            .child(tag),
                    )
                    .children(disabled),
            )
            .child(more)
            .into_any_element()
    }

    fn set_automatic(
        &mut self,
        account: &Account,
        eligible: bool,
        rigid: bool,
        cx: &mut Context<Self>,
    ) {
        self.account_request(
            json!({"operation":"update","id":account.id(),"name":account.name(),
                   "color":account.color(),"eligible":eligible,"rigid":rigid}),
            None,
            cx,
        );
    }

    /// Automatic, Manual (flexible), Manual (rigid) or paused. Pausing never interrupts existing
    /// work. Manual (rigid) is CDXC:AgentProviders 2026-12-15 (server/src/accounts/model.rs
    /// `keeps_its_sessions`).
    pub(super) fn render_use_row(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        busy: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = account.id();
        let value = if account.user_disabled() {
            "paused"
        } else if account.eligible() {
            "auto"
        } else if account.rigid() {
            "rigid"
        } else {
            "manual"
        };
        let options = [
            ("auto", "Automatically"),
            ("manual", "Manual (flexible)"),
            ("rigid", "Manual (rigid)"),
            ("paused", "Paused"),
        ]
        .map(|(value, label)| SettingOption {
            label: label.into(),
            value: value.into(),
        });
        let description = match value {
            "auto" => "New chats and automatic switches can use it.",
            "manual" => {
                "Only used when you choose it. At a limit, its chats move to an Automatically account."
            }
            "rigid" => {
                "Only used when you choose it. Its chats never move to another account, and a coordinator's workers use it too."
            }
            _ => "Choose Automatically or Manual to resume with your previous sidebar setting.",
        };
        let disabled_now = account.user_disabled();
        let previous = account.clone();
        let select = settings_select(
            self,
            p,
            SharedString::from(format!("account-editor-{id}-use")),
            &options,
            value,
            Some(DETAIL_CONTROL_WIDTH),
            busy,
            Some("Accounts are being updated.".into()),
            {
                let id = id.clone();
                move |page: &mut Self, next, _window, cx| {
                    if page.client.read(cx).busy || next == value {
                        return;
                    }
                    let pause = next == "paused";
                    let auto = next == "auto";
                    let rigid = next == "rigid";
                    if pause == disabled_now {
                        page.set_automatic(&previous, auto, rigid, cx);
                        return;
                    }
                    let this = cx.weak_entity();
                    let saved_id = id.clone();
                    page.account_request(
                        json!({ "operation": "setEnabled", "id": id, "enabled": !pause, "eligible": auto, "rigid": rigid }),
                        Some(Box::new(move |ok, cx| {
                            if !ok { return; }
                            let _ = this.update(cx, |page, cx| {
                                page.flows.remove(&format!("reconnect:{saved_id}"));
                                // Older computers ignore eligible on resume. Only they
                                // need a second save, using the latest name and colour.
                                let saved = page.client.read(cx).data.as_ref()
                                    .and_then(|data| data.accounts().into_iter().find(|a| a.id() == saved_id));
                                if !pause && let Some(account) = saved && account.eligible() != auto {
                                    page.set_automatic(&account, auto, rigid, cx);
                                }
                            });
                        })),
                        cx,
                    );
                }
            },
            window,
            cx,
        );
        setting_row(
            p,
            SharedString::from(format!("account-editor-{id}-use-row")),
            RowSpec::new("Use this account").hint(description),
            None,
            select,
            cx,
        )
    }

    /// "claude.ai in Ghostex": whether this account's own Browser profile is signed in to
    /// claude.ai, with Sign in to claude.ai or Sign out (CDXC:ClaudeCloud in
    /// app/claude_cloud_page.rs). Ghostex learns it from the account's claude.ai pages.
    fn render_claude_ai_row(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = account.id();
        let signin = claude_ai_signin(&id);
        let (description, signed_in) = match &signin {
            Some(Some(email)) => (
                format!("Signed in as {email}. Its cloud sessions open here."),
                true,
            ),
            Some(None) => (
                "Not signed in. Its cloud sessions' pages ask you to sign in.".to_string(),
                false,
            ),
            None => (
                "Not checked yet. Sign in once so this account's cloud sessions open in Ghostex."
                    .to_string(),
                false,
            ),
        };
        let waiting = super::claude_ai_wait::waiting(&id, signed_in);
        if waiting {
            self.watch_claude_ai_sign_ins(cx);
        }
        let (name, email) = (account.name(), account.email());
        let button = if signed_in {
            let id = id.clone();
            settings_button(
                p,
                SharedString::from(format!("account-editor-{id}-claude-ai-signout")),
                "Sign out",
                None,
                ButtonVariant::Outline,
                false,
                None,
                move |page: &mut Self, _window, cx| {
                    super::super::super::store::post_store_message(
                        &page.store,
                        json!({ "type": "signOutClaudeAccountFromClaudeAi", "accountId": id }),
                        cx,
                    );
                },
                cx,
            )
        } else {
            let id = id.clone();
            settings_button(
                p,
                SharedString::from(format!("account-editor-{id}-claude-ai-signin")),
                "Sign in to claude.ai",
                None,
                ButtonVariant::Outline,
                false,
                None,
                move |page: &mut Self, _window, cx| {
                    super::claude_ai_wait::start(&id);
                    page.watch_claude_ai_sign_ins(cx);
                    super::super::super::store::post_store_message(
                        &page.store,
                        json!({
                            "type": "signInClaudeAccountToClaudeAi",
                            "accountId": id,
                            "name": name,
                            "email": email,
                            "machineId": page.store.read(cx).picked_machine(),
                        }),
                        cx,
                    );
                },
                cx,
            )
        };
        setting_row(
            p,
            SharedString::from(format!("account-editor-{}-claude-ai", account.id())),
            RowSpec::new("claude.ai in Ghostex").description(description),
            None,
            h_flex()
                .gap(px(8.0))
                .items_center()
                .when(waiting, |row| {
                    row.child(
                        div()
                            .id(SharedString::from(format!(
                                "account-editor-{}-claude-ai-waiting",
                                account.id()
                            )))
                            .flex()
                            .tooltip(tooltip_text(super::claude_ai_wait::WAITING_TOOLTIP))
                            .child(super::connect::spinner(
                                format!("account-editor-{}-claude-ai-spinner", account.id()),
                                p.muted,
                            )),
                    )
                })
                .child(button)
                .into_any_element(),
            cx,
        )
    }

    /// Preferences and account management.
    #[allow(clippy::too_many_arguments)]
    fn render_detail_rows(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        accounts: &[Account],
        draft: &EditorDraft,
        busy: bool,
        hide: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = account.id();
        let mut rows: Vec<AnyElement> = Vec::new();
        let enabled = !account.user_disabled();
        let mut groups = Vec::new();
        rows.push(self.render_use_row(p, account, busy, window, cx));
        // Show usage in the sidebar means nothing while the account is paused.
        if enabled {
            // Show usage in the sidebar.
            let shown = account.show_in_titlebar();
            let sidebar_account = account.clone();
            rows.push(setting_row(
                p,
                SharedString::from(format!("account-editor-{id}-sidebar")),
                RowSpec::new("Show usage in the sidebar")
                    .hint("Hiding the meter keeps the account saved."),
                None,
                switch_control(
                    p,
                    SharedString::from(format!("account-editor-{id}-sidebar-switch")),
                    "Show usage in the sidebar",
                    shown,
                    busy,
                    Some("Accounts are being updated.".into()),
                    move |page: &mut Self, next, _window, cx| {
                        page.set_sidebar_usage(&sidebar_account, next, cx)
                    },
                    cx,
                ),
                cx,
            ));
        }
        let data = self.client.read(cx).data.clone();
        if let Some(data) = &data
            && let Some(starts) = self.render_start_rows(p, account, data, cx)
        {
            rows.extend(starts);
        }
        groups.extend(settings_section(
            p,
            "Preferences",
            None,
            None,
            std::mem::take(&mut rows),
        ));
        if enabled && self.client.read(cx).machine().is_none() {
            if account.provider() == "claude" && !cfg!(target_arch = "wasm32") {
                rows.push(self.render_claude_ai_row(p, account, cx));
            }
            #[cfg(not(ghostex_web))]
            if account.provider() == "codex" && crate::app::claude_web::WebPlace::Codex.enabled() {
                let web_id = account.id();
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
                        super::super::super::store::post_store_message(
                            &page.store,
                            json!({"type":"openCodexAccountWebsite","accountId":web_id}),
                            cx,
                        );
                        page.return_to_work(window, cx);
                    },
                    cx,
                );
                rows.push(settings_list_item(p,None,None,"ChatGPT",Some(div().child("Sign in or sign out in Codex Web. This login is separate from the agent.").into_any_element()),Some(open)));
            }
            groups.extend(settings_section(
                p,
                "Website",
                None,
                None,
                std::mem::take(&mut rows),
            ));
        }
        if let Some(data) = &data {
            groups.extend(self.chat_start_section(p, account, data, cx));
        }
        // During a night cover the card at the top has this button.
        if enabled && !account.needs_sign_in() && account.on_token_since().is_none() {
            let login = account.clone();
            let button = settings_sized_button(
                p,
                "account-reauth",
                "Sign in again",
                None,
                None,
                SizedButtonVariant::Outline,
                SizedButtonSize::Sm,
                busy,
                None,
                move |page: &mut Self, _, cx| page.start_reconnect(&login, cx),
                cx,
            );
            rows.push(settings_list_item(
                p,
                None,
                None,
                "Refresh this login",
                Some(
                    div()
                        .child(match account.sign_in_ends() {
                            Some(ends) => {
                                format!("{ends}. Signing in again keeps this account's settings.")
                            }
                            None => "Keep the same identity and preferences.".to_string(),
                        })
                        .into_any_element(),
                ),
                Some(button),
            ));
        }
        // Keep the destructive action outside the number swap group. A synced
        // account without a local slot cannot participate in a swap.
        let can_swap = !account.selector().is_empty()
            && accounts
                .iter()
                .any(|other| other.id() != id && !other.selector().is_empty());
        if can_swap {
            let advanced_id = id.clone();
            let open = draft.advanced;
            rows.push(
                h_flex()
                    .id(SharedString::from(format!("account-editor-{id}-advanced")))
                    .w_full()
                    .min_h(px(44.0))
                    .px(px(20.0))
                    .gap(px(8.0))
                    .items_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |page, _: &ClickEvent, _window, cx| {
                        page.update_editor(&advanced_id, cx, |draft| {
                            draft.advanced = !draft.advanced
                        })
                    }))
                    .child(settings_icon(
                        if open {
                            "modals/settings/chevron-down.svg"
                        } else {
                            "modals/settings/chevron-right.svg"
                        },
                        14.0,
                        p.muted,
                    ))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .text_color(hsla(p.foreground))
                            .child(ghostex_i18n::tr("Advanced")),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(12.5))
                            .text_color(hsla(p.muted))
                            .child(if open {
                                String::new()
                            } else {
                                format!("Account number {}", account.selector())
                            }),
                    )
                    .into_any_element(),
            );
            if open {
                rows.push(
                    self.render_number_row(p, account, accounts, draft, busy, hide, window, cx),
                );
            }
            groups.extend(settings_section(
                p,
                "Manage",
                None,
                None,
                std::mem::take(&mut rows),
            ));
        }
        if draft.remove {
            groups.push(
                div()
                    .w_full()
                    .child(self.render_remove_confirmation(p, account, busy, hide, cx)),
            );
        } else {
            let remove_id = account.id();
            let remove = settings_sized_button(
                p,
                "account-ask-remove",
                "Remove…",
                None,
                None,
                SizedButtonVariant::Outline,
                SizedButtonSize::Sm,
                busy,
                None,
                move |page: &mut Self, _, cx| {
                    page.update_editor(&remove_id, cx, |d| d.remove = true)
                },
                cx,
            );
            rows.push(settings_list_item(
                p,
                None,
                None,
                "Remove from Ghostex",
                Some(
                    div()
                        .child(format!(
                            "The saved login stays in {}.",
                            helper_label(&account.provider())
                        ))
                        .into_any_element(),
                ),
                Some(remove),
            ));
            groups.extend(settings_section(
                p,
                if can_swap { "" } else { "Manage" },
                None,
                None,
                rows,
            ));
        }
        v_flex()
            .w_full()
            .gap(px(16.))
            .children(groups)
            .into_any_element()
    }

    fn render_badge_row(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        draft: &EditorDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = account.id();
        let indicator_id = SharedString::from(format!("account-editor-{id}-indicator"));
        let indicator_input = FieldStates::text_state(
            self,
            &indicator_id,
            &draft.indicator,
            Some(&account.selector()),
            {
                let id = id.clone();
                let indicator_id = indicator_id.clone();
                move |page: &mut Self, text, window, cx| {
                    let normalized = normalize_account_indicator_input(&text);
                    page.update_editor(&id, cx, |draft| draft.indicator = normalized.clone());
                    if normalized != text
                        && let Some(state) = page.fields.texts.get(&indicator_id)
                    {
                        let input = state.input.clone();
                        input.update(cx, |input, cx| input.set_value(normalized, window, cx));
                    }
                }
            },
            window,
            cx,
        );
        self.commit_on_blur(&indicator_id, &indicator_input, &id, window, cx);
        let badge = if draft.indicator.is_empty() {
            account.selector()
        } else {
            draft.indicator.clone()
        };
        setting_row(
            p,
            SharedString::from(format!("account-editor-{id}-indicator-row")),
            RowSpec::new("Session badge")
                .description(format!(
                    "Up to two letters or numbers on this account's session icons, such as cw for Claude work. Enter - to show none, or leave it empty to show its number, {}.",
                    account.selector()
                ))
,
            None,
            h_flex()
                .w(px(DETAIL_CONTROL_WIDTH))
                .gap(px(8.0))
                .items_center()
                .child(
                    div()
                        .h(px(32.0))
                        .min_w(px(32.0))
                        .px(px(7.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(MODAL_RADIUS_CONTROL))
                        .border_1()
                        .border_color(hsla(p.hairline))
                        .child(account_mark(p, &account.provider(), &badge, 1.0)),
                )
                .child(div().flex_1().min_w_0().child(settings_text_input(
                    p,
                    &indicator_input,
                    None,
                    false,
                    window,
                    cx,
                )))
                .into_any_element(),
            cx,
        )
    }

    /// Account number: swap it with another saved account's.
    #[allow(clippy::too_many_arguments)]
    fn render_number_row(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        accounts: &[Account],
        draft: &EditorDraft,
        busy: bool,
        hide: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = account.id();
        let options: Vec<SettingOption> = accounts
            .iter()
            .filter(|other| other.id() != id && !other.selector().is_empty())
            .map(|other| SettingOption {
                label: format!(
                    "{} · {}",
                    other.selector(),
                    account_text(&other.name(), hide)
                ),
                value: other.id(),
            })
            .collect();
        let target = options
            .iter()
            .find(|option| option.value == draft.swap_target)
            .map(|option| option.value.clone())
            .unwrap_or_default();
        let select = settings_select(
            self,
            p,
            SharedString::from(format!("account-editor-{id}-swap")),
            &options,
            &target,
            Some(DETAIL_CONTROL_WIDTH),
            busy,
            None,
            {
                let id = id.clone();
                move |page: &mut Self, next, _window, cx| {
                    page.update_editor(&id, cx, |draft| draft.swap_target = next)
                }
            },
            window,
            cx,
        );
        let select = if target.is_empty() {
            placeholder_select(p, select)
        } else {
            select
        };
        let swap = {
            let id = id.clone();
            let this = cx.weak_entity();
            settings_sized_button(
                p,
                SharedString::from(format!("account-editor-{id}-swap-button")),
                "Swap numbers",
                None,
                None,
                SizedButtonVariant::Outline,
                SizedButtonSize::Default,
                busy || target.is_empty(),
                None,
                move |page: &mut Self, _window, cx| {
                    if page.client.read(cx).busy {
                        return;
                    }
                    let edited = id.clone();
                    let page_ref = this.clone();
                    page.account_request(
                        json!({ "operation": "swapSlots", "firstId": id, "secondId": target }),
                        Some(Box::new(move |ok, cx| {
                            if ok {
                                let _ = page_ref.update(cx, |page, cx| {
                                    page.update_editor(&edited, cx, |draft| {
                                        draft.swap_target.clear()
                                    })
                                });
                            }
                        })),
                        cx,
                    )
                },
                cx,
            )
        };
        let helper = helper_label(&account.provider());
        setting_row(
            p,
            SharedString::from(format!("account-editor-{id}-swap-row")),
            RowSpec::new(format!("Account number {}", account.selector()))
            .hint(if account.provider() == "claude" {
                "Swap numbers in Claude Swap. Stop chats on both accounts first."
            } else {
                "Swap numbers in Codex Swap. Chats keep their accounts."
            }).description(
                if account.provider() == "claude" {
                    format!("{helper}'s number for this login (cswap run {}). Swap it with another account to change the order. Stop sessions using either account first.", account.selector())
                } else {
                    format!("{helper}'s number for this login (xswap run {}). Swap it with another account to change the order.", account.selector())
                },
            ),
            None,
            h_flex()
                .flex_shrink_0()
                .gap(px(8.0))
                .items_center()
                .child(select)
                .child(swap)
                .into_any_element(),
            cx,
        )
    }

    /// Confirm in place so Remove cannot be confused with swapping numbers.
    pub(crate) fn render_remove_confirmation(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        busy: bool,
        hide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = account.id();
        let mut column = v_flex().w_full().gap(px(12.0));
        {
            let remove_id = id.clone();
            let confirm = settings_sized_button(
                p,
                SharedString::from(format!("account-editor-{id}-remove-confirm")),
                "Remove account",
                None,
                None,
                SizedButtonVariant::Destructive,
                SizedButtonSize::Sm,
                busy,
                None,
                move |page: &mut Self, _window, cx| {
                    let this = cx.weak_entity();
                    let close_id = remove_id.clone();
                    page.account_request(
                        json!({ "operation": "remove", "id": remove_id }),
                        Some(Box::new(move |ok, cx| {
                            if ok {
                                let _ = this.update(cx, |page, cx| {
                                    page.editors.remove(&close_id);
                                    if page.pane == Some(Pane::Account(close_id.clone())) {
                                        page.pane = None;
                                    }
                                    cx.notify();
                                });
                            }
                        })),
                        cx,
                    );
                },
                cx,
            );
            let cancel_id = id.clone();
            let cancel = settings_sized_button(
                p,
                SharedString::from(format!("account-editor-{id}-remove-cancel")),
                "Cancel",
                None,
                None,
                SizedButtonVariant::Outline,
                SizedButtonSize::Sm,
                false,
                None,
                move |page: &mut Self, _window, cx| {
                    page.update_editor(&cancel_id, cx, |draft| draft.remove = false)
                },
                cx,
            );
            let computer = super::super::machine_picker::changed_computer(self.store.read(cx));
            let sessions = account.session_count();
            let effect = match sessions {
                0 => "No saved chats are linked.".to_string(),
                1 => "One saved chat is linked. Choose another account to resume it.".to_string(),
                count => format!(
                    "{count} saved chats are linked. Choose another account to resume them."
                ),
            };
            column = column.child(
                v_flex()
                    .w_full()
                    .gap(px(8.0))
                    .p(px(12.0))
                    .rounded(px(MODAL_RADIUS_CONTROL))
                    .border_1()
                    .border_color(hsla(css_fade(p.destructive, 0.35)))
                    .bg(hsla(css_fade(p.destructive, 0.06)))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(p.foreground))
                            .child(format!(
                                "Remove {} from {}?",
                                account_text(&account.shown_name(), hide),
                                computer.as_deref().unwrap_or("Ghostex")
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .line_height(px(17.0))
                            .text_color(hsla(p.muted))
                            .child(if account.usage_only() {
                                format!(
                                    "Its sign-in is deleted from {}. You can add it again at any time.",
                                    computer.as_deref().unwrap_or("this computer")
                                )
                            } else {
                                format!(
                                    "{effect} Your login and history stay in {}.",
                                    helper_label(&account.provider())
                                )
                            }),
                    )
                    .child(h_flex().gap(px(8.0)).child(confirm).child(cancel)),
            );
        }
        column.into_any_element()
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

/// A select with no value shows its placeholder ("Swap with…") in the muted tone; the label sits
/// over the empty trigger and lets clicks through to it.
fn placeholder_select(p: &SettingsPalette, select: AnyElement) -> AnyElement {
    div()
        .relative()
        .child(select)
        .child(
            div()
                .absolute()
                .left(px(13.0))
                .top_0()
                .bottom_0()
                .flex()
                .items_center()
                .text_size(px(14.0))
                .text_color(hsla(p.muted))
                .child(ghostex_i18n::tr("Swap with…")),
        )
        .into_any_element()
}
