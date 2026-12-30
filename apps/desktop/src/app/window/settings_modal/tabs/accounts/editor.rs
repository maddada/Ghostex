//! An account's page. The header opens the name and session badge fields immediately below it.
//!
//! CDXC:Settings 2026-12-28 DECISION:
//! User picked "New" for the account page on the page of drawings: three groups, Usage, When Ghostex uses it and Sign-ins (sign_ins.rs), with Start a chat in the header and Advanced and Remove last. How the account is used is said once, by the Use this account menu, so the header's "Auto-switch on/off" tag (2026-10-14) is gone and its quiet line says how the account stands. Supersedes the Preferences, Website, Start work, Computers and one-year sign-in cards.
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
    FieldStates, Off, ROW_MIN_HEIGHT, ROW_PADDING_X, RowSpec, SizedButtonSize, SizedButtonVariant,
    setting_row, settings_icon, settings_list_item, settings_section, settings_select,
    settings_sized_button, settings_text_input, settings_text_input_with_disabled, switch_control,
    tooltip_text,
};
use super::super::super::palette::SettingsPalette;
use super::data::{Account, helper_label, normalize_account_indicator_input};
use super::rows::standing_words;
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
use serde_json::{Value, json};

/// The width of every text field and menu in the detail pane.
pub(crate) const DETAIL_CONTROL_WIDTH: f32 = 194.0;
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
    /// The same for the badge.
    pub(crate) saved_indicator: String,
    pub(crate) remove: bool,
    pub(crate) advanced: bool,
    pub(super) editing: bool,
    pub(super) confirm_reset: Option<String>,
    pub(super) reset_busy: bool,
    pub(super) reset_notice: Option<String>,
    pub(crate) swap_target: String,
    /// Keep its chats apart waits for an answer: on or off, and how many chats run (workspace.rs).
    pub(super) apart_waits: Option<(bool, u64)>,
}

impl EditorDraft {
    pub(super) fn new(account: &Account) -> Self {
        Self {
            name: account.name(),
            saved_name: account.name(),
            indicator: account.indicator(),
            saved_indicator: account.indicator(),
            remove: false,
            advanced: false,
            editing: false,
            confirm_reset: None,
            reset_busy: false,
            reset_notice: None,
            swap_target: String::new(),
            apart_waits: None,
        }
    }

    /// Takes what is saved now where the user changed nothing.
    fn follow(&mut self, account: &Account) {
        let name = account.name();
        if !self.name_edited() {
            self.name = name.clone();
        }
        self.saved_name = name;
        let indicator = account.indicator();
        if self.indicator == self.saved_indicator {
            self.indicator = indicator.clone();
        }
        self.saved_indicator = indicator;
    }

    fn name_edited(&self) -> bool {
        self.name.trim() != self.saved_name.trim()
    }

    /// What saves the name and badge the user changed on `account`, `None` when nothing did.
    fn update(&self, account: &Account) -> Option<Value> {
        let name =
            Some(self.name.trim()).filter(|name| self.name_edited() && *name != account.name());
        let indicator = Some(&self.indicator).filter(|indicator| {
            **indicator != self.saved_indicator && **indicator != account.indicator()
        });
        if name.is_none() && indicator.is_none() {
            return None;
        }
        // gxserver wants the name, the colour and the switching with every update.
        let mut params = json!({
            "operation": "update",
            "id": account.id(),
            "name": name.map_or_else(|| account.name(), str::to_string),
            "color": account.color(),
            "eligible": account.eligible(),
        });
        if let Some(indicator) = indicator {
            params["indicator"] = json!(indicator);
        }
        Some(params)
    }
}

impl AccountsTab {
    pub(crate) fn editor_draft(&mut self, account: &Account) -> EditorDraft {
        let draft = self
            .editors
            .entry(account.id())
            .or_insert_with(|| EditorDraft::new(account));
        draft.follow(account);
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

    /// Saves the pane's name and badge when the user changed them. A blank name goes back to the
    /// saved one instead. Nothing is saved from accounts this visit hasn't read.
    pub(crate) fn commit_editor(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(draft) = self.editors.get(id).cloned() else {
            return;
        };
        let client = self.client.read(cx);
        let Some(account) = client
            .data
            .as_ref()
            .filter(|_| client.answered)
            .and_then(|data| {
                data.accounts()
                    .into_iter()
                    .find(|account| account.id() == id)
            })
        else {
            return;
        };
        if draft.name_edited() && draft.name.trim().is_empty() {
            self.update_editor(id, cx, |draft| {
                draft.name = account.name();
                draft.saved_name = account.name();
            });
            return;
        }
        if let Some(params) = draft.update(&account) {
            self.account_request(params, None, cx);
        }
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
        let busy = self.client.read(cx).off(cx);
        let id = account.id();
        let provider = super::data::chat_provider(&account.provider()).unwrap_or("codex");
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
        let edit = settings_sized_button(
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
        let buttons = [Some(edit), self.start_chat_button(p, account, cx)];
        let mut blocks: Vec<AnyElement> = vec![self.render_detail_header(
            p,
            account,
            &draft,
            connected,
            hide,
            buttons.into_iter().flatten().collect(),
        )];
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
                    .px(px(ROW_PADDING_X))
                    .py(px(12.0))
                    .rounded(px(MODAL_RADIUS_CONTROL))
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .bg(hsla(p.foreground_alpha(0.03)))
                    .text_size(px(12.5))
                    .line_height(px(17.0))
                    .text_color(hsla(p.muted))
                    .child(ghostex_i18n::tr("Hidden from the sidebar. New chats, switches and usage checks skip this account. Your login stays saved and open chats keep running."))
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
                    ghostex_i18n::tr_args(
                        "Reconnect {account}",
                        &[("account", &account_text(&account.shown_name(), hide))],
                    ),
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
                Some(from) => self.here_or_there(&ghostex_i18n::tr_args("Added from {from}. Logins stay on each computer, so sign in on this one once to use it here.", &[("from", &from)]), |name| ghostex_i18n::tr_args("Added from {from}. Logins stay on each computer, so sign in on {name} once to use it there.", &[("from", &from), ("name", &name)]), cx),
                None if on_token.is_some() => ghostex_i18n::tr_args(
                    "Its sign-in ended. Chats run on the one-year one since {time} until you sign in again.",
                    &[("time", on_token.as_deref().unwrap_or_default())],
                ),
                None => ghostex_i18n::tr("Its login stopped working. Reconnect to see its usage and use it again.").to_string(),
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
                    .px(px(ROW_PADDING_X))
                    .py(px(12.0))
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
                    .px(px(2.0))
                    .child(status_tag(
                        p,
                        "Connected. Usage is up to date.",
                        TagTone::Success,
                    ))
                    .into_any_element(),
            );
        }
        blocks.extend(self.detail_usage(p, account, window, cx));
        blocks.extend(self.render_uses(p, account, busy, window, cx));
        blocks.extend(self.render_sign_ins(p, account, cx));
        blocks.extend(self.render_last_rows(p, account, accounts, &draft, busy, hide, window, cx));
        v_flex()
            .id(SharedString::from(format!("account-{id}-detail")))
            .w_full()
            .pt(px(4.0))
            .gap(px(24.0))
            .children(blocks)
            .into_any_element()
    }

    /// The badge, the name, who and how the account is, and its buttons.
    fn render_detail_header(
        &self,
        p: &SettingsPalette,
        account: &Account,
        draft: &EditorDraft,
        connected: bool,
        hide: bool,
        buttons: Vec<AnyElement>,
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
            let mut parts = vec![label.to_string()];
            if !email.is_empty() && email != account.name() {
                parts.push(account_text(&email, hide));
            }
            if connected && !account.needs_sign_in() {
                parts.push(tr_text("Connected").to_string());
            } else {
                parts.extend(standing_words(account).map(|words| tr_text(words).to_string()));
            }
            parts.join(" · ")
        };
        // CDXC:AgentProviders 2026-10-08 DECISION: User: show why gxserver set an account to Manual, as a short line under its Automatic/Manual status ("Subscription access disabled"), with the full reason in its tooltip. Since 2026-12-28 the line stands under the account's name.
        let disabled = account.disabled_reason().filter(|_| !account.eligible() && !account.user_disabled()).map(|reason| {
            div()
                .id(SharedString::from(format!("account-{id}-disabled-reason")))
                .text_size(px(11.5))
                .text_color(hsla(p.destructive))
                .tooltip(tooltip_text(ghostex_i18n::tr_args("{reason} Ghostex only uses this account when you pick it now. Set Use this account back to Automatically, reconnect it, or pick it for a session when its access works again.", &[("reason", &reason)])))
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
                    )
                    .children(disabled),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .ml_auto()
                    .gap(px(8.0))
                    .children(buttons),
            )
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
        busy: Off,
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
        // A Grok chat never moves by itself, so there is one Manual and nothing to say of moving.
        let stays = account.provider() == "grok";
        let value = if stays && value == "rigid" {
            "manual"
        } else {
            value
        };
        let options: Vec<_> = [
            ("auto", "Automatically"),
            ("manual", if stays { "Manual" } else { "Manual (flexible)" }),
            ("rigid", "Manual (rigid)"),
            ("paused", "Paused"),
        ]
        .into_iter()
        .filter(|(value, _)| !stays || *value != "rigid")
        .map(|(value, label)| SettingOption {
            label: label.into(),
            value: value.into(),
        })
        .collect();
        let description = match value {
            "auto" if stays => "New chats can use it.",
            "manual" if stays => "Only used when you choose it.",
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

    /// Start a chat on this account, on this computer only.
    fn start_chat_button(
        &self,
        p: &SettingsPalette,
        account: &Account,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.client.read(cx).machine().is_some()
            || account.user_disabled()
            || account.status() != "ready"
        {
            return None;
        }
        let (agent, id) = (account.provider(), account.id());
        let block = self.chat_launch_block(cx);
        Some(settings_sized_button(
            p,
            SharedString::from(format!("account-{id}-start-chat")),
            "Start a chat",
            None,
            None,
            SizedButtonVariant::Primary,
            SizedButtonSize::Sm,
            block.is_some(),
            block,
            move |page: &mut Self, window, cx| page.start_chat_on(&agent, &id, window, cx),
            cx,
        ))
    }

    /// When Ghostex uses it: how, for which workspace, whether every new chat starts on it, its usage in the sidebar,
    /// and the chat Settings was opened from.
    fn render_uses(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        busy: Off,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut rows = vec![self.render_use_row(p, account, busy, window, cx)];
        rows.extend(self.workspace_rows(p, account, busy, window, cx));
        if !account.user_disabled() {
            rows.extend(self.always_start_row(p, account, busy, cx));
            let id = account.id();
            let sidebar_account = account.clone();
            rows.push(setting_row(
                p,
                SharedString::from(format!("account-editor-{id}-sidebar")),
                RowSpec::new("Show its usage in the sidebar"),
                None,
                switch_control(
                    p,
                    SharedString::from(format!("account-editor-{id}-sidebar-switch")),
                    "Show its usage in the sidebar",
                    account.show_in_titlebar(),
                    busy,
                    Some("Accounts are being updated.".into()),
                    move |page: &mut Self, next, _window, cx| {
                        page.set_sidebar_usage(&sidebar_account, next, cx)
                    },
                    cx,
                ),
                cx,
            ));
            rows.extend(self.chat_row(p, Some(account), cx));
        }
        settings_section(p, "When Ghostex uses it", None, None, rows)
            .map(IntoElement::into_any_element)
    }

    /// Every new chat of this agent starts on the account while it is on; off goes back to the
    /// automatic choice (New chats start on, in rules.rs).
    fn always_start_row(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        busy: Off,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let provider = super::data::chat_provider(&account.provider()).unwrap_or("codex");
        let id = account.id();
        let hide = self.hide_emails(cx);
        let unread = self.never_read(cx);
        let sidebar = unread.then(|| self.sidebar_accounts(cx));
        let data = self.client.read(cx).data.as_ref().or(sidebar.as_ref())?;
        let choice = data.new_session_choice(provider);
        let on = choice["rule"] == "pinned" && choice["id"] == id.as_str();
        if !on && account.status() != "ready" {
            return None;
        }
        let label = match provider {
            "claude" => "Always start new Claude chats here",
            "grok" => "Always start new Grok Build chats here",
            _ => "Always start new Codex chats here",
        };
        let hint = if on {
            "Chats already open stay on their accounts.".to_string()
        } else {
            let now = self.new_chats_label(data, provider, hide);
            ghostex_i18n::tr_args("Now: {account}", &[("account", &now)])
        };
        let row = RowSpec::new(label);
        let row = match unread {
            true => row.hint_coming(hint).coming(true),
            false => row.hint(hint),
        };
        Some(setting_row(
            p,
            SharedString::from(format!("account-editor-{id}-always")),
            row,
            None,
            switch_control(
                p,
                SharedString::from(format!("account-editor-{id}-always-switch")),
                label,
                on,
                busy,
                Some("Accounts are being updated.".into()),
                move |page: &mut Self, next, _window, cx| {
                    let choice = if next {
                        json!({ "rule": "pinned", "id": id })
                    } else {
                        json!({ "rule": "auto" })
                    };
                    page.account_request(
                        json!({ "operation": "defaultAccount", "provider": provider, "choice": choice }),
                        None,
                        cx,
                    );
                },
                cx,
            ),
            cx,
        ))
    }

    /// The rare things at the end: the account's number under Advanced, and Remove.
    #[allow(clippy::too_many_arguments)]
    fn render_last_rows(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        accounts: &[Account],
        draft: &EditorDraft,
        busy: Off,
        hide: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let id = account.id();
        let mut rows: Vec<AnyElement> = Vec::new();
        // A synced account without a local slot has no number to swap.
        // Grok Build accounts have no helper tool that orders them.
        let can_swap = account.provider() != "grok"
            && !account.selector().is_empty()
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
                    .min_h(px(ROW_MIN_HEIGHT))
                    .px(px(ROW_PADDING_X))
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
                                ghostex_i18n::tr_args(
                                    "Account number {selector}",
                                    &[("selector", &account.selector())],
                                )
                            }),
                    )
                    .into_any_element(),
            );
            if open {
                rows.push(
                    self.render_number_row(p, account, accounts, draft, busy, hide, window, cx),
                );
            }
        }
        let mut blocks: Vec<AnyElement> = Vec::new();
        if draft.remove {
            blocks.extend(
                settings_section(p, "", None, None, rows).map(IntoElement::into_any_element),
            );
            blocks.push(self.render_remove_confirmation(p, account, busy, hide, cx));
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
                ghostex_i18n::tr("Remove from Ghostex"),
                Some(
                    div()
                        .child(if account.provider() == "grok" && account.selector() != "1" {
                            ghostex_i18n::tr("Its sign-in is deleted, so a chat still running on it stops answering. The history stays.").to_string()
                        } else {
                            ghostex_i18n::tr_args(
                                "The saved login stays in {helper}.",
                                &[("helper", helper_label(&account.provider()))],
                            )
                        })
                        .into_any_element(),
                ),
                Some(remove),
            ));
            blocks.extend(
                settings_section(p, "", None, None, rows).map(IntoElement::into_any_element),
            );
        }
        blocks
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
                .description(ghostex_i18n::tr_args("Up to two letters or numbers on this account's session icons, such as cw for Claude work. Enter - to show none, or leave it empty to show its number, {selector}.", &[("selector", &account.selector())]))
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
                .child(div().flex_1().min_w_0().child(settings_text_input_with_disabled(
                    p,
                    &indicator_input,
                    None,
                    false,
                    self.client.read(cx).unread(cx),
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
        busy: Off,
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
                busy.or(target.is_empty()),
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
            RowSpec::new(ghostex_i18n::tr_args("Account number {selector}", &[("selector", &account.selector())]))
            .hint(if account.provider() == "claude" {
                "Swap numbers in Claude Swap. Stop chats on both accounts first."
            } else {
                "Swap numbers in Codex Swap. Chats keep their accounts."
            }).description(
                if account.provider() == "claude" {
                    ghostex_i18n::tr_args("{helper}'s number for this login (cswap run {selector}). Swap it with another account to change the order. Stop sessions using either account first.", &[("helper", &helper), ("selector", &account.selector())])
                } else {
                    ghostex_i18n::tr_args("{helper}'s number for this login (xswap run {selector}). Swap it with another account to change the order.", &[("helper", &helper), ("selector", &account.selector())])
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
        busy: Off,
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
            // A Grok account that was added has its sign-in nowhere else; number 1 is the computer's own.
            let deletes_sign_in = account.provider() == "grok" && account.selector() != "1";
            let sessions = account.session_count();
            let effect = match sessions {
                0 => ghostex_i18n::tr("No saved chats are linked.").to_string(),
                1 => ghostex_i18n::tr(
                    "One saved chat is linked. Choose another account to resume it.",
                )
                .to_string(),
                count => ghostex_i18n::tr_args(
                    "{count} saved chats are linked. Choose another account to resume them.",
                    &[("count", &count.to_string())],
                ),
            };
            column = column.child(
                v_flex()
                    .w_full()
                    .gap(px(8.0))
                    .px(px(ROW_PADDING_X))
                    .py(px(12.0))
                    .rounded(px(MODAL_RADIUS_CONTROL))
                    .border_1()
                    .border_color(hsla(css_fade(p.destructive, 0.35)))
                    .bg(hsla(css_fade(p.destructive, 0.06)))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(p.foreground))
                            .child(ghostex_i18n::tr_args("Remove {account} from {place}?", &[("account", &account_text(&account.shown_name(), hide)), ("place", &computer.as_deref().unwrap_or("Ghostex"))])),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .line_height(px(17.0))
                            .text_color(hsla(p.muted))
                            .child(if account.usage_only() {
                                match computer.as_deref() { Some(computer) => ghostex_i18n::tr_args("Its sign-in is deleted from {computer}. You can add it again at any time.", &[("computer", computer)]), None => ghostex_i18n::tr("Its sign-in is deleted from this computer. You can add it again at any time.").to_string() }
                            } else if deletes_sign_in {
                                effect
                            } else {
                                ghostex_i18n::tr_args("{effect} Your login and history stay in {helper}.", &[("effect", &effect), ("helper", &helper_label(&account.provider()))])
                            }),
                    )
                    .children(deletes_sign_in.then(|| {
                        div()
                            .text_size(px(12.5))
                            .line_height(px(17.0))
                            .text_color(hsla(p.muted))
                            .child(tr_text("Its sign-in is deleted, so a chat still running on it stops answering. The history stays."))
                    }))
                    .child(h_flex().gap(px(8.0)).child(confirm).child(cancel)),
            );
        }
        column.into_any_element()
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn account(name: &str, badge: &str) -> Account {
        Account {
            raw: json!({
                "id": "a", "provider": "claude", "name": name, "indicator": badge,
                "color": "blue", "eligible": true,
            }),
        }
    }

    #[test]
    fn a_draft_nobody_touched_follows_what_is_saved() {
        let mut draft = EditorDraft::new(&account("Work", "w"));
        let now = account("Office", "of");
        draft.follow(&now);
        assert_eq!(
            (draft.name.as_str(), draft.indicator.as_str()),
            ("Office", "of")
        );
        assert_eq!(draft.update(&now), None);
    }

    #[test]
    fn only_what_the_user_changed_is_saved() {
        let mut draft = EditorDraft::new(&account("Work", "w"));
        draft.name = "Agency".into();
        let now = account("Work", "of");
        draft.follow(&now);
        let saved = draft.update(&now).expect("the new name");
        assert_eq!(saved["name"], "Agency");
        assert_eq!(saved.get("indicator"), None);

        let mut draft = EditorDraft::new(&account("Work", "w"));
        draft.indicator = "x".into();
        let now = account("Office", "of");
        draft.follow(&now);
        let saved = draft.update(&now).expect("the new badge");
        assert_eq!(
            (&saved["name"], &saved["indicator"]),
            (&json!("Office"), &json!("x"))
        );
    }
}
